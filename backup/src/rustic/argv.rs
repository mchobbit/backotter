//! rustic-bko's argument lists (docs/design/bko-backup.md, decision 3 and
//! Run step 9), built and checked here, apart from running them, so the
//! unit tests read every one: never a password, never the repository
//! (`-r`: it goes in `RUSTIC_REPOSITORY`), never `--one-file-system`, the
//! empty `-P` profile and `--no-progress` on every call, excludes written
//! with the tree T before them.
//!
//! A value that comes from the system (a host name, a tag, a path) is
//! given as `--OPTION=VALUE`, one argument, so one that starts with `-`
//! can't be taken for an option.

use super::parse::is_id;
use std::path::{Path, PathBuf};

/// The repository's cache (`--cache-dir`, Targets: `/var/cache/backotter/
/// rustic`), or none (`--no-cache`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cache {
    Dir(PathBuf),
    None,
}

/// The options every call but `--help` and `--version` starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Globals {
    /// The empty profile (`-P /ABS/archiver-profile.toml`: that file and
    /// nothing else, load/archprofile.rs).
    pub profile: PathBuf,
    pub password_file: PathBuf,
    pub cache: Cache,
}

fn path_arg(p: &Path, what: &str) -> Result<String, String> {
    // autoreviewed: original kept
    let s = p
        .to_str()
        .ok_or_else(|| format!("{what} {}: not UTF-8", p.display()))?;
    if !s.starts_with('/') {
        return Err(format!("{what} {s:?}: not an absolute path"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("{what} {s:?}: a control character in it"));
    }
    Ok(s.to_string())
}

impl Globals {
    /// # Errors
    ///
    /// A path that isn't absolute and UTF-8 or holds a control character,
    /// or a profile whose name doesn't end in `.toml` (rustic-bko would
    /// look for `NAME.toml`).
    pub fn args(&self) -> Result<Vec<String>, String> {
        // autorewritten
        let profile = path_arg(&self.profile, "the profile")?;
        if self.profile.extension().is_none_or(|e| e != "toml") {
            return Err(format!(
                "the profile {profile:?}: its name must end in .toml"
            ));
        }
        let password_file = path_arg(&self.password_file, "the password file")?;

        let mut args = vec![
            "-P".into(),
            profile,
            "--password-file".into(),
            password_file,
            "--no-progress".into(),
        ];
        match &self.cache {
            Cache::Dir(dir) => args.extend(["--cache-dir".into(), path_arg(dir, "the cache")?]),
            Cache::None => args.push("--no-cache".into()),
        }
        Ok(args)
    }
}

/// What a backup leaves out, by the folder's path in the system (the
/// backup reads it at T + PATH).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Glob {
    /// The folder's contents; the folder kept with its metadata
    /// (`!T/PATH/*`, bko-stick-backup's exclude).
    Contents(String),
    /// What is inside the folder's folders; they are kept (`!T/PATH/*/*`,
    /// bko-stick-backup's `/home`: each user's home stays, empty).
    ContentsOfEach(String),
    /// The path itself (`!T/PATH`: `/.bko-holt` by the B6 rule,
    /// `/.bko-backup-snap`).
    Whole(String),
}

/// S with the characters a rustic glob gives a meaning to escaped by a
/// backslash (bko-stick-backup's `sed 's/[][*?{}\\!]/\\&/g'`).
pub fn glob_escape(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '[' | ']' | '*' | '?' | '{' | '}' | '\\' | '!') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// A system path as the globs and tags take it: absolute, plain (no `.`,
/// `..`, empty component or trailing slash), no control character.
fn plain_abs(p: &str, what: &str) -> Result<(), String> {
    // autoreviewed: original kept
    let Some(rest) = p.strip_prefix('/') else {
        return Err(format!("{what} {p:?}: not an absolute path"));
    };
    if p.chars().any(char::is_control) {
        return Err(format!("{what} {p:?}: a control character in it"));
    }
    if rest.is_empty() {
        return Ok(());
    }
    if rest
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return Err(format!("{what} {p:?}: not a plain path"));
    }
    Ok(())
}

