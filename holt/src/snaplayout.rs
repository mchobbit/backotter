//! `bko-holt snapshot-layout OUT --repo REPO ...`: the disk layout a
//! snapshot's own system.json carries, read from the backup and written to
//! OUT for `load` (holt-json.md, "bko-holt-snapshot-layout"; its open
//! question 15, approved 2026-11-26).
//!
//! The backup tool puts the machine's system.json in each snapshot, at
//! `SYSTEM_PATH`, beside the LUKS2 headers' `luksfetch::REPO_DIR`
//! (stick-config.md, "Which copy wins").  The stick's copy is the newest
//! backup's (or older, or none: open question 16), so a restore of any
//! snapshot plans from that snapshot's own layout when it has one, and
//! fetches its headers from the same snapshot.  This reads that one file
//! with the archiver's `dump`, read-only toward the repository and every
//! disk, and checks it as `stick --copy` checks the stick's: a
//! backotter-system document of a schema this bko-holt reads, of the
//! machine asked for (`--install-id`), its `layout` one `load` takes, and
//! its kept headers a list `luks-headers` can fetch.  OUT is that `layout`,
//! printed as dump prints it, in a new 0600 file.  No checksum file: the
//! repository authenticates what it holds.
//!
//! A snapshot without the file (a backup from before the backup tool kept
//! it) is `no_system_json`, told from every other failure by the
//! archiver's own words for a path the snapshot doesn't hold, so a caller
//! may fall back to the stick's copy for it only; any other failure
//! (`system_fetch_failed`: a wrong password, a repository not there) is
//! never taken for it.

use crate::json::Value;
use crate::load::jsonout::{self, ErrorCode as E};
use crate::luksfetch::{DumpFailed, Fetch};
use std::path::Path;

/// Where each snapshot holds the machine's system.json (the backup tool
/// puts it there, stick-config.md's "Which copy wins").
pub const SYSTEM_PATH: &str = "/.bko-holt/system.json";

/// The biggest system.json read from a snapshot: a whole dump (up to
/// `LAYOUT_MAX`) and the envelope.  The backup's copy has no stick to fit,
/// so it may be bigger than the stick's `SYSTEM_MAX`.
pub const SNAPSHOT_SYSTEM_MAX: u64 = crate::LAYOUT_MAX + crate::stick::SYSTEM_MAX;

/// The archiver load runs unless --archiver says.
const DEFAULT_ARCHIVER: &str = "rustic-bko";

pub const USAGE: &str = "Usage: bko-holt snapshot-layout OUT --repo REPO|--repo-file FILE
                             [--password-file FILE] [--ssh-key FILE] [--snapshot ID] [--install-id ID]
                             [--archiver PROGRAM] [--json]

