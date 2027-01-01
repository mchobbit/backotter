//! The databases a backup should know of (docs/design/bko-backup.md,
//! "Consistency model", Databases): a running PostgreSQL, MySQL or MariaDB
//! server, and a service holding a SQLite database open in WAL mode (its
//! `-wal` file open: the busy ones), each named by its unit, with where
//! its data is.
//!
//! Read from `/proc`, as root: a server's data directory is its working
//! folder (they all chdir into it), a SQLite database is the file beside its
//! open `-wal`.  A server's other files (those its processes hold open
//! outside its data folder, PostgreSQL's `pg_wal` and tablespace links) are
//! kept with it: the warning looks at each one's file system.
//!
//! A process of a user's session (`user.slice`) belongs to no service: its
//! SQLite databases (a browser's history) are passed over.  A server with no
//! unit (no systemd, or in a user's session) is named by its program, and by
//! its data folder too (`full_name`) when another server's name is the same.
//!
//! A process in another mount namespace than init's, with another root
//! folder or PID namespace too (a container: docker, podman, systemd-nspawn,
//! LXC; a unit's `RootDirectory=`), gives paths of its own namespace, not
//! this system's: it is marked so, named by the host's unit it runs under
//! (or its program), and its paths are nobody's to judge.  A service's
//! sandbox (systemd's `ProtectSystem=`, `PrivateTmp=`) is a mount namespace
//! too, but with this system's root folder: its paths are this system's,
//! unless its data folder is another one here (`BindPaths=`), which is
//! marked as a container's is.

use bko_holt::bytes::sha256_hex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What kind of database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    PostgreSql,
    MySql,
    MariaDb,
    Sqlite,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::PostgreSql => "PostgreSQL",
            Kind::MySql => "MySQL",
            Kind::MariaDb => "MariaDB",
            Kind::Sqlite => "SQLite",
        }
    }
}

/// One database found running.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Db {
    pub kind: Kind,
    /// Its unit (`postgresql@16-main.service`), else its program's name, or
    /// its `full_name`.
    pub unit: String,
    /// A server's data directory, or the SQLite database's file.
    pub path: String,
    /// The folders of a server's other files, outside `path`.
    pub extra: Vec<String>,
    /// It runs in a container, or its data folder is another one here:
    /// `path` is its own namespace's, not this system's.
    pub contained: bool,
}

impl Db {
    pub fn new(kind: Kind, unit: impl Into<String>, path: impl Into<String>) -> Self {
        Db {
            kind,
            unit: unit.into(),
            path: path.into(),
            extra: Vec::new(),
            contained: false,
        }
    }

    /// Whether a hook's `covers` entry COVER names it: by its unit, or by its
    /// full name, whether it needs that now or not (the other server may be
    /// stopped).
    pub fn covered_by(&self, cover: &str) -> bool {
        covers(cover, &self.unit) || cover == full_name(&self.unit, &self.path, self.contained)
    }
}

/// PROGRAM's server with its data in DATA, as `covers` can hold it and no
/// other server has it: `postgres:var-lib-postgresql-15-main`, in a container
/// (CONTAINED) `postgres:container:...`.  `/` is `-`, any other byte but an
/// ASCII letter or digit `_` and its two hex digits.  A long folder's is its
/// start, `:` and the SHA-256 of it all: `covers` and a file name have limits.
fn full_name(program: &str, data: &str, contained: bool) -> String {
    let place = if contained { "container:" } else { "" };
    let bytes = data.trim_start_matches('/').bytes();
    let mut folder: String = bytes
        .map(|b| match b {
            b'/' => "-".to_string(),
            _ if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            _ => format!("_{b:02x}"),
        })
        .collect();
    if folder.len() > 200 {
        let sum = sha256_hex(folder.as_bytes());
        folder.truncate(135);
        folder = format!("{folder}:{sum}");
    }
    format!("{program}:{place}{folder}")
}

/// The cgroup path in CGROUP (`/proc/PID/cgroup`): cgroup v2's `0::` line,
/// else v1's `name=systemd`.  None: no such line, or a user's session.
fn system_path(cgroup: &str) -> Option<&str> {
    let line = cgroup
        .lines()
        .find(|l| l.starts_with("0::"))
        .or_else(|| cgroup.lines().find(|l| l.contains(":name=systemd:")))?;
    // ID:CONTROLLERS:PATH, and the path may hold colons too.
    let path = line.splitn(3, ':').nth(2)?;
    let session = path.split('/').any(|c| c == "user.slice");
    (!session).then_some(path)
}

/// The service a process belongs to, from its `/proc/PID/cgroup`: the
/// innermost systemd unit (`.service`) it runs in, never one of a user's
/// session; `OpenRC`'s `openrc.NAME` as `NAME`.  None: no service.
pub fn unit_of(cgroup: &str) -> Option<String> {
    let unit = system_path(cgroup)?.rsplit('/').find_map(|c| {
        if c.ends_with(".service") {
            Some(c)
        } else {
            c.strip_prefix("openrc.")
        }
    })?;
    crate::config::unit_ok(unit).then(|| unit.to_string())
}