impl Glob {
    /// The `--glob` value, T before the path.
    ///
    /// # Errors
    ///
    /// The path isn't plain and absolute, is `/` (that would leave out
    /// everything), or ends in white space that can't be escaped.
    pub fn arg(&self, tree: &str) -> Result<String, String> {
        // autorewritten
        let (path, tail) = match self {
            Glob::Contents(path) => (path, "/*"),
            Glob::ContentsOfEach(path) => (path, "/*/*"),
            Glob::Whole(path) => (path, ""),
        };
        plain_abs(path, "an exclude")?;
        if path == "/" {
            return Err("an exclude of / would leave out everything".into());
        }

        // PATH brings its own slash.
        let tree = if tree == "/" { "" } else { tree };
        let mut arg = format!("--glob=!{}{}{tail}", glob_escape(tree), glob_escape(path));

        // rustic reads a glob as a gitignore line, which loses its trailing
        // white space, but for a space with a backslash before it. So a last
        // space gets one, which keeps those before it too; other white space
        // is refused. (Only `Whole` ends in the path itself.)
        if arg.ends_with(' ') {
            arg.insert(arg.len() - 1, '\\');
        } else if arg.ends_with(char::is_whitespace) {
            return Err(format!(
                "an exclude {path:?}: white space at its end other than a space"
            ));
        }
        Ok(arg)
    }
}

/// A file of the tool's own put into the snapshot (`--add-file
/// PATH=FILE`): system.json, a LUKS2 header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddFile {
    /// Where it goes in the snapshot, e.g. `/.bko-holt/system.json`.
    pub at: String,
    /// Where it is read from (in RAM, outside the tree).
    pub file: PathBuf,
}

impl AddFile {
    /// The `--add-file` value. rustic splits it at the first `=`, so only
    /// FILE may hold one.
    fn arg(&self) -> Result<String, String> {
        let at = &self.at;
        plain_abs(at, "an added file's path")?;
        if at == "/" || at.contains('=') {
            return Err(format!("an added file's path {at:?} can't be given"));
        }
        let file = path_arg(&self.file, "an added file")?;
        Ok(format!("--add-file={at}={file}"))
    }
}

/// A snapshot tag: rustic splits `--tag` at commas, so a tag can't hold
/// one; nor be empty, nor hold a control character.
///
/// # Errors
///
/// Which of those it is.
pub fn tag_ok(t: &str) -> Result<(), String> {
    // autoreviewed: original kept
    if t.is_empty() {
        return Err("an empty tag".into());
    }
    if t.contains(',') {
        return Err(format!(
            "the tag {t:?} holds a comma, which rustic-bko takes for two tags"
        ));
    }
    if t.chars().any(char::is_control) {
        return Err(format!("the tag {t:?}: a control character in it"));
    }
    Ok(())
}

/// Run step 9's backup (bko-stick-backup's snapshot format, decision 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// T: the tree, backed up as `/` (`--as-path /`).
    pub tree: PathBuf,
    /// `--host`: the system's host name.
    pub host: String,
    /// Tags besides `bko-unchecked` (which every backup gets first):
    /// `excluded:P`, `partial` comes later by `tag`.
    pub tags: Vec<String>,
    pub globs: Vec<Glob>,
    pub add_files: Vec<AddFile>,
}

pub const UNCHECKED: &str = "bko-unchecked";

impl Backup {
    /// `backup ...` (after the globals).
    ///
    /// # Errors
    ///
    /// A tree, exclude, tag, host or added file that can't be given.
    pub fn args(&self) -> Result<Vec<String>, String> {
        // autorewritten
        let tree = path_arg(&self.tree, "the tree")?;
        plain_abs(&tree, "the tree")?;
        let host = &self.host;
        if host.is_empty() || host.contains(|c: char| c == ',' || c.is_control()) {
            return Err(format!(
                "the host name {host:?} can't be given to rustic-bko"
            ));
        }

        let fixed = "backup --json --set-atime yes --group-by host,label --as-path /";
        let mut args: Vec<String> = fixed.split(' ').map(String::from).collect();
        args.push(format!("--host={host}"));
        args.push(format!("--tag={UNCHECKED}"));
        for tag in &self.tags {
            tag_ok(tag)?;
            if tag != UNCHECKED {
                args.push(format!("--tag={tag}"));
            }
        }
        for glob in &self.globs {
            args.push(glob.arg(&tree)?);
        }
        for added in &self.add_files {
            args.push(added.arg()?);
        }
        args.push(tree);
        Ok(args)
    }
}

fn ids_ok(ids: &[String]) -> Result<(), String> {
    match ids.iter().find(|i| !is_id(i)) {
        Some(bad) => Err(format!("{bad:?} isn't a whole snapshot ID")),
        None => Ok(()),
    }
}

