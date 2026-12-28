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

/// The flags that take a value: each has its variable in `asked`.
const VALUE_FLAGS: [&str; 7] = [
    "--repo",
    "--repo-file",
    "--password-file",
    "--ssh-key",
    "--snapshot",
    "--install-id",
    "--archiver",
];

/// `bko-holt snapshot-layout ARGS`: the exit status.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    if jsonout::asks_for_help(args, &VALUE_FLAGS) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, &VALUE_FLAGS).is_some();
    let refuse = |exit: u8, (code, why): (E, String)| -> u8 {
        let line = format!("bko-holt snapshot-layout: {why}");
        if json {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        // The usage helps with the arguments only.
        if code == E::BadArgs {
            eprintln!("{line}\n\n{USAGE}");
        } else {
            eprintln!("{line}");
        }
        exit
    };
    let (ask, out) = match asked(args, json) {
        Ok(asked) => asked,
        Err(refusal) => return refuse(2, refusal),
    };
    // No core dumps: the archiver holds the repository's key.
    crate::sys::no_core_dumps();
    let doc = match copy(&ask, Path::new(&out)) {
        Ok(doc) => doc,
        Err(refusal) => return refuse(1, refusal),
    };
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

/// What ARGS ask for, and OUT; or the refusal's code and line: `bad_args`,
/// `schema_unknown` or `out_unsafe`.
fn asked(args: &[String], json: bool) -> Result<(Ask, String), (E, String)> {
    // autorewritten
    if let Some(why) = jsonout::schema_error(args, &VALUE_FLAGS) {
        return Err((E::SchemaUnknown, why));
    }
    let bad = |why: &str| Err((E::BadArgs, why.to_string()));
    let mut repo = None;
    let mut repo_file = None;
    let mut password_file = None;
    let mut ssh_key = None;
    let mut snapshot = None;
    let mut install_id = None;
    let mut archiver = None;
    let mut files = Vec::new();
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let slot = match a.as_str() {
            "--repo" => &mut repo,
            "--repo-file" => &mut repo_file,
            "--password-file" => &mut password_file,
            "--ssh-key" => &mut ssh_key,
            "--snapshot" => &mut snapshot,
            "--install-id" => &mut install_id,
            "--archiver" => &mut archiver,
            // `main` has found it already: JSON.
            json if jsonout::is_json_flag(json) => continue,
            flag if flag.starts_with('-') => return bad(&format!("unknown argument {a:?}")),
            _ => {
                files.push(a);
                continue;
            }
        };
        let Some(value) = rest.next() else {
            return bad(&format!("{a} needs a value"));
        };
        if slot.replace(value.clone()).is_some() {
            return bad(&format!("{a} is given twice"));
        }
    }
    let [out] = files[..] else {
        return bad("give the one file to write the layout to");
    };
    if install_id
        .as_deref()
        .is_some_and(|id| !crate::stick::is_uuid(id))
    {
        // Not echoed: it may be anything typed in its place.
        return bad(
            "--install-id isn't an install ID (a UUID, the name of its directory under backotter/machines/)",
        );
    }
    let repo = crate::repofile::chosen(repo, repo_file.as_deref(), json, "the snapshot is in")
        .map_err(|why| (E::BadArgs, why))?;
    let archiver = archiver.unwrap_or_else(|| DEFAULT_ARCHIVER.to_string());
    if let Some(why) = crate::sftp::args_refused(&archiver, Some(&repo), ssh_key.as_deref(), json) {
        return bad(&why);
    }
    if json {
        // Nothing asks under --json, and the password file is checked as
        // load checks it (holt-json.md, "Secrets" 4).
        let Some(file) = &password_file else {
            return bad(
                "--repo: give the repository's password with --password-file FILE (under --json nothing asks for it)",
            );
        };
        let host = crate::sys::Sys::host();
        if let Some((_, why)) = crate::load::plan::key_file_unsafe(&host, file, false) {
            return bad(&format!(
                "--password-file {file}: {why}; under --json it must be a private file of bko-holt's own user"
            ));
        }
    }
    if !Path::new(out).is_absolute() {
        return Err((E::OutUnsafe, "OUT isn't an absolute path".to_string()));
    }
    if let Some(why) = crate::recoverycmd::out_unsafe(out) {
        return Err((E::OutUnsafe, format!("{out}: {why}")));
    }
    let fetch = Fetch {
        repo,
        repo_file,
        password_file,
        ssh_key,
        snapshot: snapshot.unwrap_or_else(|| "latest".to_string()),
        archiver,
        stdin_null: json,
        archiver_threads: Fetch::env_cap(),
    };
    Ok((Ask { fetch, install_id }, out.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;
    use crate::load::layout::Layout;
    use crate::testutil::{TempDir, executable, golden_json};
    use std::fs::{Permissions, read_to_string, set_permissions, write};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    const ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    const OTHER: &str = "1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5";
    /// How the refusals name the file in `Rig::ask`'s snapshot.
    const FILE: &str = "snapshot 1a2b3c4d's /.bko-holt/system.json";

    /// A private directory with an archiver in it, which writes the
    /// directory's `system.json` for any dump, or without one says what is
    /// in `said` and fails.  It keeps its arguments in `argv` (after
    /// `profile:empty` when its first are an empty profile's) and its
    /// variables for an sftp repository in `env`.
    struct Rig(TempDir);

    impl Rig {
        fn new() -> Self {
            // autorewritten
            let dir = TempDir::new("snaplayout");
            set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
            let rig = Self(dir);
            let script = "#!/bin/sh
cd 'DIR' || exit 9
printf '%s %s\\n' \"$OPENDAL_ENDPOINT\" \"$OPENDAL_KEY\" > env
[ \"$1\" = -P ] && [ -f \"$2\" ] && [ ! -s \"$2\" ] && echo profile:empty >> argv
printf '%s\\n' \"$@\" >> argv
[ -f system.json ] && exec cat system.json
cat said >&2
exit 1
";
            let dir = rig.0.path().display().to_string();
            write(rig.p("rustic-bko"), script.replace("DIR", &dir)).unwrap();
            executable(rig.p("rustic-bko"));
            rig
        }

        /// The archiver has SYSTEM to write.
        fn holding(system: impl AsRef<[u8]>) -> Self {
            let rig = Self::new();
            write(rig.p("system.json"), system).unwrap();
            rig
        }

        /// The archiver fails with WORDS on standard error.
        fn saying(words: &str) -> Self {
            let rig = Self::new();
            write(rig.p("said"), words).unwrap();
            rig
        }

        fn p(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn path(&self, name: &str) -> String {
            self.p(name).display().to_string()
        }

        fn read(&self, name: &str) -> String {
            read_to_string(self.p(name)).unwrap()
        }

        fn ask(&self) -> Ask {
            // autorewritten
            Ask {
                fetch: Fetch {
                    repo: "sftp://nas/bko".into(),
                    repo_file: None,
                    password_file: Some("/k/pw".into()),
                    ssh_key: Some("/k/ssh-key".into()),
                    snapshot: "1a2b3c4d".into(),
                    archiver: self.path("rustic-bko"),
                    stdin_null: true,
                    archiver_threads: None,
                },
                install_id: Some(ID.to_string()),
            }
        }

        /// `copy`'s refusal of ASK, which leaves no OUT.
        fn refusal(&self, ask: &Ask) -> (E, String) {
            let refusal = copy(ask, &self.p("layout.json")).unwrap_err();
            assert!(!self.p("layout.json").exists(), "{refusal:?}");
            refusal
        }
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    fn dump() -> Value {
        json(include_str!("../tests/corpus/debian13-stack/src.json"))
    }

    /// `dump` with its storage's KEY as the JSON text V.
    fn dump_with(key: &str, v: &str) -> Value {
        let mut d = dump();
        d.at_mut(&["storage"]).unwrap().put(key, json(v));
        d
    }

    fn machine(id: &str) -> Value {
        Obj::new()
            .set("install_id", id)
            .set("hostname", "lovelace")
            .build()
    }

    /// ID's system.json, with LAYOUT.
    fn system(layout: Value) -> Value {
        Obj::new()
            .set("format", "backotter-system")
            .set("schema", 1u64)
            .set("sequence", 7u64)
            .set("written", "2026-11-20T21:14:03Z")
            .set("machine", machine(ID))
            .set("layout", layout)
            .build()
    }

    /// rustic-bko's and restic-bko's own lines for a dump of a path the
    /// snapshot doesn't hold, as recorded 2026-11-26 on cinqcent.
    #[test]
    fn the_archivers_words_for_a_missing_file() {
        // autorewritten
        let sub = "/mnt/src/.bko-holt/system.json";
        let restic =
            "Fatal: cannot dump file: path \"/.bko-holt/system.json\" not found in snapshot";
        for (said, path) in [
            ("Node `.bko-holt` not found in tree.", SYSTEM_PATH),
            ("Node `system.json` not found in tree.", SYSTEM_PATH),
            (" Node `system.json` not found in tree.\n", SYSTEM_PATH),
            ("Node `.bko-holt` not found in tree.", sub),
            (restic, SYSTEM_PATH),
            (
                "Fatal: cannot dump file: path \"/.bko-holt\" not found in snapshot",
                SYSTEM_PATH,
            ),
            ("path \"/mnt/src/.bko-holt\" not found in snapshot", sub),
            // The last path named is the one not found.
            (
                "path \"/r\": path \"/.bko-holt\" not found in snapshot",
                SYSTEM_PATH,
            ),
            ("path \"/\" not found in snapshot", "/x"),
        ] {
            assert!(says_missing(said, path), "{said:?} for {path}");
        }
        for (said, path) in [
            // A SUBPATH that isn't there, or another file.
            ("Node `mnt` not found in tree.", sub),
            ("Node `src` not found in tree.", sub),
            (restic, sub),
            ("Node `etc` not found in tree.", SYSTEM_PATH),
            (
                "Fatal: cannot dump file: path \"/etc\" not found in snapshot",
                SYSTEM_PATH,
            ),
            (
                "path \"/.bko-holt\": path \"/etc\" not found in snapshot",
                SYSTEM_PATH,
            ),
            // restic-bko 0.20.0+backotter.1's line for a SUBPATH not there
            // (seen 2026-11-26).
            ("Fatal: cannot dump file: path sub: not found", SYSTEM_PATH),
            // A wrong password, no such snapshot, no repository.
            (
                "The password that has been entered, seems to be incorrect. No suitable key found for the given password. Please check your password and try again.",
                SYSTEM_PATH,
            ),
            ("No suitable id found for `deadbeef`.", SYSTEM_PATH),
            (
                "No repository config file found for `local:/x`. Please check the repository.",
                SYSTEM_PATH,
            ),
            ("Fatal: wrong password or no key found", SYSTEM_PATH),
            ("", SYSTEM_PATH),
            // More after the archiver's words, or not all of them.
            (
                "Node `system.json` not found in tree. (the server hung up)",
                SYSTEM_PATH,
            ),
            ("Node `system.json` not found", SYSTEM_PATH),
            ("system.json", SYSTEM_PATH),
            // A path of one part has no directory that could be missing.
            ("path \"\" not found in snapshot", "x"),
        ] {
            assert!(!says_missing(said, path), "{said:?} for {path}");
        }
    }

    #[test]
    fn the_path_dumped_is_the_archivers() {
        // autorewritten
        let rig = Rig::new();
        let dumped = |snapshot: &str, archiver: &str| {
            let f = Fetch {
                snapshot: snapshot.into(),
                archiver: archiver.into(),
                ..rig.ask().fetch
            };
            dumped_path(&f.argv_path(SYSTEM_PATH)).to_string()
        };
        assert_eq!(dumped("1a2b3c4d", "rustic-bko"), SYSTEM_PATH);
        // So a SUBPATH with a space or a colon is still told apart.
        assert_eq!(
            dumped("1a2b3c4d:/mnt/my src:2", "rustic-bko"),
            "/mnt/my src:2/.bko-holt/system.json"
        );
        assert_eq!(dumped("1a2b3c4d:/mnt/my src:2", "restic-bko"), SYSTEM_PATH);
        assert_eq!(dumped("latest", "/usr/bin/restic-bko"), SYSTEM_PATH);

        for (argv, want) in [
            // A password file and a snapshot named dump.
            (&["a", "--password-file", "dump", "dump", "s:/p"][..], "/p"),
            (&["a", "dump", "dump", "/p"], "/p"),
            (&["a", "dump", "/p"], "/p"),
            (&["a", "dump", "s", "/p:q"], "/p:q"),
            // No dump this knows.
            (&["a", "dump"], SYSTEM_PATH),
            (&["a", "dump", "s", "/p", "/q"], SYSTEM_PATH),
            (&["a", "s:/p"], SYSTEM_PATH),
            (&["s:/p"], SYSTEM_PATH),
            (&[], SYSTEM_PATH),
        ] {
            let argv: Vec<String> = argv.iter().map(ToString::to_string).collect();
            assert_eq!(dumped_path(&argv), want, "{argv:?}");
        }
    }

    #[test]
    fn the_snapshots_own_layout_is_written() {
        // autorewritten
        let body = system(dump()).pretty();
        let rig = Rig::holding(&body);
        let out = rig.p("layout.json");
        let doc = copy(&rig.ask(), &out).unwrap();
        let text = rig.read("layout.json");
        assert_eq!(text, dump().pretty());
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(doc.get_str("out"), out.to_str());
        assert_eq!(doc.get_u64("bytes"), Some(text.len() as u64));
        for (field, of) in [("sha256", &text), ("system_sha256", &body)] {
            let sum = crate::bytes::sha256_hex(of.as_bytes());
            assert_eq!(doc.get_str(field), Some(sum.as_str()), "{field}");
        }
        // Every field and their order.
        let mut golden = doc;
        golden.put("out", "OUT");
        golden_json("snapshot-layout-json", "ok", &golden);

        // rustic-bko read its empty profile (load/archprofile.rs), never
        // the machine's: a file of its own here, gone after the run.
        let argv = rig.read("argv");
        let argv: Vec<&str> = argv.lines().collect();
        assert_eq!(argv[..2], ["profile:empty", "-P"], "{argv:?}");
        assert!(argv[2].ends_with(crate::load::archprofile::NAME));
        assert!(!Path::new(argv[2]).exists(), "{argv:?}");
        // The sftp repository as rustic-bko reads one (crate::sftp): its
        // address and the key in the variables.
        assert_eq!(
            argv[3..],
            [
                "--repository",
                "opendal:sftp",
                "--password-file",
                "/k/pw",
                "--no-progress",
                "dump",
                "1a2b3c4d:/.bko-holt/system.json"
            ]
        );
        assert_eq!(rig.read("env"), "ssh://nas:22 /k/ssh-key\n");
    }

    /// load's reading of a dump changes it (a read-only subvolume's
    /// property becomes its `readonly`): OUT is the dump all the same.
    #[test]
    fn the_layout_is_written_as_the_snapshot_has_it() {
        let ro = dump_with(
            "btrfs",
            r#"[{"subvolumes": [{"path": "s", "properties": {"ro": "true"}}]}]"#,
        );
        assert!(Layout::from_json(ro.clone()).unwrap().v != ro);
        let rig = Rig::holding(system(ro.clone()).compact());
        copy(&rig.ask(), &rig.p("layout.json")).unwrap();
        assert_eq!(rig.read("layout.json"), ro.pretty());
    }

    #[test]
    fn the_document_tells_what_the_system_json_holds() {
        // autorewritten
        let sum = "5".repeat(64);
        let headers = format!(
            r#"[{{"device": "vda5", "file": "a.img", "sha256": "{sum}"}},
                {{"device": "vda6", "file": "b.img", "sha256": "{sum}"}}]"#
        );
        let mut sys = system(dump_with("luks_headers", &headers));
        sys.put("machine", machine(&ID.to_uppercase()));
        let rig = Rig::new();
        let doc_of = |sys: &Value| {
            write(rig.p("system.json"), sys.pretty()).unwrap();
            let _ = std::fs::remove_file(rig.p("layout.json"));
            copy(&rig.ask(), &rig.p("layout.json")).unwrap()
        };
        let doc = doc_of(&sys);
        assert_eq!(doc.get_u64("luks_headers"), Some(2));
        assert_eq!(doc.get_str("install_id"), Some(ID));

        // A time too long to be one, or no string, isn't passed on; nor is
        // a sequence that isn't a number.  Neither refuses the layout.
        let longest = "é".repeat(crate::stick::FIELD_MAX / 2);
        let too_long = format!("{longest}x");
        for (key, given, told) in [
            ("written", longest.as_str().into(), longest.as_str().into()),
            ("written", too_long.into(), Value::Null),
            ("written", 5u64.into(), Value::Null),
            ("written", Value::Null, Value::Null),
            ("sequence", "7".into(), Value::Null),
            ("sequence", Value::Null, Value::Null),
        ] {
            sys.put(key, given);
            assert_eq!(doc_of(&sys).get(key), Some(&told), "{key}");
        }
    }

    /// restic-bko is given the snapshot and the path apart.
    #[test]
    fn restic_bko_reads_it_too() {
        // autorewritten
        let rig = Rig::holding(system(dump()).pretty());
        std::fs::rename(rig.p("rustic-bko"), rig.p("restic-bko")).unwrap();
        let mut ask = rig.ask();
        ask.fetch.archiver = rig.path("restic-bko");
        let doc = copy(&ask, &rig.p("layout.json")).unwrap();
        assert_eq!(doc.get_str("from"), Some("1a2b3c4d /.bko-holt/system.json"));
        let argv = rig.read("argv");
        assert!(
            argv.ends_with("\ndump\n1a2b3c4d\n/.bko-holt/system.json\n"),
            "{argv}"
        );
    }

    #[test]
    fn a_subpath_snapshot_reads_under_it() {
        // autorewritten
        let mut ask = Rig::new().ask();
        ask.fetch.snapshot = "1a2b3c4d:/mnt/src".into();
        let from = "1a2b3c4d:/mnt/src/.bko-holt/system.json";

        let rig = Rig::holding(system(dump()).pretty());
        ask.fetch.archiver = rig.path("rustic-bko");
        let doc = copy(&ask, &rig.p("layout.json")).unwrap();
        assert_eq!(doc.get_str("from"), Some(from));
        assert_eq!(doc.get_str("snapshot"), Some("1a2b3c4d:/mnt/src"));

        // The path looked for in the archiver's words is the one it was
        // given; a SUBPATH that isn't there is no old backup.
        for (words, code) in [
            (
                "path \"/mnt/src/.bko-holt\" not found in snapshot",
                E::NoSystemJson,
            ),
            ("Node `mnt` not found in tree.", E::SystemFetchFailed),
        ] {
            let rig = Rig::saying(words);
            ask.fetch.archiver = rig.path("rustic-bko");
            assert_eq!(rig.refusal(&ask).0, code, "{words}");
        }
    }

    #[test]
    fn a_snapshot_without_one_is_told_apart() {
        // autorewritten
        let rig = Rig::saying(
            "error: internal operations.\n\nMessage:\nNode `.bko-holt` not found in tree.\n\nWe believe this is a bug\n",
        );
        let mut ask = rig.ask();
        let (code, why) = rig.refusal(&ask);
        assert_eq!(code, E::NoSystemJson, "{why}");
        let line = format!("bko-holt snapshot-layout: {why}");
        let doc = json(&jsonout::error_doc(1, code, &line));
        golden_json("snapshot-layout-json", "no-system-json", &doc);

        // Any other failure of the archiver: never taken for it.
        let refused = |why: &str| {
            let from = "1a2b3c4d:/.bko-holt/system.json";
            let line = format!("{FILE} couldn't be read ({from}): {why}");
            (E::SystemFetchFailed, line)
        };
        let archiver = rig.path("rustic-bko");
        let wrong = "The password that has been entered, seems to be incorrect.";
        write(rig.p("said"), format!("Message:\n{wrong}\n")).unwrap();
        assert_eq!(
            rig.refusal(&ask),
            refused(&format!("{archiver} exited 1: {wrong}"))
        );
        // Without a word, though its words were read.
        write(rig.p("said"), "").unwrap();
        assert_eq!(rig.refusal(&ask), refused(&format!("{archiver} exited 1")));
        ask.fetch.archiver = rig.path("nope");
        assert_eq!(rig.refusal(&ask).0, E::SystemFetchFailed);
    }

    /// The archiver may ask for the password: its words are the terminal's.
    #[test]
    fn unread_words_say_so() {
        // autorewritten
        let rig = Rig::saying("Node `.bko-holt` not found in tree.\n");
        let mut ask = rig.ask();
        ask.fetch.password_file = None;
        ask.fetch.stdin_null = false;
        let (code, why) = rig.refusal(&ask);
        assert_eq!(code, E::SystemFetchFailed, "{why}");
        assert!(
            why.contains(" exited 1; its own words are above: if they say"),
            "{why}"
        );
        // Not under --json: nothing asks there.
        ask.fetch.stdin_null = true;
        assert_eq!(rig.refusal(&ask).0, E::NoSystemJson);
    }

    /// The checks of the stick's system.json, in their order: a document
    /// with everything wrong, one thing put right after another, is refused
    /// for the first that is still wrong.
    #[test]
    fn what_it_holds_is_checked_as_the_sticks() {
        // autorewritten
        let refused = |why: &str| (E::SystemRefused, format!("{FILE} {why}"));
        let not_ours = refused("isn't a backotter-system document");
        for (body, refusal) in [
            (&b"not json"[..], refused("isn't JSON")),
            (b"\"\xff\"", refused("isn't JSON")),
            (b"", refused("isn't JSON")),
            (b"[]", not_ours.clone()),
        ] {
            let rig = Rig::holding(body);
            assert_eq!(rig.refusal(&rig.ask()), refusal);
        }

        let bad_heads = dump_with("luks_headers", r#"[{"device": "vda5", "file": "../x"}]"#);
        let mut bad_dump = bad_heads.clone();
        bad_dump.put("format", "not-bko-holt");
        let not_taken = Layout::from_json(bad_dump.clone()).err().unwrap();
        let not_fetchable = crate::luksfetch::entries(&bad_heads).unwrap_err();
        let no_schema = refused("gives no schema");
        let no_id = refused("names no install ID (machine.install_id)");
        let no_dump = (
            E::NoLayout,
            format!(
                "{FILE}'s \"layout\" isn't a bko-holt dump document: it carries no disk layout"
            ),
        );
        let steps: Vec<(&str, Value, (E, String))> = vec![
            ("format", Value::Null, not_ours.clone()),
            ("format", "something-else".into(), not_ours),
            ("format", "backotter-system".into(), no_schema.clone()),
            ("schema", "1".into(), no_schema),
            (
                "schema",
                2u64.into(),
                refused(
                    "is of schema 2; this bko-holt reads schema 1: a newer image's bko-holt reads it",
                ),
            ),
            ("schema", 1u64.into(), no_id.clone()),
            ("machine", Obj::new().build(), no_id),
            (
                "machine",
                machine("../../etc"),
                refused("names an install ID that isn't a UUID"),
            ),
            (
                "machine",
                machine(&OTHER.to_uppercase()),
                refused(&format!(
                    "is machine {OTHER}'s, not {ID}'s: a backup of another machine in the same repository"
                )),
            ),
            (
                "machine",
                machine(ID),
                (
                    E::NoLayout,
                    format!(
                        "{FILE} carries no disk layout: it has no \"layout\", where the backup tool puts the bko-holt dump"
                    ),
                ),
            ),
            ("layout", Value::Null, no_dump.clone()),
            ("layout", "x".into(), no_dump),
            (
                "layout",
                bad_dump,
                (
                    E::LayoutRefused,
                    format!("{FILE}'s layout isn't a layout bko-holt load takes: {not_taken}"),
                ),
            ),
            (
                "layout",
                bad_heads,
                (
                    E::LayoutRefused,
                    format!(
                        "{FILE}'s layout kept LUKS2 headers bko-holt can't fetch from the backup: {not_fetchable}"
                    ),
                ),
            ),
        ];
        let rig = Rig::new();
        // The machine asked for in capitals is the same one.
        let mut ask = rig.ask();
        ask.install_id = Some(ID.to_uppercase());
        let mut sys = Obj::new().build();
        for (key, v, refusal) in steps {
            sys.put(key, v);
            write(rig.p("system.json"), sys.pretty()).unwrap();
            assert_eq!(rig.refusal(&ask), refusal);
        }
        sys.put("layout", dump());
        write(rig.p("system.json"), sys.pretty()).unwrap();
        assert!(copy(&ask, &rig.p("layout.json")).is_ok());
        // None asked for: any machine's, which the document names.
        ask.install_id = None;
        sys.put("machine", machine(OTHER));
        write(rig.p("system.json"), sys.pretty()).unwrap();
        let doc = copy(&ask, &rig.p("2.json")).unwrap();
        assert_eq!(doc.get_str("install_id"), Some(OTHER));
    }

    #[test]
    fn an_out_that_cant_be_made_is_said() {
        // autorewritten
        let rig = Rig::holding(system(dump()).pretty());
        let refusal = |out: &Path| {
            let (code, why) = copy(&rig.ask(), out).unwrap_err();
            assert_eq!(code, E::CopyFailed, "{why}");
            assert!(why.starts_with(&format!("{}: ", out.display())), "{why}");
            why
        };
        // There since the caller's check: another's, left as it is.
        write(rig.p("there"), "another's").unwrap();
        let why = refusal(&rig.p("there"));
        assert!(
            why.ends_with(" (something is there now, left as it is)"),
            "{why}"
        );
        assert_eq!(rig.read("there"), "another's");
        let why = refusal(&rig.p("no-dir/layout.json"));
        assert!(why.ends_with(" (nothing left there)"), "{why}");
    }

    /// `main`'s exit status for ARGS.
    fn exit(args: &[&str]) -> u8 {
        main(&args.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn the_arguments_reach_the_archiver() {
        // autorewritten
        let rig = Rig::holding(system(dump()).pretty());
        let archiver = rig.path("rustic-bko");
        let argv_of = |args: &[&str], status: u8| {
            let _ = std::fs::remove_file(rig.p("argv"));
            let _ = std::fs::remove_file(rig.p("layout.json"));
            assert_eq!(exit(args), status, "{args:?}");
            assert_eq!(rig.p("layout.json").exists(), status == 0, "{args:?}");
            let argv = rig.read("argv");
            // Behind `profile:empty`, -P and the profile.
            argv.lines().skip(3).collect::<Vec<_>>().join(" ")
        };
        let out = rig.path("layout.json");
        let mut args = vec!["--repo", "sftp://nas/bko", "--ssh-key", "/k/ssh-key", &out];
        args.extend(["--password-file", "/k/pw", "--archiver", &archiver]);
        args.extend(["--snapshot", "1a2b3c4d", "--install-id", ID]);
        assert_eq!(
            argv_of(&args, 0),
            "--repository opendal:sftp --password-file /k/pw --no-progress dump 1a2b3c4d:/.bko-holt/system.json"
        );
        assert_eq!(rig.read("env"), "ssh://nas:22 /k/ssh-key\n");
        // A refusal after the archiver ran.
        *args.last_mut().unwrap() = OTHER;
        argv_of(&args, 1);

        // The newest snapshot unless one is named; a flag's value is taken
        // whatever it looks like.
        let args = ["--archiver", &archiver, "--repo", "/srv/r", &out];
        assert_eq!(
            argv_of(&args, 0),
            "--repository /srv/r --no-progress dump latest:/.bko-holt/system.json"
        );
        let args = [&args[..], &["--snapshot", "--json"]].concat();
        assert!(argv_of(&args, 0).ends_with(" dump --json:/.bko-holt/system.json"));

        // --repo-file's address is in no argument.
        let file = rig.path("address");
        write(&file, "rest:http://bko:pw@nas.local:8000/m\n").unwrap();
        set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        let args = ["--archiver", &archiver, "--repo-file", &file, &out];
        assert_eq!(
            argv_of(&args, 0),
            "--no-progress dump latest:/.bko-holt/system.json"
        );
    }

    #[test]
    fn bad_arguments_are_refused_before_the_archiver_runs() {
        // autorewritten
        let rig = Rig::holding(system(dump()).pretty());
        let out = rig.path("layout.json");
        let there = rig.path("system.json");
        let archiver = rig.path("rustic-bko");
        let good = ["--archiver", &archiver, "--repo", "/srv/r", &out];
        for more in [
            &["second.json"][..],
            &[""],
            &["--frob"],
            &["-"],
            &["--"],
            &["--snapshot=x"],
            &["--snapshot"],
            &["--repo"],
            &["--repo", "/srv/r"],
            &["--snapshot", "a", "--snapshot", "a"],
            &["--repo-file", "/k/repo"],
            &["--install-id", "../../etc/passwd"],
            // The key is for an sftp repository only.
            &["--ssh-key", "/k/ssh-key"],
        ] {
            assert_eq!(exit(&[&good[..], more].concat()), 2, "{more:?}");
        }
        for args in [
            &[][..],
            // No OUT, one that isn't absolute, one there already, no --repo.
            &["--archiver", &archiver, "--repo", "/srv/r"],
            &["--archiver", &archiver, "--repo", "/srv/r", "layout.json"],
            &["--archiver", &archiver, "--repo", "/srv/r", &there],
            &["--archiver", &archiver, &out],
            &["--archiver", &archiver, "--repo", "http://u:pw@nas/r", &out],
        ] {
            assert_eq!(exit(args), 2, "{args:?}");
        }
        // OUT in a directory others may enter.
        set_permissions(rig.0.path(), Permissions::from_mode(0o755)).unwrap();
        assert_eq!(exit(&good), 2);
        set_permissions(rig.0.path(), Permissions::from_mode(0o700)).unwrap();
        assert!(!rig.p("argv").exists() && !rig.p("layout.json").exists());

        // The help comes before every error, but not as a flag's value.
        for help in ["-h", "--help"] {
            assert_eq!(exit(&["--frob", help, "--json=2"]), 0);
            assert_eq!(exit(&["--snapshot", help]), 2);
        }
        assert_eq!(exit(&good), 0);
    }

    #[test]
    fn a_whole_dump_and_its_envelope_may_be_read() {
        assert_eq!(
            SNAPSHOT_SYSTEM_MAX,
            crate::LAYOUT_MAX + crate::stick::SYSTEM_MAX
        );
    }
}
