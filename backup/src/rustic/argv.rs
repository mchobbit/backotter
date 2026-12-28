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

    const A: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";

    fn globals() -> Globals {
        Globals {
            profile: "/run/bko-backup/archiver-profile.toml".into(),
            password_file: "/var/lib/backotter/password".into(),
            cache: Cache::Dir("/var/cache/backotter/rustic".into()),
        }
    }

    #[test]
    fn globals_first() {
        assert_eq!(
            globals().args().unwrap(),
            [
                "-P",
                "/run/bko-backup/archiver-profile.toml",
                "--password-file",
                "/var/lib/backotter/password",
                "--no-progress",
                "--cache-dir",
                "/var/cache/backotter/rustic"
            ]
        );
        let mut g = globals();
        g.cache = Cache::None;
        assert_eq!(g.args().unwrap().last().unwrap(), "--no-cache");
        g.profile = "/run/bko-backup/archiver-profile".into();
        assert!(g.args().unwrap_err().contains(".toml"));
        g.profile = "archiver-profile.toml".into();
        assert!(g.args().unwrap_err().contains("absolute"));
        let mut g = globals();
        g.password_file = "pw".into();
        assert!(g.args().is_err());
    }

    fn backup() -> Backup {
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
    fn backup_as_bko_stick_backup() {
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
        // bko-unchecked given again goes once; a tree at / has no T.
        let mut b = backup();
        b.tags = vec![UNCHECKED.into()];
        b.tree = "/".into();
        b.globs = vec![Glob::Contents("/var/cache/backotter/rustic".into())];
        b.add_files.clear();
        let a = b.args().unwrap();
        assert_eq!(a.iter().filter(|x| x.contains(UNCHECKED)).count(), 1);
        assert!(a.contains(&"--glob=!/var/cache/backotter/rustic/*".to_string()));
        // A path that ends in spaces: the last one escaped, so the line
        // keeps them all.
        assert_eq!(
            Glob::Whole("/srv/a  ".into()).arg("/t").unwrap(),
            "--glob=!/t/srv/a \\ "
        );
        assert_eq!(
            Glob::Contents("/srv/a ".into()).arg("/").unwrap(),
            "--glob=!/srv/a /*"
        );
        // A host that starts with - is one argument.
        b.host = "-x".into();
        assert!(b.args().unwrap().contains(&"--host=-x".to_string()));
    }

    #[test]
    fn backup_refusals() {
        type Case = (fn(&mut Backup), &'static str);
        let cases: Vec<Case> = vec![
            (|b| b.tree = "tree".into(), "absolute"),
            (|b| b.tree = "/run/x/../tree".into(), "plain"),
            (|b| b.host = String::new(), "host"),
            (|b| b.host = "a,b".into(), "host"),
            (|b| b.tags = vec!["excluded:/a,b".into()], "comma"),
            (|b| b.tags = vec![String::new()], "empty"),
            (|b| b.tags = vec!["a\nb".into()], "control"),
            (|b| b.globs = vec![Glob::Contents("/".into())], "everything"),
            (|b| b.globs = vec![Glob::Contents("srv".into())], "absolute"),
            (|b| b.globs = vec![Glob::Whole("/srv/".into())], "plain"),
            (|b| b.globs = vec![Glob::Whole("/srv/./x".into())], "plain"),
            (
                |b| b.globs = vec![Glob::Whole("/srv/a\u{3000}".into())],
                "white space",
            ),
            (
                |b| b.add_files[0].at = "/.bko-holt/a=b".into(),
                "can't be given",
            ),
            (|b| b.add_files[0].at = "rel".into(), "absolute"),
            (|b| b.add_files[0].file = "rel".into(), "absolute"),
        ];
        for (change, want) in cases {
            let mut b = backup();
            change(&mut b);
            let e = b.args().unwrap_err();
            assert!(e.contains(want), "{e} (wanted {want})");
        }
    }

    #[test]
    fn other_commands() {
        let id = vec![A.to_string()];
        assert_eq!(
            check(&id, ReadData::All).unwrap(),
            ["check", "--read-data", A]
        );
        assert_eq!(check(&[], ReadData::None).unwrap(), ["check"]);
        assert_eq!(
            check(&id, ReadData::Subset { n: 3, m: 7 }).unwrap(),
            ["check", "--read-data", "--read-data-subset=3/7", A]
        );
        assert!(check(&id, ReadData::Subset { n: 0, m: 7 }).is_err());
        assert!(check(&id, ReadData::Subset { n: 8, m: 7 }).is_err());
        let new = |parent: &str, n| ReadData::New {
            parent: parent.into(),
            n,
            m: 7,
        };
        assert_eq!(
            check(&id, new(A, 3)).unwrap(),
            [
                "check",
                "--read-data",
                "--read-data-new",
                &format!("--read-data-parent={A}"),
                "--read-data-subset=3/7",
                A
            ]
        );
        assert!(check(&id, new("latest", 3)).is_err());
        assert!(check(&id, new(A, 0)).is_err());
        assert!(check(&[], new(A, 3)).is_err());
        assert!(check(&["latest".into()], ReadData::All).is_err());
        assert_eq!(
            check_packs(&id, Path::new("/var/lib/backotter/read-packs")).unwrap(),
            [
                "check",
                "--read-data",
                "--read-data-packs-from=/var/lib/backotter/read-packs",
                A
            ]
        );
        assert!(check_packs(&id, Path::new("read-packs")).is_err());
        assert!(
            check_packs(&[], Path::new("/r"))
                .unwrap_err()
                .contains("no snapshot ID")
        );
        assert!(check_packs(&["latest".into()], Path::new("/r")).is_err());
        assert_eq!(
            tag(A, &TagChange::Remove(vec![UNCHECKED.into()])).unwrap(),
            ["tag", "--remove=bko-unchecked", A]
        );
        assert_eq!(
            tag(A, &TagChange::Add(vec!["partial:3".into(), "x".into()])).unwrap(),
            ["tag", "--add=partial:3", "--add=x", A]
        );
        assert!(tag(A, &TagChange::Add(vec![])).is_err());
        assert!(tag(&A[..8], &TagChange::Add(vec!["x".into()])).is_err());
        assert!(tag(A, &TagChange::Add(vec!["a,b".into()])).is_err());
        assert_eq!(forget(&id).unwrap(), ["forget", A]);
        assert!(forget(&[]).unwrap_err().contains("no snapshot ID"));
        assert!(forget(&["0123".into()]).is_err());
        assert_eq!(prune_least(false, false), ["prune", "--max-repack=0"]);
        assert_eq!(
            prune_least(true, true),
            ["prune", "--max-repack=0", "--instant-delete", "--dry-run"]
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
        assert!(key_add(Path::new("recovery")).is_err());
        assert_eq!(
            dump(A, "/.bko-holt/system.json").unwrap(),
            ["dump", &format!("{A}:/.bko-holt/system.json")]
        );
        assert!(dump(A, ".bko-holt/system.json").is_err());
        assert!(dump("latest", "/x").is_err());
    }

    /// No builder ever gives the repository, a password or
    /// --one-file-system.
    #[test]
    fn never_on_argv() {
        let id = vec![A.to_string()];
        let mut all = vec![
            globals().args().unwrap(),
            backup().args().unwrap(),
            check(&id, ReadData::All).unwrap(),
            check_packs(&id, Path::new("/r")).unwrap(),
            tag(A, &TagChange::Add(vec!["x".into()])).unwrap(),
            forget(&id).unwrap(),
            prune_least(true, true),
            key_add(Path::new("/r")).unwrap(),
            dump(A, "/x").unwrap(),
        ];
        let mut g = globals();
        g.cache = Cache::None;
        all.push(g.args().unwrap());
        for argv in &all {
            assert_eq!(forbidden(argv), None, "{argv:?}");
        }
        for bad in [
            vec!["-r".to_string(), "/repo".into()],
            vec!["--repo=/x".into()],
            vec!["--repository".into()],
            vec!["--password=hunter2".into()],
            vec!["-x".into()],
            vec!["--one-file-system".into()],
            vec!["--prune".into()],
        ] {
            assert!(forbidden(&bad).is_some(), "{bad:?}");
        }
    }
}