/// How much of the data a check reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadData {
    /// The index and trees only (`check`).
    None,
    /// Every pack the snapshots use (`check --read-data`; open question 4
    /// until `BB2b`).
    All,
    /// Pack IDs equal to N mod M (`--read-data-subset N/M`).
    Subset { n: u32, m: u32 },
    /// Run step 11's read (open question 4, rustic-bko 0.12.0+backotter.9
    /// or later): in full the packs the snapshot adds over PARENT (`--read-
    /// data-new --read-data-parent=PARENT`, a whole ID: the group's newest
    /// checked snapshot), and of its other packs those `--read-data-subset
    /// N/M` chooses.
    New { parent: String, n: u32, m: u32 },
}

/// `check [--read-data[-subset N/M]] [ID]...`: IDS empty checks every
/// snapshot (`bko-backup check --full`).
///
/// # Errors
///
/// An ID that isn't whole, or a subset that isn't one.
pub fn check(ids: &[String], read: ReadData) -> Result<Vec<String>, String> {
    // autoreviewed: original kept
    ids_ok(ids)?;
    let mut a = vec!["check".to_string()];
    match read {
        ReadData::None => {}
        ReadData::All => a.push("--read-data".into()),
        ReadData::Subset { n, m } => {
            if m == 0 || n == 0 || n > m {
                return Err(format!("--read-data-subset {n}/{m}: N from 1 to M"));
            }
            a.push("--read-data".into());
            a.push(format!("--read-data-subset={n}/{m}"));
        }
        ReadData::New { parent, n, m } => {
            if m == 0 || n == 0 || n > m {
                return Err(format!("--read-data-subset {n}/{m}: N from 1 to M"));
            }
            if !is_id(&parent) {
                return Err(format!("--read-data-parent {parent:?}: not a whole ID"));
            }
            if ids.is_empty() {
                return Err("--read-data-new with no snapshot ID".into());
            }
            a.push("--read-data".into());
            a.push("--read-data-new".into());
            a.push(format!("--read-data-parent={parent}"));
            a.push(format!("--read-data-subset={n}/{m}"));
        }
    }
    a.extend(ids.iter().cloned());
    Ok(a)
}

/// `check --read-data --read-data-packs-from=FILE ID...`: the trees of the
/// snapshots IDS checked, and in full exactly the packs FILE names (whole
/// IDs, one a line), no other (Run step 14: the packs a prune wrote).
/// Which packs are read doesn't depend on IDS.  IDS may not be empty: no
/// ID would check every snapshot's trees, a `bko-damaged` one's missing
/// blobs included, so the read would fail for as long as it is kept.
/// rustic-bko 0.12.0+backotter.10 or later; a named pack the index or the
/// repository lacks is a finding, never skipped.  The pack IDs go in a
/// file, not on argv, so thousands fit.
///
/// # Errors
///
/// No snapshot ID, one that isn't whole, or FILE isn't absolute.
pub fn check_packs(ids: &[String], file: &Path) -> Result<Vec<String>, String> {
    // autoreviewed: original kept
    if ids.is_empty() {
        return Err(
            "check of named packs: no snapshot ID (none would check every snapshot)".into(),
        );
    }
    ids_ok(ids)?;
    let mut a = vec![
        "check".into(),
        "--read-data".into(),
        format!(
            "--read-data-packs-from={}",
            path_arg(file, "the list of packs to read")?
        ),
    ];
    a.extend(ids.iter().cloned());
    Ok(a)
}

/// A tag change; rustic-bko can't add and remove in one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagChange {
    Add(Vec<String>),
    Remove(Vec<String>),
}

/// `tag --add|--remove=TAG... ID`.
///
/// # Errors
///
/// No tag, a tag that can't be given, an ID that isn't whole.
pub fn tag(id: &str, change: &TagChange) -> Result<Vec<String>, String> {
    // autorewritten
    ids_ok(&[id.into()])?;
    let (option, tags) = match change {
        TagChange::Add(tags) => ("--add", tags),
        TagChange::Remove(tags) => ("--remove", tags),
    };
    if tags.is_empty() {
        return Err("a tag change with no tag".into());
    }
    let mut args = vec!["tag".to_string()];
    for tag in tags {
        tag_ok(tag)?;
        args.push(format!("{option}={tag}"));
    }
    args.push(id.into());
    Ok(args)
}

/// `forget ID...`: by ID only (open question 5: the tool computes the
/// keep policy itself). Never with no ID: rustic-bko would then go by
/// its filters over every snapshot.
///
/// # Errors
///
/// No ID, or one that isn't whole.
pub fn forget(ids: &[String]) -> Result<Vec<String>, String> {
    if ids.is_empty() {
        return Err("forget with no snapshot ID".into());
    }
    ids_ok(ids)?;
    let mut args = vec!["forget".to_string()];
    args.extend_from_slice(ids);
    Ok(args)
}