Writes the disk layout a snapshot's own system.json carries (the bko-holt
dump in its `layout`) to OUT, for `bko-holt load OUT`.  The backup tool keeps
the machine's system.json in each snapshot, at /.bko-holt/system.json; it is
read with the archiver's dump of that one file and checked as `stick --copy`
checks the stick's: a backotter-system document of a schema this bko-holt
reads, of machine ID when --install-id names one, its layout one load takes.
OUT must be a new file in a directory of bko-holt's own user that no one else
may enter; it is written with mode 0600.

  --repo REPO          the repository (as load's --repo)
  --repo-file FILE     instead: the file that holds a rest-server's address,
                       login included (as load's --repo-file)
  --password-file FILE its password (under --json, required: nothing asks;
                       without it the archiver asks on the terminal)
  --ssh-key FILE       the private key that logs in to an sftp repository's
                       server (as load's --ssh-key)
  --snapshot ID        the snapshot (default latest)
  --install-id ID      the machine it must be (a UUID); refused if another's
  --archiver PROGRAM   rustic-bko (the default) or restic-bko
  --json               one JSON document on standard output
                       (`bko-holt-snapshot-layout`, docs/design/holt-json.md)
  -h, --help           show this help

It reads the repository only and writes no disk, so the dry-run lock
(BKO_HOLT_NO_COMMIT) allows it.

Exit status: 0 when OUT is written, 1 when the snapshot holds no system.json
(code no_system_json: a backup from before the backup tool kept one), it
can't be read, or it isn't one this takes (nothing left in OUT), 2 for bad
arguments or an OUT that isn't a new file in a private directory.  Without
--password-file the archiver's words go to the terminal unread, so a
snapshot without the file is told only by them: the line says so.
";

/// Whether SAID, the archiver's last line for a dump of PATH that failed,
/// says the snapshot doesn't hold the file.
///
/// rustic-bko then says "Node `X` not found in tree.", X one of PATH's last
/// two parts, `.bko-holt` or `system.json` (a SUBPATH that isn't there names
/// another part).  Both are recorded from rustic-bko 0.12.0+backotter.4 by
/// testvm/rescue/record-snaplayout.py (scenario snapshot-layout, 05-before
/// and 08-headers-only).
///
/// restic-bko says "path \"P\" not found in snapshot" of PATH or its
/// directory, behind "Fatal: cannot dump file: " (`path %q not found in
/// snapshot` in `cmd/restic/cmd_dump.go`, 0.20.0+backotter.1): seen 2026-11-26
/// on cinqcent with the dump run by hand, and recorded by the same script
/// when it is given restic-bko (recorded.txt).  holt's own restic-bko argv
/// can't run yet (its `--repository`).
pub fn says_missing(said: &str, path: &str) -> bool {
    // autorewritten
    let said = said.trim();
    let file = Path::new(path);
    let dir = file.parent();
    if let Some(node) = said
        .strip_prefix("Node `")
        .and_then(|rest| rest.strip_suffix("` not found in tree."))
    {
        let ends_in_node = |p: &Path| p.file_name().is_some_and(|name| name == node);
        return ends_in_node(file) || dir.is_some_and(ends_in_node);
    }
    let Some((_, missing)) = said
        .strip_suffix("\" not found in snapshot")
        .and_then(|rest| rest.rsplit_once("path \""))
    else {
        return false;
    };
    // A PATH of one part has the directory "", which names nothing.
    let dir = dir.and_then(Path::to_str).filter(|dir| !dir.is_empty());
    missing == path || dir == Some(missing)
}

/// The path the archiver's dump was given in ARGV (`Fetch::argv_path`'s):
/// rustic-bko's after `SNAPSHOT:` (a snapshot ID holds no colon, so a
/// SUBPATH's colons and spaces stay in it), restic-bko's its own argument.
fn dumped_path(argv: &[String]) -> &str {
    // The last `dump`: an option's value before it may be that word too.
    let dump = argv.iter().rposition(|a| a == "dump");
    match dump.map(|i| &argv[i + 1..]) {
        Some([one]) => one.split_once(':').map_or(one, |(_snapshot, path)| path),
        Some([_snapshot, path]) => path,
        _ => SYSTEM_PATH,
    }
}

/// What was asked: the repository, the snapshot, the machine.
pub struct Ask {
    pub fetch: Fetch,
    pub install_id: Option<String>,
}

/// SNAPSHOT's layout in OUT (checked by the caller to be a new file in a
/// private directory): the document's fields.
///
/// # Errors
///
/// The refusal's code and line: `no_system_json`, `system_fetch_failed`,
/// `system_refused`, `no_layout`, `layout_refused` or `copy_failed`, with
/// nothing left in OUT (or, when a file appeared there after the check,
/// that file left as it is).
pub fn copy(ask: &Ask, out: &Path) -> Result<Value, (E, String)> {
    // autorewritten
    let f = &ask.fetch;
    let argv = f.argv_path(SYSTEM_PATH);
    let body =
        crate::luksfetch::run_dump(&argv, &f.env(), SNAPSHOT_SYSTEM_MAX, f.stdin_null, f.asks())
            .map_err(|failed| not_fetched(f, &argv, failed))?;

    let in_snap = in_snapshot(f);
    let refused = |why: &str| (E::SystemRefused, format!("{in_snap} {why}"));
    let system = std::str::from_utf8(&body)
        .ok()
        .and_then(|t| crate::json::parse(t).ok())
        .ok_or_else(|| refused("isn't JSON"))?;
    let id = machine_of(&system, ask.install_id.as_deref()).map_err(|why| refused(&why))?;
    let (text, headers) = layout_of(&system, &in_snap)?;

    crate::recoverycmd::write_new(out, text.as_bytes()).map_err(|e| {
        // O_EXCL: a file there now isn't this one's, and is left as it is.
        let left = if e.kind() == std::io::ErrorKind::AlreadyExists {
            "something is there now, left as it is"
        } else {
            "nothing left there"
        };
        (E::CopyFailed, format!("{}: {e} ({left})", out.display()))
    })?;

    let written = system
        .get_str("written")
        .filter(|when| when.len() <= crate::stick::FIELD_MAX);
    Ok(jsonout::header("bko-holt-snapshot-layout")
        .set("snapshot", f.snapshot.as_str())
        .set("from", dump_args(&argv).join(" "))
        .set("install_id", id)
        .set("sequence", system.get_u64("sequence"))
        .set("written", written)
        .set("out", out.display().to_string())
        .set("bytes", text.len())
        .set("sha256", crate::bytes::sha256_hex(text.as_bytes()))
        .set("system_sha256", crate::bytes::sha256_hex(&body))
        .set("luks_headers", headers)
        .build())
}

/// What ARGV (`Fetch::argv_path`'s) has the archiver dump, the arguments
/// after `dump`: rustic-bko's one, `SNAPSHOT:PATH`, or restic-bko's two,
/// SNAPSHOT and PATH.  The last `dump`: a file named so may stand before it.
fn dump_args(argv: &[String]) -> &[String] {
    match argv.iter().rposition(|a| a == "dump") {
        Some(i) => &argv[i + 1..],
        None => &[],
    }
}

/// The file, as the refusals name it.
fn in_snapshot(f: &Fetch) -> String {
    format!("snapshot {}'s {SYSTEM_PATH}", f.snapshot)
}

/// The refusal for ARGV's dump that FAILED: a snapshot without the file is
/// told from everything else.
fn not_fetched(f: &Fetch, argv: &[String], failed: DumpFailed) -> (E, String) {
    // autorewritten
    let in_snap = in_snapshot(f);
    let from = dump_args(argv).join(" ");
    match failed {
        DumpFailed::TooBig(_) => (
            E::SystemRefused,
            format!(
                "{in_snap} ({from}) is bigger than the {} MiB a system.json may be",
                SNAPSHOT_SYSTEM_MAX >> 20
            ),
        ),
        DumpFailed::Fetch { said, .. } if says_missing(&said, dumped_path(argv)) => (
            E::NoSystemJson,
            format!(
                "snapshot {} holds no {SYSTEM_PATH}: a backup made before the backup tool kept the machine's system.json in each snapshot, so its own layout isn't in it (the archiver said: {said})",
                f.snapshot
            ),
        ),
        DumpFailed::Fetch { why, said } => {
            // The archiver's words went to the terminal, unread (it may
            // ask for the password there): they alone tell a missing file.
            let unread = if said.is_empty() && f.asks() {
                "; its own words are above: if they say the path isn't in the snapshot, it is a backup from before the backup tool kept one (with --password-file the archiver's words are read, and that is told apart)"
            } else {
                ""
            };
            (
                E::SystemFetchFailed,
                format!("{in_snap} couldn't be read ({from}): {why}{unread}"),
            )
        }
    }
}

/// The install ID, in small letters, of the machine SYSTEM is of: a
/// backotter-system document of a schema this bko-holt reads, and WANT's
/// when one is asked for.  Else what is wrong with it.
fn machine_of(system: &Value, want: Option<&str>) -> Result<String, String> {
    // autorewritten
    if system.get_str("format") != Some("backotter-system") {
        return Err("isn't a backotter-system document".into());
    }
    let schema = system.get_u64("schema").ok_or("gives no schema")?;
    let known = crate::stick::SYSTEM_SCHEMAS;
    if !known.contains(&schema) {
        let known: Vec<String> = known.iter().map(u64::to_string).collect();
        return Err(format!(
            "is of schema {schema}; this bko-holt reads schema {}: a newer image's bko-holt reads it",
            known.join(", ")
        ));
    }
    let id = system
        .str_at(&["machine", "install_id"])
        .ok_or("names no install ID (machine.install_id)")?;
    if !crate::stick::is_uuid(id) {
        return Err("names an install ID that isn't a UUID".into());
    }
    let id = id.to_ascii_lowercase();
    match want.map(str::to_ascii_lowercase) {
        Some(want) if want != id => Err(format!(
            "is machine {id}'s, not {want}'s: a backup of another machine in the same repository"
        )),
        _ => Ok(id),
    }
}

/// The layout SYSTEM carries, one `load` takes, as OUT holds it, and how
/// many LUKS2 headers it kept.  Else the refusal, SYSTEM named as `IN_SNAP`.
fn layout_of(system: &Value, in_snap: &str) -> Result<(String, usize), (E, String)> {
    // autorewritten
    let key = crate::stick::LAYOUT_KEY;
    let layout = match system.get(key) {
        Some(dump @ Value::Obj(_)) => dump,
        Some(_) => {
            return Err((
                E::NoLayout,
                format!(
                    "{in_snap}'s \"{key}\" isn't a bko-holt dump document: it carries no disk layout"
                ),
            ));
        }
        None => {
            return Err((
                E::NoLayout,
                format!(
                    "{in_snap} carries no disk layout: it has no \"{key}\", where the backup tool puts the bko-holt dump"
                ),
            ));
        }
    };
    let refused = |why: String| (E::LayoutRefused, format!("{in_snap}'s {key} {why}"));
    // Only a check, of a copy: from_json changes what it is given, and OUT
    // is the dump as it was made.
    crate::load::layout::Layout::from_json(layout.clone())
        .map_err(|e| refused(format!("isn't a layout bko-holt load takes: {e}")))?;
    let headers = crate::luksfetch::entries(layout)
        .map_err(|e| {
            refused(format!(
                "kept LUKS2 headers bko-holt can't fetch from the backup: {e}"
            ))
        })?
        .len();
    let text = layout.pretty();
    if text.len() as u64 > crate::LAYOUT_MAX {
        return Err(refused(format!(
            "is bigger than the {} MiB load reads",
            crate::LAYOUT_MAX >> 20
        )));
    }
    Ok((text, headers))
}

/// `bko-holt snapshot-layout ARGS`: the exit status.
pub fn main(args: &[String]) -> u8 {
    const VALUE_FLAGS: &[&str] = &[
        "--repo",
        "--repo-file",
        "--password-file",
        "--ssh-key",
        "--snapshot",
        "--install-id",
        "--archiver",
    ];
    if jsonout::asks_for_help(args, VALUE_FLAGS) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, VALUE_FLAGS).is_some();
    let refuse = |exit: u8, code: E, line: String| -> u8 {
        if json {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        if exit == 2 && code == E::BadArgs {
            eprintln!("{line}\n\n{USAGE}");
        } else {
            eprintln!("{line}");
        }
        exit
    };
    let say = |what: &str| format!("bko-holt snapshot-layout: {what}");
    if let Some(e) = jsonout::schema_error(args, VALUE_FLAGS) {
        return refuse(2, E::SchemaUnknown, say(&e));
    }
    let mut pos: Vec<String> = Vec::new();
    let mut repo = None;
    let mut repo_file = None;
    let mut password_file = None;
    let mut ssh_key = None;
    let mut snapshot = None;
    let mut install_id = None;
    let mut archiver = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            a if jsonout::is_json_flag(a) => continue,
            "--repo" => &mut repo,
            "--repo-file" => &mut repo_file,
            "--password-file" => &mut password_file,
            "--ssh-key" => &mut ssh_key,
            "--snapshot" => &mut snapshot,
            "--install-id" => &mut install_id,
            "--archiver" => &mut archiver,
            a if a.starts_with('-') => {
                return refuse(2, E::BadArgs, say(&format!("unknown argument {a:?}")));
            }
            _ => {
                pos.push(a.clone());
                continue;
            }
        };
        match it.next() {
            Some(v) if slot.is_none() => *slot = Some(v.clone()),
            Some(_) => return refuse(2, E::BadArgs, say(&format!("{a} is given twice"))),
            None => return refuse(2, E::BadArgs, say(&format!("{a} needs a value"))),
        }
    }
    let [out] = pos.as_slice() else {
        return refuse(
            2,
            E::BadArgs,
            say("give the one file to write the layout to"),
        );
    };
    // Not echoed: it may be anything typed in its place.
    if install_id
        .as_deref()
        .is_some_and(|i| !crate::stick::is_uuid(i))
    {
        return refuse(
            2,
            E::BadArgs,
            say(
                "--install-id isn't an install ID (a UUID, the name of its directory under backotter/machines/)",
            ),
        );
    }
    let what = "the snapshot is in";
    let repo = match crate::repofile::chosen(repo, repo_file.as_deref(), json, what) {
        Ok(r) => r,
        Err(e) => return refuse(2, E::BadArgs, say(&e)),
    };
    let archiver = archiver.unwrap_or_else(|| DEFAULT_ARCHIVER.to_string());
    if let Some(why) = crate::sftp::args_refused(&archiver, Some(&repo), ssh_key.as_deref(), json) {
        return refuse(2, E::BadArgs, say(&why));
    }
    if json {
        // Nothing asks under --json, and the password file is checked as
        // load checks it (holt-json.md, "Secrets" 4).
        let Some(p) = &password_file else {
            return refuse(
                2,
                E::BadArgs,
                say(
                    "--repo: give the repository's password with --password-file FILE (under --json nothing asks for it)",
                ),
            );
        };
        if let Some((_, why)) =
            crate::load::plan::key_file_unsafe(&crate::sys::Sys::host(), p, false)
        {
            return refuse(
                2,
                E::BadArgs,
                say(&format!(
                    "--password-file {p}: {why}; under --json it must be a private file of bko-holt's own user"
                )),
            );
        }
    }
    if !Path::new(out).is_absolute() {
        return refuse(2, E::OutUnsafe, say("OUT isn't an absolute path"));
    }
    if let Some(why) = crate::recoverycmd::out_unsafe(out) {
        return refuse(2, E::OutUnsafe, say(&format!("{out}: {why}")));
    }
    // No core dumps: the archiver holds the repository's key.
    crate::sys::no_core_dumps();
    let ask = Ask {
        fetch: Fetch {
            repo,
            repo_file,
            password_file,
            ssh_key,
            snapshot: snapshot.unwrap_or_else(|| "latest".to_string()),
            archiver,
            stdin_null: json,
            archiver_threads: Fetch::env_cap(),
        },
        install_id,
    };
    match copy(&ask, Path::new(out)) {
        Ok(doc) => {
            if json {
                jsonout::write_stdout(&jsonout::line(&doc));
            } else {
                println!(
                    "{out}: the layout {} holds, machine {}, {} bytes",
                    doc.get_str("from").unwrap_or(""),
                    doc.get_str("install_id").unwrap_or(""),
                    doc.get_u64("bytes").unwrap_or(0)
                );
            }
            0
        }
        Err((code, line)) => refuse(1, code, say(&line)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;
    use crate::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt;

    const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";

    /// rustic-bko's and restic-bko's own lines for a dump of a path the
    /// snapshot doesn't hold, as recorded 2026-11-26 on cinqcent.
    #[test]
    fn the_archivers_words_for_a_missing_file() {
        let p = SYSTEM_PATH;
        assert!(says_missing("Node `.bko-holt` not found in tree.", p));
        assert!(says_missing("Node `system.json` not found in tree.", p));
        assert!(says_missing(
            "Fatal: cannot dump file: path \"/.bko-holt\" not found in snapshot",
            p
        ));
        assert!(says_missing(
            "Fatal: cannot dump file: path \"/.bko-holt/system.json\" not found in snapshot",
            p
        ));
        // A SUBPATH that isn't there, a wrong password, no such snapshot,
        // no repository: not "no system.json".
        let sub = "/mnt/src/.bko-holt/system.json";
        assert!(says_missing("Node `.bko-holt` not found in tree.", sub));
        assert!(!says_missing("Node `mnt` not found in tree.", sub));
        assert!(!says_missing("Node `etc` not found in tree.", p));
        for other in [
            "The password that has been entered, seems to be incorrect. No suitable key found for the given password. Please check your password and try again.",
            "No suitable id found for `deadbeef`.",
            "No repository config file found for `local:/x`. Please check the repository.",
            "Fatal: wrong password or no key found",
            "Fatal: cannot dump file: path \"/etc\" not found in snapshot",
            "",
        ] {
            assert!(!says_missing(other, p), "{other}");
        }
    }

    fn system(id: &str, layout: Option<Value>) -> Value {
        let mut o = Obj::new()
            .set("format", "backotter-system")
            .set("schema", 1u64)
            .set("sequence", 7u64)
            .set("written", "2026-11-20T21:14:03Z")
            .set(
                "machine",
                Obj::new()
                    .set("install_id", id)
                    .set("hostname", "lovelace")
                    .build(),
            )
            .build();
        if let Some(l) = layout {
            o.put("layout", l);
        }
        o
    }

    fn dump() -> Value {
        crate::json::parse(include_str!("../tests/corpus/debian13-stack/src.json")).unwrap()
    }

    /// A private directory, and an archiver that writes its `system.json`
    /// for the dump of `SYSTEM_PATH`, or says what rustic-bko says.
    fn rig(body: Option<&[u8]>) -> (TempDir, Ask) {
        let d = TempDir::new("snaplayout");
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let file = d.path().join("system.json");
        if let Some(b) = body {
            std::fs::write(&file, b).unwrap();
        }
        let arch = d.path().join("rustic-bko");
        std::fs::write(
            &arch,
            format!(
                "#!/bin/sh\nprintf '%s %s\\n' \"$OPENDAL_ENDPOINT\" \"$OPENDAL_KEY\" > '{env}'\nif [ \"$1\" = -P ]; then if [ -f \"$2\" ] && [ ! -s \"$2\" ]; then echo profile:empty; else echo profile:bad; fi >> '{log}'; fi\nprintf '%s\\n' \"$@\" >> '{log}'\n[ -f '{f}' ] || {{ printf 'error: internal operations.\\n\\nMessage:\\nNode `.bko-holt` not found in tree.\\n\\nWe believe this is a bug\\n' >&2; exit 1; }}\ncat '{f}'\n",
                log = d.path().join("argv").display(),
                env = d.path().join("env").display(),
                f = file.display()
            ),
        )
        .unwrap();
        crate::testutil::executable(&arch);
        let ask = Ask {
            fetch: Fetch {
                repo: "sftp://nas/bko".into(),
                repo_file: None,
                password_file: Some("/k/pw".into()),
                ssh_key: Some("/k/ssh-key".into()),
                snapshot: "1a2b3c4d".into(),
                archiver: arch.display().to_string(),
                stdin_null: true,
                archiver_threads: None,
            },
            install_id: Some(ID.to_string()),
        };
        (d, ask)
    }

    #[test]
    fn the_snapshots_own_layout_is_written() {
        let body = system(ID, Some(dump())).pretty();
        let (d, ask) = rig(Some(body.as_bytes()));
        let out = d.path().join("layout.json");
        let v = copy(&ask, &out).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(crate::json::parse(&text).unwrap(), dump());
        assert_eq!(text, dump().pretty());
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(v.get_str("from"), Some("1a2b3c4d:/.bko-holt/system.json"));
        assert_eq!(v.get_str("install_id"), Some(ID));
        assert_eq!(v.get_u64("sequence"), Some(7));
        assert_eq!(v.get_u64("bytes"), Some(text.len() as u64));
        assert_eq!(v.get_u64("luks_headers"), Some(0));
        assert_eq!(
            v.get_str("system_sha256"),
            Some(crate::bytes::sha256_hex(body.as_bytes()).as_str())
        );
        let keys: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "format",
                "schema",
                "version",
                "generated",
                "dry_run",
                "snapshot",
                "from",
                "install_id",
                "sequence",
                "written",
                "out",
                "bytes",
                "sha256",
                "system_sha256",
                "luks_headers"
            ]
        );
        let argv = std::fs::read_to_string(d.path().join("argv")).unwrap();
        assert!(
            argv.ends_with("--no-progress\ndump\n1a2b3c4d:/.bko-holt/system.json\n"),
            "{argv}"
        );
        // The sftp repository as rustic-bko reads one (crate::sftp): its
        // address and the key in the variables.
        assert!(argv.contains("\n--repository\nopendal:sftp\n"), "{argv}");
        assert_eq!(
            std::fs::read_to_string(d.path().join("env")).unwrap(),
            "ssh://nas:22 /k/ssh-key\n"
        );
        // rustic-bko read its empty profile (load/archprofile.rs), never
        // the machine's: a file of its own here, gone after the run.
        assert!(argv.starts_with("profile:empty\n-P\n"), "{argv}");
        let profile = argv.lines().nth(2).unwrap();
        assert!(
            profile.ends_with(crate::load::archprofile::NAME) && !Path::new(profile).exists(),
            "{argv}"
        );
        let mut g = v.clone();
        g.put("out", "OUT");
        crate::testutil::golden_json("snapshot-layout-json", "ok", &g);
        // The ID in capitals is the same machine; none asked takes any.
        let mut upper = ask;
        upper.install_id = Some(ID.to_uppercase());
        assert!(copy(&upper, &d.path().join("2.json")).is_ok());
        upper.install_id = None;
        assert!(copy(&upper, &d.path().join("3.json")).is_ok());
        // OUT there now: left as it is.
        let (code, why) = copy(&upper, &out).unwrap_err();
        assert_eq!(code, E::CopyFailed);
        assert!(why.contains("left as it is"), "{why}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
    }

    #[test]
    fn a_snapshot_without_one_is_told_apart() {
        let (d, ask) = rig(None);
        let out = d.path().join("layout.json");
        let (code, why) = copy(&ask, &out).unwrap_err();
        assert_eq!(code, E::NoSystemJson, "{why}");
        assert!(
            why.contains("snapshot 1a2b3c4d holds no /.bko-holt/system.json"),
            "{why}"
        );
        assert!(!out.exists());
        let v = crate::json::parse(&jsonout::error_doc(
            1,
            code,
            &format!("bko-holt snapshot-layout: {why}"),
        ))
        .unwrap();
        crate::testutil::golden_json("snapshot-layout-json", "no-system-json", &v);
        // Any other failure of the archiver: never taken for it.
        let arch = d.path().join("other");
        std::fs::write(&arch, "#!/bin/sh\nprintf 'Message:\\nThe password that has been entered, seems to be incorrect.\\n' >&2\nexit 1\n").unwrap();
        crate::testutil::executable(&arch);
        let mut ask = ask;
        ask.fetch.archiver = arch.display().to_string();
        let (code, why) = copy(&ask, &out).unwrap_err();
        assert_eq!(code, E::SystemFetchFailed, "{why}");
        assert!(
            why.ends_with("exited 1: The password that has been entered, seems to be incorrect."),
            "{why}"
        );
        ask.fetch.archiver = d.path().join("nope").display().to_string();
        assert_eq!(copy(&ask, &out).unwrap_err().0, E::SystemFetchFailed);
        assert!(!out.exists());
    }

    #[test]
    fn what_it_holds_is_checked_as_the_sticks() {
        let other = "1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5";
        let mut schema2 = system(ID, Some(dump()));
        schema2.put("schema", 2u64);
        let mut not_ours = system(ID, Some(dump()));
        not_ours.put("format", "something-else");
        let mut bad_layout = dump();
        bad_layout.put("format", "not-bko-holt");
        let mut heads = dump();
        heads.at_mut(&["storage"]).unwrap().put(
            "luks_headers",
            crate::json::parse(r#"[{"device": "vda5", "file": "../x.img"}]"#).unwrap(),
        );
        let cases: Vec<(String, E, &str)> = vec![
            ("not json".into(), E::SystemRefused, "isn't JSON"),
            (
                not_ours.pretty(),
                E::SystemRefused,
                "isn't a backotter-system document",
            ),
            (
                schema2.pretty(),
                E::SystemRefused,
                "of schema 2; this bko-holt reads schema 1",
            ),
            (
                system(other, Some(dump())).pretty(),
                E::SystemRefused,
                "is machine 1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5's, not 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90's",
            ),
            (
                system("../../etc", Some(dump())).pretty(),
                E::SystemRefused,
                "isn't a UUID",
            ),
            (system(ID, None).pretty(), E::NoLayout, "has no \"layout\""),
            (
                system(ID, Some(Value::from("x"))).pretty(),
                E::NoLayout,
                "isn't a bko-holt dump document",
            ),
            (
                system(ID, Some(bad_layout)).pretty(),
                E::LayoutRefused,
                "isn't a layout bko-holt load takes",
            ),
            (
                system(ID, Some(heads)).pretty(),
                E::LayoutRefused,
                "kept LUKS2 headers bko-holt can't fetch",
            ),
        ];
        for (i, (body, code, words)) in cases.into_iter().enumerate() {
            let (d, ask) = rig(Some(body.as_bytes()));
            let out = d.path().join("layout.json");
            let (c, why) = copy(&ask, &out).unwrap_err();
            assert_eq!(c, code, "{i}: {why}");
            assert!(why.contains(words), "{i}: {why}");
            assert!(!out.exists(), "{i}");
        }
        // A machine's system.json without the machine named: still its own.
        let mut no_id = system(ID, Some(dump()));
        no_id.put("machine", Obj::new().build());
        let (d, ask) = rig(Some(no_id.pretty().as_bytes()));
        let (c, why) = copy(&ask, &d.path().join("l.json")).unwrap_err();
        assert_eq!(
            (c, why.contains("names no install ID")),
            (E::SystemRefused, true),
            "{why}"
        );
    }

    #[test]
    fn the_path_dumped_is_the_archivers() {
        let f = |snapshot: &str, archiver: &str| Fetch {
            repo: "/r".into(),
            repo_file: None,
            password_file: Some("/k/pw".into()),
            ssh_key: None,
            snapshot: snapshot.into(),
            archiver: archiver.into(),
            stdin_null: true,
            archiver_threads: None,
        };
        let p = |snapshot: &str, archiver: &str| {
            dumped_path(&f(snapshot, archiver).argv_path(SYSTEM_PATH)).to_string()
        };
        assert_eq!(p("1a2b3c4d", "rustic-bko"), SYSTEM_PATH);
        assert_eq!(
            p("1a2b3c4d:/mnt/my src:2", "rustic-bko"),
            "/mnt/my src:2/.bko-holt/system.json"
        );
        assert_eq!(p("1a2b3c4d:/mnt/my src:2", "restic-bko"), SYSTEM_PATH);
        assert_eq!(p("latest", "/usr/bin/restic-bko"), SYSTEM_PATH);
        // So a SUBPATH with a space is still told apart.
        assert!(says_missing(
            "Node `.bko-holt` not found in tree.",
            &p("1a2b3c4d:/mnt/my src", "rustic-bko")
        ));
        // restic-bko 0.20.0+backotter.1's line for a SUBPATH not there
        // (seen 2026-11-26): not the file missing.
        assert!(!says_missing(
            "Fatal: cannot dump file: path sub: not found",
            SYSTEM_PATH
        ));
    }

    #[test]
    fn unread_words_say_so() {
        let (d, mut ask) = rig(None);
        ask.fetch.password_file = None;
        ask.fetch.stdin_null = false;
        let (code, why) = copy(&ask, &d.path().join("layout.json")).unwrap_err();
        assert_eq!(code, E::SystemFetchFailed, "{why}");
        assert!(why.contains("its own words are above"), "{why}");
    }

    #[test]
    fn a_subpath_snapshot_reads_under_it() {
        let body = system(ID, Some(dump())).pretty();
        let (d, mut ask) = rig(Some(body.as_bytes()));
        ask.fetch.snapshot = "1a2b3c4d:/mnt/src".into();
        let v = copy(&ask, &d.path().join("layout.json")).unwrap();
        assert_eq!(
            v.get_str("from"),
            Some("1a2b3c4d:/mnt/src/.bko-holt/system.json")
        );
    }
}
