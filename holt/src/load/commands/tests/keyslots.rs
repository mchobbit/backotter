//! Tests of commands/keyslots.rs.

use super::{
    ARGON2_SLOT0, BIOS_SWAP, BIOS_SWAP_FSTAB, DATA_UUID, GRUB_212, LUKS2_UNREAD, PBKDF2_SLOT1,
    boot_key_adds, built_from, data_content, data_crypttab, data_luks, every_command, every_step,
    grub_luks_layout, luks_format_of, pbkdf_notes, root_passphrase, swapped,
};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::load::codes::{Note, NoteCode, ProblemCode};
use crate::load::commands::Built;
use crate::load::commands::keyslots::{KEY_FILES, luks_grub_passphrase_keyslot};
use crate::load::layout::{Layout, sample};

const GRUB_214: Option<&str> = Some("2.14-2ubuntu2.1");

/// crypto-3: GRUB reading /boot through the container needs a PBKDF2
/// keyslot for the new passphrase (the source's GRUB opened it by its
/// second, argon2id first): the cost of the strongest untokened PBKDF2 one
/// (the user's decision, 2026-12-21); with none, PBKDF2 benchmarked, and a
/// note.  Without GRUB, the first untokened keyslot's, as before (A29).
/// GRUB 2.12 throughout, which opens no argon2 keyslot.
#[test]
fn a_new_passphrases_keyslot_takes_a_pbkdf_that_fits_its_use() {
    let mut wrong = Vec::new();
    let weak = PBKDF2_SLOT1
        .replace(r#""id": "1""#, r#""id": "2""#)
        .replace("2000000", "500000");
    let grub_slots = format!("{ARGON2_SLOT0}, {weak}, {PBKDF2_SLOT1}");
    for (what, key) in [("key file", Some("/etc/keys/root.key")), ("typed", None)] {
        let b = built_from(&grub_luks_layout(&grub_slots, key, GRUB_212), &[]);
        let c = root_passphrase(&b);
        let strongest = [
            "--pbkdf=pbkdf2 ",
            "--pbkdf-force-iterations=2000000 ",
            "--hash=sha256 ",
        ];
        if !strongest.iter().all(|x| c.contains(x)) && b.problems.is_empty() {
            wrong.push(format!("GRUB's passphrase ({what}), no problem: {c}"));
        }
    }
    // No PBKDF2 keyslot: PBKDF2 still, benchmarked, and a note.
    let b = built_from(&grub_luks_layout(ARGON2_SLOT0, None, GRUB_212), &[]);
    let c = root_passphrase(&b);
    if !c.contains("--pbkdf=pbkdf2 ")
        || c.contains("--pbkdf-force-iterations")
        || c.contains("argon2")
    {
        wrong.push(format!("GRUB's passphrase, no PBKDF2 keyslot: {c}"));
    }
    if !b.notes.iter().any(|n| n.contains("no PBKDF2 keyslot")) {
        wrong.push(format!("no note: {:?}", b.notes));
    }
    // GRUB not reading it: the first untokened keyslot's, as before.
    let b = built_from(&grub_luks_layout(&grub_slots, None, None), &[]);
    let c = root_passphrase(&b);
    if !c.contains("--pbkdf=argon2id ") {
        wrong.push(format!("not GRUB's: {c}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A LUKS2 keyslot ID as a dump gives it: argon2id at COST KiB of memory,
/// or PBKDF2 sha256 at COST iterations.
fn keyslot(id: u32, kdf: &str, cost: u64) -> String {
    let c = match kdf {
        "pbkdf2" => format!(r#""kdf_hash": "sha256", "kdf_iterations": {cost}"#),
        _ => format!(r#""kdf_time": 4, "kdf_memory": {cost}, "kdf_cpus": 4"#),
    };
    format!(r#"{{"id": "{id}", "type": "luks2", "key_bits": 512, "kdf": "{kdf}", {c}}}"#)
}

/// JSON with crypttab's options for the test root OPTIONS.
fn with_tab_options(json: &str, options: &[&str]) -> String {
    let mut v = crate::json::parse(json).unwrap();
    v.at_mut(&["storage", "crypttab", "0"]).unwrap().put(
        "options",
        Value::Arr(options.iter().map(|o| Value::from(*o)).collect()),
    );
    v.compact()
}

/// What the new passphrase's keyslot of the test root gets from GRUB's
/// passphrase choice: PBKDF2 sha256 at Some(iterations), or None when they
/// are benchmarked; the notes are LuksPbkdf's.  Panics on any other cost.
fn grub_passphrase_cost(b: &Built) -> (Option<u64>, Vec<String>) {
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let c = root_passphrase(b);
    assert!(
        c.contains("--pbkdf=pbkdf2 ") && !c.contains("argon2"),
        "{c}"
    );
    let n = c
        .split(' ')
        .find_map(|w| w.strip_prefix("--pbkdf-force-iterations="))
        .map(|n| n.parse().unwrap());
    // (With no PBKDF2 keyslot left to go by, none is said: the test root's
    // volume key digest records none.)
    assert!(
        c.contains("--hash=sha256 ") || (n.is_none() && !c.contains("--hash=")),
        "{c}"
    );
    (n, pbkdf_notes(b))
}

/// crypto-3 with a GRUB that may open argon2 keyslots (2.14 on, or its
/// version not in the dump): with an argon2 keyslot no token names beside
/// PBKDF2 ones, the passphrase's own may be the argon2 one and the PBKDF2
/// ones key files' at any cost, so none is copied: PBKDF2 benchmarked here,
/// and a note says why.  58d3a190's review (F-R1: debian13-hostile-l2
/// without its slot 2) and 2918d3ef8's: crypttab's key file alone; a second
/// key file beside it; a key file crypttab doesn't name.  The key file's
/// own keyslot keeps its cost.
#[test]
fn a_grub_that_opens_argon2_leaves_mixed_keyslots_costs_alone() {
    let argon = keyslot(0, "argon2id", 262_144);
    let tab = Some("/etc/keys/root.key");
    let mut wrong = Vec::new();
    for grub in [GRUB_214, Some("")] {
        for (what, slots, key, named) in [
            (
                "one key file",
                vec![keyslot(1, "pbkdf2", 100_000)],
                tab,
                "keyslot 1 (PBKDF2)",
            ),
            // The stronger is the key file's, or an old key file's cheap one.
            (
                "two key files",
                vec![keyslot(1, "pbkdf2", 100_000), keyslot(2, "pbkdf2", 1000)],
                tab,
                "keyslots 1, 2 (PBKDF2)",
            ),
            // The initramfs's own (/etc/cryptsetup-keys.d, rd.luks.key=).
            (
                "no key file crypttab names",
                vec![keyslot(1, "pbkdf2", 1000)],
                None,
                "keyslot 1 (PBKDF2)",
            ),
        ] {
            let slots = format!("{argon}, {}", slots.join(", "));
            let b = built_from(&grub_luks_layout(&slots, key, grub), &[]);
            let (cost, notes) = grub_passphrase_cost(&b);
            let grub_said = if grub == Some("") {
                "GRUB (its version isn't in the dump) may open argon2"
            } else {
                "GRUB (2.14-2ubuntu2.1) may open argon2"
            };
            if cost.is_some()
                || notes.len() != 1
                || !["keyslot 0 (argon2)", named, grub_said, "benchmarked here"]
                    .iter()
                    .all(|x| notes[0].contains(x))
            {
                wrong.push(format!("{what}, GRUB {grub:?}: {cost:?}, {notes:?}"));
            }
            if key.is_none() {
                continue;
            }
            // The key file's own keyslot (the boot stage's), and the
            // passphrase given instead of asked for.
            let boot = boot_key_adds(&b).join("\n");
            if !boot.contains(&format!("luksAddKey --key-file={RUN_DIR}/keys/cryptroot --pbkdf=pbkdf2 --pbkdf-force-iterations=100000 ")) {
                wrong.push(format!("{what}, GRUB {grub:?}: the key file's keyslot\n{boot}"));
            }
            let b = built_from(
                &grub_luks_layout(&slots, key, grub),
                &["--key-file", "cryptroot=/k/pw"],
            );
            let f = luks_format_of(&b).join(" ");
            if !(f.contains("--key-file=/k/pw")
                && f.contains("--pbkdf=pbkdf2")
                && !f.contains("--pbkdf-force-iterations"))
                || pbkdf_notes(&b).len() != 1
            {
                wrong.push(format!(
                    "{what}, GRUB {grub:?}, given: {f}, {:?}",
                    pbkdf_notes(&b)
                ));
            }
        }
        // PBKDF2 alone: GRUB's passphrase opened one of them.
        let two = format!(
            "{}, {}",
            keyslot(0, "pbkdf2", 400_000),
            keyslot(1, "pbkdf2", 100_000)
        );
        let got = grub_passphrase_cost(&built_from(&grub_luks_layout(&two, tab, grub), &[]));
        if got != (Some(400_000), vec![]) {
            wrong.push(format!("PBKDF2 alone, GRUB {grub:?}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// crypto-3 with a GRUB before 2.14, which opens no argon2 keyslot: the
/// passphrase it asked for opened a PBKDF2 one, so a lone one is copied and
/// no note written, though a key file's keyslot isn't known (2918d3ef8's
/// review: slot 0 the passphrase's, slot 1 crypttab's key file's, argon2id
/// as cryptsetup's luksAddKey makes it); of more, the strongest, as before
/// (debian13-hostile-l2, whose GRUB is this one: its slot 2).
#[test]
fn a_grub_before_2_14_opened_a_pbkdf2_keyslot() {
    let tab = Some("/etc/keys/root.key");
    let l2 = format!(
        "{}, {}, {}",
        keyslot(0, "argon2id", 262_144),
        keyslot(1, "pbkdf2", 100_000),
        keyslot(2, "pbkdf2", 400_000)
    );
    for (what, slots, key) in [
        (
            "the key file's argon2id",
            format!(
                "{}, {}",
                keyslot(0, "pbkdf2", 400_000),
                keyslot(1, "argon2id", 1_048_576)
            ),
            tab,
        ),
        (
            "the argon2id one first",
            format!(
                "{}, {}",
                keyslot(0, "argon2id", 1_048_576),
                keyslot(1, "pbkdf2", 400_000)
            ),
            None,
        ),
        ("l2", l2, tab),
    ] {
        let b = built_from(&grub_luks_layout(&slots, key, GRUB_212), &[]);
        assert_eq!(grub_passphrase_cost(&b), (Some(400_000), vec![]), "{what}");
    }
}

/// crypttab's `key-slot=1` says which keyslot its key file opens, so that
/// one isn't GRUB's passphrase's: the other's cost is copied, and no note is
/// written, whatever kind the key file's is; with no PBKDF2 one left, PBKDF2
/// benchmarked, and a note that says so.  With both kinds left and a GRUB
/// that may open argon2 keyslots, nothing is copied, and the note names those
/// left alone.  The one keyslot of a container is copied still.
#[test]
fn crypttab_key_slot_places_a_grub_containers_keys() {
    let tab = Some("/etc/keys/root.key");
    let (pass, argon) = (
        keyslot(0, "pbkdf2", 500_000),
        keyslot(0, "argon2id", 262_144),
    );
    for grub in [GRUB_212, GRUB_214, Some("")] {
        let cost = |slots: &[&str], key, options: &[&str]| {
            let t = with_tab_options(&grub_luks_layout(&slots.join(", "), key, grub), options);
            grub_passphrase_cost(&built_from(&t, &[]))
        };
        let pinned = ["luks", "key-slot=1"];
        assert_eq!(
            cost(&[&pass, &keyslot(1, "argon2id", 1_048_576)], tab, &pinned),
            (Some(500_000), vec![]),
            "{grub:?}"
        );
        assert_eq!(
            cost(&[&pass, &keyslot(1, "pbkdf2", 100_000)], tab, &pinned),
            (Some(500_000), vec![]),
            "{grub:?}"
        );
        let (n, notes) = cost(&[&argon, &keyslot(1, "pbkdf2", 1000)], tab, &pinned);
        assert!(
            n.is_none()
                && notes.len() == 1
                && notes[0].contains("no PBKDF2 keyslot of the passphrase's")
                && !notes[0].contains("doesn't say"),
            "{grub:?}: {n:?}, {notes:?}"
        );
        assert_eq!(
            cost(&[&keyslot(1, "pbkdf2", 400_000)], tab, &pinned),
            (Some(400_000), vec![]),
            "{grub:?}"
        );
        let (n, notes) = cost(
            &[
                &argon,
                &keyslot(1, "pbkdf2", 1000),
                &keyslot(2, "pbkdf2", 400_000),
            ],
            tab,
            &pinned,
        );
        if grub == GRUB_212 {
            assert_eq!((n, notes), (Some(400_000), vec![]));
        } else {
            assert!(
                n.is_none()
                    && notes.len() == 1
                    && notes[0].contains("keyslot 0 (argon2), and keyslot 2 (PBKDF2)"),
                "{grub:?}: {n:?}, {notes:?}"
            );
        }
    }
}

/// `key-slot=1` with no key file in crypttab isn't the typed passphrase's
/// keyslot for that (2fce673ca's review, K1): systemd tries
/// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian passes it to
/// a keyscript's key.  A GRUB that may open argon2 keyslots, with an argon2
/// one beside it: PBKDF2 benchmarked, however many iterations keyslot 1 has,
/// and a note.  An earlier GRUB's passphrase did open a PBKDF2 one.
#[test]
fn a_key_slot_without_a_key_file_isnt_taken_for_the_typed_passphrases() {
    for options in [
        &["luks", "key-slot=1"][..],
        &["luks", "keyscript=/usr/local/sbin/usbkey", "keyslot=1"],
    ] {
        for iterations in [1000, 400_000] {
            let slots = format!(
                "{}, {}",
                keyslot(0, "argon2id", 1_048_576),
                keyslot(1, "pbkdf2", iterations)
            );
            let cost = |grub| {
                grub_passphrase_cost(&built_from(
                    &with_tab_options(&grub_luks_layout(&slots, None, grub), options),
                    &[],
                ))
            };
            for grub in [GRUB_214, Some("")] {
                let (n, notes) = cost(grub);
                assert!(
                    n.is_none()
                        && notes.len() == 1
                        && [
                            "keyslot 0 (argon2)",
                            "keyslot 1 (PBKDF2)",
                            "benchmarked here"
                        ]
                        .iter()
                        .all(|x| notes[0].contains(x)),
                    "{options:?}, GRUB {grub:?}: {n:?}, {notes:?}"
                );
            }
            assert_eq!(cost(GRUB_212), (Some(iterations), vec![]), "{options:?}");
        }
    }
}

/// A key file the dump found opening the container (`content.key_files`,
/// where crypttab gives none), with its keyslot: left out of the choice, so
/// no PBKDF2 keyslot of the passphrase's is left; with none, the choice is
/// as without the record.  The argon2 one a key file's: the PBKDF2 one is
/// the passphrase's, and its cost is copied, whatever GRUB opens.
#[test]
fn a_recorded_key_files_keyslot_isnt_a_grub_passphrases() {
    let two = format!(
        "{}, {}",
        keyslot(0, "argon2id", 262_144),
        keyslot(1, "pbkdf2", 100_000)
    );
    for (grub, slot, cost, says) in [
        (GRUB_212, "1", None, "no PBKDF2 keyslot of the passphrase's"),
        (GRUB_214, "1", None, "no PBKDF2 keyslot of the passphrase's"),
        (GRUB_212, "0", Some(100_000), ""),
        (GRUB_214, "0", Some(100_000), ""),
        (GRUB_212, "null", Some(100_000), ""),
        (GRUB_214, "null", None, "keyslot 1 (PBKDF2)"),
    ] {
        let mut v = crate::json::parse(&grub_luks_layout(&two, None, grub)).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap()
            .put(
                "key_files",
                crate::json::parse(&format!(
                    r#"[{{"key_file": "/crypto_keyfile.bin", "slot": {slot}}}]"#
                ))
                .unwrap(),
            );
        let (n, notes) = grub_passphrase_cost(&built_from(&v.compact(), &[]));
        assert_eq!(
            (n, notes.len()),
            (cost, usize::from(cost.is_none())),
            "{grub:?}, slot {slot}: {notes:?}"
        );
        assert!(
            notes.iter().all(|x| x.contains(says)),
            "{grub:?}, slot {slot}: {notes:?}"
        );
    }
}

/// PBKDF2 keyslots of several hashes, where the key file's isn't known
/// (58d3a190c's review, K2): the strongest one's sha512 may be a key file's,
/// and GRUB not open the new passphrase's keyslot by it.  Neither its hash
/// nor any iterations are copied, whatever GRUB's version, a `key-slot=`
/// with no key file in crypttab or the volume key digest's hash: PBKDF2
/// benchmarked with sha256, and a note that says why.  The key file's own
/// keyslot keeps the source's cost.  With one hash only, that one is copied.
#[test]
fn pbkdf2_keyslots_of_several_hashes_lend_a_grub_passphrase_none() {
    let sha512 = |k: String| k.replace(r#""sha256""#, r#""sha512""#);
    let tab = Some("/etc/keys/root.key");
    let (pass, file) = (
        keyslot(0, "pbkdf2", 400_000),
        sha512(keyslot(1, "pbkdf2", 2_000_000)),
    );
    let two = format!("{pass}, {file}");
    let mut wrong = Vec::new();
    for grub in [GRUB_212, GRUB_214, Some("")] {
        for digest in ["sha256", "sha512"] {
            for (key, options) in [
                (tab, &["luks"][..]),
                (None, &["luks"]),
                (None, &["luks", "key-slot=1"]),
            ] {
                let t = swapped(
                    &with_tab_options(&grub_luks_layout(&two, key, grub), options),
                    r#""tokens":[]"#,
                    &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#),
                );
                let b = built_from(&t, &[]);
                let (cost, c, notes) = (
                    grub_passphrase_cost(&b).0,
                    root_passphrase(&b),
                    pbkdf_notes(&b),
                );
                if cost.is_some()
                    || c.contains("sha512")
                    || notes.len() != 1
                    || ![
                        "(keyslot 0 sha256, keyslot 1 sha512)",
                        "gets PBKDF2 with sha256",
                        "benchmarked here",
                    ]
                    .iter()
                    .all(|x| notes[0].contains(x))
                    || notes[0].contains("argon2")
                {
                    wrong.push(format!(
                        "GRUB {grub:?}, digest {digest}, {key:?} {options:?}: {c}\n{notes:?}"
                    ));
                }
            }
        }
        // The key file's own keyslot, in the boot stage.
        let b = built_from(
            &with_tab_options(&grub_luks_layout(&two, tab, grub), &["luks", "key-slot=1"]),
            &[],
        );
        let boot = boot_key_adds(&b).join("\n");
        if !boot.contains("--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha512") {
            wrong.push(format!("GRUB {grub:?}: the key file's keyslot\n{boot}"));
        }
        // One hash, GRUB's passphrase's whichever it opened: copied.
        let one = format!("{}, {file}", sha512(pass.clone()));
        let b = built_from(&grub_luks_layout(&one, tab, grub), &[]);
        let c = root_passphrase(&b);
        if !(c.contains("--pbkdf-force-iterations=2000000 --hash=sha512 ")
            && pbkdf_notes(&b).is_empty())
        {
            wrong.push(format!("GRUB {grub:?}, sha512 alone: {c}"));
        }
    }
    // An argon2 keyslot beside them, which GRUB 2.14 may open: both said.
    let three = format!("{two}, {}", keyslot(2, "argon2id", 262_144));
    for (grub, argon2) in [(GRUB_212, false), (GRUB_214, true)] {
        let (cost, notes) =
            grub_passphrase_cost(&built_from(&grub_luks_layout(&three, tab, grub), &[]));
        let said = notes.len() == 1
            && notes[0].contains("keyslot 1 sha512")
            && notes[0].contains("keyslot 2 (argon2)") == argon2;
        if cost.is_some() || !said {
            wrong.push(format!("three, GRUB {grub:?}: {cost:?} {notes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where the dump (`content.key_files`) or crypttab (its key file and
/// `key-slot=`) says which keyslot is the key file's, it puts the
/// passphrase's in no doubt (8aa4dbe21's review, finding 2), fewer PBKDF2
/// iterations of the same hash or an argon2 one: the other PBKDF2 keyslot's
/// hash and iterations are copied with no note, whatever GRUB's version, and
/// the key file's own keyslot keeps its own.
#[test]
fn a_placed_key_files_keyslot_puts_a_grub_passphrases_in_no_doubt() {
    let mut wrong = Vec::new();
    for (file, its) in [
        (
            keyslot(1, "pbkdf2", 1000),
            [
                "--pbkdf=pbkdf2",
                "--pbkdf-force-iterations=1000",
                "--hash=sha256",
            ],
        ),
        (
            keyslot(1, "argon2id", 1_048_576),
            [
                "--pbkdf=argon2id",
                "--pbkdf-memory=1048576",
                "--pbkdf-force-iterations=4",
            ],
        ),
    ] {
        let slots = format!("{}, {file}", keyslot(0, "pbkdf2", 400_000));
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let pinned = with_tab_options(
                &grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub),
                &["luks", "key-slot=1"],
            );
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put(
                    "key_files",
                    crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#)
                        .unwrap(),
                );
            for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                let b = built_from(&t, &[]);
                let got = grub_passphrase_cost(&b);
                if got != (Some(400_000), vec![]) {
                    wrong.push(format!("{what}, GRUB {grub:?}, {its:?}: {got:?}"));
                }
                let boot = boot_key_adds(&b).join("\n");
                if !its.iter().all(|o| boot.contains(&format!("{o} "))) {
                    wrong.push(format!(
                        "{what}, GRUB {grub:?}: the key file's keyslot isn't at {its:?}\n{boot}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A key file can hold the typed passphrase itself, so its keyslot, left out
/// as the dump or crypttab says, may be GRUB's passphrase's still (8aa4dbe21's
/// review, finding 3).  With more than twice the iterations of the strongest
/// PBKDF2 one left, that one may be another key's: nothing is copied, and a
/// note says why, whatever GRUB's version.  With twice as many or fewer, the
/// one left is copied, no note: two
/// benchmarked on one machine differ by chance (F1 of 904f1d11's review:
/// 2011023 beside the passphrase's 1923992).
#[test]
fn a_key_files_stronger_keyslot_leaves_the_cost_of_a_weaker_one_alone() {
    let p = |i, n| keyslot(i, "pbkdf2", n);
    let more = |a: &str, b: &str| {
        vec![
            format!("{a}, left out as a key file's"),
            format!("has more than twice the iterations of {b}, the most of the others"),
            "benchmarked here".into(),
        ]
    };
    let first = more(
        "keyslot 0 (400000 iterations)",
        "keyslot 1 (1000 iterations)",
    );
    let mut wrong = Vec::new();
    // (the keyslots, the key file's in 0; what is copied; what a note says)
    for (slots, cost, says) in [
        (vec![p(0, 400_000), p(1, 1000)], None, first),
        (
            vec![p(0, 400_000), p(1, 1000), p(2, 199_999)],
            None,
            more(
                "keyslot 0 (400000 iterations)",
                "keyslot 2 (199999 iterations)",
            ),
        ),
        (
            vec![p(0, 400_000), p(1, 1000), p(2, 200_000)],
            Some(200_000),
            vec![],
        ),
        (
            vec![p(0, 2_011_023), p(1, 1_923_992)],
            Some(1_923_992),
            vec![],
        ),
        (vec![p(0, 1000), p(1, 400_000)], Some(400_000), vec![]),
    ] {
        let slots = slots.join(", ");
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let pinned = with_tab_options(
                &grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub),
                &["luks", "key-slot=0"],
            );
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put(
                    "key_files",
                    crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 0}]"#)
                        .unwrap(),
                );
            for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                let (got, notes) = grub_passphrase_cost(&built_from(&t, &[]));
                if got != cost
                    || notes.len() != usize::from(cost.is_none())
                    || !says.iter().all(|x| notes[0].contains(x))
                {
                    wrong.push(format!(
                        "{what}, GRUB {grub:?}, {slots}: {got:?}, {notes:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The key file whose keyslot was left out may hold the typed passphrase
/// itself, so another hash there puts the one that would be copied in doubt,
/// however many iterations either has (2a2d402a's review, findings 2 and 3):
/// counts of two hashes don't compare, and GRUB may know only one of the two.
/// Nothing is copied: sha256 benchmarked, and a note says why, whatever
/// GRUB's version and the volume key digest's hash.  Its argon2 keyslot does
/// so too, where the source's GRUB may open argon2 and the hash to copy is
/// neither sha256 nor the digest's: the digest's then, which GRUB checked.
/// One that is the digest's is copied, as GRUB knows it (bc3342b1's review,
/// finding 1).  Its own keyslot, in the boot stage, keeps the source's cost.
#[test]
fn a_key_files_keyslot_of_another_hash_puts_a_grub_passphrases_cost_in_doubt() {
    let p = |i, n, hash: &str| keyslot(i, "pbkdf2", n).replace("sha256", hash);
    let argon = keyslot(1, "argon2id", 1_048_576);
    let mut wrong = Vec::new();
    for digest in ["sha256", "sha512"] {
        for grub in [GRUB_212, GRUB_214, Some("")] {
            // (the passphrase's keyslot, the key file's; the new one's
            // iterations and hash; what a note says)
            let other = |f: &str, k: &str| {
                Some(format!(
                    "keyslot 1 ({f}), left out as a key file's (as the dump found, or crypttab's key-slot= says), has another hash than keyslot 0 ({k}), whose cost would be copied"
                ))
            };
            let mut cases = vec![
                (
                    p(0, 150_000, "sha512"),
                    p(1, 300_000, "sha256"),
                    None,
                    "sha256",
                    other("sha256", "sha512"),
                ),
                (
                    p(0, 2_122_622, "sha512"),
                    p(1, 6_689_480, "sha256"),
                    None,
                    "sha256",
                    other("sha256", "sha512"),
                ),
                (
                    p(0, 400_000, "sha512"),
                    p(1, 1000, "sha256"),
                    None,
                    "sha256",
                    other("sha256", "sha512"),
                ),
                (
                    p(0, 1_000_000, "sha256"),
                    p(1, 1_900_000, "sha512"),
                    None,
                    "sha256",
                    other("sha512", "sha256"),
                ),
                (
                    p(0, 400_000, "sha256"),
                    p(1, 2_000_000, "sha512"),
                    None,
                    "sha256",
                    other("sha512", "sha256"),
                ),
                (
                    p(0, 2_000_000, "sha256"),
                    p(1, 1000, "sha512"),
                    None,
                    "sha256",
                    other("sha512", "sha256"),
                ),
                // One hash, whichever: copied.
                (
                    p(0, 400_000, "sha512"),
                    p(1, 400_000, "sha512"),
                    Some(400_000),
                    "sha512",
                    None,
                ),
                (
                    p(0, 400_000, "sha256"),
                    argon.clone(),
                    Some(400_000),
                    "sha256",
                    None,
                ),
            ];
            cases.push(if grub == GRUB_212 || digest == "sha512" {
                (p(0, 400_000, "sha512"), argon.clone(), Some(400_000), "sha512", None)
            } else {
                (p(0, 400_000, "sha512"), argon.clone(), None, digest, Some("GRUB may not know the hash of keyslot 0 (sha512), whose cost would be copied".into()))
            });
            for (pass, file, cost, hash, says) in cases {
                let slots = format!("{pass}, {file}");
                let f = crate::json::parse(&file).unwrap();
                let own = match f.get_u64_lenient("kdf_iterations") {
                    Some(n) => vec![
                        format!("--pbkdf-force-iterations={n} "),
                        format!("--hash={} ", f.get_str("kdf_hash").unwrap()),
                    ],
                    None => vec!["--pbkdf=argon2id ".into(), "--pbkdf-memory=1048576 ".into()],
                };
                let digests = |t: &str| {
                    swapped(
                        t,
                        r#""tokens":[]"#,
                        &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#),
                    )
                };
                let pinned = with_tab_options(
                    &grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub),
                    &["luks", "key-slot=1"],
                );
                let mut recorded =
                    crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
                recorded
                    .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                    .unwrap()
                    .put(
                        "key_files",
                        crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#)
                            .unwrap(),
                    );
                for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                    let b = built_from(&digests(&t), &[]);
                    assert!(b.problems.is_empty(), "{:?}", b.problems);
                    let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
                    let its =
                        cost.map_or(String::new(), |n| format!("--pbkdf-force-iterations={n} "));
                    let noted = match &says {
                        None => notes.is_empty(),
                        Some(x) => {
                            notes.len() == 1
                                && notes[0].contains(x)
                                && notes[0]
                                    .contains(&format!("gets PBKDF2 with {hash}, which GRUB opens"))
                        }
                    };
                    let boot = boot_key_adds(&b).join("\n");
                    if !(c.contains("--pbkdf=pbkdf2 ")
                        && c.contains(&its)
                        && c.contains("--pbkdf-force-iterations") == cost.is_some()
                        && c.contains(&format!("--hash={hash} "))
                        && noted
                        && own.iter().all(|o| boot.contains(o)))
                    {
                        wrong.push(format!("{what}, GRUB {grub:?}, digest {digest}, {slots}: {c}\n{notes:?}\n{boot}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nothing copied, but the PBKDF2 keyslots the passphrase may have opened all
/// have one hash: the new keyslot gets that one, not the volume key digest's,
/// which none of them has (F6 of 904f1d11's review: both sha256 beside a
/// sha512 digest).  Not where an argon2 keyslot may be the passphrase's and
/// the PBKDF2 ones, a key file's all, have a hash that GRUB may not know: the
/// digest's then, which it checked, as with no PBKDF2 keyslot of the
/// passphrase's at all.  The note names the hash, whichever it is.
#[test]
fn a_benchmarked_grub_passphrase_gets_the_hash_its_keyslots_agree_on() {
    let p = |i, n, hash: &str| keyslot(i, "pbkdf2", n).replace("sha256", hash);
    let argon = keyslot(0, "argon2id", 262_144);
    let mut wrong = Vec::new();
    // (the keyslots, the key file's in 1; GRUB; the digest's hash; the new
    // keyslot's)
    for (slots, grub, digest, hash) in [
        (
            vec![p(0, 1000, "sha256"), p(1, 400_000, "sha256")],
            GRUB_212,
            "sha512",
            "sha256",
        ),
        (
            vec![p(0, 1000, "sha256"), p(1, 400_000, "sha256")],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![p(0, 1000, "sha512"), p(1, 400_000, "sha512")],
            GRUB_214,
            "sha256",
            "sha512",
        ),
        (
            vec![p(0, 1000, "sha512"), p(1, 400_000, "sha256")],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![argon.clone(), p(1, 1000, "sha256"), p(2, 1000, "sha256")],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![argon.clone(), p(1, 1000, "sha256"), p(2, 1000, "sha512")],
            GRUB_214,
            "sha256",
            "sha256",
        ),
        (
            vec![argon.clone(), p(1, 1000, "sha256")],
            GRUB_212,
            "sha512",
            "sha512",
        ),
    ] {
        let t = swapped(
            &with_tab_options(
                &grub_luks_layout(&slots.join(", "), Some("/etc/keys/root.key"), grub),
                &["luks", "key-slot=1"],
            ),
            r#""tokens":[]"#,
            &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#),
        );
        let b = built_from(&t, &[]);
        let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
        if !(c.contains("--pbkdf=pbkdf2 ")
            && !c.contains("--pbkdf-force-iterations")
            && c.matches("--hash=").count() == 1
            && c.contains(&format!("--hash={hash} "))
            && notes.len() == 1
            && notes[0].contains(&format!("gets PBKDF2 with {hash}, which GRUB opens")))
        {
            wrong.push(format!(
                "GRUB {grub:?}, digest {digest}, {slots:?}: {c}\n{notes:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nothing copied, the container keeps the volume key's size still: a
/// keyslot's that may be the passphrase's (the first), not the dump's first
/// one's, which can be unbound, its key of another size (bc3342b1's review,
/// finding 3).  With none that may be the passphrase's, the dump's first.  A
/// key luksFormat refuses (OPAL's, the cipher's and the drive's together) is
/// looked for in the same keyslot, before the wipe.
#[test]
fn a_container_whose_cost_isnt_copied_keeps_the_passphrases_keyslots_key_size() {
    let bits =
        |k: String, n: u32| swapped(&k, r#""key_bits": 512"#, &format!(r#""key_bits": {n}"#));
    let sha512 = |k: String| swapped(&k, r#""sha256""#, r#""sha512""#);
    let (p, a) = (
        |i, n| keyslot(i, "pbkdf2", n),
        |i| keyslot(i, "argon2id", 262_144),
    );
    let unbound = || bits(p(0, 1000), 256);
    let tpm = |i: &str| format!(r#"{{"id": "0", "type": "systemd-tpm2", "keyslots": [{i}]}}"#);
    let deepin = r#", {"id": "1", "type": "usec-full-crypt", "keyslots": ["1"]}"#;
    let plan = |slots: &[String], tokens: &str, grub, segment: &str| {
        let mut v = crate::json::parse(&grub_luks_layout(&slots.join(", "), None, grub)).unwrap();
        let c = v
            .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap();
        c.put(
            "tokens",
            crate::json::parse(&format!("[{tokens}]")).unwrap(),
        );
        c.put(
            "key_files",
            crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 2}]"#).unwrap(),
        );
        if !segment.is_empty() {
            c.put(
                "segments",
                crate::json::parse(&format!("[{segment}]")).unwrap(),
            );
        }
        built_from(&v.compact(), &[])
    };
    let mut wrong = Vec::new();
    // (the keyslots, a TPM's in 0 and a key file's in 2; the tokens; GRUB; the
    // key size; whether a cost is copied)
    for (slots, tokens, grub, size, copied) in [
        (
            vec![unbound(), p(1, 400_000), sha512(p(2, 400_000))],
            tpm(r#""0""#),
            GRUB_212,
            512,
            false,
        ),
        (
            vec![unbound(), p(1, 1000), p(2, 400_000)],
            tpm(r#""0""#),
            GRUB_212,
            512,
            false,
        ),
        (vec![unbound(), a(1)], tpm(r#""0""#), GRUB_212, 512, false),
        (
            vec![unbound(), a(1), p(3, 400_000)],
            tpm(r#""0""#),
            GRUB_214,
            512,
            false,
        ),
        (
            vec![unbound(), a(1), p(3, 400_000)],
            tpm(r#""0""#) + deepin,
            GRUB_212,
            512,
            false,
        ),
        (
            vec![unbound(), p(1, 400_000)],
            tpm(r#""0""#),
            GRUB_212,
            512,
            true,
        ),
        (
            vec![unbound(), p(1, 400_000)],
            tpm(r#""0", "1""#),
            GRUB_212,
            256,
            false,
        ),
    ] {
        let b = plan(&slots, &tokens, grub, "");
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let c = luks_format_of(&b).join(" ");
        if !c.contains(&format!("--key-size={size} "))
            || c.matches("--key-size=").count() != 1
            || pbkdf_notes(&b).is_empty() != copied
        {
            wrong.push(format!(
                "GRUB {grub:?}, {tokens}, {slots:?}: {c}\n{:?}",
                pbkdf_notes(&b)
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let opal = r#"{"id": "0", "type": "hw-opal-crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512}"#;
    let slots = [unbound(), bits(p(1, 400_000), 768), sha512(p(2, 400_000))];
    let codes: Vec<ProblemCode> = plan(&slots, &tpm(r#""0""#), GRUB_212, opal)
        .coded_problems()
        .0
        .iter()
        .map(|p| p.code)
        .collect();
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
    let argon = keyslot(1, "argon2id", 1_048_576);
    let mut wrong = Vec::new();
    for (n, file, grub, noted) in [
        (1000, &argon, GRUB_214, true),
        (1000, &argon, Some(""), true),
        (99_999, &argon, GRUB_214, true),
        (100_000, &argon, GRUB_214, false),
        (2_000_000, &argon, GRUB_214, false),
        (1000, &argon, GRUB_212, false),
        (1000, &keyslot(1, "pbkdf2", 1000), GRUB_214, false),
    ] {
        let slots = format!("{}, {file}", keyslot(0, "pbkdf2", n));
        let pinned = with_tab_options(
            &grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub),
            &["luks", "key-slot=1"],
        );
        let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
        recorded
            .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap()
            .put(
                "key_files",
                crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#).unwrap(),
            );
        for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
            let (cost, notes) = grub_passphrase_cost(&built_from(&t, &[]));
            let said = [
                format!("the cost of the source's keyslot 0, {n} iterations of PBKDF2"),
                "keyslot 1 (argon2), left out as a key file's".into(),
                "cryptsetup luksConvertKey --pbkdf=pbkdf2".into(),
            ];
            if cost != Some(n)
                || notes.len() != usize::from(noted)
                || !notes.iter().all(|x| said.iter().all(|y| x.contains(y)))
            {
                wrong.push(format!(
                    "{what}, GRUB {grub:?}, {slots}: {cost:?}, {notes:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The keyslot deepin's usec-full-crypt token names is the typed passphrase's
/// (the user's decision, 2026-12-14), so where GRUB reads /boot through the
/// container its PBKDF2 cost and hash are copied, no note, whatever the
/// others are and whatever GRUB opens: a cheap one, a key file's with more
/// iterations or another hash, an argon2 one.  An argon2 one's cost is none
/// for PBKDF2, and no other keyslot's is taken for it: benchmarked, and a
/// note names it, as for any passphrase known to be argon2, by a GRUB that
/// opened it (2.14) or can't have (2.12).  (2a2d402a's review, finding 1:
/// every keyslot a token names was left out.)
#[test]
fn deepins_token_says_which_keyslot_is_a_grub_passphrases() {
    let sha512 = |k: String| k.replace(r#""sha256""#, r#""sha512""#);
    let p = |i, n| keyslot(i, "pbkdf2", n);
    let a = |i| keyslot(i, "argon2id", 262_144);
    let mut wrong = Vec::new();
    // (the keyslots, deepin's first; its iterations and hash, or none)
    for (slots, cost) in [
        (vec![p(0, 2_000_000)], Some((2_000_000, "sha256"))),
        (
            vec![p(0, 2_000_000), p(1, 1000)],
            Some((2_000_000, "sha256")),
        ),
        (vec![p(0, 1000), p(1, 2_000_000)], Some((1000, "sha256"))),
        (
            vec![p(0, 400_000), sha512(p(1, 2_000_000))],
            Some((400_000, "sha256")),
        ),
        (
            vec![sha512(p(0, 400_000)), p(1, 2_000_000)],
            Some((400_000, "sha512")),
        ),
        (vec![p(0, 1000), a(1)], Some((1000, "sha256"))),
        (vec![sha512(p(0, 1000)), a(1)], Some((1000, "sha512"))),
        (vec![a(0), p(1, 1000)], None),
        (vec![a(0), p(1, 2_000_000)], None),
        (vec![a(0), a(1)], None),
        (vec![a(0)], None),
    ] {
        let slots = slots.join(", ");
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let deepin = |t: String| {
                swapped(
                    &t,
                    r#""tokens":[]"#,
                    r#""tokens":[{"id":"0","type":"usec-full-crypt","keyslots":["0"]}],"digest_hashes":["sha256"]"#,
                )
            };
            let tab = |options: &[&str]| {
                deepin(with_tab_options(
                    &grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub),
                    options,
                ))
            };
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put(
                    "key_files",
                    crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#)
                        .unwrap(),
                );
            for (what, t) in [
                (
                    "no key file",
                    deepin(with_tab_options(
                        &grub_luks_layout(&slots, None, grub),
                        &["luks"],
                    )),
                ),
                ("crypttab's", tab(&["luks"])),
                ("crypttab's in 1", tab(&["luks", "key-slot=1"])),
                ("crypttab's in 0", tab(&["luks", "key-slot=0"])),
                ("the dump's", deepin(recorded.compact())),
            ] {
                let b = built_from(&t, &[]);
                assert!(b.problems.is_empty(), "{:?}", b.problems);
                let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
                let ok = match cost {
                    Some((n, h)) => c.contains(&format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={n} --hash={h} ")) && notes.is_empty(),
                    None => {
                        c.contains("--pbkdf=pbkdf2 ")
                            && c.contains("--hash=sha256 ")
                            && !c.contains("iterations")
                            && notes.len() == 1
                            && ["keyslot 0, the passphrase's as deepin's usec-full-crypt token says, is argon2id", "benchmarked here"].iter().all(|x| notes[0].contains(x))
                    }
                };
                if !ok {
                    wrong.push(format!("{what}, GRUB {grub:?}, {slots}: {c}\n{notes:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `luks_grub_passphrase_keyslot`: the strongest PBKDF2 keyslot; with a GRUB
/// that may open argon2 ones, none beside an argon2 one (both kinds' ids).
/// Tokens' and reencrypt keyslots aren't the passphrase's, nor one left out
/// of the view as a key file's, of either kind, unless it is a PBKDF2 one of
/// another hash or with more than twice the iterations, or an argon2 one that
/// GRUB may open beside another hash than sha256 and the volume key digest's.
#[test]
fn luks_grub_passphrase_keyslot_leaves_pbkdf2_beside_argon2_to_doubt() {
    let c = |slots: &[&String], tokens: &str| {
        let slots: Vec<&str> = slots.iter().map(|s| s.as_str()).collect();
        crate::json::parse(&format!(
            r#"{{"keyslots": [{}], "tokens": [{tokens}]}}"#,
            slots.join(", ")
        ))
        .unwrap()
    };
    // (The keyslot copied, or the reasons for none, each by its first words.)
    let id_of = |c: &Value, view: &Value, argon2: bool| {
        luks_grub_passphrase_keyslot(c, view, argon2.then_some("2.14-1"))
            .map(|k| k.get_str("id").unwrap().to_string())
            .map_err(|d| {
                let said = |w: &String| {
                    let w = w.replace(&format!("{KEY_FILES}, "), "");
                    // (Each reason's own part: from the first to the second.)
                    [
                        ("so it may be ", " a key file's"),
                        ("the same hash (", ")"),
                        ("", ", the most of the others"),
                        ("", ", whose cost would be copied: "),
                        ("", " the passphrase opened"),
                        ("the source has ", " of the passphrase's"),
                    ]
                    .iter()
                    .find_map(|(a, z)| Some(w.split_once(a)?.1.split_once(z)?.0.to_string()))
                    .unwrap_or_else(|| panic!("{w}"))
                };
                d.why.iter().map(said).collect::<Vec<_>>()
            })
    };
    let id = |c: Value, argon2| id_of(&c, &c, argon2);
    let one = |i: &str| Ok(i.to_string());
    let doubt = |a: &str, p: &str| Err(vec![format!("keyslot {a} (argon2), and {p} (PBKDF2)")]);
    let none = || Err(vec!["no PBKDF2 keyslot".to_string()]);
    let stronger = |f: &str, n: u64, p: &str, m: u64| {
        format!(
            "keyslot {f} ({n} iterations), has more than twice the iterations of keyslot {p} ({m} iterations)"
        )
    };
    let (a0, p1, p2) = (
        keyslot(0, "argon2id", 262_144),
        keyslot(1, "pbkdf2", 100_000),
        keyslot(2, "pbkdf2", 400_000),
    );
    let i0 = keyslot(0, "argon2i", 262_144);
    assert_eq!(id(c(&[&a0, &p1], ""), false), one("1"));
    assert_eq!(id(c(&[&a0, &p1], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&i0, &p1], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(
        id(c(&[&a0, &p1, &p2], ""), true),
        doubt("0", "keyslots 1, 2")
    );
    assert_eq!(id(c(&[&a0, &p1, &p2], ""), false), one("2"));
    // One of them left out as a key file's: the argon2 one, no doubt; a
    // weaker PBKDF2 one, the others' as if it weren't there; one more than
    // twice as strong, none is copied, unless the others are in doubt without
    // it.
    let all = c(&[&a0, &p1, &p2], "");
    assert_eq!(id_of(&all, &c(&[&p1, &p2], ""), true), one("2"));
    assert_eq!(id_of(&all, &c(&[&a0, &p2], ""), false), one("2"));
    assert_eq!(
        id_of(&all, &c(&[&a0, &p2], ""), true),
        doubt("0", "keyslot 2")
    );
    assert_eq!(
        id_of(&all, &c(&[&a0, &p1], ""), false),
        Err(vec![stronger("2", 400_000, "1", 100_000)])
    );
    assert_eq!(
        id_of(&all, &c(&[&a0, &p1], ""), true),
        doubt("0", "keyslot 1")
    );
    assert_eq!(id_of(&all, &c(&[&a0], ""), true), none());
    // Twice the iterations are no more than twice; a crafted dump's count
    // doubles past none.
    for (file, pass, copied) in [
        (200_000, 100_000, true),
        (200_001, 100_000, false),
        (u64::MAX, u64::MAX / 2 + 1, true),
        (u64::MAX, 1, false),
    ] {
        let (p1, p2) = (keyslot(1, "pbkdf2", pass), keyslot(2, "pbkdf2", file));
        let got = id_of(&c(&[&p1, &p2], ""), &c(&[&p1], ""), false);
        assert_eq!(
            got,
            if copied {
                one("1")
            } else {
                Err(vec![stronger("2", file, "1", pass)])
            },
            "{file}, {pass}"
        );
    }
    // One kind alone: no doubt.  The first of two as strong.
    assert_eq!(id(c(&[&p2, &p1], ""), true), one("2"));
    assert_eq!(
        id(c(&[&p1, &keyslot(3, "pbkdf2", 100_000)], ""), true),
        one("1")
    );
    assert_eq!(id(c(&[&a0], ""), true), none());
    assert_eq!(id(c(&[&a0], ""), false), none());
    // A token's keyslot (of either kind) isn't the passphrase's.
    let tpm = |i: u32| format!(r#"{{"id": "0", "type": "systemd-tpm2", "keyslots": ["{i}"]}}"#);
    assert_eq!(
        id(c(&[&a0, &p1, &p2], &tpm(2)), true),
        doubt("0", "keyslot 1")
    );
    assert_eq!(id(c(&[&a0, &p1, &p2], &tpm(0)), true), one("2"));
    // deepin's names the passphrase's: that one alone counts, of either kind.
    // Not when a TPM's names it too, or deepin's names two.
    let deepin =
        |i: &str| format!(r#"{{"id": "1", "type": "usec-full-crypt", "keyslots": [{i}]}}"#);
    for argon2 in [false, true] {
        assert_eq!(id(c(&[&a0, &p1, &p2], &deepin(r#""1""#)), argon2), one("1"));
        assert_eq!(
            id_of(
                &c(&[&a0, &p1, &p2], &deepin(r#""1""#)),
                &c(&[&a0, &p2], ""),
                argon2
            ),
            one("1")
        );
        assert_eq!(id(c(&[&a0, &p1, &p2], &deepin(r#""0""#)), argon2), none());
        assert_eq!(
            id(
                c(&[&p1, &p2], &format!("{}, {}", deepin(r#""1""#), tpm(1))),
                argon2
            ),
            one("2")
        );
        assert_eq!(
            id(
                c(
                    &[&p1, &p2, &keyslot(3, "pbkdf2", 1000)],
                    &deepin(r#""1", "2""#)
                ),
                argon2
            ),
            one("3")
        );
    }
    // A reencrypt keyslot is no passphrase's: not counted.
    let re = r#"{"id": "3", "type": "reencrypt", "kdf": "pbkdf2", "kdf_iterations": 900000}"#
        .to_string();
    assert_eq!(id(c(&[&a0, &p1, &re], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&a0, &p1, &re], ""), false), one("1"));
    // Several hashes among the PBKDF2 ones the passphrase may have opened:
    // none.  Not a token's, nor a reencrypt one's (its hash isn't recorded
    // here).
    let s2 = keyslot(2, "pbkdf2", 400_000).replace("sha256", "sha512");
    let two = c(&[&a0, &p1, &s2], "");
    let words = || Err(vec!["keyslot 1 sha256, keyslot 2 sha512".to_string()]);
    assert_eq!(id_of(&two, &two, false), words());
    assert_eq!(id(c(&[&a0, &p1, &s2], &tpm(2)), false), one("1"));
    // Nor one of another hash left out as a key file's, stronger or weaker;
    // one more than twice as strong of the same hash is a reason of its own.
    let other = |f: &str, p: &str| format!("keyslot {f}, has another hash than keyslot {p}");
    assert_eq!(
        id_of(&two, &c(&[&a0, &p1], ""), false),
        Err(vec![other("2 (sha512)", "1 (sha256)")])
    );
    assert_eq!(
        id_of(&two, &c(&[&a0, &s2], ""), false),
        Err(vec![other("1 (sha256)", "2 (sha512)")])
    );
    let p3 = keyslot(3, "pbkdf2", 1000);
    assert_eq!(
        id_of(&c(&[&p1, &s2, &p3], ""), &c(&[&p3], ""), false),
        Err(vec![
            other("2 (sha512)", "3 (sha256)"),
            stronger("1", 100_000, "3", 1000)
        ])
    );
    // They aren't weighed where those left are in doubt without them.
    assert_eq!(
        id_of(&two, &c(&[&a0, &s2], ""), true),
        doubt("0", "keyslot 2")
    );
    assert_eq!(
        id_of(&c(&[&p1, &s2, &p3], ""), &c(&[&s2, &p3], ""), false),
        Err(vec!["keyslot 2 sha512, keyslot 3 sha256".into()])
    );
    // An argon2 one left out: only with a GRUB that may open it, beside
    // another hash than sha256; no PBKDF2 one of sha256 left out with it.
    let argon = || Err(vec!["keyslot 0 (argon2), may be the one".to_string()]);
    assert_eq!(id_of(&c(&[&a0, &s2], ""), &c(&[&s2], ""), true), argon());
    assert_eq!(id_of(&c(&[&a0, &s2], ""), &c(&[&s2], ""), false), one("2"));
    assert_eq!(id_of(&c(&[&a0, &p1], ""), &c(&[&p1], ""), true), one("1"));
    assert_eq!(
        id_of(&two, &c(&[&s2], ""), true),
        Err(vec![other("1 (sha256)", "2 (sha512)")])
    );
    // (A hash the dump doesn't record is the digest's, which GRUB checked.)
    let n2 = s2.replace(r#""kdf_hash": "sha512", "#, "");
    assert_eq!(id_of(&c(&[&a0, &n2], ""), &c(&[&n2], ""), true), one("2"));
    // Nor beside a recorded one that is the digest's.
    for (digest, want) in [("sha512", one("2")), ("sha256", argon())] {
        let mut all = c(&[&a0, &s2], "");
        all.put("digest_hashes", Value::Arr(vec![digest.into()]));
        assert_eq!(id_of(&all, &c(&[&s2], ""), true), want, "{digest}");
    }
}

/// Whether GRUB may open argon2 keyslots: from 2.14 on (2.13, its
/// development version, may), by the version of a package that is GRUB's
/// own, or LoaderInfo's when that is later; unknown, it may, a LoaderInfo
/// alone telling nothing of an earlier one (a patched build says it too).
#[test]
fn grubs_version_says_whether_it_opens_argon2() {
    let two = format!(
        "{}, {}",
        keyslot(0, "argon2id", 262_144),
        keyslot(1, "pbkdf2", 100_000)
    );
    let copied = |packages: &str, info: Option<&str>| {
        let mut v = crate::json::parse(&grub_luks_layout(&two, None, Some(""))).unwrap();
        let boot = v.at_mut(&["boot"]).unwrap();
        boot.put("packages", crate::json::parse(packages).unwrap());
        if let Some(i) = info {
            let efi = format!(r#"{{"loader_interface": {{"loader_info": "{i}"}}}}"#);
            boot.put("efi", crate::json::parse(&efi).unwrap());
        }
        let (n, notes) = grub_passphrase_cost(&built_from(&v.compact(), &[]));
        assert_eq!(
            notes.len(),
            usize::from(n.is_none()),
            "{packages} {info:?}: {notes:?}"
        );
        n == Some(100_000)
    };
    for (old, packages, info) in [
        (
            true,
            r#"{"grub2-common": "2.12-9+deb13u4", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#,
            None,
        ),
        (true, r#"{"grub-pc": "2.06-13+deb12u2"}"#, None),
        (true, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.12")),
        (true, r#"{"grub": "2.12_2"}"#, Some("rEFInd 0.14.2")),
        (true, r#"{"grub2-tools": "2.12-66.fc44"}"#, None),
        (false, r#"{"grub2-common": "2.14-160100.3.3"}"#, None),
        (false, r#"{"grub": "2:2.16-1"}"#, None),
        (false, r#"{"grub-common": "2.13-1"}"#, None),
        (false, r#"{"grub": "r1234.abcdef-1"}"#, None),
        // The ESP's GRUB is newer than the package.
        (false, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.14")),
        // No package whose version is GRUB's own.
        (
            false,
            r#"{"anduinos-grub": "2.0.5+repack1-2+resolute"}"#,
            None,
        ),
        (
            false,
            r#"{"grub-btrfs": "4.14-1", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#,
            None,
        ),
        (false, "{}", None),
        (false, "{}", Some("GRUB 2.12")),
    ] {
        assert_eq!(copied(packages, info), old, "{packages} {info:?}");
    }
}

/// crypto-3's other half (rank 10, A29 concern 3): a cheap PBKDF2 key-file
/// keyslot listed first sets a typed passphrase's cost when GRUB doesn't
/// read the container.  The user kept the first untokened keyslot's cost
/// for those (2026-12-21).
#[test]
#[ignore = "crypto-3: rank 10's narrowing not taken, the user kept the first untokened keyslot for containers GRUB doesn't read"]
fn a_typed_passphrase_doesnt_take_a_cheap_first_keyslots_cost() {
    let cheap = PBKDF2_SLOT1
        .replace(r#""id": "1""#, r#""id": "0""#)
        .replace("2000000", "1000");
    let slow = ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#);
    let b = built_from(
        &grub_luks_layout(&format!("{cheap}, {slow}"), None, None),
        &[],
    );
    let c = root_passphrase(&b);
    assert!(
        !c.contains("--pbkdf-force-iterations=1000 "),
        "a typed passphrase at 1000 PBKDF2 iterations: {c}"
    );
}

/// OpenRC's dmcrypt gives the container its key file, not crypttab
/// (`dmcrypt_key`): of three keyslots, the new passphrase gets the cost of
/// the one neither that file nor another recorded one opened; with no such
/// keyslot that no token holds, the other file's, which holds the
/// passphrase then.  crypttab's key file with the same records: the first
/// keyslot `key_files` hasn't, or where that is the file's own the next one,
/// if there is one that no token holds.
#[test]
fn the_passphrases_cost_is_no_key_files_beside_dmcrypts() {
    let slot = |i: u32, t: u32| {
        ARGON2_SLOT0
            .replace(r#""id": "0""#, &format!(r#""id": "{i}""#))
            .replace(r#""kdf_time": 4"#, &format!(r#""kdf_time": {t}"#))
    };
    let plan = |tokens: &str, own: u32, dmcrypt: bool| {
        let h = format!(
            r#", "keyslots": [{}, {}, {}], "tokens": {tokens}, "key_files": [{{"key_file": "/etc/a.key", "slot": 0}}], "crypttab_key_file": {{"key_file": "/etc/keys/data.key", "slot": {own}}}"#,
            slot(0, 4),
            slot(1, 5),
            slot(2, 6)
        );
        let mut j = data_luks(&h, Some("/etc/keys/data.key"), &[]);
        if dmcrypt {
            let line = data_crypttab("vda2", Some("/etc/keys/data.key"), &[]);
            let entries = line.replacen(r#""crypttab""#, r#""entries""#, 1);
            j = swapped(
                &j,
                &line,
                &format!(r#""crypttab": null, "dmcrypt": {{{entries}, "other_lines": []}}"#),
            );
        }
        let b = built_from(&j, &["--key-file", "data=/root/pass"]);
        let cmds = every_command(&b);
        let format = cmds.lines().find(|l| l.contains("luksFormat")).unwrap();
        let add = boot_key_adds(&b)[0].clone();
        assert!(
            add.contains(&format!(
                "--pbkdf-force-iterations={} --key-slot={own} /dev/vdb2 ",
                own + 4
            )),
            "{add}"
        );
        let cost = format.split(" --pbkdf-force-iterations=").nth(1).unwrap();
        cost.split(' ').next().unwrap().to_string()
    };
    let held = r#"[{"id": "0", "type": "systemd-tpm2", "keyslots": ["2"]}]"#;
    for (tokens, own, want, tab) in [
        ("[]", 1, "6", "6"),
        ("[]", 2, "5", "5"),
        (held, 1, "4", "5"),
    ] {
        assert_eq!(plan(tokens, own, true), want, "{tokens} {own}");
        assert_eq!(plan(tokens, own, false), tab, "{tokens} {own}");
    }
}

/// A LUKS2 keyslot ID of argon2id at time T, 1 GiB, 4 threads.
fn argon2_at(id: u32, t: u32) -> String {
    keyslot(id, "argon2id", 1_048_576).replace(r#""kdf_time": 4"#, &format!(r#""kdf_time": {t}"#))
}

/// The record of the key file K in SLOT (`content.crypttab_key_file`).
fn tab_record(k: &str, slot: u32) -> String {
    format!(r#", "crypttab_key_file": {{"key_file": "{k}", "slot": {slot}}}"#)
}

/// The user's decision, 2026-12-28: with crypttab's key file in an earlier
/// keyslot than the passphrase, --key-file's key gets the cost of the next
/// keyslot, not the key file's, which keeps its own.  Which one that is, of
/// several: the first, as without a key file, but never a token's, one
/// whose key isn't the volume key's (another size), nor a PBKDF2 one under
/// 100000 iterations, a random key's (layout A), unless the key file's own
/// has fewer still.  With no such keyslot (layout B: the key file holds the
/// passphrase itself), wherever the key file's isn't the first, and without
/// --key-file, where only the temporary key would take it, the cost is the
/// one it was without the dump's record.
#[test]
fn a_passphrase_after_crypttabs_key_file_keeps_its_own_cost() {
    let key = "/etc/keys/data.key";
    let argon2 = |t: u32| {
        format!(
            "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations={t} "
        )
    };
    let pbkdf2 = |n: u32| format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={n} --hash=sha256 ");
    let plan = |slots: &[String], tokens: &str, more: &str, opts: &[&str]| {
        let h = format!(
            r#", "keyslots": [{}], "tokens": [{tokens}]{more}"#,
            slots.join(", ")
        );
        let b = built_from(&data_luks(&h, Some(key), opts), GIVEN);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let format = every_command(&b)
            .lines()
            .find(|l| l.contains("luksFormat"))
            .unwrap()
            .to_string();
        assert!(format.contains("--key-size=512 "), "{format}");
        (format, boot_key_adds(&b)[0].clone())
    };
    let weak = || keyslot(0, "pbkdf2", 1000);
    let token =
        |kind: &str, n: u32| format!(r#"{{"id": "0", "type": "{kind}", "keyslots": ["{n}"]}}"#);
    let unbound = keyslot(1, "pbkdf2", 1000).replace("512", "256");
    let luks = &["luks"][..];
    for (what, slots, tokens, own, want, file) in [
        (
            "c4",
            vec![argon2_at(0, 5), argon2_at(1, 6)],
            String::new(),
            0,
            argon2(6),
            argon2(5),
        ),
        (
            "c8",
            vec![weak(), argon2_at(1, 6)],
            String::new(),
            0,
            argon2(6),
            pbkdf2(1000),
        ),
        (
            "the first of several",
            vec![weak(), argon2_at(1, 7), keyslot(2, "pbkdf2", 3000)],
            String::new(),
            0,
            argon2(7),
            pbkdf2(1000),
        ),
        (
            "a token's is passed over",
            vec![argon2_at(0, 5), keyslot(1, "pbkdf2", 1000), argon2_at(2, 6)],
            token("systemd-tpm2", 1),
            0,
            argon2(6),
            argon2(5),
        ),
        (
            "a token's before both",
            vec![weak(), argon2_at(1, 5), argon2_at(2, 6)],
            token("systemd-fido2", 0),
            1,
            argon2(6),
            argon2(5),
        ),
        (
            "an unbound one is passed over",
            vec![argon2_at(0, 5), unbound.clone(), argon2_at(2, 6)],
            String::new(),
            0,
            argon2(6),
            argon2(5),
        ),
        (
            "A: a random key's is passed over",
            vec![argon2_at(0, 5), keyslot(1, "pbkdf2", 1000), argon2_at(2, 6)],
            String::new(),
            0,
            argon2(6),
            argon2(5),
        ),
        (
            "one as cheap as the key file's too",
            vec![weak(), keyslot(1, "pbkdf2", 1000), argon2_at(2, 6)],
            String::new(),
            0,
            argon2(6),
            pbkdf2(1000),
        ),
        (
            "just too few",
            vec![
                argon2_at(0, 5),
                keyslot(1, "pbkdf2", 99_999),
                argon2_at(2, 6),
            ],
            String::new(),
            0,
            argon2(6),
            argon2(5),
        ),
        (
            "just enough",
            vec![
                argon2_at(0, 5),
                keyslot(1, "pbkdf2", 100_000),
                argon2_at(2, 6),
            ],
            String::new(),
            0,
            pbkdf2(100_000),
            argon2(5),
        ),
        (
            "few, but more than the key file's",
            vec![weak(), keyslot(1, "pbkdf2", 3000)],
            String::new(),
            0,
            pbkdf2(3000),
            pbkdf2(1000),
        ),
    ] {
        let more = tab_record(key, own);
        let (format, add) = plan(&slots, &tokens, &more, luks);
        assert!(format.contains(&want), "{what}: {format}");
        assert!(
            add.contains(&format!("{file}--key-slot={own} /dev/vdb2 "))
                || add.contains(&format!("{} --key-slot={own} /dev/vdb2 ", file.trim_end())),
            "{what}: {add}"
        );
    }
    // As it was: the key file's alone, or beside keyslots that aren't a
    // passphrase's; the key file's after the passphrase's, a third or not.
    for (what, slots, tokens, own, want) in [
        ("alone", vec![argon2_at(0, 5)], String::new(), 0, argon2(5)),
        (
            "beside a recovery key's",
            vec![argon2_at(0, 5), keyslot(1, "pbkdf2", 1000)],
            token("systemd-recovery", 1),
            0,
            argon2(5),
        ),
        (
            "beside an unbound one",
            vec![argon2_at(0, 5), unbound],
            String::new(),
            0,
            argon2(5),
        ),
        (
            "B: beside a random key's",
            vec![argon2_at(0, 5), keyslot(1, "pbkdf2", 1000)],
            String::new(),
            0,
            argon2(5),
        ),
        (
            "second",
            vec![argon2_at(0, 6), argon2_at(1, 5)],
            String::new(),
            1,
            argon2(6),
        ),
        (
            "second of three",
            vec![keyslot(0, "pbkdf2", 3000), argon2_at(1, 5), argon2_at(2, 6)],
            String::new(),
            1,
            pbkdf2(3000),
        ),
    ] {
        let (format, _) = plan(&slots, &tokens, &tab_record(key, own), luks);
        assert!(format.contains(&want), "{what}: {format}");
        let (old, _) = plan(&slots, &tokens, "", luks);
        assert_eq!(format.replace(" --key-slot=1", ""), old, "{what}");
    }
    // No record: an older dump's plan, whatever crypttab's key-slot= says;
    // with one, key-slot= may name it too.
    let two = [weak(), argon2_at(1, 6)];
    for opts in [
        luks,
        &["luks", "key-slot=0"],
        &["luks", "key-slot=1"],
        &["luks", "keyscript=askpass", "keyslot=0"],
    ] {
        assert!(
            plan(&two, "", "", opts).0.contains(&pbkdf2(1000)),
            "{opts:?}"
        );
    }
    assert!(
        plan(&two, "", &tab_record(key, 0), &["luks", "key-slot=0"])
            .0
            .contains(&argon2(6))
    );
    // No --key-file: the temporary key alone, at the first's cost.
    let temporary = |more: &str| {
        let h = format!(r#", "keyslots": [{}], "tokens": []{more}"#, two.join(", "));
        let b = built_from(&data_luks(&h, Some(key), luks), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        every_command(&b)
            .lines()
            .find(|l| l.contains("luksFormat"))
            .unwrap()
            .to_string()
    };
    assert_eq!(
        temporary(&tab_record(key, 0)).replace(" --key-slot=31", ""),
        temporary("")
    );
}

/// The same in LUKS1, where the header's record has the first active slot's
/// count only: the dump's `other_iterations` is the passphrase's.  Without
/// it, or without --key-file, the first's, as before.
#[test]
fn a_luks1_passphrase_after_crypttabs_key_file_keeps_its_own_count() {
    let key = "/etc/keys/data.key";
    let plan = |more: &str, extra: &[&str]| {
        let r = format!(
            r#", "crypttab_key_file": {{"key_file": "{key}", "slot": 0, "iterations": 1075462{more}}}"#
        );
        let b = built_from(&data_luks1(2, Some(key), &r), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let format = every_command(&b)
            .lines()
            .find(|l| l.contains("luksFormat"))
            .unwrap()
            .to_string();
        assert!(
            boot_key_adds(&b)[0].contains(" --pbkdf-force-iterations=1075462 --key-slot=0 "),
            "{:?}",
            boot_key_adds(&b)
        );
        format
    };
    let own = r#", "other_iterations": 1500000"#;
    assert!(plan(own, GIVEN).contains(" --pbkdf-force-iterations=1500000 "));
    assert_eq!(plan(own, &[]), plan("", &[]));
    for none in [
        "",
        r#", "other_iterations": 999"#,
        r#", "other_iterations": 4294967296"#,
    ] {
        assert!(
            plan(none, GIVEN).contains(" --pbkdf-force-iterations=1075462 "),
            "{none}"
        );
    }
}

/// Where GRUB reads /boot through the container and crypttab's key file has
/// the first keyslot, the passphrase's own PBKDF2 cost is copied, however
/// many iterations the key file has; measured where the passphrase's isn't
/// PBKDF2 or has under 100000.  Never argon2, nor the key file's cost.
/// After the passphrase's, or with crypttab's key-slot=, the plan as without
/// the record.
#[test]
fn a_grub_passphrase_after_crypttabs_key_file_keeps_its_own_pbkdf2_cost() {
    let key = "/etc/keys/root.key";
    let plan = |slots: &[String], grub: Option<&str>, own: Option<u32>| {
        let j = grub_luks_layout(&slots.join(", "), Some(key), grub);
        let more = own.map_or(String::new(), |n| tab_record(key, n));
        grub_passphrase_cost(&built_from(
            &swapped(
                &j,
                r#""tokens": []}, "x""#,
                &format!(r#""tokens": []{more}}}, "x""#),
            ),
            &[],
        ))
    };
    let p = |i: u32, n: u64| keyslot(i, "pbkdf2", n);
    for grub in [GRUB_212, GRUB_214] {
        // Its own cost, not the key file's higher one.
        assert_eq!(
            plan(&[p(0, 2_000_000), p(1, 1_500_000)], grub, Some(0)),
            (Some(1_500_000), vec![])
        );
        assert_eq!(
            plan(&[p(0, 1000), p(1, 1_500_000)], grub, Some(0)),
            (Some(1_500_000), vec![])
        );
        // The key file's argon2, or the passphrase's: PBKDF2 still, the
        // latter's cost benchmarked, and a note.
        assert_eq!(
            plan(&[argon2_at(0, 5), p(1, 1_500_000)], grub, Some(0)),
            (Some(1_500_000), vec![])
        );
        let (cost, notes) = plan(&[p(0, 1000), argon2_at(1, 6)], grub, Some(0));
        assert!(
            cost.is_none()
                && notes.len() == 1
                && notes[0].contains("no PBKDF2 keyslot of the passphrase's"),
            "{notes:?}"
        );
        // Also when the key file has more than twice as many.
        assert_eq!(
            plan(&[p(0, 5_000_000), p(1, 1_500_000)], grub, Some(0)),
            (Some(1_500_000), vec![])
        );
        // Beside a random key's: layout A; and that one alone (B), or a
        // passphrase's as cheap: measured, and a note.
        assert_eq!(
            plan(
                &[p(0, 5_000_000), p(1, 1000), p(2, 1_500_000)],
                grub,
                Some(0)
            ),
            (Some(1_500_000), vec![])
        );
        for slots in [
            [p(0, 5_000_000), p(1, 1000)],
            [p(0, 1000), p(1, 99_999)],
            [argon2_at(0, 5), p(1, 1000)],
        ] {
            let (cost, notes) = plan(&slots, grub, Some(0));
            assert!(
                cost.is_none()
                    && notes.len() == 1
                    && notes[0].contains("too few for a typed passphrase"),
                "{slots:?}: {notes:?}"
            );
        }
        assert_eq!(
            plan(&[p(0, 5_000_000), p(1, 100_000)], grub, Some(0)),
            (Some(100_000), vec![])
        );
        // crypttab's key-slot= names it: the rule of 2026-12-21.
        let j = with_tab_options(
            &grub_luks_layout(
                &[p(0, 5_000_000), p(1, 1_500_000)].join(", "),
                Some(key),
                grub,
            ),
            &["luks", "key-slot=0"],
        );
        for more in [String::new(), tab_record(key, 0)] {
            let (cost, notes) = grub_passphrase_cost(&built_from(
                &swapped(&j, r#""tokens":[]"#, &format!(r#""tokens":[]{more}"#)),
                &[],
            ));
            assert!(
                cost.is_none()
                    && notes.len() == 1
                    && notes[0].contains("more than twice the iterations"),
                "{notes:?}"
            );
        }
        // The key file's comes after, or is the only one: as before.
        for (slots, own) in [
            (vec![p(0, 1_500_000), p(1, 2_000_000)], 1),
            (vec![argon2_at(0, 6), p(1, 2_000_000)], 1),
            (vec![p(0, 2_000_000)], 0),
        ] {
            assert_eq!(
                plan(&slots, grub, Some(own)),
                plan(&slots, grub, None),
                "{slots:?}"
            );
        }
    }
}

/// There the hash is copied only when GRUB knows it: sha256, or the volume
/// key digest's, which GRUB checked on the source.  Another keyslot's may be
/// a second key file's (i: the passphrase's is too cheap and left out), or
/// the key file may hold the typed passphrase (ii): PBKDF2 is measured then,
/// with the digest's hash, and a note says why.
#[test]
fn a_grub_passphrase_after_crypttabs_key_file_gets_no_hash_grub_may_not_know() {
    let key = "/etc/keys/root.key";
    let p = |i: u32, n: u64, hash: &str| keyslot(i, "pbkdf2", n).replace("sha256", hash);
    let plan = |slots: &[String], grub: Option<&str>, digest: Option<&str>| {
        let j = grub_luks_layout(&slots.join(", "), Some(key), grub);
        let digest = digest.map_or(String::new(), |d| format!(r#", "digest_hashes": ["{d}"]"#));
        let more = format!(r#""tokens": []{digest}{}}}, "x""#, tab_record(key, 0));
        let b = built_from(&swapped(&j, r#""tokens": []}, "x""#, &more), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        (root_passphrase(&b), pbkdf_notes(&b))
    };
    let second_key_file = [
        p(0, 2_000_000, "sha256"),
        p(1, 50_000, "sha256"),
        p(2, 500_000, "sha512"),
    ];
    let passphrase_in_key_file = [p(0, 2_000_000, "sha256"), p(1, 1_000_000, "sha512")];
    let all_sha512 = [p(0, 2_000_000, "sha512"), p(1, 1_000_000, "sha512")];
    for grub in [GRUB_212, GRUB_214] {
        for (slots, digest) in [
            (&second_key_file[..], Some("sha256")),
            (&passphrase_in_key_file[..], Some("sha256")),
            (&passphrase_in_key_file[..], None),
        ] {
            let (c, notes) = plan(slots, grub, digest);
            assert!(
                c.contains("--pbkdf=pbkdf2 ")
                    && !c.contains("--pbkdf-force-iterations")
                    && !c.contains("sha512"),
                "{c}"
            );
            assert_eq!(c.contains("--hash=sha256 "), digest.is_some(), "{c}");
            assert!(
                notes.len() == 1
                    && notes[0].contains("whose hash (sha512) is neither sha256 nor known to be"),
                "{notes:?}"
            );
        }
        // GRUB read a sha512 container on the source: copied, no note.
        for slots in [&all_sha512[..], &passphrase_in_key_file[..]] {
            let (c, notes) = plan(slots, grub, Some("sha512"));
            assert!(
                c.contains("--pbkdf=pbkdf2 --pbkdf-force-iterations=1000000 --hash=sha512 "),
                "{c}"
            );
            assert_eq!(notes, Vec::<String>::new());
        }
        // sha256 is copied whatever the digest's.
        let (c, notes) = plan(
            &[p(0, 2_000_000, "sha512"), p(1, 1_000_000, "sha256")],
            grub,
            Some("sha512"),
        );
        assert!(
            c.contains("--pbkdf=pbkdf2 --pbkdf-force-iterations=1000000 --hash=sha256 "),
            "{c}"
        );
        assert_eq!(notes, Vec::<String>::new());
    }
}

/// crypto-2's note is for a header with more keyslots than the key
/// file's: not with one, nor when --key-file gives the passphrase (which
/// keeps its keyslot), nor for a passphrase crypttab asks for.
#[test]
fn the_dropped_keyslot_note_is_only_where_one_is_dropped() {
    let one = format!(r#", "keyslots": [{ARGON2_SLOT0}], "tokens": []"#);
    let two = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {}], "tokens": []"#,
        ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#)
    );
    let key = Some("/etc/keys/data.key");
    let said = |b: &Built| {
        b.notes
            .iter()
            .any(|n| n.contains("only crypttab's key file"))
    };
    let b = built_from(&data_luks(&two, key, &["luks"]), &[]);
    let n: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("only crypttab's key file"))
        .collect();
    assert_eq!(n.len(), 1, "{:?}", b.notes);
    assert!(
        n[0].starts_with("data: the source's LUKS header had 2 keyslots")
            && n[0].contains("/etc/keys/data.key")
            && n[0].contains("--key-file data=FILE"),
        "{}",
        n[0]
    );
    assert!(!said(&built_from(&data_luks(&one, key, &["luks"]), &[])));
    assert!(!said(&built_from(
        &data_luks(&two, key, &["luks"]),
        &["--key-file", "data=/root/pass"]
    )));
    assert!(!said(&built_from(&data_luks(&two, None, &["luks"]), &[])));
}

/// `data_luks`'s header with N keyslots of one cost, held by TOKENS.
fn data_slots(n: u32, tokens: &str) -> String {
    let slots: Vec<String> = (0..n)
        .map(|i| ARGON2_SLOT0.replace(r#""id": "0""#, &format!(r#""id": "{i}""#)))
        .collect();
    format!(
        r#", "keyslots": [{}], "tokens": [{tokens}]"#,
        slots.join(", ")
    )
}

/// The same as LUKS1, N keyslots active, MORE further fields.
fn data_luks1(n: u32, key: Option<&str>, more: &str) -> String {
    let h = format!(r#", "keyslots_active": {n}, "keyslot_iterations": 1075462{more}"#);
    data_luks(&h, key, &["luks"]).replace(r#""version": "2""#, r#""version": "1""#)
}

/// B's `luks_keyslots_lost` notes; each is among the text plan's too.
fn keyslots_lost(b: &Built) -> Vec<Note> {
    let n: Vec<Note> = b
        .coded_notes()
        .iter()
        .filter(|n| n.code == NoteCode::LuksKeyslotsLost)
        .cloned()
        .collect();
    assert!(n.iter().all(|n| b.notes.contains(&n.text)), "{:?}", b.notes);
    n
}

const GIVEN: &[&str] = &["--key-file", "data=/root/pass"];

/// The source's keyslots that don't come back in a container made anew are
/// counted in a note (the user's decision, 2026-12-27): a second
/// passphrase's, in LUKS2 and in LUKS1 beside crypttab's key file.
#[test]
fn a_second_passphrases_keyslot_that_doesnt_come_back_gets_a_note() {
    let field = |n: &Note, k: &str| {
        n.fields
            .iter()
            .find(|(f, _)| f == k)
            .map(|(_, v)| v.compact())
            .unwrap()
    };
    let rest = format!(
        "any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey /dev/disk/by-uuid/{DATA_UUID}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell"
    );
    let two = data_luks(&data_slots(2, ""), None, &["luks"]);
    for (extra, whose) in [(&[][..], "the new passphrase"), (GIVEN, "--key-file's key")] {
        let b = built_from(&two, extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = keyslots_lost(&b);
        assert_eq!(n.len(), 1, "{:?}", b.notes);
        assert_eq!(
            n[0].text,
            format!(
                "data: the source's LUKS header had 2 keyslots a passphrase or key file opens, and only 1 comes back ({whose}): {rest}. A backup whose dump used --keep-luks-header vda2 brings them all back"
            )
        );
        assert_eq!(
            (
                field(&n[0], "dev"),
                field(&n[0], "keyslots"),
                field(&n[0], "back")
            ),
            ("\"vda2\"".into(), "2".into(), "1".into())
        );
    }
    // LUKS1: a passphrase, crypttab's key file and a second passphrase.
    let key = Some("/etc/keys/data.key");
    let b = built_from(&data_luks1(3, key, ""), GIVEN);
    let n = keyslots_lost(&b);
    assert_eq!(n.len(), 1, "{:?}", b.notes);
    assert_eq!(
        n[0].text,
        format!(
            "data: the source's LUKS header had 3 keyslots a passphrase or key file opens, and at most 2 come back (--key-file's key and the key file /etc/keys/data.key): {rest}"
        )
    );
    // GRUB asks for the passphrase, the key file beside it.
    let b = built_from(
        &grub_luks_layout(
            &format!(
                "{ARGON2_SLOT0}, {PBKDF2_SLOT1}, {}",
                PBKDF2_SLOT1.replace(r#""id": "1""#, r#""id": "2""#)
            ),
            Some("/etc/keys/root.key"),
            GRUB_212,
        ),
        &[],
    );
    let n = keyslots_lost(&b);
    assert!(
        n.len() == 1
            && n[0].text.contains("had 3 keyslots")
            && n[0].text.contains(
                "at most 2 come back (the new passphrase and the key file /etc/keys/root.key)"
            ),
        "{:?}",
        b.notes
    );
    // A key file on another device: --key-file's key alone comes back.
    let b = built_from(
        &data_luks(
            &data_slots(2, ""),
            Some("/dev/disk/by-id/usb-key"),
            &["luks"],
        ),
        GIVEN,
    );
    assert!(
        keyslots_lost(&b)[0]
            .text
            .contains("only 1 comes back (--key-file's key)"),
        "{:?}",
        b.notes
    );
}

/// A token's keyslots aren't counted (the plan has them already); deepin's
/// own token marks its typed passphrase's, which is.
#[test]
fn the_lost_keyslots_note_leaves_tokens_keyslots_out() {
    let had = |n: u32, tokens: &str| {
        let b = built_from(&data_luks(&data_slots(n, tokens), None, &["luks"]), &[]);
        keyslots_lost(&b).first().map(|n| {
            n.fields
                .iter()
                .find(|(f, _)| f == "keyslots")
                .and_then(|(_, v)| v.as_u64())
                .unwrap()
        })
    };
    let tpm = r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["0"]}"#;
    let recovery = r#", {"id": "1", "type": "systemd-recovery", "keyslots": ["1"]}"#;
    assert_eq!(had(3, tpm), Some(2));
    assert_eq!(had(2, tpm), None);
    assert_eq!(had(3, &format!("{tpm}{recovery}")), None);
    assert_eq!(had(2, &format!("{tpm}{recovery}")), None);
    assert_eq!(
        had(
            2,
            r#"{"id": "0", "type": "usec-full-crypt", "keyslots": ["0"]}"#
        ),
        Some(2)
    );
    // cryptsetup's luks2-keyring marks a passphrase's too, but for a keyslot
    // another token holds as well.
    let keyring =
        |i: u32| format!(r#"{{"id": "3", "type": "luks2-keyring", "keyslots": ["{i}"]}}"#);
    assert_eq!(had(2, &keyring(1)), Some(2));
    assert_eq!(had(1, &keyring(0)), None);
    assert_eq!(had(3, &format!("{tpm}, {}", keyring(1))), Some(2));
    assert_eq!(had(2, &format!("{tpm}, {}", keyring(0))), None);
    // A recorded key file on such a keyslot: its own note says that it gets
    // none, and only a further keyslot is counted.
    for (n, lost) in [(2, false), (3, true)] {
        for token in [
            keyring(1),
            keyring(1).replace("luks2-keyring", "usec-full-crypt"),
        ] {
            let h = format!(
                r#"{}, "key_files": [{{"key_file": "/etc/other.key", "slot": 1}}]"#,
                data_slots(n, &token)
            );
            let b = built_from(&data_luks(&h, None, &["luks"]), &[]);
            assert!(
                b.notes
                    .iter()
                    .any(|x| x
                        .contains("/etc/other.key opening its key slot 1, which a token holds")),
                "{:?}",
                b.notes
            );
            assert_eq!(
                !keyslots_lost(&b).is_empty(),
                lost,
                "{n} {token}: {:?}",
                b.notes
            );
        }
    }
    // Whose keyslots a token holds isn't known: nothing said.
    assert_eq!(had(2, r#"{"type": "systemd-tpm2"}"#), None);
}

/// The note's advice is one that works: no --keep-luks-header where load
/// refuses the kept header (`kept_header_requirements`), and a PBKDF2
/// keyslot where GRUB reads /boot through a LUKS2 container.
#[test]
fn the_lost_keyslots_notes_advice_works() {
    let note = |j: &str| {
        let b = built_from(j, &[]);
        let n = keyslots_lost(&b);
        assert_eq!(n.len(), 1, "{:?} {:?}", b.problems, b.notes);
        n[0].text.clone()
    };
    for (req, kept) in [
        (r#""opal""#, false),
        (r#""offline-reencrypt""#, false),
        (r#""future", "opal""#, false),
        (r#""future""#, true),
        (r#""online-reencrypt-v2""#, true),
        ("", true),
    ] {
        let h = format!(
            r#"{}, "config_requirements": {{"mandatory": [{req}]}}"#,
            data_slots(2, "")
        );
        let n = note(&data_luks(&h, None, &["luks"]));
        assert_eq!(n.contains("--keep-luks-header vda2"), kept, "{req}: {n}");
        assert!(
            n.contains("(cryptsetup luksAddKey /dev/disk/by-uuid/"),
            "{n}"
        );
    }
    let slots = format!(
        "{PBKDF2_SLOT1}, {}",
        PBKDF2_SLOT1.replace(r#""id": "1""#, r#""id": "2""#)
    );
    for (grub, pbkdf2) in [(GRUB_212, true), (GRUB_214, true), (None, false)] {
        let j = grub_luks_layout(&slots, None, grub);
        // As load's own new passphrase's keyslot, whatever GRUB's version.
        let j = if pbkdf2 {
            j
        } else {
            j.replace("pbkdf2", "argon2id")
        };
        assert_eq!(
            root_passphrase(&built_from(&j, &[])).contains("--pbkdf=pbkdf2"),
            pbkdf2
        );
        let n = note(&j);
        assert_eq!(
            n.contains("(cryptsetup luksAddKey --pbkdf=pbkdf2 /dev/disk/by-uuid/"),
            pbkdf2,
            "{n}"
        );
        assert_eq!(
            n.contains("(cryptsetup luksAddKey /dev/disk/by-uuid/"),
            !pbkdf2,
            "{n}"
        );
    }
    // LUKS1 has PBKDF2 keyslots alone.
    let j = grub_luks_layout(&slots, None, GRUB_212);
    let luks1 = j.replace(
        r#""version": "2", "keyslots""#,
        r#""version": "1", "keyslots_active": 2, "keyslots""#,
    );
    assert_ne!(j, luks1);
    assert!(note(&luks1).contains("(cryptsetup luksAddKey /dev/disk/by-uuid/"));
}

/// No note where every keyslot comes back, where another note says it, or
/// where their number isn't known.
#[test]
fn no_lost_keyslots_note_where_none_is_known_to_be_lost() {
    let key = Some("/etc/keys/data.key");
    let silent = |what: &str, j: &str, extra: &[&str]| {
        let b = built_from(j, extra);
        assert!(keyslots_lost(&b).is_empty(), "{what}: {:?}", b.notes);
        b
    };
    let two = data_slots(2, "");
    for extra in [&[][..], GIVEN] {
        silent(
            "one passphrase",
            &data_luks(&data_slots(1, ""), None, &["luks"]),
            extra,
        );
        silent("LUKS1, one passphrase", &data_luks1(1, None, ""), extra);
        silent("no record", &data_luks("", None, &["luks"]), extra);
        silent(
            "a key file alone",
            &data_luks(&data_slots(1, ""), key, &["luks"]),
            extra,
        );
    }
    silent(
        "a passphrase and a key file",
        &data_luks(&two, key, &["luks"]),
        GIVEN,
    );
    silent(
        "LUKS1, a passphrase and a key file",
        &data_luks1(2, key, ""),
        GIVEN,
    );
    silent(
        "GRUB's passphrase and a key file",
        &grub_luks_layout(
            &format!("{ARGON2_SLOT0}, {PBKDF2_SLOT1}"),
            Some("/etc/keys/root.key"),
            GRUB_212,
        ),
        &[],
    );
    // crypttab doesn't name the key file: the dump found it.
    let files = r#", "key_files": [{"key_file": "/crypto_keyfile.bin", "slot": 1, "iterations": 2000000}, {"key_file": "/etc/other.key", "slot": 2, "iterations": 2000000}]"#;
    silent(
        "a recorded key file, and one its own note names",
        &data_luks1(3, None, files),
        GIVEN,
    );
    let b = built_from(&data_luks1(4, None, files), GIVEN);
    assert!(
        keyslots_lost(&b)[0].text.contains("had 4 keyslots")
            && keyslots_lost(&b)[0].text.contains(
                "at most 2 come back (--key-file's key and the key file /crypto_keyfile.bin)"
            ),
        "{:?}",
        b.notes
    );
    // crypttab's key file alone comes back: that note says so.
    let b = silent("the temporary key's", &data_luks(&two, key, &["luks"]), &[]);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("only crypttab's key file")),
        "{:?}",
        b.notes
    );
    // A key file on another device and no --key-file: a problem.
    let b = silent(
        "refused",
        &data_luks(&two, Some("/dev/disk/by-id/usb-key"), &["luks"]),
        &[],
    );
    assert!(!b.problems.is_empty());
    silent(
        "unread",
        &data_luks(LUKS2_UNREAD, None, &["luks"]),
        &["--accept-luks-defaults", "vda2"],
    );
    silent(
        "unread, keyslots or not",
        &data_luks(&format!("{LUKS2_UNREAD}{two}"), None, &["luks"]),
        &["--accept-luks-defaults", "vda2"],
    );
    // A kept header brings them all back.
    let mut v = crate::json::parse(&data_luks(&two, None, &["luks"])).unwrap();
    let header = format!(
        r#"[{{"device": "vda2", "uuid": "{DATA_UUID}", "file": "luks2-header-{DATA_UUID}.img", "bytes": 16777216, "sha256": "{}"}}]"#,
        "0".repeat(64)
    );
    v.at_mut(&["storage"])
        .unwrap()
        .put("luks_headers", crate::json::parse(&header).unwrap());
    let b = silent("kept", &v.compact(), &[]);
    assert!(
        !every_command(&b).contains("luksFormat"),
        "{}",
        every_command(&b)
    );
}

/// The lost keyslots' note is a note only: the steps, the problems and the
/// other notes are those of the dump without the extra keyslot.
#[test]
fn the_lost_keyslots_note_changes_no_step() {
    let key = Some("/etc/keys/data.key");
    for (one, more, extra) in [
        (
            data_luks(&data_slots(1, ""), None, &["luks"]),
            data_luks(&data_slots(2, ""), None, &["luks"]),
            &[][..],
        ),
        (
            data_luks(&data_slots(1, ""), None, &["luks"]),
            data_luks(&data_slots(3, ""), None, &["luks"]),
            GIVEN,
        ),
        (data_luks1(2, key, ""), data_luks1(3, key, ""), GIVEN),
    ] {
        let (a, b) = (built_from(&one, extra), built_from(&more, extra));
        assert_eq!(every_step(&a), every_step(&b));
        assert_eq!(a.problems, b.problems);
        assert!(keyslots_lost(&a).is_empty());
        let lost = keyslots_lost(&b);
        assert_eq!(lost.len(), 1, "{:?}", b.notes);
        let others: Vec<&String> = b.notes.iter().filter(|n| **n != lost[0].text).collect();
        assert_eq!(a.notes.iter().collect::<Vec<_>>(), others);
    }
}

/// The partition stage tries the cipher of a container that load makes, not
/// that of one that was closed when the dump was made, on whose partition it
/// makes nothing: a rescue without SM4 restores that layout.
#[test]
fn a_closed_luks_containers_cipher_isnt_tried() {
    let sm4 = r#", "segments": [{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "sm4-xts-plain64", "sector_size": 512}], "keyslots": [{"id": "0", "type": "luks2", "key_bits": 256, "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}], "tokens": []"#;
    let tries = |b: &Built| {
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        every_command(b).matches("cipher-probe.img").count()
    };
    let open = built_from(&data_luks(sm4, None, &["luks"]), &[]);
    assert_eq!(tries(&open), 1);
    let cmds = every_command(&open);
    assert!(
        cmds.find("--cipher=sm4-xts-plain64") < cmds.find("wipefs"),
        "{cmds}"
    );
    let closed = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let closed = swapped(&closed, BIOS_SWAP, &data_content(sm4));
    let closed = swapped(
        &closed,
        r#""crypttab": null"#,
        &data_crypttab("vda2", None, &["luks", "noauto"]),
    );
    assert_eq!(tries(&built_from(&closed, &[])), 0);
}

/// crypto-1's note names the container's crypttab line, and none is given
/// for a container that was open (data_luks).  The close check's own
/// test of it (`status::crypt_over`) agrees.
#[test]
fn a_closed_luks_container_note_names_its_crypttab_line() {
    let base = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let closed = swapped(&base, BIOS_SWAP, &data_content(""));
    let closed = swapped(
        &closed,
        r#""crypttab": null"#,
        &data_crypttab("vda2", None, &["luks", "noauto"]),
    );
    let b = built_from(&closed, &[]);
    let n: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains("was closed"))
        .collect();
    assert_eq!(n.len(), 1, "{:?}", b.notes);
    assert!(
        n[0].starts_with("vda2: it holds a LUKS container (crypttab's data) that was closed")
            && n[0].contains("the restored crypttab's line data"),
        "{}",
        n[0]
    );
    let open = data_luks("", None, &["luks"]);
    let b = built_from(&open, &[]);
    assert!(
        !b.notes.iter().any(|n| n.contains("was closed")),
        "{:?}",
        b.notes
    );
    let l = |j: &str| Layout::from_json(crate::json::parse(j).unwrap()).unwrap();
    assert!(!crate::load::status::crypt_over(&l(&closed), "vda2", 0));
    assert!(crate::load::status::crypt_over(&l(&open), "vda2", 0));
}