/// `bko-backup prune`'s `prune`, the one that needs the least room: no
/// pack is written (`--max-repack=0`: one only partly used stays as it
/// is), only a new index, and never `--early-delete-index`, which would
/// leave the snapshots without one when it is stopped half way.
///
/// INSTANT: what no snapshot uses is deleted now, with what earlier prunes
/// marked and the packs in no index (a failed backup's): only where nobody
/// else works in the repository. Else it is marked as Run step 14's prune
/// marks it, and what was marked 23 hours ago or earlier deleted.
///
/// DRY: nothing is written.
pub fn prune_least(instant: bool, dry: bool) -> Vec<String> {
    let mut args = vec!["prune".into(), "--max-repack=0".into()];
    if instant {
        args.push("--instant-delete".into());
    }
    if dry {
        args.push("--dry-run".into());
    }
    args
}

/// `key add --new-password-file FILE`.
///
/// # Errors
///
/// FILE can't be given (not absolute, say).
pub fn key_add(file: &Path) -> Result<Vec<String>, String> {
    let file = path_arg(file, "the new password's file")?;
    Ok(vec![
        "key".into(),
        "add".into(),
        "--new-password-file".into(),
        file,
    ])
}

/// `dump ID:PATH`.
///
/// # Errors
///
/// The ID isn't whole or the path isn't absolute and plain.
pub fn dump(id: &str, path: &str) -> Result<Vec<String>, String> {
    ids_ok(&[id.into()])?;
    plain_abs(path, "the dumped path")?;
    Ok(vec!["dump".into(), format!("{id}:{path}")])
}

/// The words that may be in no argv (checked by `Rustic` before it runs
/// anything): every one that would hand rustic-bko the repository, a
/// password or a key there; `-x`, `--one-file-system`, which would leave
/// out the file systems mounted in the tree; and `--prune`, a prune on the
/// side of another command.
pub const NEVER: &[&str] = &[
    "-r",
    "--repo",
    "--repository",
    "--password",
    "--password-command",
    "--key",
    "-x",
    "--one-file-system",
    "--new-password",
    "--prune",
];