/// The host's service a container's process runs under, from its
/// CGROUP: the outermost `.service` (podman's Quadlet unit,
/// `systemd-nspawn@NAME.service`), never one of a user's session.
pub fn host_unit_of(cgroup: &str) -> Option<String> {
    let unit = system_path(cgroup)?
        .split('/')
        .find(|c| c.ends_with(".service"))?;
    crate::config::unit_ok(unit).then(|| unit.to_string())
}

/// UNIT without its suffix, and the suffix: `service` when it has none (the
/// `.0` of `mysql8.0` isn't one).
fn split_suffix(unit: &str) -> (&str, &str) {
    match unit.rsplit_once('.') {
        Some((name, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            (name, suffix)
        }
        _ => (unit, "service"),
    }
}

/// Whether a hook's `covers` entry COVER names UNIT: the same name, with
/// `.service` taken as said when either has no suffix; and for an instance
/// (`postgresql@16-main.service`) its template (`postgresql@.service`) or
/// its base name (`postgresql.service`, Debian's umbrella unit).
pub fn covers(cover: &str, unit: &str) -> bool {
    // autorewritten
    let (cover, cover_suffix) = split_suffix(cover);
    let (unit, unit_suffix) = split_suffix(unit);
    if cover_suffix != unit_suffix {
        return false;
    }
    let names_all_instances = unit
        .split_once('@')
        .is_some_and(|(base, _)| cover.strip_suffix('@').unwrap_or(cover) == base);
    cover == unit || names_all_instances
}

/// Each process's facts, as `scan` reads them.
#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub comm: String,
    pub cgroup: String,
    /// Its working folder (`read_procs` asks only a server's).
    pub cwd: Option<String>,
    /// Its open files' paths (a server's: all but deleted ones and the
    /// kernel's; another service's: its `-wal` files).
    pub files: Vec<String>,
    /// Folders a PostgreSQL server's data folder links to (`pg_wal`,
    /// `pg_tblspc/*`).
    pub dirs: Vec<String>,
    /// Its parent's `comm`.
    pub parent_comm: String,
    /// As `Db`'s.
    pub contained: bool,
}

fn server_kind(comm: &str) -> Option<Kind> {
    match comm {
        "postgres" | "postmaster" => Some(Kind::PostgreSql),
        "mysqld" => Some(Kind::MySql),
        "mariadbd" => Some(Kind::MariaDb),
        _ => None,
    }
}

/// SQLite databases a package manager keeps: the run checks those itself
/// (Consistency model, the package databases' marks).
const PACKAGE_DBS: &[&str] = &["rpmdb.sqlite"];

/// The unit P is named by: the host's for a contained one.  None: no unit.
fn unit_name(p: &Proc) -> Option<String> {
    if p.contained {
        host_unit_of(&p.cgroup)
    } else {
        unit_of(&p.cgroup)
    }
}

/// What tells one server from another.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ServerKey<'a> {
    kind: Kind,
    /// Its unit, else its program.
    name: String,
    /// Its data folder.
    data: &'a str,
    /// For a server with no unit: whether it runs in a container.
    no_unit: Option<bool>,
}

/// The server P is a process of; None: of none, or its working folder can't
/// be a data folder (not known, not absolute, `/`).
fn server_key(p: &Proc) -> Option<ServerKey<'_>> {
    let kind = server_kind(&p.comm)?;
    let data = p.cwd.as_deref()?;
    if !data.starts_with('/') || data == "/" {
        return None;
    }
    let unit = unit_name(p);
    Some(ServerKey {
        kind,
        no_unit: unit.is_none().then_some(p.contained),
        name: unit.unwrap_or_else(|| p.comm.clone()),
        data,
    })
}

/// Whether P is a PostgreSQL backend: the postmaster's child, no server of
/// its own.
fn is_backend(p: &Proc) -> bool {
    let postgres = |comm: &str| server_kind(comm) == Some(Kind::PostgreSql);
    postgres(&p.comm) && postgres(&p.parent_comm)
}

/// The folders outside DATA, its server's data folder, that P has files in or
/// links to.
fn folders_elsewhere<'a>(p: &'a Proc, data: &str) -> impl Iterator<Item = &'a str> {
    // autorewritten
    let of_files = p
        .files
        .iter()
        .filter(move |f| !super::under(f, data))
        .filter_map(|f| Path::new(f).parent()?.to_str());
    let linked = p
        .dirs
        .iter()
        .map(String::as_str)
        .filter(move |d| !super::under(d, data));
    of_files.chain(linked).filter(|d| d.starts_with('/'))
}

/// The SQLite database whose WAL file FILE is; None: it's no such file, or a
/// package manager's.
fn sqlite_of(file: &str) -> Option<&str> {
    let db = file.strip_suffix("-wal")?;
    let name = db.rsplit('/').next()?;
    let counts = db.starts_with('/') && !name.is_empty() && !PACKAGE_DBS.contains(&name);
    counts.then_some(db)
}

