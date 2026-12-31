//! Tests of commands/luks.rs: the LUKS containers that load makes anew, and
//! the LUKS2 headers that it writes back.

use super::{
    ARGON2_SLOT0, BIOS_SWAP, BIOS_SWAP_FSTAB, DATA_UUID, Dump, LUKS2_UNREAD, at_mut, built_from,
    built_on, closed_data_luks, corpus, corpus_json, data_content, data_crypttab, data_luks,
    data_luks1, every_command, every_step, json, line_of, luks_format_of, notes_of, notes_with,
    options, pbkdf_notes, problems_with, renamed_all, set, swapped, swapped_all, text, told,
};
use crate::bytes::sha256_hex;
use crate::json::Value;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::luks::{LUKS2_PERSISTENT_FLAGS, luks2_persistent_options};
use crate::load::commands::names::num;
use crate::load::layout::sample;
use crate::load::luksunread;
use crate::load::target::{Mapping, System};
use crate::load::{RUN_DIR, Stage};
use crate::luksheader;
use crate::testutil::TempDir;

/// The option that gives `data`, the container on vda2 (`data_luks`), its key.
const KEYED: &[&str] = &["--key-file", "data=/k/pw"];
/// The one that has it made with cryptsetup's defaults.
const ACCEPTED: &[&str] = &["--accept-luks-defaults", "vda2"];

fn assemble_text(b: &Built) -> String {
    text(b.stage(Stage::Assemble))
}

/// How many LUKS containers COMMANDS make.  (The cipher probe's isn't of a
/// disk: `cipher_probes`.)
fn luks_formats(commands: &str) -> usize {
    let probes = "bko-holt-probe | cryptsetup luksFormat";
    commands.matches("cryptsetup luksFormat").count() - commands.matches(probes).count()
}

/// B's one problem, its code CODE, about the device vda2: its text.
#[track_caller]
fn only_problem(b: &Built, code: &str, case: &str) -> String {
    let mut problems = b.coded_problems().0;
    assert_eq!(problems.len(), 1, "{case}: {:?}", b.problems);
    let problem = problems.remove(0);
    assert_eq!(problem.code.as_str(), code, "{case}: {}", problem.text);
    assert_eq!(problem.str_field("dev"), Some("vda2"), "{case}");
    problem.text
}

// LUKS1, as Guix's installer makes it (Guix's cryptsetup is built
// --with-default-luks-format=LUKS1, and Guix's GRUB opens it: docs/
// design/guix.md "guix15-luks").