/// ARGV's first argument that is a word of `NEVER`, as itself or as
/// `WORD=...`; the whole argument, its value too.
pub fn forbidden(argv: &[String]) -> Option<&str> {
    argv.iter().map(String::as_str).find(|arg| {
        let word = arg.split_once('=').map_or(*arg, |(word, _)| word);
        NEVER.iter().any(|never| *never == word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    const A: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";
    const B: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";

    /// Several IDs, not in order and one given twice: every list must give
    /// them back just so.
    const IDS: [&str; 3] = [A, B, A];

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_string()).collect()
    }

    fn not_utf8() -> PathBuf {
        OsStr::from_bytes(b"/a\xff").into()
    }

    fn globals() -> Globals {
        Globals {
            profile: "/run/bko-backup/archiver-profile.toml".into(),
            password_file: "/var/lib/backotter/password".into(),
            cache: Cache::Dir("/var/cache/backotter/rustic".into()),
        }
    }

    fn backup() -> Backup {
        // autorewritten
        Backup {
            tree: "/run/bko-backup/tree".into(),
            host: "otter".into(),
            tags: vec!["excluded:/srv/big".into()],
            globs: vec![
                Glob::Contents("/srv/big".into()),
                Glob::ContentsOfEach("/home".into()),
                Glob::Whole("/.bko-backup-snap".into()),
                Glob::Contents("/srv/odd [1]*?{x}!\\".into()),
            ],
            add_files: vec![
                AddFile {
                    at: "/.bko-holt/system.json".into(),
                    file: "/run/bko-backup/system.json".into(),
                },
                AddFile {
                    at: "/.bko-holt/luks-headers/x.img".into(),
                    file: "/run/bko-backup/d/x.img".into(),
                },
            ],
        }
    }

    #[test]
    fn globals_first() {
        // autorewritten
        let with_cache = [
            "-P",
            "/run/bko-backup/archiver-profile.toml",
            "--password-file",
            "/var/lib/backotter/password",
            "--no-progress",
            "--cache-dir",
            "/var/cache/backotter/rustic",
        ];
        assert_eq!(globals().args().unwrap(), with_cache);

        let mut g = globals();
        g.cache = Cache::None;
        let mut without = with_cache[..5].to_vec();
        without.push("--no-cache");
        assert_eq!(g.args().unwrap(), without);
    }

    #[test]
    fn globals_refusals() {
        // autorewritten
        type Case = (fn(&mut Globals), &'static str);
        let cases: &[Case] = &[
            (
                |g| g.profile = "p.toml".into(),
                r#"the profile "p.toml": not an absolute path"#,
            ),
            (
                |g| g.profile = "/run/profile".into(),
                r#"the profile "/run/profile": its name must end in .toml"#,
            ),
            (
                |g| g.profile = "/run/p.TOML".into(),
                r#"the profile "/run/p.TOML": its name must end in .toml"#,
            ),
            // A dot file with no extension.
            (
                |g| g.profile = "/run/.toml".into(),
                r#"the profile "/run/.toml": its name must end in .toml"#,
            ),
            (
                |g| g.password_file = "pw".into(),
                r#"the password file "pw": not an absolute path"#,
            ),
            (
                |g| g.password_file = "/p\nw".into(),
                r#"the password file "/p\nw": a control character in it"#,
            ),
            (
                |g| g.password_file = not_utf8(),
                "the password file /a\u{fffd}: not UTF-8",
            ),
            (
                |g| g.cache = Cache::Dir("c".into()),
                r#"the cache "c": not an absolute path"#,
            ),
        ];
        for (change, want) in cases {
            let mut g = globals();
            change(&mut g);
            assert_eq!(g.args().unwrap_err(), *want);
        }

        // With several faults, the first in the list's order is named.
        let mut g = Globals {
            profile: "/p".into(),
            password_file: "pw".into(),
            cache: Cache::Dir("c".into()),
        };
        assert!(g.args().unwrap_err().starts_with("the profile"));
        g.profile = "/p.toml".into();
        assert!(g.args().unwrap_err().starts_with("the password file"));
    }

    #[test]
    fn backup_as_bko_stick_backup() {
        // autorewritten
        assert_eq!(
            backup().args().unwrap(),
            [
                "backup",
                "--json",
                "--set-atime",
                "yes",
                "--group-by",
                "host,label",
                "--as-path",
                "/",
                "--host=otter",
                "--tag=bko-unchecked",
                "--tag=excluded:/srv/big",
                "--glob=!/run/bko-backup/tree/srv/big/*",
                "--glob=!/run/bko-backup/tree/home/*/*",
                "--glob=!/run/bko-backup/tree/.bko-backup-snap",
                "--glob=!/run/bko-backup/tree/srv/odd \\[1\\]\\*\\?\\{x\\}\\!\\\\/*",
                "--add-file=/.bko-holt/system.json=/run/bko-backup/system.json",
                "--add-file=/.bko-holt/luks-headers/x.img=/run/bko-backup/d/x.img",
                "/run/bko-backup/tree"
            ]
        );
    }

    #[test]
    fn backup_odd_values() {
        // autorewritten
        let b = Backup {
            tree: "/".into(),
            // One argument, though it starts with -.
            host: "-x".into(),
            // bko-unchecked goes once, first; other tags as often as given.
            tags: owned(&["b", UNCHECKED, "a", "b", UNCHECKED]),
            globs: vec![Glob::Contents("/var/cache/backotter/rustic".into())],
            // rustic splits at the first =, so FILE may hold one.
            add_files: vec![AddFile {
                at: "/at".into(),
                file: "/f=1,2/../x".into(),
            }],
        };
        assert_eq!(
            b.args().unwrap()[8..],
            [
                "--host=-x",
                "--tag=bko-unchecked",
                "--tag=b",
                "--tag=a",
                "--tag=b",
                "--glob=!/var/cache/backotter/rustic/*",
                "--add-file=/at=/f=1,2/../x",
                "/"
            ]
        );
    }

    #[test]
    fn globs() {
        // autorewritten
        let contents = |p: &str| Glob::Contents(p.into());
        let of_each = |p: &str| Glob::ContentsOfEach(p.into());
        let whole = |p: &str| Glob::Whole(p.into());

        for (glob, tree, want) in [
            // The tree is escaped as the path is.
            (whole("/a"), "/t[1]", r"--glob=!/t\[1\]/a"),
            (whole("/a"), "/", "--glob=!/a"),
            // Of the spaces at the end, the last is escaped, so the line
            // keeps them all.
            (whole("/srv/a  "), "/t", r"--glob=!/t/srv/a \ "),
            (whole(r"/a\ "), "/", r"--glob=!/a\\\ "),
            // Before a tail, no white space is at the line's end.
            (contents("/srv/a "), "/", "--glob=!/srv/a /*"),
            (contents("/a\u{3000}"), "/", "--glob=!/a\u{3000}/*"),
            (of_each("/a\u{a0}"), "/", "--glob=!/a\u{a0}/*/*"),
        ] {
            assert_eq!(glob.arg(tree).unwrap(), want);
        }

        for glob in [contents("/"), of_each("/"), whole("/")] {
            assert_eq!(
                glob.arg("/t").unwrap_err(),
                "an exclude of / would leave out everything"
            );
        }
        for space in ['\u{a0}', '\u{2028}', '\u{3000}'] {
            let path = format!("/srv/a{space}");
            assert_eq!(
                whole(&path).arg("/t").unwrap_err(),
                format!("an exclude {path:?}: white space at its end other than a space")
            );
        }
    }

    #[test]
    fn backup_refusals() {
        // autorewritten
        type Case = (fn(&mut Backup), &'static str);
        let cases: &[Case] = &[
            (
                |b| b.tree = "tree".into(),
                r#"the tree "tree": not an absolute path"#,
            ),
            (
                |b| b.tree = "/run/x/../tree".into(),
                r#"the tree "/run/x/../tree": not a plain path"#,
            ),
            (
                |b| b.host = String::new(),
                r#"the host name "" can't be given to rustic-bko"#,
            ),
            (
                |b| b.host = "a,b".into(),
                r#"the host name "a,b" can't be given to rustic-bko"#,
            ),
            (
                |b| b.host = "a\u{85}".into(),
                r#"the host name "a\u{85}" can't be given to rustic-bko"#,
            ),
            (|b| b.tags = vec![String::new()], "an empty tag"),
            // The comma is named before the control character.
            (
                |b| b.tags = vec!["a,\n".into()],
                r#"the tag "a,\n" holds a comma, which rustic-bko takes for two tags"#,
            ),
            (
                |b| b.tags = vec!["a\nb".into()],
                r#"the tag "a\nb": a control character in it"#,
            ),
            (
                |b| b.globs = vec![Glob::Contents("/".into())],
                "an exclude of / would leave out everything",
            ),
            (
                |b| b.globs = vec![Glob::Contents("srv".into())],
                r#"an exclude "srv": not an absolute path"#,
            ),
            (
                |b| b.globs = vec![Glob::Whole("/srv/".into())],
                r#"an exclude "/srv/": not a plain path"#,
            ),
            (
                |b| b.add_files[0].at = "rel".into(),
                r#"an added file's path "rel": not an absolute path"#,
            ),
            (
                |b| b.add_files[0].at = "/a/../b".into(),
                r#"an added file's path "/a/../b": not a plain path"#,
            ),
            (
                |b| b.add_files[0].at = "/".into(),
                r#"an added file's path "/" can't be given"#,
            ),
            (
                |b| b.add_files[0].at = "/.bko-holt/a=b".into(),
                r#"an added file's path "/.bko-holt/a=b" can't be given"#,
            ),
            (
                |b| b.add_files[0].file = "rel".into(),
                r#"an added file "rel": not an absolute path"#,
            ),
        ];
        for (change, want) in cases {
            let mut b = backup();
            change(&mut b);
            assert_eq!(b.args().unwrap_err(), *want);
        }
    }

    /// With several faults, the first in this order is named: each step
    /// mends that one.
    #[test]
    fn backup_names_the_first_fault() {
        // autorewritten
        let mut b = Backup {
            tree: "tree".into(),
            host: String::new(),
            tags: vec![String::new()],
            globs: vec![Glob::Whole("srv".into())],
            add_files: vec![AddFile {
                at: "/a=b".into(),
                file: "rel".into(),
            }],
        };
        let mut refused = |mend: fn(&mut Backup), want: &str| {
            let e = b.args().unwrap_err();
            assert!(e.starts_with(want), "{e} (wanted {want})");
            mend(&mut b);
        };
        refused(|b| b.tree = "/t".into(), "the tree");
        refused(|b| b.host = "otter".into(), "the host name");
        refused(|b| b.tags.clear(), "an empty tag");
        refused(|b| b.globs.clear(), "an exclude");
        refused(|b| b.add_files[0].at = "/a".into(), "an added file's path");
        refused(|b| b.add_files.clear(), "an added file \"rel\"");
        assert!(b.args().is_ok());
    }

    /// `dump` takes a plain path, `key_add` any absolute one.
    #[test]
    fn paths() {
        // autorewritten
        for plain in ["/", "/.bko-holt/system.json", "/...", "/a:b =,"] {
            assert_eq!(dump(A, plain).unwrap(), ["dump", &format!("{A}:{plain}")]);
            assert_eq!(key_add(Path::new(plain)).unwrap()[3], plain);
        }
        for odd in ["//", "/a/", "/a//b", "/.", "/a/./b", "/..", "/a/../b"] {
            assert_eq!(
                dump(A, odd).unwrap_err(),
                format!("the dumped path {odd:?}: not a plain path")
            );
            assert_eq!(key_add(Path::new(odd)).unwrap()[3], odd);
        }
        // Each also has the faults that are named after its own.
        for (bad, fault) in [
            ("", "not an absolute path"),
            ("a\n/..", "not an absolute path"),
            ("/a\n/..", "a control character in it"),
            ("/a\u{7f}", "a control character in it"),
            ("/a\u{85}", "a control character in it"),
        ] {
            assert_eq!(
                dump(A, bad).unwrap_err(),
                format!("the dumped path {bad:?}: {fault}")
            );
            assert_eq!(
                key_add(Path::new(bad)).unwrap_err(),
                format!("the new password's file {bad:?}: {fault}")
            );
        }
        assert_eq!(
            key_add(&not_utf8()).unwrap_err(),
            "the new password's file /a\u{fffd}: not UTF-8"
        );
    }

    #[test]
    fn checks() {
        // autorewritten
        let ids = owned(&IDS);
        let new = |n, m| ReadData::New {
            parent: A.into(),
            n,
            m,
        };
        let parent = format!("--read-data-parent={A}");

        assert_eq!(check(&[], ReadData::None).unwrap(), ["check"]);
        assert_eq!(
            check(&ids, ReadData::All).unwrap(),
            ["check", "--read-data", A, B, A]
        );
        assert_eq!(
            check(&ids, ReadData::Subset { n: 3, m: 7 }).unwrap(),
            ["check", "--read-data", "--read-data-subset=3/7", A, B, A]
        );
        assert_eq!(
            check(&ids, new(3, 7)).unwrap(),
            [
                "check",
                "--read-data",
                "--read-data-new",
                &parent,
                "--read-data-subset=3/7",
                A,
                B,
                A
            ]
        );
        assert_eq!(
            check_packs(&ids, Path::new("/var/lib/backotter/read-packs")).unwrap(),
            [
                "check",
                "--read-data",
                "--read-data-packs-from=/var/lib/backotter/read-packs",
                A,
                B,
                A
            ]
        );

        // N from 1 to M, both ends included.
        for (n, m) in [(1, 1), (1, 7), (7, 7)] {
            let subset = format!("--read-data-subset={n}/{m}");
            assert!(
                check(&ids, ReadData::Subset { n, m })
                    .unwrap()
                    .contains(&subset)
            );
            assert!(check(&ids, new(n, m)).unwrap().contains(&subset));
        }
        for (n, m) in [(0, 0), (0, 7), (1, 0), (8, 7)] {
            let want = format!("--read-data-subset {n}/{m}: N from 1 to M");
            assert_eq!(check(&ids, ReadData::Subset { n, m }).unwrap_err(), want);
            assert_eq!(check(&ids, new(n, m)).unwrap_err(), want);
        }
    }

    #[test]
    fn check_refusals() {
        // autorewritten
        let new = |parent: &str, n| ReadData::New {
            parent: parent.into(),
            n,
            m: 7,
        };
        // The faults of one call are named in this order.
        for (ids, read, want) in [
            (
                owned(&["latest"]),
                new("latest", 0),
                r#""latest" isn't a whole snapshot ID"#,
            ),
            (
                vec![],
                new("latest", 0),
                "--read-data-subset 0/7: N from 1 to M",
            ),
            (
                vec![],
                new("latest", 3),
                r#"--read-data-parent "latest": not a whole ID"#,
            ),
            (vec![], new(A, 3), "--read-data-new with no snapshot ID"),
        ] {
            assert_eq!(check(&ids, read).unwrap_err(), want);
        }

        let (list, relative) = (Path::new("/r"), Path::new("r"));
        assert_eq!(
            check_packs(&[], relative).unwrap_err(),
            "check of named packs: no snapshot ID (none would check every snapshot)"
        );
        assert_eq!(
            check_packs(&owned(&["latest"]), relative).unwrap_err(),
            r#""latest" isn't a whole snapshot ID"#
        );
        assert_eq!(
            check_packs(&owned(&[A]), relative).unwrap_err(),
            r#"the list of packs to read "r": not an absolute path"#
        );

        // Of several IDs that aren't whole, the first is named.
        let ids = owned(&[A, "0123", "latest"]);
        let want = r#""0123" isn't a whole snapshot ID"#;
        assert_eq!(check(&ids, ReadData::None).unwrap_err(), want);
        assert_eq!(check_packs(&ids, list).unwrap_err(), want);
        assert_eq!(forget(&ids).unwrap_err(), want);
    }

    #[test]
    fn tag_changes() {
        // autorewritten
        let add = |tags: &[&str]| tag(A, &TagChange::Add(owned(tags)));
        assert_eq!(
            add(&["partial:3", "x", "x"]).unwrap(),
            ["tag", "--add=partial:3", "--add=x", "--add=x", A]
        );
        assert_eq!(
            tag(A, &TagChange::Remove(vec![UNCHECKED.into()])).unwrap(),
            ["tag", "--remove=bko-unchecked", A]
        );

        assert_eq!(add(&[]).unwrap_err(), "a tag change with no tag");
        assert_eq!(add(&["x", ""]).unwrap_err(), "an empty tag");
        assert!(add(&["a,b"]).unwrap_err().contains("comma"));
        assert_eq!(
            tag(&A[..8], &TagChange::Add(vec![])).unwrap_err(),
            r#""58e6d50e" isn't a whole snapshot ID"#
        );
    }

    #[test]
    fn other_commands() {
        // autorewritten
        assert_eq!(forget(&owned(&IDS)).unwrap(), ["forget", A, B, A]);
        assert_eq!(forget(&[]).unwrap_err(), "forget with no snapshot ID");

        let least = ["prune", "--max-repack=0"];
        assert_eq!(prune_least(false, false), least);
        assert_eq!(
            prune_least(true, false),
            [&least[..], &["--instant-delete"]].concat()
        );
        assert_eq!(
            prune_least(false, true),
            [&least[..], &["--dry-run"]].concat()
        );
        assert_eq!(
            prune_least(true, true),
            [&least[..], &["--instant-delete", "--dry-run"]].concat()
        );

        assert_eq!(
            key_add(Path::new("/run/bko-backup/recovery")).unwrap(),
            [
                "key",
                "add",
                "--new-password-file",
                "/run/bko-backup/recovery"
            ]
        );
        // The ID is looked at before the path.
        assert_eq!(
            dump("latest", "x").unwrap_err(),
            r#""latest" isn't a whole snapshot ID"#
        );
    }

    /// No builder ever gives the repository, a password or
    /// --one-file-system.
    #[test]
    fn never_on_argv() {
        // autorewritten
        let ids = owned(&IDS);
        let mut no_cache = globals();
        no_cache.cache = Cache::None;
        let new = ReadData::New {
            parent: A.into(),
            n: 3,
            m: 7,
        };
        for argv in [
            globals().args().unwrap(),
            no_cache.args().unwrap(),
            backup().args().unwrap(),
            check(&ids, ReadData::All).unwrap(),
            check(&ids, new).unwrap(),
            check_packs(&ids, Path::new("/r")).unwrap(),
            tag(A, &TagChange::Add(vec!["x".into()])).unwrap(),
            tag(A, &TagChange::Remove(vec!["x".into()])).unwrap(),
            forget(&ids).unwrap(),
            prune_least(true, true),
            key_add(Path::new("/r")).unwrap(),
            dump(A, "/x").unwrap(),
        ] {
            assert_eq!(forbidden(&argv), None, "{argv:?}");
        }
    }

    #[test]
    fn forbidden_words() {
        // autorewritten
        // Written out, so that none can go from `NEVER` unseen.
        for word in [
            "-r",
            "--repo",
            "--repository",
            "--password",
            "--password-command",
            "--key",
            "-x",
            "--one-file-system",
            "--new-password",
            "--prune",
        ] {
            for bad in [word.to_string(), format!("{word}=a=b")] {
                let argv = ["backup".into(), bad.clone(), "/t".into()];
                assert_eq!(forbidden(&argv), Some(bad.as_str()));
            }
        }
        // The first in ARGV's order, whichever comes first in `NEVER`.
        assert_eq!(forbidden(&owned(&["--prune", "-r"])), Some("--prune"));

        // Only the whole word counts, not a value nor a longer option.
        let fine = [
            "",
            "=-r",
            "-rfoo",
            "prune",
            "--host=--repo",
            "--password-file",
            "--new-password-file",
        ];
        assert_eq!(forbidden(&owned(&fine)), None);
    }
}