/// What PROCS run: the servers (one per unit and folder, with the folders of
/// their other files) and the SQLite databases services hold open in WAL
/// mode (not a package manager's: the run watches those itself).
pub fn found(procs: &[Proc]) -> Vec<Db> {
    // autorewritten
    // Each server's `contained` and `extra`.
    let mut servers: BTreeMap<ServerKey<'_>, (bool, BTreeSet<&str>)> = BTreeMap::new();
    for p in procs.iter().filter(|p| !is_backend(p)) {
        if let Some(key) = server_key(p) {
            servers.entry(key).or_insert((p.contained, BTreeSet::new()));
        }
    }
    // Every server process's files (a backend's too) with its server's; a
    // container's say nothing of this system.
    for p in procs {
        let Some(key) = server_key(p) else { continue };
        if let Some((false, extra)) = servers.get_mut(&key) {
            extra.extend(folders_elsewhere(p, key.data));
        }
    }

    let mut out = Vec::new();
    for (key, (contained, extra)) in &servers {
        // One `covers` entry must not count for two servers.
        let shares_name = servers
            .keys()
            .any(|k| k != key && (covers(&key.name, &k.name) || covers(&k.name, &key.name)));
        let unit = if key.no_unit.is_some() && shares_name {
            full_name(&key.name, key.data, *contained)
        } else {
            key.name.clone()
        };
        out.push(Db {
            extra: extra.iter().map(ToString::to_string).collect(),
            contained: *contained,
            ..Db::new(key.kind, unit, key.data)
        });
    }
    // A server's own files aren't looked at for SQLite's.
    for p in procs.iter().filter(|p| server_kind(&p.comm).is_none()) {
        let Some(unit) = unit_name(p) else { continue };
        for db in p.files.iter().filter_map(|f| sqlite_of(f)) {
            out.push(Db {
                contained: p.contained,
                ..Db::new(Kind::Sqlite, unit.as_str(), db)
            });
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether an open file's path (`/proc/PID/fd`'s link) is one of a
/// server's files: a path, not deleted, not of a kernel file system.
fn a_file(l: &str) -> bool {
    l.starts_with('/')
        && !l.ends_with(" (deleted)")
        && !["/dev/", "/proc/", "/sys/"]
            .iter()
            .any(|p| l.starts_with(p))
}

/// What the link at P says; None: no link, or it can't be read.
fn link(p: &Path) -> Option<String> {
    let to = std::fs::read_link(p).ok()?;
    Some(to.display().to_string())
}

/// What each link in FOLDER says; none when it can't be read.
fn links_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries.flatten().filter_map(|e| link(&e.path())).collect()
}

/// The program's name of the process at DIR (`/proc/PID`); empty: not known.
fn comm_of(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("comm"))
        .map(|s| s.trim_end().to_string())
        .unwrap_or_default()
}

/// The PID of the parent of the process at DIR (`/proc/PID`).
fn parent_of(dir: &Path) -> Option<String> {
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    // pid (comm) state ppid ...: comm may hold spaces and ')'.
    let (_, after_comm) = stat.rsplit_once(')')?;
    after_comm.split_whitespace().nth(1).map(str::to_string)
}

/// Whether the processes at A and B (`/proc/PID`) share their KIND (`mnt`,
/// `pid`) of namespace; None: not known.
fn same_ns(a: &Path, b: &Path, kind: &str) -> Option<bool> {
    let ns = |dir: &Path| std::fs::read_link(dir.join("ns").join(kind)).ok();
    Some(ns(a)? == ns(b)?)
}

/// Whether the processes at A and B (`/proc/PID`) are seen to have the same
/// folder at PATH.
fn same_folder(a: &Path, b: &Path, path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |dir: &Path| {
        // Joined with its leading `/`, PATH would replace the root.
        let at = dir.join("root").join(path.trim_start_matches('/'));
        std::fs::metadata(at).ok().map(|m| (m.dev(), m.ino()))
    };
    id(a).is_some_and(|i| id(b) == Some(i))
}

/// The facts of process PID under PROC (`/proc`); None when its cgroup can't
/// be read.  It may end at any point: what can't be read by then is left
/// empty.
fn proc_facts(proc: &Path, pid: &str) -> Option<Proc> {
    // autorewritten
    let dir = proc.join(pid);
    let init = proc.join("1");
    let comm = comm_of(&dir);
    let cgroup = crate::ns::read_lossy(dir.join("cgroup")).ok()?;
    let kind = server_kind(&comm);

    // A service's sandbox is a mount namespace of its own, with init's PID
    // namespace and root folder; without both, or when they can't be read,
    // it's a container.  Asked before its files: a process that ends
    // meanwhile then has none, while a container's files with its namespace
    // unknown would pass for this system's.
    let own_mounts = same_ns(&dir, &init, "mnt") == Some(false);
    let boxed =
        own_mounts && !(same_ns(&dir, &init, "pid") == Some(true) && same_folder(&dir, &init, "/"));

    // Only a server's files, and a service's `-wal` ones, are of interest.
    let open_links = || links_in(&dir.join("fd")).into_iter();
    let files = if kind.is_some() {
        open_links().filter(|l| a_file(l)).collect()
    } else if unit_of(&cgroup).is_some() || host_unit_of(&cgroup).is_some() {
        open_links().filter(|l| l.ends_with("-wal")).collect()
    } else {
        Vec::new()
    };

    // PostgreSQL's WAL and tablespaces may be links to elsewhere.
    let mut dirs = Vec::new();
    if kind == Some(Kind::PostgreSql) {
        let data = dir.join("cwd");
        dirs.extend(link(&data.join("pg_wal")));
        dirs.extend(links_in(&data.join("pg_tblspc")));
    }

    let parent_comm = parent_of(&dir)
        .map(|ppid| comm_of(&proc.join(ppid)))
        .unwrap_or_default();
    let cwd = kind.and_then(|_| link(&dir.join("cwd")));
    // A sandbox can have another folder there (`BindPaths=`).
    let elsewhere = own_mounts && cwd.as_ref().is_some_and(|c| !same_folder(&dir, &init, c));

    Some(Proc {
        comm,
        cgroup,
        cwd,
        files,
        dirs,
        parent_comm,
        contained: boxed || elsewhere,
    })
}