/// `bios_mbr` with its swap in a LUKS1 container, open as cryptswap: HASH its
/// hash, COUNTS the fields of its PBKDF2 iterations.
fn luks1_swap(hash: &str, counts: &str) -> String {
    // autorewritten
    let container = format!(
        r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0", "label": null, "version": "1", "cipher": "aes-xts-plain64", "hash": "{hash}", "key_bits": 512, "data_offset_bytes": 2097152, "keyslots_active": 1{counts}}}"#
    );
    let mapping = format!(
        r#""dm_devices": [{{"name": "dm-0", "kind": "dm", "size_bytes": 1997537280, "slaves": ["vda2"], "holders": [], {BIOS_SWAP},
            "dm": {{"dm_name": "cryptswap", "dm_uuid": "CRYPT-LUKS1-a8aa9f2050644dfdb28607e35e0767b0-cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS1", "luks_uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0"}}}}]"#
    );
    let line = swapped_all(
        BIOS_SWAP_FSTAB,
        &[
            (
                "UUID=5e5e5e5e-0000-4000-8000-000000000002",
                "/dev/mapper/cryptswap",
            ),
            (r#""resolves_to": "vda2""#, r#""resolves_to": "dm-0""#),
        ],
    );
    swapped_all(
        &sample::bios_mbr(),
        &[
            (BIOS_SWAP_FSTAB, &line),
            (BIOS_SWAP, &container),
            (r#""dm_devices": []"#, &mapping),
        ],
    )
}

/// The volume key digest's and the first keyslot's iterations.
const COUNTS: &str = r#", "mk_iterations": 394795, "keyslot_iterations": 6297752"#;

fn luks1_plan(hash: &str, counts: &str) -> Built {
    let given = ["--key-file", "cryptswap=/root/k"];
    built_from(&luks1_swap(hash, counts), &given)
}

/// Made again with the dump's cipher, key size, hash, offset and UUID, and the
/// passphrase's keyslot with the source's first active slot's PBKDF2
/// iterations, not a benchmark in the rescue system, so GRUB's cryptomount
/// costs what it did.  The volume key digest's iterations are the source's
/// too: a volume key of load's (64 bytes, the key's 512 bits), luksFormat, the
/// digest made again, the key removed, then open.
#[test]
fn luks1_keeps_cipher_uuid_and_the_iterations() {
    // autorewritten
    let b = luks1_plan("sha256", COUNTS);
    assert_empty!(b.problems);
    let key = format!("{RUN_DIR}/keys/cryptswap.volume-key");
    assert_order!(
        assemble_text(&b),
        [
            format!("mkdir -p -m 700 {RUN_DIR}/keys\n"),
            format!("dd if=/dev/urandom of={key} bs=64 count=1 status=none\n"),
            format!(
                "cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={key} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=6297752 --uuid=a8aa9f20-5064-4dfd-b286-07e35e0767b0 --key-file=/root/k /dev/vdb2\n"
            ),
            format!(" luks1-digest /dev/vdb2 {key} 394795\n"),
            format!("rm -f {key}\n"),
            "cryptsetup open --key-file=/root/k /dev/vdb2 cryptswap\n".to_string(),
        ]
    );
}

/// A dump from before `keyslot_iterations`, or with none (0).
#[test]
fn a_luks1_keyslot_with_no_iterations_recorded_is_benchmarked() {
    // autorewritten
    for keyslots in ["", r#", "keyslot_iterations": 0"#] {
        let counts = format!(r#", "mk_iterations": 394795{keyslots}"#);
        let b = luks1_plan("sha256", &counts);
        assert_empty!(b.problems);
        let commands = assemble_text(&b);
        assert_has!(commands, "--type=luks1 ");
        assert_lacks!(commands, "--pbkdf-force-iterations", "{keyslots}");
        assert_has!(commands, " luks1-digest /dev/vdb2 ");
    }
}

/// The digest's steps, which these plans leave out.
#[track_caller]
fn assert_no_digest_steps(b: &Built, case: &str) {
    let commands = assemble_text(b);
    assert_lacks!(commands, "luks1-digest", "{case}");
    assert_lacks!(commands, "--volume-key-file", "{case}");
    assert_lacks!(commands, "dd if=", "{case}");
}

/// Another hash's digest has cryptsetup's count, and a note says so.
#[test]
fn a_luks1_digest_of_another_hash_gets_cryptsetups_iterations() {
    let b = luks1_plan("sha1", COUNTS);
    assert_no_digest_steps(&b, "sha1");
    let mut notes = b.notes.iter();
    let says = "volume key digest gets cryptsetup's iterations, not the source's 394795";
    let noted = notes.any(|n| n.contains(says) && n.contains("hash is sha1"));
    assert!(noted, "{:?}", b.notes);
}

/// None recorded, or fewer than cryptsetup's least.
#[test]
fn a_luks1_digest_with_no_usable_iterations_is_left_alone() {
    for digests in ["", r#", "mk_iterations": 999"#] {
        let counts = format!(r#"{digests}, "keyslot_iterations": 6297752"#);
        let b = luks1_plan("sha256", &counts);
        assert_no_digest_steps(&b, digests);
        assert_lacks!(b.notes, "volume key digest", "{digests}");
    }
}

/// A digest count past `luks1digest::ITERATIONS_MAX`: the plan refuses it, before
/// luksFormat; at the cap, it's set (ext-audit 013).  Another hash's count
/// isn't used.
#[test]
fn a_luks1_digest_count_past_the_cap_is_refused() {
    // autorewritten
    let counts = |digests: &str| swapped(COUNTS, "394795", digests);
    for past in ["10000001", "4294967296"] {
        let b = luks1_plan("sha256", &counts(past));
        let problem = format!(
            "LUKS1 on /dev/vdb2: the dump gives its volume key digest {past} PBKDF2 iterations, more than the 10000000"
        );
        assert_has!(b.problems, problem);
        assert_no_digest_steps(&b, past);

        let b = luks1_plan("sha1", &counts(past));
        assert_empty!(b.problems, "{past}");
        assert_has!(b.notes, format!("not the source's {past}"));
    }
    let b = luks1_plan("sha256", &counts("10000000"));
    assert_empty!(b.problems);
    let digest = format!(" luks1-digest /dev/vdb2 {RUN_DIR}/keys/cryptswap.volume-key 10000000\n");
    assert_has!(assemble_text(&b), digest);
}

// LUKS2's persistent flags (alma1: Anaconda's allow-discards), which
// `cryptsetup open --persistent` writes into the header.

/// The options for `config_flags` FLAGS (JSON).
fn options_for(flags: &str) -> Result<Vec<String>, String> {
    let content = json(&format!(r#"{{"config_flags": {flags}}}"#));
    luks2_persistent_options(&content)
}

/// With --persistent first, each once; none gives none.
#[test]
fn luks2_persistent_flags_are_opens_options() {
    // autorewritten
    let known: Vec<&str> = LUKS2_PERSISTENT_FLAGS
        .iter()
        .map(|(flag, _)| *flag)
        .collect();
    assert_eq!(
        known,
        [
            "allow-discards",
            "same-cpu-crypt",
            "submit-from-crypt-cpus",
            "no-read-workqueue",
            "no-write-workqueue",
            "high_priority",
        ]
    );
    let discards = ["--persistent", "--allow-discards"];
    assert_eq!(options_for(r#"["allow-discards"]"#).unwrap(), discards);
    let every_one = r#"["allow-discards", "same-cpu-crypt", "submit-from-crypt-cpus", "no-read-workqueue", "no-write-workqueue", "high_priority", "allow-discards"]"#;
    assert_eq!(
        options_for(every_one).unwrap(),
        [
            "--persistent",
            "--allow-discards",
            "--perf-same_cpu_crypt",
            "--perf-submit_from_crypt_cpus",
            "--perf-no_read_workqueue",
            "--perf-no_write_workqueue",
            "--perf-high_priority",
        ]
    );
    assert_empty!(options_for("[]").unwrap());
    assert_empty!(options_for("null").unwrap());
    assert_empty!(luks2_persistent_options(&json("{}")).unwrap());
}

/// One bko-holt doesn't know, dm-integrity's no-journal, or not a string.
#[test]
fn a_luks2_persistent_flag_that_cant_be_set_is_named() {
    let why = options_for(r#"["allow-discards", "no-journal", "inline", 7]"#).unwrap_err();
    let start = r#"persistent flags "no-journal", "inline", 7 bko-holt can't set (it sets allow-discards, "#;
    assert!(why.starts_with(start), "{why}");
    assert!(options_for(r#""allow-discards""#).is_err());
}

/// The plan for elementary 8's dump, its container's flags FLAGS (JSON).
fn with_flags(flags: &str) -> Built {
    let dump = corpus_json("elementary8-luks");
    let none = r#""config_flags": []"#;
    assert_eq!(dump.matches(none).count(), 1);
    built_from(
        &swapped(&dump, none, &format!(r#""config_flags": {flags}"#)),
        &[],
    )
}

/// The one line of COMMANDS that opens a container.
#[track_caller]
fn open_line(commands: &str) -> &str {
    let opens = commands
        .lines()
        .filter(|l| l.starts_with("cryptsetup open "));
    let opens: Vec<&str> = opens.collect();
    assert_eq!(opens.len(), 1, "{commands}");
    opens[0]
}

#[test]
fn a_container_without_flags_is_opened_plainly() {
    let b = with_flags("[]");
    assert_empty!(b.problems);
    let commands = assemble_text(&b);
    assert_lacks!(open_line(&commands), "--persistent");
    assert_lacks!(commands, "persistent flags");
    // Nor is the header read back.
    assert!(b.stage(Stage::Assemble).iter().all(|c| c.check.is_none()));
}

/// Right after luksFormat, with a why; then the header is read back, as
/// cryptsetup's open exits 0 when it can't write them.  Nothing else changes.
#[test]
fn a_containers_flags_are_given_back_when_it_is_first_opened() {
    // autorewritten
    let plain = assemble_text(&with_flags("[]"));
    let b = with_flags(r#"["allow-discards"]"#);
    assert_empty!(b.problems);
    let commands = assemble_text(&b);
    let open = open_line(&commands);
    let persistent = "cryptsetup open --persistent --allow-discards ";
    assert_eq!(
        open,
        swapped(open_line(&plain), "cryptsetup open ", persistent)
    );
    assert_has!(commands, "persistent flags (allow-discards)");

    let dev = open.rsplit(' ').nth(1).unwrap();
    let (_, after) = commands.split_once(open).unwrap();
    let read_back = format!(
        "\n# LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent\n\
         # check: {dev}'s LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"
    );
    assert!(after.starts_with(&read_back), "{commands}");
    let checks = b.stage(Stage::Assemble).iter();
    let checks: Vec<_> = checks.filter_map(|c| c.check.clone()).collect();
    let want = crate::load::readback::luks2_flags_want(&json(r#"["allow-discards"]"#));
    assert_eq!(checks, [(dev.to_string(), want)]);

    let others = |commands: &str| -> Vec<String> {
        let of_flags = |l: &str| {
            l.starts_with("cryptsetup open ")
                || l.contains("persistent flags")
                || l.contains("make the flags persistent")
        };
        let lines = commands.lines().filter(|l| !of_flags(l));
        lines.map(str::to_string).collect()
    };
    assert_eq!(others(&plain), others(&commands));
}

/// The reopen of later stages (--only).
#[test]
fn reopening_never_writes_the_header_again() {
    let b = with_flags(r#"["allow-discards"]"#);
    assert!(!b.open.is_empty());
    assert_lacks!(text(&b.open), "--persistent");
}

#[test]
fn a_flag_that_cant_be_set_is_refused_before_luks_format() {
    let b = with_flags(r#"["allow-discards", "no-journal"]"#);
    let problem = r#"its header's persistent flag "no-journal" bko-holt can't set"#;
    assert_has!(b.problems, problem);
    assert_lacks!(every_command(&b), "cryptsetup luksFormat");
}

/// Whatever the dump says.
#[test]
fn luks1_has_no_persistent_flags() {
    // autorewritten
    let dump = corpus_json("guix15-luks");
    let of_luks = r#""type": "crypto_LUKS","#;
    let flags = r#" "config_flags": ["allow-discards", "bogus"],"#;
    let flagged = renamed_all(&dump, &[(of_luks, &format!("{of_luks}{flags}"))]);
    let plain = built_from(&dump, &[]);
    let b = built_from(&flagged, &[]);
    assert_empty!(b.problems);
    let commands = assemble_text(&b);
    assert_eq!(commands, assemble_text(&plain));
    assert_has!(commands, "cryptsetup open ");
}

/// crypto-1: a LUKS container on a partition or a whole disk that was
/// closed when the dump was made (crypttab `noauto`) gets its partition or
/// disk made anew and nothing on it, and no backup of files has what was in
/// it: load must refuse it or say so.
#[test]
fn a_closed_luks_container_off_lvm_is_not_silently_left_empty() {
    // autorewritten
    let boot_disks_end = r#""content": null, "boot_code": {"kind": "grub2"}
    }"#;
    let vdc = format!(
        r#", {{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": null, "partitions": [], {}}}"#,
        data_content("")
    );
    let whole_disk = swapped_all(
        &sample::bios_mbr(),
        &[
            (boot_disks_end, &format!("{boot_disks_end}{vdc}")),
            (
                r#""crypttab": null"#,
                &data_crypttab("vdc", None, &["luks", "noauto"]),
            ),
        ],
    );
    let both_disks = [("vda", "vdb"), ("vdc", "vdd")];
    for (dump, from, to, pairs) in [
        (closed_data_luks(""), "vda2", "/dev/vdb", &both_disks[..1]),
        (whole_disk, "vdc", "/dev/vdd", &both_disks),
    ] {
        let b = built_on(&dump, pairs, &[]);
        let commands = every_command(&b);
        // The target is written, and nothing makes the container.
        assert_has!(commands, to);
        assert_lacks!(commands, "cryptsetup", "{from}");
        let said = told(&b, |m| m.contains(from));
        assert!(said, "{from}: {:?} {:?}", b.problems, b.notes);
    }
}

/// crypto-8: OPAL hardware encryption (cryptsetup luksFormat --hw-opal and
/// --hw-opal-only: the segment's type, the header's requirement `opal`) is
/// either made again as such, or load says it isn't.
#[test]
#[ignore = "crypto-8: an OPAL hardware-encrypted segment is remade as software LUKS unsaid"]
fn an_opal_segment_is_not_remade_as_software_luks_silently() {
    // autorewritten
    let software = r#", "encryption": "aes-xts-plain64", "sector_size": 512"#;
    let mut wrong = Vec::new();
    for (kind, cipher) in [("hw-opal-crypt", software), ("hw-opal", "")] {
        let header = format!(
            r#", "segments": [{{"id": "0", "type": "{kind}", "offset": "16777216", "size": "dynamic"{cipher}}}], "config_requirements": {{"mandatory": ["opal"]}}"#
        );
        let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
        let said = told(&b, |m| {
            let m = m.to_lowercase();
            m.contains("opal") || m.contains("hardware encr")
        });
        let commands = every_command(&b);
        if !said && !commands.contains("--hw-opal") {
            let formats = commands.lines().filter(|l| l.contains("luksFormat"));
            wrong.push(format!(
                "{kind}: problems {:?}, notes {:?}, {:?}",
                b.problems,
                b.notes,
                formats.collect::<Vec<_>>()
            ));
        }
    }
    assert_empty!(wrong, "OPAL comes back as software LUKS2, unsaid");
}

#[test]
fn luks2_keeps_the_headers_label_and_subsystem() {
    let plain = r#""uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "version": "2""#;
    let named = swapped(plain, "null", r#""vault", "subsystem": "tagged""#);
    let dump = swapped(&sample::luks_keyfile(), plain, &named);
    let format = luks_format_of(&built_from(&dump, &[]));
    assert_one_is!(format, "--subsystem=tagged");
    assert_one_is!(format, "--label=vault");
}

// The user's decision, 2026-12-22: a LUKS2 container load would make anew
// whose header metadata the dump couldn't read is refused;
// --accept-luks-defaults with its name makes it with cryptsetup's defaults.

/// `built_from`, of the layout as `load::run` completes it.
fn built_completed(v: &Value, args: &[&str]) -> Built {
    built_from(&completed(v, args), args)
}

fn completed(v: &Value, args: &[&str]) -> Value {
    luksunread::completed(v, &options(args)).unwrap_or_else(|| v.clone())
}

fn unread_problems(b: &Built) -> Vec<Problem> {
    problems_with(b, ProblemCode::LuksUnread)
}

/// The notes of `--accept-luks-defaults`.
fn defaults_notes(b: &Built) -> Vec<Note> {
    notes_with(b, NoteCode::LuksDefaults)
}

/// The text of B's one such note; nothing is refused.
#[track_caller]
fn defaults_note(b: &Built, case: &str) -> String {
    assert_empty!(unread_problems(b), "{case}");
    let mut notes = defaults_notes(b);
    assert_eq!(notes.len(), 1, "{case}: {:?}", b.notes);
    notes.remove(0).text
}

fn unread_data_luks() -> Value {
    json(&data_luks(LUKS2_UNREAD, None, &["luks"]))
}

/// It is named, with why, what would be lost and the flag.
#[test]
fn luks2_with_unread_metadata_is_refused() {
    // autorewritten
    let v = unread_data_luks();
    let b = built_from(&v, &[]);
    let text = only_problem(&b, "luks_unread", "");
    assert_eq!(
        text,
        "vda2: the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so what it was made with isn't known: its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards); load would make it anew on /dev/vdb2 with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header vda2 its own header is written back) and back up again, or give --accept-luks-defaults vda2 to restore with cryptsetup's defaults"
    );
    let why = unread_problems(&b)[0]
        .str_field("json_error")
        .map(str::to_string);
    assert_eq!(why.as_deref(), Some("unexpected character at 0"));
    assert_empty!(defaults_notes(&b));

    // The filesystem inside made as another type: refused all the same.
    let b = built_from(&v, &["--reformat", "/srv=xfs"]);
    assert_eq!(unread_problems(&b).len(), 1, "{:?}", b.problems);
}

/// The same commands, and one note says what isn't kept.
#[test]
fn luks2_with_unread_metadata_is_made_where_the_defaults_are_accepted() {
    // autorewritten
    let v = unread_data_luks();
    let (refused, b) = (built_from(&v, &[]), built_from(&v, ACCEPTED));
    assert_empty!(b.problems);
    assert_eq!(
        defaults_note(&b, ""),
        "--accept-luks-defaults: vda2 (/dev/vdb2): the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so it is made with cryptsetup's defaults: the source's cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards) aren't kept; its data offset (16777216 bytes) and sector size (512) are worked out from the opened container's; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis)"
    );
    assert_eq!(every_step(&b), every_step(&refused));
    assert_eq!(b.notes.len(), refused.notes.len() + 1);
    assert_eq!(
        luks_format_of(&b),
        [
            "cryptsetup",
            "luksFormat",
            "--batch-mode",
            "--type=luks2",
            "--sector-size=512",
            "--offset=32768",
            "--luks2-metadata-size=16384",
            "--subsystem=tagged",
            &format!("--uuid={DATA_UUID}"),
            "/dev/vdb2",
        ]
    );
    // crypttab asks for the token: said too.
    let tpm = data_luks(LUKS2_UNREAD, None, &["luks", "tpm2-device=auto"]);
    let note = defaults_note(&built_from(&tpm, ACCEPTED), "tpm");
    let end = "; crypttab's tpm2-device=auto finds no token on it until then";
    assert!(note.ends_with(end), "{note}");
    // So too with crypttab's options as its line has them.
    let mut as_line = json(&tpm);
    let options = "luks,tpm2-device=auto";
    set(&mut as_line, "storage.crypttab.0.options", options);
    assert_eq!(defaults_note(&built_from(&as_line, ACCEPTED), "line"), note);
}

/// A header size cryptsetup makes no header of ("implausible header size"):
/// left out of luksFormat, which would refuse it after the wipe.
#[test]
fn luks2_unread_for_its_header_size_is_made_with_the_default_one() {
    let header = r#", "header_size": 999, "json_error": "implausible header size 999""#;
    let b = built_from(&data_luks(header, None, &["luks"]), ACCEPTED);
    assert_empty!(b.problems);
    assert_lacks!(luks_format_of(&b), "--luks2-metadata-size");
    let says = " aren't kept, nor its header's size (recorded as 999, which cryptsetup makes none of); its data offset (16777216 bytes)";
    assert_has!(defaults_note(&b, ""), says);
}

#[test]
fn cryptsetup_makes_headers_of_some_sizes_only() {
    // autorewritten
    for (size, makes) in [
        (0, false),
        (8192, false),
        (16384, true),
        (24576, false),
        (4 << 20, true),
        (8 << 20, false),
    ] {
        assert_eq!(luksunread::header_size_ok(size), makes, "{size}");
    }
}

/// An LV is named VG/LV, and taken by either name.
#[test]
fn luks2_with_unread_metadata_on_an_lv_is_named_as_the_lv() {
    // autorewritten
    let lv = format!(
        r#"{{"name": "dm-5", "kind": "dm", "size_bytes": 1999634432, "slaves": [], "holders": ["dm-0"], {}, "dm": {{"dm_name": "vg0-data", "vg": "vg0", "lv": "data", "target": "linear"}}}}"#,
        data_content(LUKS2_UNREAD)
    );
    let vg = r#"[{"name": "vg0", "uuid": "x", "physical_volumes": [{"device": "vda3"}], "logical_volumes": [{"name": "data"}]}]"#;
    let mut v = unread_data_luks();
    set(&mut v, "storage.dm_devices.0.slaves", vec!["dm-5"]);
    let mappings = at_mut(&mut v, "storage.dm_devices").as_array_mut();
    mappings.unwrap().insert(0, json(&lv));
    set(&mut v, "storage.lvm.volume_groups", json(vg));

    let problems = unread_problems(&built_from(&v, &[]));
    assert_eq!(problems.len(), 1, "{problems:?}");
    let text = &problems[0].text;
    assert!(text.starts_with("vg0/data: "), "{text}");
    assert_has!(text, " --accept-luks-defaults vg0/data ");
    for name in ["vg0/data", "dm-5"] {
        let b = built_from(&v, &["--accept-luks-defaults", name]);
        defaults_note(&b, name);
        assert_lacks!(b.problems, "--accept-luks-defaults", "{name}");
    }
}

// LUKS2, its header read.

/// The whole commands.
#[test]
fn luks2_keeps_all_that_its_header_says() {
    // autorewritten
    let header = format!(
        r#", "subsystem": "sub", "header_size": 16384, "keyslots_size": 16744448, "segments": [{{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 4096}}], "keyslots": [{ARGON2_SLOT0}], "config_flags": ["allow-discards"]"#
    );
    let mut v = json(&data_luks(&header, None, &["luks"]));
    set(&mut v, "storage.disks.0.partitions.1.content.label", "data");
    let assemble = assemble_text(&built_from(&v, KEYED));
    let commands = assemble.lines().filter(|l| l.starts_with("cryptsetup "));
    assert_eq!(
        commands.collect::<Vec<_>>(),
        [
            &format!(
                "cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=512 --sector-size=4096 --offset=32768 --pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=4 --luks2-metadata-size=16384 --luks2-keyslots-size=16744448 --subsystem=sub --label=data --uuid={DATA_UUID} --key-file=/k/pw /dev/vdb2"
            ),
            "cryptsetup open --key-file=/k/pw --persistent --allow-discards /dev/vdb2 data",
        ]
    );
}

/// At the cost of the key file's.
#[test]
fn a_passphrase_is_added_beside_the_key_file() {
    let b = built_from(&corpus("debian13-hostile"), &[]);
    let key = format!("{RUN_DIR}/keys/vda2_crypt");
    assert_eq!(
        line_of(&assemble_text(&b), "luksAddKey"),
        format!(
            "cryptsetup luksAddKey --key-file={key} --pbkdf-force-iterations=1075462 /dev/vdb2"
        )
    );
}

/// What the refusal leaves alone: there the flag names nothing, and says so.
#[test]
fn luks_with_read_metadata_or_luks1_is_not_refused() {
    // autorewritten
    let read = format!(
        r#", "header_size": 16384, "keyslots_size": 16744448, "segments": [{{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 4096}}], "keyslots": [{ARGON2_SLOT0}], "config_flags": ["allow-discards"]"#
    );
    let luks2 = |header: &str| json(&data_luks(header, None, &["luks"]));
    for (case, v) in [
        ("read", luks2(&read)),
        ("no error", luks2(r#", "json_error": null"#)),
        ("LUKS1", data_luks1(LUKS2_UNREAD, None)),
    ] {
        assert!(luksunread::completed(&v, &options(&[])).is_none(), "{case}");
        let b = built_from(&v, &[]);
        assert_empty!(b.problems, "{case}");
        assert_empty!(defaults_notes(&b), "{case}");
        let flagged = built_from(&v, ACCEPTED);
        assert_eq!(every_step(&flagged), every_step(&b), "{case}");
        assert_eq!(
            flagged.problems,
            [
                "--accept-luks-defaults vda2: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; this layout has none"
            ],
            "{case}"
        );
    }
}

/// Beside one that it can be.
#[test]
fn a_name_that_the_flag_cant_take_is_told_which_it_can() {
    let flag = ["--accept-luks-defaults", "vda1"];
    let problems = built_from(&unread_data_luks(), &flag).problems;
    let of_flag = |p: &&String| p.starts_with("--accept-luks-defaults vda1: ");
    let problem = problems.iter().find(of_flag).unwrap();
    assert!(problem.ends_with("; those are vda2"), "{problem}");
}

/// The adversarial review's S2-2: made anew, the container gets the data
/// offset and sector size of the one that was opened, so what was in it
/// fits.
#[test]
fn luks2_unread_keeps_its_offset_and_sector_size() {
    // autorewritten
    let mut v = unread_data_luks();
    // A 4 MiB offset.
    set(&mut v, "storage.dm_devices.0.size_bytes", 1_995_440_128_u64);
    set(&mut v, "storage.dm_devices.0.logical_sector_size", 4096_u64);
    for b in [built_from(&v, ACCEPTED), built_completed(&v, ACCEPTED)] {
        assert_empty!(b.problems);
        let format = luks_format_of(&b);
        assert_one_is!(format, "--offset=8192");
        assert_one_is!(format, "--sector-size=4096");
    }
}

/// Where the dump can't show them, the flag is refused, before anything is
/// wiped.
#[test]
fn luks2_unread_of_unknown_geometry_is_refused_with_the_flag_too() {
    // autorewritten
    let mapping = r#""size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"]"#;
    let of_size = |size: &str| swapped(mapping, "1982857216", size);
    let another = r#", "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "0b0b0b0b-0000-4000-8000-000000000009"}"#;
    for (case, to) in [
        (
            "no sector size",
            swapped(mapping, r#""logical_sector_size": 512, "#, ""),
        ),
        (
            "no size",
            swapped(mapping, r#""size_bytes": 1982857216, "#, ""),
        ),
        ("no room for a header", of_size("1999110144")),
        ("as big as the device", of_size("1999634432")),
        ("bigger than it", of_size("2999634432")),
        ("not whole 4 KiB", of_size("1982856704")),
        ("another container", format!("{mapping}{another}")),
    ] {
        let dump = data_luks(LUKS2_UNREAD, None, &["luks"]);
        let v = json(&swapped(&dump, mapping, &to));
        for args in [&[][..], ACCEPTED] {
            let b = built_completed(&v, args);
            let problems = unread_problems(&b);
            assert_eq!(problems.len(), 1, "{case}: {:?}", b.problems);
            assert_empty!(defaults_notes(&b), "{case}");
            let says = "--accept-luks-defaults can't make it";
            assert_has!(problems[0].text, says, "{case}");
            assert_flag_helps(&problems[0], false, case);
        }
    }
}

/// Whether the problem P says (`accept`) that the flag gets past it.
#[track_caller]
fn assert_flag_helps(p: &Problem, helps: bool, case: &str) {
    let accept = p.field("accept").and_then(Value::as_bool);
    assert_eq!(accept, Some(helps), "{case}: {}", p.text);
}

// The LUKS2 headers that a dump kept (--keep-luks-header): their files, and
// what is written back.

/// A directory for `--luks-header-dir`.
struct HeaderDir(TempDir);

/// The LUKS2 metadata of a kept header: 8 MiB before the data.
fn kept_metadata() -> String {
    luksheader::sample::json(8 << 20, 8_355_840)
}

/// The header of `data_luks` as cryptsetup backs it up; if `FIRST_WHOLE` isn't
/// so, its first copy's metadata is damaged.
fn backup(first_whole: bool) -> Vec<u8> {
    luksheader::sample::backup(DATA_UUID, &kept_metadata(), first_whole)
}

/// The header of the container UUID with neither copy readable.
fn unreadable_backup(uuid: &str) -> Vec<u8> {
    let mut bytes = luksheader::sample::backup(uuid, &kept_metadata(), false);
    bytes[16384 + 4096] ^= 1;
    bytes
}

/// The metadata of `kept_metadata`, as a dump that could read it has it.
const LUKS2_READ: &str = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;

impl HeaderDir {
    fn new(tag: &str) -> Self {
        Self(TempDir::new(tag))
    }

    fn path(&self) -> &str {
        self.0.path().to_str().unwrap()
    }

    fn header_file(&self) -> String {
        format!("{}/luks2-header-{DATA_UUID}.img", self.path())
    }

    /// `data_luks` with HEADER, whose header the dump kept as BYTES.
    fn keep(&self, header: &str, bytes: &[u8]) -> Value {
        // autorewritten
        std::fs::write(self.header_file(), bytes).unwrap();
        let mut v = json(&data_luks(header, None, &["luks"]));
        let kept = json(&format!(
            r#"[{{"device": "vda2", "luks_uuid": "{DATA_UUID}", "file": "luks2-header-{DATA_UUID}.img", "bytes": {}, "sha256": "{}"}}]"#,
            bytes.len(),
            sha256_hex(bytes)
        ));
        set(&mut v, "storage.luks_headers", kept);
        v
    }

    /// load's plan of V with this directory and the options MORE.
    fn plan(&self, v: &Value, more: &[&[&str]]) -> Built {
        let dir = ["--luks-header-dir", self.path()];
        built_completed(v, &[&dir[..], &more.concat()].concat())
    }
}

/// The adversarial review's S2-1: a kept header whose metadata the dump
/// couldn't read is written back as any other, what its volume key would
/// bring back cleared from where the header's own file says the data
/// starts: the plan is the same as with the metadata read.  The opened
/// container's size isn't asked (here it says 16 MiB, the header 8).
#[test]
fn a_kept_header_of_unread_metadata_is_read_from_its_file() {
    // autorewritten
    let dir = HeaderDir::new("kept-unread");
    for first_whole in [true, false] {
        let file = backup(first_whole);
        let read = dir.plan(&dir.keep(LUKS2_READ, &file), &[KEYED]);
        assert_empty!(read.problems);
        let v = dir.keep(LUKS2_UNREAD, &file);
        let b = dir.plan(&v, &[KEYED]);
        assert_empty!(b.problems);
        assert_eq!(every_step(&b), every_step(&read));
        let commands = every_command(&b);
        assert_has!(commands, "luksHeaderRestore");
        assert_lacks!(commands, "luksFormat");
        assert_empty!(defaults_notes(&b));

        // Nothing to accept.
        let b = dir.plan(&v, &[KEYED, ACCEPTED]);
        assert_eq!(every_step(&b), every_step(&read));
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        let end = "this layout has none";
        assert!(b.problems[0].ends_with(end), "{:?}", b.problems);
    }
}

/// The kept file not there: that alone is said, with the flag too, which is no
/// answer to it.
#[test]
fn a_kept_header_of_unread_metadata_needs_its_file() {
    // autorewritten
    let dir = HeaderDir::new("kept-unread-gone");
    let v = dir.keep(LUKS2_UNREAD, &backup(true));
    std::fs::remove_file(dir.header_file()).unwrap();
    for flag in [&[][..], ACCEPTED] {
        let b = dir.plan(&v, &[KEYED, flag]);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert_starts!(b.problems, "vda2: the LUKS2 header the dump kept: ");
        assert_lacks!(every_command(&b), "luksFormat");
    }
}

/// J20: a kept header is hashed by the SHA-256 the dump kept, which its
/// file is checked against, not by where the file is.  Planned from two
/// directories (two temp trees, two bko-rescue sessions), the step that
/// runs names the file in each, and `plan_sha256` is the same; another
/// header, another hash.
#[test]
fn a_kept_header_is_hashed_by_its_sha256_not_its_path() {
    // autorewritten
    let dirs = [HeaderDir::new("kept-hash-1"), HeaderDir::new("kept-hash-2")];
    let rescue = System {
        disks: Vec::new(),
        mounts: Vec::new(),
        pools: Vec::new(),
        pvs: Vec::new(),
        devs: Vec::new(),
        swaps: Vec::new(),
    };
    let runner = Box::new(crate::sys::FakeRunner::default());
    let sys = crate::sys::Sys::new(dirs[0].0.path(), runner, true);
    let plan = |dir: &HeaderDir, bytes: &[u8]| {
        let b = dir.plan(&dir.keep(LUKS2_READ, bytes), &[KEYED]);
        assert_empty!(b.problems);
        let hash = crate::load::jsonout::plan_sha256(&b, &Mapping::default(), &rescue, &sys);
        (hash, b)
    };
    let file = backup(true);
    let hashes = dirs.each_ref().map(|dir| {
        let (hash, b) = plan(dir, &file);
        let mut commands = b.stages.iter().flat_map(|(_, commands)| commands);
        let restores = |c: &&Cmd| c.argv.get(1).is_some_and(|a| a == "luksHeaderRestore");
        let step = commands.find(restores).unwrap();
        let argv = [
            "cryptsetup",
            "luksHeaderRestore",
            "--batch-mode",
            "/dev/vdb2",
            "--header-backup-file",
            &dir.header_file(),
        ];
        assert_eq!(step.argv, argv);
        let mut hashed = argv.map(str::to_string);
        hashed[5] = format!("sha256:{}", sha256_hex(&file));
        assert_eq!(step.planned_argv.as_deref(), Some(&hashed[..]));
        hash
    });
    assert_eq!(hashes[0], hashes[1]);
    assert_ne!(plan(&dirs[1], &backup(false)).0, hashes[0]);
}

/// The kept file's own metadata can't be read either: the coded refusal,
/// which the flag turns into a container made anew, the header not written
/// back.
#[test]
fn a_kept_header_nothing_can_read_is_made_anew_only_on_the_flag() {
    // autorewritten
    let dir = HeaderDir::new("kept-unread-both");
    let odd_offset = luksheader::sample::json(8 << 20 | 1, 1);
    let odd_offset = luksheader::sample::backup(DATA_UUID, &odd_offset, true);
    let another = "0b0b0b0b-0000-4000-8000-000000000009";
    let another = luksheader::sample::backup(another, &kept_metadata(), true);
    for (file, why) in [
        (
            unreadable_backup(DATA_UUID),
            "neither copy of the header in its file can be read",
        ),
        (odd_offset, "doesn't say where its data starts"),
        (another, "has another UUID"),
    ] {
        let v = dir.keep(LUKS2_UNREAD, &file);
        let b = dir.plan(&v, &[]);
        let text = only_problem(&b, "luks_unread", why);
        assert_has!(text, why);
        assert_has!(text, "isn't written back", "{why}");
        // It was kept: keeping it is no advice.
        let advice = "put a good backup of that header back on the source";
        assert_has!(text, advice, "{why}");
        assert_lacks!(text, "--keep-luks-header", "{why}");
        let commands = every_command(&b);
        assert_lacks!(commands, "luksHeaderRestore", "{why}");
        assert_lacks!(commands, "luksFormat", "{why}");

        let b = dir.plan(&v, &[ACCEPTED]);
        assert_empty!(b.problems, "{why}");
        assert_has!(defaults_note(&b, why), "isn't written back", "{why}");
        let format = luks_format_of(&b);
        assert_one_is!(format, "--offset=32768");
        assert_one_is!(format, "--sector-size=512");
        assert_lacks!(every_command(&b), "luksHeaderRestore", "{why}");
    }
}

/// A requirement no cryptsetup restores is refused before the wipe, another
/// only said; the dump's metadata read or not.
#[test]
fn a_kept_headers_requirements_are_judged_at_plan_time() {
    // autorewritten
    let dir = HeaderDir::new("kept-req");
    for (requirements, refused, noted) in [
        ("null", 0, 0),
        (r#"{"mandatory":[]}"#, 0, 0),
        (r#"{"optional":["x"]}"#, 0, 0),
        (r#"{"mandatory":["opal"]}"#, 1, 0),
        (r#"{"mandatory":["offline-reencrypt"]}"#, 1, 0),
        (r#"{"mandatory":["inline-hw-tags"]}"#, 0, 1),
        (r#"{"mandatory":["online-reencrypt-v2"]}"#, 0, 0),
        (r#"{"mandatory":["future"]}"#, 0, 1),
        (r#"{"mandatory":["future","opal"]}"#, 1, 0),
    ] {
        let mut metadata = kept_metadata();
        if requirements != "null" {
            let config = format!(r#""config":{{"requirements":{requirements},"#);
            metadata = swapped(&metadata, r#""config":{"#, &config);
        }
        let file = luksheader::sample::backup(DATA_UUID, &metadata, false);
        let read = format!(
            r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "integrity": null}}], "config_requirements": {requirements}"#
        );
        for header in [LUKS2_UNREAD, &read] {
            let b = dir.plan(&dir.keep(header, &file), &[KEYED]);
            assert_eq!(
                b.problems.len(),
                refused,
                "{requirements}: {:?}",
                b.problems
            );
            let problems = problems_with(&b, ProblemCode::KeptHeaderRequirement);
            assert_eq!(problems.len(), refused, "{requirements}");
            let notes = notes_with(&b, NoteCode::KeptHeaderRequirement);
            assert_eq!(notes.len(), noted, "{requirements}");
        }
    }
}

// On the corpus's dumps, their LUKS2 containers' metadata made unread.

/// The corpus's dumps with a LUKS container, by guest.
fn luks_dumps() -> Vec<(String, Value)> {
    // autorewritten
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut dumps = Vec::new();
    for guest in std::fs::read_dir(dir).unwrap() {
        let guest = guest.unwrap();
        let Ok(dump) = std::fs::read_to_string(guest.path().join("src.json")) else {
            continue;
        };
        if dump.contains("crypto_LUKS") {
            dumps.push((guest.file_name().into_string().unwrap(), json(&dump)));
        }
    }
    dumps.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(dumps.len() >= 15, "{}", dumps.len());
    dumps
}

/// V with the metadata of its LUKS2 containers unread, as probe/luks.rs
/// leaves a JSON area it can't parse; their devices' names and contents
/// before.
fn unread(v: &Value) -> (Value, Vec<(String, Value)>) {
    // autorewritten
    const METADATA: [&str; 8] = [
        "segments",
        "keyslots",
        "tokens",
        "digest_hashes",
        "json_size",
        "keyslots_size",
        "config_flags",
        "config_requirements",
    ];
    fn in_devices(v: &mut Value, containers: &mut Vec<(String, Value)>) {
        let name = v.get_str("name").unwrap_or_default().to_string();
        let is_luks2 = |c: &Value| {
            c.get_str("type") == Some("crypto_LUKS")
                && c.get_str("version") == Some("2")
                && c.at(&["segments", "0"]).is_some()
        };
        if let Some(content) = v.get_mut("content").filter(|c| is_luks2(c)) {
            containers.push((name, content.clone()));
            if let Value::Obj(fields) = content {
                fields.retain(|(key, _)| !METADATA.contains(&key.as_str()));
            }
            content.put("json_error", "unexpected character at 0");
        }
        match v {
            Value::Obj(fields) => {
                let others = fields.iter_mut().filter(|(key, _)| key != "content");
                others.for_each(|(_, value)| in_devices(value, containers));
            }
            Value::Arr(items) => items.iter_mut().for_each(|i| in_devices(i, containers)),
            _ => {}
        }
    }
    let mut v = v.clone();
    let mut containers = Vec::new();
    in_devices(at_mut(&mut v, "storage"), &mut containers);
    (v, containers)
}

/// Has each header that V's dump kept be the one that MAKE gives for its
/// container's content.
fn keep_as(v: &mut Value, dir: &HeaderDir, make: impl Fn(&Value) -> Vec<u8>) {
    // autorewritten
    let (_, containers) = unread(v);
    let headers = at_mut(v, "storage.luks_headers").as_array_mut();
    for header in headers.unwrap() {
        let is_its = |(dev, _): &&(String, Value)| header.get_str("device") == Some(dev);
        let (_, content) = containers.iter().find(is_its).unwrap();
        let bytes = make(content);
        let file = dir.0.path().join(header.get_str("file").unwrap());
        std::fs::write(file, &bytes).unwrap();
        header.put("sha256", sha256_hex(&bytes));
    }
}

/// `luksunread::geometry`: the data offset and sector size that the opened
/// device tells.
#[test]
fn the_corpus_containers_geometry_is_what_their_headers_say() {
    // autorewritten
    let mut checked = 0;
    for (guest, v) in luks_dumps() {
        let (unread, containers) = unread(&v);
        for (dev, content) in containers {
            let segment = content.at(&["segments", "0"]).unwrap();
            let read = |key| num(segment, key).unwrap();
            assert_eq!(
                luksunread::geometry(&unread, &dev),
                Ok((read("offset"), read("sector_size"))),
                "{guest} {dev}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 13, "{checked}");
}

/// The options that give every container of V its key.
fn keys_for_all(v: &Value) -> Vec<String> {
    let mappings = v.at(&["storage", "dm_devices"]).and_then(Value::as_array);
    let is_crypt = |d: &&Value| d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt");
    let opened = mappings.into_iter().flatten().filter(is_crypt);
    let names = opened.map(|d| d.at(&["dm", "dm_name"]).unwrap().as_str().unwrap());
    names
        .flat_map(|name| ["--key-file".to_string(), format!("{name}=/k/pw")])
        .collect()
}

/// The plan for V, completed, every disk onto one of another name.
fn plan_on_others(v: &Value, args: &[String], dir: &HeaderDir) -> Built {
    // autorewritten
    let mut options = vec!["--luks-header-dir", dir.path()];
    options.extend(args.iter().map(String::as_str));
    let v = completed(v, &options);
    let layout = v.layout();
    let targets: Vec<String> = ('k'..)
        .take(layout.disks.len())
        .map(|c| format!("sd{c}"))
        .collect();
    let names = layout.disks.iter().map(|d| d.name.as_str());
    let pairs: Vec<(&str, &str)> = names.zip(targets.iter().map(String::as_str)).collect();
    built_on(&v, &pairs, &options)
}

/// S2-1: with their kept headers' metadata unread by the dump, Ubuntu Core,
/// deepin and GNOME OS plan the same commands as with it.
#[test]
fn corpus_containers_with_kept_headers_plan_as_with_read_metadata() {
    // autorewritten
    let dir = HeaderDir::new("corpus-unread");
    let mut guests = Vec::new();
    for (guest, mut v) in luks_dumps() {
        if v.at(&["storage", "luks_headers", "0"]).is_none() {
            continue;
        }
        keep_as(&mut v, &dir, |content| {
            let offset = num(content.at(&["segments", "0"]).unwrap(), "offset");
            let keyslots = num(content, "keyslots_size");
            let metadata = luksheader::sample::json(offset.unwrap(), keyslots.unwrap());
            let uuid = content.get_str("uuid").unwrap();
            luksheader::sample::backup(uuid, &metadata, false)
        });
        let keys = keys_for_all(&v);
        let read = plan_on_others(&v, &keys, &dir);
        let b = plan_on_others(&unread(&v).0, &keys, &dir);
        assert_eq!(b.problems, read.problems, "{guest}");
        assert_eq!(every_command(&b), every_command(&read), "{guest}");
        assert_has!(every_command(&b), "luksHeaderRestore", "{guest}");
        guests.push(guest);
    }
    for guest in ["deepin25", "gnomeos51-tpm", "uc24-fde"] {
        assert_one_is!(guests, guest);
    }
}

/// Made anew on the flag, the others' containers keep offset and sector size,
/// and lose only what the note names.
#[test]
fn corpus_containers_of_unread_metadata_keep_their_geometry() {
    // autorewritten
    /// These options of each luksFormat of a LUKS2 container.
    fn geometry(b: &Built) -> Vec<Vec<String>> {
        let kept = |word: &&str| {
            let options = [
                "--offset=",
                "--sector-size=",
                "--uuid=",
                "--luks2-metadata-size=",
            ];
            options.iter().any(|o| word.starts_with(o))
        };
        let commands = every_command(b);
        let lines = commands.lines();
        lines
            .filter(|l| l.contains(" luksFormat ") && l.contains("--type=luks2"))
            .map(|l| l.split(' ').filter(kept).map(str::to_string).collect())
            .collect()
    }
    let dir = HeaderDir::new("corpus-unread-made");
    let mut guests = Vec::new();
    for (guest, v) in luks_dumps() {
        let (unread, containers) = unread(&v);
        if containers.is_empty() || v.at(&["storage", "luks_headers", "0"]).is_some() {
            continue;
        }
        let keys = keys_for_all(&v);
        let mut accepted = keys.clone();
        for (dev, _) in containers {
            accepted.extend(["--accept-luks-defaults".into(), dev]);
        }
        let read = plan_on_others(&v, &keys, &dir);
        let b = plan_on_others(&unread, &accepted, &dir);
        assert_eq!(b.problems, read.problems, "{guest}");
        let formats = geometry(&b);
        assert_eq!(formats, geometry(&read), "{guest}");
        assert!(formats.iter().all(|f| f.len() == 4), "{guest}: {formats:?}");
        guests.push(guest);
    }
    assert!(guests.len() >= 8, "{guests:?}");
}

/// --fit-largest resizes it from the same data offset.
#[test]
fn an_unread_container_is_fitted_as_a_read_one() {
    // autorewritten
    use crate::load::fit::{By, Fit, Target, fit_each};
    let mut fitted = 0;
    for (guest, v) in luks_dumps() {
        let (unread, containers) = unread(&v);
        if containers.is_empty() || v.at(&["storage", "luks_headers"]).is_some() {
            continue;
        }
        let unread = luksunread::completed(&unread, &options(&[])).unwrap();
        let bigger = v.layout().disks.into_iter().map(|d| {
            let target = Target {
                path: format!("/dev/{}", d.name),
                size_bytes: d.size_bytes + (8 << 30),
                disk: d.name,
            };
            (target, By::Fill)
        });
        let bigger: Vec<(Target, By)> = bigger.collect();
        let told = |fit: &Fit| -> (Vec<String>, Vec<String>) {
            let problems = fit.problems.iter().map(|p| p.text.clone());
            let notes = fit.notes.iter().map(|n| n.text.clone());
            (problems.collect(), notes.collect())
        };
        let (read, unread) = (fit_each(&v, &bigger), fit_each(&unread, &bigger));
        assert_eq!(told(&read), told(&unread), "{guest}");
        fitted += usize::from(unread.v.is_some());
    }
    assert!(fitted >= 5, "{fitted}");
}

// elementary 8's container, with GRUB reading /boot through it.

/// V, whose / holds /boot.
fn without_boot_mount(mut v: Value) -> Value {
    let mounts = at_mut(&mut v, "storage.mounts").as_array_mut();
    mounts
        .unwrap()
        .retain(|m| m.get_str("target") != Some("/boot"));
    v
}

/// Made anew, unread: its passphrase's keyslot is PBKDF2, the only kind GRUB
/// before 2.14 opens, typed, given or beside a key file's; where GRUB doesn't
/// read /boot through it, cryptsetup's default.
#[test]
fn an_unread_container_grub_opens_gets_pbkdf2() {
    // autorewritten
    let (boot_outside, containers) = unread(&corpus("elementary8-luks"));
    let boot_inside = without_boot_mount(boot_outside.clone());
    let mut key_file = boot_inside.clone();
    set(
        &mut key_file,
        "storage.crypttab.0.key_file",
        "/etc/keys/root.key",
    );
    let accepted = ["--accept-luks-defaults", &containers[0].0];
    let given = [&accepted[..], &["--key-file", "cryptdata=/k/pw"]].concat();
    for (case, v, args, keyslots) in [
        ("/boot outside", &boot_outside, &accepted[..], 0),
        ("typed", &boot_inside, &accepted, 1),
        ("given", &boot_inside, &given, 1),
        ("a key file", &key_file, &accepted, 2),
    ] {
        let b = built_completed(v, args);
        let commands = every_command(&b);
        let lines = commands.lines().filter(|l| {
            l.contains("--pbkdf=pbkdf2") && (l.contains("luksFormat") || l.contains("luksAddKey"))
        });
        let made: Vec<&str> = lines.collect();
        assert_eq!(made.len(), keyslots, "{case}: {commands}");
        // The unread branch alone adds it: once a line, and with no crypto-3
        // note (that one says no PBKDF2 keyslot was found, and none was read).
        for line in made {
            assert_eq!(line.matches("--pbkdf=pbkdf2").count(), 1, "{case}: {line}");
        }
        assert_empty!(pbkdf_notes(&b), "{case}");
        let note = defaults_note(&b, case);
        let says = note.contains("GRUB before 2.14 opens no other");
        assert_eq!(says, keyslots > 0, "{case}: {note}");
    }
}

/// Its metadata read: PBKDF2 (crypto-3), this source having no PBKDF2 keyslot
/// to take the cost of, so benchmarked, with the one crypto-3 note; the rest
/// as the source's own.  /boot outside it: the source's own PBKDF.
#[test]
fn a_read_container_grub_opens_gets_pbkdf2() {
    // autorewritten
    let v = corpus("elementary8-luks");
    let outside = built_from(&v, &[]);
    let inside = built_from(&without_boot_mount(v), &[]);
    let of_pbkdf = |b: &Built| -> (Vec<String>, Vec<String>) {
        let format = luks_format_of(b).into_iter();
        format.partition(|a| a.starts_with("--pbkdf"))
    };
    let (cost, others) = of_pbkdf(&inside);
    let (own_cost, own_others) = of_pbkdf(&outside);
    assert_eq!(cost, ["--pbkdf=pbkdf2"]);
    assert_one_is!(own_cost, "--pbkdf=argon2id");
    assert_eq!(others, own_others);
    assert_eq!(pbkdf_notes(&inside).len(), 1);
    assert_empty!(pbkdf_notes(&outside));
}

/// Ubuntu Core and GNOME OS, their kept headers' both copies unreadable: the
/// flag can't help (`accept` false: a new volume key would leave the TPM's
/// and the recovery key useless), nothing says no header was kept, or that
/// it comes back.
#[test]
fn a_sealed_systems_unreadable_kept_header_is_refused_with_the_flag_too() {
    // autorewritten
    let dir = HeaderDir::new("sealed-unread");
    for (guest, os) in [("uc24-fde", "Ubuntu Core"), ("gnomeos51-tpm", "GNOME OS")] {
        let mut v = corpus(guest);
        keep_as(&mut v, &dir, |content| {
            unreadable_backup(content.get_str("uuid").unwrap())
        });
        let (v, containers) = unread(&v);
        let accept_all = containers
            .iter()
            .flat_map(|(dev, _)| ["--accept-luks-defaults", dev]);
        let accept_all: Vec<&str> = accept_all.collect();
        for flag in [&[][..], &accept_all] {
            let b = dir.plan(&v, &[flag]);
            let problems = unread_problems(&b);
            assert_eq!(
                problems.len(),
                containers.len(),
                "{guest}: {:?}",
                b.problems
            );
            for problem in &problems {
                assert_flag_helps(problem, false, guest);
                let says = format!("nor the recovery key of {os} open");
                assert_has!(problem.text, says, "{guest}");
            }
            assert_empty!(defaults_notes(&b), "{guest}");
            assert_lacks!(b.problems, "kept no LUKS2 header", "{guest}");
            let mut notes = b.notes.iter();
            let comes_back =
                notes.any(|n| n.contains("byte for byte") && n.contains("LUKS2 header"));
            assert!(!comes_back, "{guest}: {:?}", b.notes);
            let commands = every_command(&b);
            assert_lacks!(commands, "luksFormat", "{guest}");
            assert_lacks!(commands, "luksHeaderRestore", "{guest}");
        }
    }
}

/// V with the container of `data_luks`, its metadata unread, on a disk of its
/// own, vdz; if KEPT, with a header of it that nothing can read.
fn with_unread_data_disk(mut v: Value, dir: &HeaderDir, kept: bool) -> Value {
    // autorewritten
    let data = dir
        .keep(LUKS2_UNREAD, &unreadable_backup(DATA_UUID))
        .compact();
    let data = data.replace("vda", "vdz").replace("dm-0", "dm-99");
    let mut data = json(&data);
    let partitions = at_mut(&mut data, "storage.disks.0.partitions").as_array_mut();
    partitions
        .unwrap()
        .retain(|p| p.get_str("name") == Some("vdz2"));
    let mut lists = vec!["disks", "dm_devices"];
    if kept {
        lists.push("luks_headers");
        if v.at(&["storage", "luks_headers"]).is_none() {
            set(&mut v, "storage.luks_headers", json("[]"));
        }
    }
    for list in lists {
        let item = data.at(&["storage", list, "0"]).unwrap().clone();
        let items = at_mut(&mut v, &format!("storage.{list}")).as_array_mut();
        items.unwrap().push(item);
    }
    v
}

/// Another container on such a system, no part of what it seals (a data
/// disk on GNOME OS, its root encrypted or not, and on Ubuntu Core): the
/// flag is offered and makes it, its header kept or not, nothing says a TPM
/// or recovery key opens it, and the system's own notes stay.
#[test]
fn an_unread_data_container_on_a_sealed_system_takes_the_flag() {
    // autorewritten
    let dir = HeaderDir::new("sealed-data-unread");
    for (guest, own_note) in [
        ("gnomeos51", "GNOME OS (unencrypted)"),
        (
            "gnomeos51-tpm",
            "the root's LUKS2 header comes back byte for byte",
        ),
        ("uc24-fde", "both LUKS2 headers come back byte for byte"),
    ] {
        for kept in [false, true] {
            let v = with_unread_data_disk(corpus(guest), &dir, kept);
            let plan = |args: &[&str]| {
                let args = [&["--luks-header-dir", dir.path()], args].concat();
                let targets = [("vda", "vdb"), ("vdz", "vdc")];
                built_on(&completed(&v, &args), &targets, &args)
            };
            let case = format!("{guest}, kept {kept}");
            let b = plan(&[]);
            let problems = unread_problems(&b);
            assert_eq!(problems.len(), 1, "{case}: {:?}", b.problems);
            assert_flag_helps(&problems[0], true, &case);
            assert_lacks!(problems[0].text, "TPM", "{case}");
            assert_lacks!(problems[0].text, "recovery key", "{case}");
            assert_empty!(defaults_notes(&b), "{case}");
            assert_has!(b.notes, own_note, "{case}");

            let b = plan(&["--accept-luks-defaults", "vdz2"]);
            defaults_note(&b, &case);
            let commands = every_command(&b);
            let mut lines = commands.lines();
            let made = lines.any(|l| l.contains("luksFormat") && l.contains(DATA_UUID));
            assert!(made, "{case}: {commands}");
            assert_has!(b.notes, own_note, "{case}");
        }
    }
}

// OPAL drives' own encryption, alone (hw-opal) or under the software's
// (hw-opal-crypt), whose keyslot's key is the cipher's and the drive's
// together.

/// The fields of `data_luks`'s header with one segment of type KIND, its
/// cipher CIPHER, a keyslot of BITS and the mandatory REQUIREMENTS (JSON).
fn opal_header(kind: &str, cipher: Option<&str>, bits: Option<u64>, requirements: &str) -> String {
    // autorewritten
    let cipher = cipher.map_or(String::new(), |c| {
        format!(r#", "encryption": "{c}", "sector_size": 512"#)
    });
    let keyslot = bits.map_or(String::new(), |bits| {
        format!(
            r#"{{"id": "0", "type": "luks2", "key_bits": {bits}, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}}"#
        )
    });
    format!(
        r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "{kind}", "offset": "8388608", "size": "1982857216"{cipher}}}], "keyslots": [{keyslot}], "tokens": [], "config_flags": [], "config_requirements": {{"mandatory": [{requirements}]}}"#
    )
}

/// The plan for such a container without a kept header.
fn opal_plan(kind: &str, cipher: Option<&str>, bits: Option<u64>, requirements: &str) -> Built {
    let header = opal_header(kind, cipher, bits, requirements);
    built_from(&data_luks(&header, None, &["luks"]), KEYED)
}

const XTS: Option<&str> = Some("aes-xts-plain64");
const OPAL: &str = r#""opal""#;

/// The next step the `opal` refusal gives is one that works.  hw-opal: from a
/// dump without the kept header load makes a software-encrypted container, by a
/// luksFormat cryptsetup takes (tried on 2.7.5: --key-size=256, no cipher).
/// hw-opal-crypt: 768 bits luksFormat refuses for the cipher, so only making it
/// anew on the source helps; 512, a 256-bit XTS key and the drive's, XTS takes.
#[test]
fn an_opal_kept_headers_refusal_says_what_to_do() {
    // autorewritten
    let dir = HeaderDir::new("kept-opal");
    for (kind, cipher, bits, without_header) in [
        ("hw-opal", None, 256, true),
        ("hw-opal-crypt", XTS, 768, false),
        ("hw-opal-crypt", XTS, 512, true),
    ] {
        for (requirements, reencrypting) in
            [(OPAL, false), (r#""opal", "offline-reencrypt""#, true)]
        {
            let header = opal_header(kind, cipher, Some(bits), requirements);
            let b = dir.plan(&dir.keep(&header, &backup(true)), &[KEYED]);
            let problems = problems_with(&b, ProblemCode::KeptHeaderRequirement);
            assert_eq!(problems.len(), 1, "{kind}: {:?}", b.problems);
            for (says, when) in [
                ("dump again without --keep-luks-header", without_header),
                ("without --hw-opal", !without_header),
                ("finish the reencryption", reencrypting),
            ] {
                let text = &problems[0].text;
                assert_eq!(text.contains(says), when, "{kind} {bits}, {says}: {text}");
            }
            if !without_header {
                continue;
            }
            let b = opal_plan(kind, cipher, Some(bits), requirements);
            assert_empty!(b.problems);
            let format = luks_format_of(&b).join(" ");
            assert_has!(format, format!("--key-size={bits}"));
            assert_eq!(format.contains("--cipher"), cipher.is_some(), "{format}");
            assert_lacks!(format, "opal");
        }
    }
}

/// Where the key is more than the cipher takes, luksFormat would refuse it once
/// the disk is wiped (tried on 2.7.5: XTS with 640 and 768 bits, CBC with 384
/// and 512, adiantum with 512), so the plan does, with a step that works.
#[test]
fn an_opal_crypt_key_past_its_ciphers_is_refused_at_plan_time() {
    // autorewritten
    for (cipher, bits) in [
        ("aes-xts-plain64", 768),
        ("aes-xts-plain64", 640),
        ("serpent-xts-plain64", 768),
        ("aes-cbc-essiv:sha256", 512),
        ("aes-cbc-essiv:sha256", 384),
        ("xchacha20,aes-adiantum-plain64", 512),
    ] {
        let case = format!("{cipher} {bits}");
        let b = opal_plan("hw-opal-crypt", Some(cipher), Some(bits), OPAL);
        let text = only_problem(&b, "opal_key_size", &case);
        let key_bits = b.coded_problems().0[0].field("key_bits").cloned();
        assert_eq!(key_bits, Some(bits.into()), "{case}");
        for says in [
            "vda2",
            &format!("{bits} bits"),
            cipher,
            "after the disk is wiped",
            "without --hw-opal",
        ] {
            assert_has!(text, says, "{case}");
        }
        assert_lacks!(text, "--keep-luks-header", "{case}");
        assert_eq!(luks_formats(&every_command(&b)), 0, "{case}");
    }
}

/// As software ones: the plan of a `crypt` segment, byte for byte.
#[test]
fn an_opal_container_luksformat_takes_is_planned_as_ever() {
    // autorewritten
    for (kind, cipher, bits) in [
        ("hw-opal", None, Some(256)),
        ("hw-opal-crypt", XTS, Some(512)),
        ("hw-opal-crypt", XTS, None),
        ("hw-opal-crypt", Some("blowfish-cbc-plain64"), Some(384)),
    ] {
        let case = format!("{kind} {cipher:?} {bits:?}");
        let b = opal_plan(kind, cipher, bits, OPAL);
        assert_empty!(b.problems, "{case}");
        assert_eq!(luks_formats(&every_command(&b)), 1, "{case}");
        let software = opal_plan("crypt", cipher, bits, OPAL);
        assert_eq!(every_command(&b), every_command(&software), "{case}");
        assert_empty!(software.problems, "{case}");
        assert_eq!(b.notes, software.notes, "{case}");
    }
    // An odd key size of another container isn't judged here.
    let b = opal_plan("crypt", XTS, Some(768), OPAL);
    assert_eq!(luks_formats(&every_command(&b)), 1);
}

/// It takes any key size (tried: 1024 bits).
#[test]
fn an_opal_container_of_cipher_null_is_planned() {
    for bits in [512, 768] {
        let b = opal_plan("hw-opal-crypt", Some("cipher_null-ecb"), Some(bits), OPAL);
        assert_empty!(b.problems, "{bits}");
        let format = luks_format_of(&b);
        assert_one_is!(format, "--cipher=cipher_null-ecb");
        assert_one_is!(format, &*format!("--key-size={bits}"));
    }
}

// Integrity.

/// cryptsetup 2.8's `inline-hw-tags`.
const INLINE: &str = r#""inline-hw-tags""#;

/// Where luksFormat without --integrity refuses the container, the plan does.
#[test]
fn an_inline_integrity_container_luksformat_refuses_is_refused_at_plan_time() {
    // autorewritten
    for (cipher, bits, why) in [
        ("aes-xts-plain64", 768, "768 bits"),
        ("aes-cbc-essiv:sha256", 512, "512 bits"),
        (
            "aes-gcm-random",
            256,
            "aes-gcm-random, works only with integrity",
        ),
        (
            "aes-xts-random",
            768,
            "aes-xts-random, works only with integrity",
        ),
    ] {
        let case = format!("{cipher} {bits}");
        let b = opal_plan("crypt", Some(cipher), Some(bits), INLINE);
        let text = only_problem(&b, "luks_inline_integrity", &case);
        for says in [
            "vda2",
            why,
            "after the disk is wiped",
            "without --integrity",
        ] {
            assert_has!(text, says, "{case}");
        }
        assert_eq!(luks_formats(&every_command(&b)), 0, "{case}");

        // Without that requirement it is planned as ever.
        let b = opal_plan("crypt", Some(cipher), Some(bits), "");
        assert_empty!(b.problems, "{case}");
        assert_eq!(luks_formats(&every_command(&b)), 1, "{case}");
    }
}

/// One that luksFormat takes is made without its integrity: said, once, and
/// nothing else differs.
#[test]
fn an_inline_integrity_container_is_made_without_it() {
    // autorewritten
    let b = opal_plan("crypt", XTS, Some(512), INLINE);
    let plain = opal_plan("crypt", XTS, Some(512), "");
    assert_empty!(b.problems);
    assert_eq!(every_command(&b), every_command(&plain));
    let notes = b.coded_notes().0;
    let dropped = notes
        .iter()
        .filter(|n| n.code.as_str() == "luks_integrity_dropped");
    let dropped: Vec<&Note> = dropped.collect();
    assert_eq!(dropped.len(), 1, "{:?}", b.notes);
    assert_eq!(dropped[0].str_field("dev"), Some("vda2"));
    for says in [
        "vda2",
        "inline-hw-tags",
        "comes back without it",
        "--integrity",
    ] {
        assert_has!(dropped[0].text, says);
    }
    let others = b.notes.iter().filter(|n| **n != dropped[0].text);
    assert_eq!(
        others.collect::<Vec<_>>(),
        plain.notes.iter().collect::<Vec<_>>()
    );
}

/// A LUKS2 container with dm-integrity under it (`luksFormat --integrity`):
/// its mapping sits on `NAME_dif`, the integrity device, not on the partition.
/// load makes no such device, so the layout is refused, whichever way the
/// dump tells that device's kind: never made without its integrity.
#[test]
fn a_dm_integrity_container_is_refused() {
    // autorewritten
    let header = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": "hmac(sha256)"}], "keyslots": [{"id": "0", "type": "luks2", "key_bits": 768, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}], "tokens": [], "config_flags": []"#;
    for target in [
        r#""target": "crypt", "crypt_type": "SUBDEV""#,
        r#""target": "integrity""#,
    ] {
        let mut v = json(&data_luks(header, None, &["luks"]));
        set(&mut v, "storage.dm_devices.0.slaves", vec!["dm-1"]);
        let integrity = json(&format!(
            r#"{{"name": "dm-1", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": ["dm-0"], "content": null, "dm": {{"dm_name": "data_dif", "mapper_path": "/dev/mapper/data_dif", {target}}}}}"#
        ));
        let mappings = at_mut(&mut v, "storage.dm_devices").as_array_mut();
        mappings.unwrap().insert(0, integrity);
        let b = built_from(&v, KEYED);
        let mut problems = b.problems.iter();
        let refused = problems.any(|p| {
            p.contains("dm-0 sits on dm-1 (data_dif), a dm-integrity device")
                && p.contains("anew without integrity")
        });
        assert!(refused, "{target}: {:?}", b.problems);
        let notes = b.coded_notes().0;
        let mut codes = notes.iter().map(|n| n.code.as_str());
        assert!(
            !codes.any(|code| code == "luks_integrity_dropped"),
            "{target}"
        );
    }
}

// A LUKS header's UUID is raw text, which cryptsetup checks only when it
// writes one.

/// Where load makes the container, one it would refuse after the wipe is
/// refused in the plan.
#[test]
fn a_luks_uuid_cryptsetup_refuses_is_refused_at_plan_time() {
    // autorewritten
    let of_uuid = |uuid: &str| {
        let dump = data_luks("", None, &["luks"]);
        built_from(&renamed_all(&dump, &[(DATA_UUID, uuid)]), KEYED)
    };
    for bad in ["not-a-uuid", ""] {
        let b = of_uuid(bad);
        let text = only_problem(&b, "layout_inconsistent", bad);
        for says in [
            "vda2: ",
            &format!("the UUID {bad:?}"),
            "after the disk is wiped",
            "--keep-luks-header vda2",
        ] {
            assert_has!(text, says, "{bad:?}");
        }
        assert_lacks!(every_command(&b), "--uuid=", "{bad:?}");
    }
    assert_empty!(of_uuid(&DATA_UUID.to_uppercase()).problems);
}

/// One opened by hand, then.
#[test]
fn a_closed_container_that_crypttab_doesnt_name_is_said() {
    // autorewritten
    let line = data_crypttab("vda2", None, &["luks", "noauto"]);
    let by_hand = swapped(&closed_data_luks(""), &line, r#""crypttab": null"#);
    let b = built_from(&by_hand, &[]);
    assert_empty!(b.problems);
    let said = notes_of(&b, "vda2: it holds a LUKS container");
    assert_eq!(said.len(), 1, "{:?}", b.notes);
    assert_has!(
        said,
        "container that was closed when the dump was made, so the dump couldn't see inside it"
    );
    assert_has!(said, "the container and its content don't come back; ");
}

/// A container load doesn't make (closed when the dump was made) or whose kept
/// header is written back.
#[test]
fn a_luks_uuid_that_cryptsetup_wont_write_may_be_odd() {
    // autorewritten
    let odd = [(DATA_UUID, "not-a-uuid")];
    let closed = renamed_all(&closed_data_luks(""), &odd);
    let b = built_from(&closed, &[]);
    assert_empty!(b.problems);
    assert_has!(b.notes, "was closed");

    let dir = HeaderDir::new("kept-odd-uuid");
    let file = luksheader::sample::backup("not-a-uuid", &kept_metadata(), true);
    let kept = dir.keep(LUKS2_READ, &file).compact();
    let renamed = renamed_all(&dir.header_file(), &odd);
    std::fs::rename(dir.header_file(), renamed).unwrap();
    let b = dir.plan(&json(&renamed_all(&kept, &odd)), &[KEYED]);
    assert_empty!(b.problems);
    assert_has!(every_command(&b), "luksHeaderRestore");
}