/// The running processes' facts under PROC (`/proc`), but ME's (this
/// process's own) and any whose cgroup can't be read.
pub fn read_procs(proc: &Path, me: u32) -> Vec<Proc> {
    // autorewritten
    let Ok(entries) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let pid = name.to_str()?;
            let is_pid = pid.bytes().all(|b| b.is_ascii_digit());
            if !is_pid || pid.parse() == Ok(me) {
                return None;
            }
            proc_facts(proc, pid)
        })
        .collect()
}

/// The databases running on this machine (`/proc`).
pub fn scan() -> Vec<Db> {
    found(&read_procs(Path::new("/proc"), std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    #[test]
    fn names_of_kinds() {
        // autorewritten
        for (comm, kind, shown) in [
            ("postgres", Kind::PostgreSql, "PostgreSQL"),
            ("postmaster", Kind::PostgreSql, "PostgreSQL"),
            ("mysqld", Kind::MySql, "MySQL"),
            ("mariadbd", Kind::MariaDb, "MariaDB"),
        ] {
            assert_eq!(server_kind(comm), Some(kind), "{comm}");
            assert_eq!(kind.as_str(), shown);
        }
        assert_eq!(server_kind("psql"), None);
        assert_eq!(Kind::Sqlite.as_str(), "SQLite");
    }

    #[test]
    fn units() {
        // autorewritten
        // A cgroup file, its innermost service and its outermost.
        for (cgroup, unit, host_unit) in [
            (
                "0::/system.slice/postgresql@16-main.service\n",
                Some("postgresql@16-main.service"),
                Some("postgresql@16-main.service"),
            ),
            (
                "12:pids:/x\n1:name=systemd:/system.slice/mariadb.service\n",
                Some("mariadb.service"),
                Some("mariadb.service"),
            ),
            // cgroup v2's line goes before v1's, wherever it stands.
            (
                "1:name=systemd:/v1.service\n0::/v2.service\n",
                Some("v2.service"),
                Some("v2.service"),
            ),
            ("1:name=systemd:/v1.service\n0::/\n", None, None),
            // v2's line has ID 0, not 10.
            ("10::/x.service\n", None, None),
            // A path with a colon.
            (
                "0::/a:b.service\n",
                Some("a:b.service"),
                Some("a:b.service"),
            ),
            // A user's session: no service.
            (
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/firefox.service\n",
                None,
                None,
            ),
            (
                "0::/user.slice/user-1000.slice/user@1000.service/x.service\n",
                None,
                None,
            ),
            // Only `user.slice` itself makes a session.
            (
                "0::/user-1000.slice/x.service\n",
                Some("x.service"),
                Some("x.service"),
            ),
            ("0::/openrc.postgresql-16\n", Some("postgresql-16"), None),
            // A container's: the host's unit it runs under is the outermost.
            (
                "0::/system.slice/app.service/libpod-payload-0123/system.slice/db.service\n",
                Some("db.service"),
                Some("app.service"),
            ),
            ("0::/system.slice/docker-abc.scope\n", None, None),
            // No unit's name: none, not the next one.
            ("0::/a.service/+x.service\n", None, Some("a.service")),
            ("0::/+x.service/a.service\n", Some("a.service"), None),
            ("0::/\n", None, None),
            ("", None, None),
        ] {
            assert_eq!(unit_of(cgroup).as_deref(), unit, "{cgroup}");
            assert_eq!(host_unit_of(cgroup).as_deref(), host_unit, "{cgroup}");
        }
    }

    #[test]
    fn covers_names() {
        // autorewritten
        for (cover, unit) in [
            ("postgresql.service", "postgresql.service"),
            ("postgresql", "postgresql.service"),
            ("postgresql.service", "postgresql"),
            ("postgresql.service", "postgresql@16-main.service"),
            ("postgresql", "postgresql@16-main.service"),
            ("postgresql@.service", "postgresql@16-main.service"),
            ("postgresql@16-main", "postgresql@16-main.service"),
            ("mysqld", "mysqld"),
            // A version is no suffix, nor is nothing.
            ("mysql8.0", "mysql8.0.service"),
            ("mysql.", "mysql..service"),
            // A socket's instance, by its own suffix.
            ("db.socket", "db@1.socket"),
            ("db@.socket", "db@1.socket"),
            // The first `@` starts the instance.
            ("a", "a@b@c.service"),
        ] {
            assert!(covers(cover, unit), "{cover} covers {unit}");
        }
        for (cover, unit) in [
            ("postgresql@15-main.service", "postgresql@16-main.service"),
            ("mysql.service", "mariadb.service"),
            ("postgres", "postgresql.service"),
            ("postgresql.socket", "postgresql.service"),
            ("db.service", "db@1.socket"),
            ("db@.service", "db@1.socket"),
            ("a@b", "a@b@c.service"),
            // An instance doesn't stand for its template.
            ("postgresql@16-main.service", "postgresql.service"),
        ] {
            assert!(!covers(cover, unit), "{cover} doesn't cover {unit}");
        }
    }

    const POSTGRES: &str = "0::/system.slice/postgresql.service\n";
    const MARIADB: &str = "0::/system.slice/mariadb.service\n";

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| (*s).to_string()).collect()
    }

    /// A server's process, started by systemd, with FILES open.
    fn server(comm: &str, cgroup: &str, cwd: &str, files: &[&str]) -> Proc {
        Proc {
            comm: comm.into(),
            cgroup: cgroup.into(),
            cwd: Some(cwd.into()),
            files: strings(files),
            parent_comm: "systemd".into(),
            ..Proc::default()
        }
    }

    /// Another program's process, with FILES open.
    fn other(comm: &str, cgroup: &str, files: &[&str]) -> Proc {
        Proc {
            cwd: None,
            ..server(comm, cgroup, "", files)
        }
    }

    fn child_of(parent_comm: &str, p: Proc) -> Proc {
        Proc {
            parent_comm: parent_comm.into(),
            ..p
        }
    }

    fn contained(p: Proc) -> Proc {
        Proc {
            contained: true,
            ..p
        }
    }

    #[test]
    fn what_runs() {
        // autorewritten
        let pg = "0::/system.slice/postgresql@16-main.service\n";
        let data = "/var/lib/postgresql/16/main";
        let library = "/var/lib/jellyfin/data/library.db-wal";
        let procs = [
            server("postgres", pg, data, &[]),
            child_of("postgres", server("postgres", pg, data, &[])),
            server("mariadbd", MARIADB, "/var/lib/mysql", &[]),
            // In a container: its own namespace's paths.
            contained(server(
                "mysqld",
                "0::/system.slice/docker-abc.scope\n",
                "/var/lib/mysql",
                &[],
            )),
            contained(server(
                "postgres",
                "0::/machine.slice/systemd-nspawn@web.service/payload/system.slice/postgresql.service\n",
                data,
                &[],
            )),
            other(
                "jellyfin",
                "0::/system.slice/jellyfin.service\n",
                &[library, library],
            ),
            // A user's browser, and a package manager's own.
            other(
                "firefox",
                "0::/user.slice/user-1000.slice/session-2.scope\n",
                &["/home/m/.mozilla/places.sqlite-wal"],
            ),
            other(
                "packagekitd",
                "0::/system.slice/packagekit.service\n",
                &["/usr/lib/sysimage/rpm/rpmdb.sqlite-wal"],
            ),
            // Servers that couldn't be placed.
            server("postgres", pg, "/", &[]),
            server("postgres", pg, "var/lib", &[]),
            other("postgres", pg, &[]),
        ];
        let in_container = |kind, unit, path| Db {
            contained: true,
            ..Db::new(kind, unit, path)
        };
        assert_eq!(
            found(&procs),
            [
                Db::new(Kind::PostgreSql, "postgresql@16-main.service", data),
                in_container(Kind::PostgreSql, "systemd-nspawn@web.service", data),
                in_container(Kind::MySql, "mysqld", "/var/lib/mysql"),
                Db::new(Kind::MariaDb, "mariadb.service", "/var/lib/mysql"),
                Db::new(
                    Kind::Sqlite,
                    "jellyfin.service",
                    "/var/lib/jellyfin/data/library.db"
                ),
            ]
        );
    }

    /// A server without a unit has its program's name only while that tells
    /// it from every other server.
    #[test]
    fn servers_without_a_unit_have_names_of_their_own() {
        let bare = |comm, data| server(comm, "0::/\n", data, &[]);
        let names = |procs: &[Proc]| -> Vec<String> {
            let names: Vec<String> = found(procs).into_iter().map(|d| d.unit).collect();
            for name in &names {
                assert!(crate::config::unit_ok(name), "{name}");
                let matched = names.iter().filter(|n| covers(name, n)).count();
                assert_eq!(matched, 1, "{name} of {names:?}");
            }
            names
        };
        let pg15 = bare("postgres", "/var/lib/postgresql/15/main");
        let pg17 = bare("postgres", "/var/lib/postgresql/17/main");
        assert_eq!(names(std::slice::from_ref(&pg15)), ["postgres"]);
        let backend = child_of("postgres", pg17.clone());
        assert_eq!(
            names(&[pg15.clone(), pg17, backend]),
            [
                "postgres:var-lib-postgresql-15-main",
                "postgres:var-lib-postgresql-17-main"
            ]
        );
        // Another program's server doesn't count.
        assert_eq!(
            names(&[pg15, bare("mysqld", "/var/lib/mysql")]),
            ["postgres", "mysqld"]
        );
        // Folders that differ only in what a name can't hold.
        assert_eq!(
            names(&["/srv/a/b", "/srv/a-b", "/srv/a@b", "/srv/a_b"].map(|d| bare("mysqld", d))),
            [
                "mysqld:srv-a-b",
                "mysqld:srv-a_2db",
                "mysqld:srv-a_40b",
                "mysqld:srv-a_5fb"
            ]
        );

        // Long folders, alike but for their ends: names a hook's `covers` and
        // the dump's file (`NAME.sql.new`) can hold.
        let long = ["a", "b"].map(|end| format!("/srv/{}/{end}", "\u{6570}".repeat(40)));
        for name in names(&[
            bare("mysqld", &long[0]),
            bare("mysqld", &long[1]),
            contained(bare("mysqld", &long[0])),
        ]) {
            assert!(name.len() <= 247, "{name}");
        }

        // One in a container has its own, with the same folder too.
        let here = bare("mysqld", "/var/lib/mysql");
        let boxed = contained(here.clone());
        for procs in [[here.clone(), boxed.clone()], [boxed.clone(), here]] {
            assert_eq!(
                names(&procs),
                ["mysqld:container:var-lib-mysql", "mysqld:var-lib-mysql"]
            );
        }
        // A unit whose name the program's would match keeps its own.
        for (cgroup, unit) in [
            ("0::/system.slice/mysqld.service\n", "mysqld.service"),
            ("0::/system.slice/mysqld@a.service\n", "mysqld@a.service"),
            ("0::/openrc.mysqld\n", "mysqld"),
        ] {
            let mut expected = ["mysqld:container:var-lib-mysql", unit];
            expected.sort_unstable();
            let with_unit = server("mysqld", cgroup, "/srv/mysql", &[]);
            assert_eq!(names(&[boxed.clone(), with_unit]), expected);
        }
    }

    /// A PostgreSQL backend whose postmaster isn't seen is no server.
    /// Only PostgreSQL has them.
    #[test]
    fn a_backend_is_no_server() {
        for parent in ["postgres", "postmaster"] {
            for comm in ["postgres", "postmaster"] {
                let backend = child_of(parent, server(comm, POSTGRES, "/data", &[]));
                assert_eq!(found(&[backend]), [], "{comm} of {parent}");
            }
        }
        let mysqld = child_of("postgres", server("mysqld", "0::/\n", "/data", &[]));
        assert_eq!(found(&[mysqld]), [Db::new(Kind::MySql, "mysqld", "/data")]);
    }

    #[test]
    fn a_service_s_sqlite_databases() {
        // autorewritten
        let app = "0::/system.slice/app.service\n";
        let files = [
            "/srv/b.db-wal",
            "/srv/a.db-wal",
            "/srv/not-open-in-wal-mode.db",
            "/srv/gone.db-wal (deleted)",
            "/srv/-wal",
            "relative.db-wal",
            // Only that very name is a package manager's.
            "/srv/my-rpmdb.sqlite-wal",
        ];
        let paths = |procs: &[Proc]| -> Vec<(String, bool)> {
            found(procs)
                .into_iter()
                .map(|d| (d.path, d.contained))
                .collect()
        };
        assert_eq!(
            paths(&[other("app", app, &files)]),
            [
                ("/srv/a.db".to_string(), false),
                ("/srv/b.db".to_string(), false),
                ("/srv/my-rpmdb.sqlite".to_string(), false),
            ]
        );
        // The same path in a container is another file.
        let one = other("app", app, &["/srv/a.db-wal"]);
        assert_eq!(
            paths(&[contained(one.clone()), one]),
            [
                ("/srv/a.db".to_string(), false),
                ("/srv/a.db".to_string(), true),
            ]
        );
        // A server's own files are its own.
        let mariadbd = server("mariadbd", MARIADB, "/var/lib/mysql", &["/srv/a.db-wal"]);
        assert_eq!(paths(&[mariadbd]), [("/var/lib/mysql".to_string(), false)]);
    }

    #[test]
    fn a_server_s_files_elsewhere() {
        // autorewritten
        let data = "/var/lib/pgsql/data";
        let postgres = |files| server("postgres", POSTGRES, data, files);
        let procs = [
            // A backend's files: one in a tablespace, one in the data.  It
            // may be listed before its server.
            child_of(
                "postgres",
                postgres(&["/srv/ts1/PG_16/5/6", "/var/lib/pgsql/data/base/1/3"]),
            ),
            Proc {
                dirs: strings(&["/srv/wal", "/var/lib/pgsql/data/x", "../wal"]),
                ..postgres(&["/var/lib/pgsql/data/base/1/2", "relative/file"])
            },
            server(
                "mariadbd",
                MARIADB,
                "/var/lib/mysql",
                &[
                    "/var/log/mysql/binlog.000002",
                    "/var/log/mysql/binlog.000001",
                    "/var/lib/mysql/ibdata1",
                    // Not in the data folder, for all that its name says.
                    "/var/lib/mysql-files/x",
                ],
            ),
        ];
        let d = found(&procs);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].kind, Kind::PostgreSql);
        assert_eq!(d[0].extra, ["/srv/ts1/PG_16/5", "/srv/wal"]);
        assert_eq!(d[1].kind, Kind::MariaDb);
        assert_eq!(d[1].extra, ["/var/lib/mysql-files", "/var/log/mysql"]);
    }

    /// A container's files say nothing of this system's folders.  The
    /// server's first process says whether it is in one.
    #[test]
    fn no_files_elsewhere_for_a_container() {
        // autorewritten
        let here = server("mariadbd", MARIADB, "/data", &["/var/log/mysql/binlog"]);
        let boxed = contained(here.clone());
        let shown = |procs: &[Proc]| {
            let d = found(procs);
            assert_eq!(d.len(), 1);
            (d[0].contained, d[0].extra.len())
        };
        assert_eq!(shown(std::slice::from_ref(&boxed)), (true, 0));
        assert_eq!(shown(&[boxed.clone(), here.clone()]), (true, 0));
        assert_eq!(shown(&[here, boxed]), (false, 1));
    }

    #[test]
    fn which_open_files_count() {
        // autorewritten
        for l in ["/var/lib/x", "/devices/x", "/system/x"] {
            assert!(a_file(l), "{l}");
        }
        for l in [
            "/var/lib/x (deleted)",
            "socket:[123]",
            "/dev/null",
            "/proc/1/stat",
            "/sys/block",
        ] {
            assert!(!a_file(l), "{l}");
        }
    }

    /// Process PID's folder in the made-up PROC, with COMM and CGROUP and
    /// empty `ns` and `fd` folders.
    fn add(proc: &Path, pid: &str, comm: &str, cgroup: &str) -> PathBuf {
        let d = proc.join(pid);
        std::fs::create_dir_all(d.join("ns")).unwrap();
        std::fs::create_dir_all(d.join("fd")).unwrap();
        std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        std::fs::write(d.join("cgroup"), cgroup).unwrap();
        d
    }

    /// A service's sandbox (systemd's `ProtectSystem=`) is a mount namespace
    /// with this system's root folder and PID namespace; a container's
    /// hasn't both.
    #[test]
    fn a_sandbox_is_no_container() {
        // autorewritten
        let t = TempDir::new("bkob-boxes");
        let proc = t.path().join("proc");
        for root in ["host", "image"] {
            std::fs::create_dir_all(t.path().join(root).join("var/lib/mysql")).unwrap();
        }
        // PID, program, unit, its mount and PID namespaces, its root, a link
        // and what it says; `-`: can't be read.
        let rows = [
            "1 systemd init.scope 1 1 host - -",
            // Sandboxed services.
            "100 mariadbd mariadb.service 2 1 host cwd /var/lib/mysql",
            "110 app app.service 3 1 host fd/7 /var/lib/app.db-wal",
            // A container; one with the host's PIDs, or a unit with
            // `RootDirectory=`; one run on this system's own root.
            "200 mysqld docker-abc.scope 4 4 image cwd /var/lib/mysql",
            "210 mariadbd rooted.service 5 1 image cwd /var/lib/mysql",
            "220 app systemd-nspawn@twin.service 6 6 host fd/7 /var/lib/app.db-wal",
            "230 app imaged.service 10 1 image fd/7 /var/lib/app.db-wal",
            // A process that ended meanwhile.
            "300 mysqld ended.service - - - - -",
            // Not known to be a sandbox.
            "310 mysqld noroot.service 7 1 - cwd /var/lib/mysql",
            "320 mysqld nopid.service 8 - host cwd /var/lib/mysql",
            // A sandbox with its data from elsewhere (`BindPaths=`).
            "330 mysqld bound.service 9 1 host cwd /srv/bound",
            // Init's own mounts: its folder isn't asked after.
            "340 mysqld plain.service 1 1 host cwd /srv/plain",
        ];
        for row in rows {
            let f: Vec<&str> = row.split(' ').collect();
            let d = add(&proc, f[0], f[1], &format!("0::/system.slice/{}\n", f[2]));
            let root = t.path().join(f[5]).display().to_string();
            for (known, name, to) in [
                (f[3], "ns/mnt", format!("mnt:[{}]", f[3])),
                (f[4], "ns/pid", format!("pid:[{}]", f[4])),
                (f[5], "root", root),
                (f[6], f[6], f[7].to_string()),
            ] {
                if known != "-" {
                    symlink(to, d.join(name)).unwrap();
                }
            }
        }
        let shown: Vec<String> = found(&read_procs(&proc, 0))
            .iter()
            .map(|d| format!("{} {} {}", d.unit, d.path, d.contained))
            .collect();
        assert_eq!(
            shown,
            [
                "bound.service /srv/bound true",
                "mysqld /var/lib/mysql true",
                "nopid.service /var/lib/mysql true",
                "noroot.service /var/lib/mysql true",
                "plain.service /srv/plain false",
                "mariadb.service /var/lib/mysql false",
                "rooted.service /var/lib/mysql true",
                "app.service /var/lib/app.db false",
                "imaged.service /var/lib/app.db true",
                "systemd-nspawn@twin.service /var/lib/app.db true",
            ]
        );
        // Init's namespace unknown: nothing taken as a container's.
        std::fs::remove_file(proc.join("1/ns/mnt")).unwrap();
        let d = found(&read_procs(&proc, 0));
        assert_eq!(d.len(), shown.len());
        assert!(d.iter().all(|d| !d.contained));
    }

    #[test]
    fn reads_a_proc_tree() {
        // autorewritten
        let t = TempDir::new("bkob-procs");
        let proc = t.path();
        let gitea = "0::/system.slice/gitea.service\n";
        // Looked into for a PostgreSQL server, so in the test's own folder.
        let data = proc.join("data").display().to_string();
        add(proc, "1", "systemd", "0::/init.scope\n");
        for (pid, ppid) in [("100", "1"), ("101", "100")] {
            let d = add(proc, pid, "postgres", POSTGRES);
            std::fs::write(d.join("stat"), format!("{pid} (postgres) S {ppid} 1 1\n")).unwrap();
            symlink(&data, d.join("cwd")).unwrap();
        }
        // Below a cgroup named in Latin-1.
        let d = add(proc, "200", "gitea", gitea);
        let latin1 = b"0::/caf\xe9/system.slice/gitea.service\n";
        std::fs::write(d.join("cgroup"), latin1).unwrap();
        symlink("/var/lib/gitea/gitea.db-wal", d.join("fd/7")).unwrap();
        symlink("/var/lib/gitea/gitea.db", d.join("fd/6")).unwrap();
        // This process itself, however its number is written; one that ended
        // before its cgroup was read; what is no process.
        add(proc, "300", "me", gitea);
        add(proc, "0300", "me", gitea);
        let d = add(proc, "400", "ended", gitea);
        std::fs::remove_file(d.join("cgroup")).unwrap();
        add(proc, "4x", "no-pid", gitea);
        std::fs::write(proc.join("self"), "").unwrap();

        let procs = read_procs(proc, 300);
        let mut comms: Vec<&str> = procs.iter().map(|p| p.comm.as_str()).collect();
        comms.sort_unstable();
        assert_eq!(comms, ["gitea", "postgres", "postgres", "systemd"]);
        assert_eq!(
            found(&procs),
            [
                Db::new(Kind::PostgreSql, "postgresql.service", data),
                Db::new(Kind::Sqlite, "gitea.service", "/var/lib/gitea/gitea.db"),
            ]
        );
        assert!(read_procs(&proc.join("none"), 300).is_empty());
    }

    /// The facts of a tree's one process, PID 7.
    fn facts(proc: &Path) -> Proc {
        let mut procs = read_procs(proc, 0);
        assert_eq!(procs.len(), 1);
        procs.remove(0)
    }

    #[test]
    fn whose_open_files_are_read() {
        // autorewritten
        let kept = |comm: &str, cgroup: &str| {
            let t = TempDir::new("bkob-fds");
            let d = add(t.path(), "7", comm, cgroup);
            for (fd, to) in [
                ("0", "/dev/null"),
                ("1", "/srv/log"),
                ("2", "/srv/a.db-wal"),
                ("3", "/srv/b (deleted)"),
            ] {
                symlink(to, d.join("fd").join(fd)).unwrap();
            }
            std::fs::write(d.join("fd/4"), "no link").unwrap();
            // Looked into for a PostgreSQL server, so in the test's own folder.
            symlink("../data", d.join("cwd")).unwrap();
            let p = facts(t.path());
            let mut files = p.files;
            files.sort();
            (files.join(" "), p.cwd)
        };
        // A server's, in a service or not.
        let all = ("/srv/a.db-wal /srv/log".to_string(), Some("../data".into()));
        assert_eq!(kept("mysqld", "0::/x.scope\n"), all);
        assert_eq!(kept("postgres", POSTGRES), all);
        // A service's: by its own unit, or by the host's alone.
        let wal = ("/srv/a.db-wal".to_string(), None);
        assert_eq!(kept("app", "0::/openrc.app\n"), wal);
        assert_eq!(kept("app", "0::/app.service/+x.service\n"), wal);
        // Nobody's.
        assert_eq!(kept("app", "0::/x.scope\n"), (String::new(), None));
    }

    /// `pg_wal` and the tablespaces, a PostgreSQL server's only.
    #[test]
    fn reads_where_postgresql_links_to() {
        // autorewritten
        let dirs = |comm: &str| {
            let t = TempDir::new("bkob-pgdata");
            let data = t.path().join("data");
            std::fs::create_dir_all(data.join("pg_tblspc/not-a-link")).unwrap();
            symlink("/srv/wal", data.join("pg_wal")).unwrap();
            symlink("/srv/ts1", data.join("pg_tblspc/16384")).unwrap();
            let proc = t.path().join("proc");
            symlink(&data, add(&proc, "7", comm, POSTGRES).join("cwd")).unwrap();
            facts(&proc).dirs
        };
        assert_eq!(dirs("postgres"), ["/srv/wal", "/srv/ts1"]);
        assert_eq!(dirs("postmaster"), ["/srv/wal", "/srv/ts1"]);
        assert!(dirs("mysqld").is_empty());
    }

    /// The program's name and its parent's, whatever stands in them.
    #[test]
    fn reads_the_parent_s_name() {
        // autorewritten
        let t = TempDir::new("bkob-parents");
        let d = add(t.path(), "7", "odd) S 8 (x \t", "0::/\n");
        // The parent: a process ending just now, with no cgroup left.
        std::fs::create_dir(t.path().join("9")).unwrap();
        std::fs::write(t.path().join("9/comm"), "postmaster \n").unwrap();
        for (stat, parent) in [
            ("7 (odd) S 8 (x) S 9 1 1\n", "postmaster"),
            ("7 (odd) S 8 (x) S 10 1 1\n", ""),
            ("7 (odd) S\n", ""),
            ("7\n", ""),
        ] {
            std::fs::write(d.join("stat"), stat).unwrap();
            let p = facts(t.path());
            assert_eq!(p.comm, "odd) S 8 (x");
            assert_eq!(p.parent_comm, parent, "{stat}");
        }
        std::fs::remove_file(d.join("stat")).unwrap();
        assert_eq!(facts(t.path()).parent_comm, "");
    }
}
