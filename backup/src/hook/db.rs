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
//! unit (no systemd, or in a user's session) is named by its program.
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
    /// Its unit (`postgresql@16-main.service`), else its program's name.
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

/// What tells one server from another: its kind, its unit (or program) and
/// its data folder.
type ServerKey<'a> = (Kind, String, &'a str);

/// The server P is a process of; None: of none, or its working folder can't
/// be a data folder (not known, not absolute, `/`).
fn server_key(p: &Proc) -> Option<ServerKey<'_>> {
    let kind = server_kind(&p.comm)?;
    let data = p.cwd.as_deref()?;
    if !data.starts_with('/') || data == "/" {
        return None;
    }
    Some((kind, unit_name(p).unwrap_or_else(|| p.comm.clone()), data))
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
            extra.extend(folders_elsewhere(p, key.2));
        }
    }

    let mut out = Vec::new();
    for ((kind, unit, data), (contained, extra)) in servers {
        out.push(Db {
            extra: extra.into_iter().map(str::to_string).collect(),
            contained,
            ..Db::new(kind, unit, data)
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

    #[test]
    fn units() {
        assert_eq!(
            unit_of("0::/system.slice/postgresql@16-main.service\n").as_deref(),
            Some("postgresql@16-main.service")
        );
        assert_eq!(
            unit_of("12:pids:/x\n1:name=systemd:/system.slice/mariadb.service\n").as_deref(),
            Some("mariadb.service")
        );
        // A user's session: no service.
        assert_eq!(
            unit_of("0::/user.slice/user-1000.slice/user@1000.service/app.slice/firefox.service\n"),
            None
        );
        assert_eq!(
            unit_of("0::/openrc.postgresql-16\n").as_deref(),
            Some("postgresql-16")
        );
        assert_eq!(unit_of("0::/system.slice/docker-abc.scope\n"), None);
        // A container's: the host's unit it runs under.
        let quadlet = "0::/system.slice/app.service/libpod-payload-0123/system.slice/db.service\n";
        assert_eq!(unit_of(quadlet).as_deref(), Some("db.service"));
        assert_eq!(host_unit_of(quadlet).as_deref(), Some("app.service"));
        assert_eq!(host_unit_of("0::/system.slice/docker-abc.scope\n"), None);
        assert_eq!(
            host_unit_of("0::/user.slice/user-1000.slice/user@1000.service/x.service\n"),
            None
        );
        assert_eq!(unit_of("0::/\n"), None);
        assert_eq!(unit_of(""), None);
    }

    #[test]
    fn covers_names() {
        assert!(covers("postgresql.service", "postgresql.service"));
        assert!(covers("postgresql", "postgresql.service"));
        assert!(covers("postgresql.service", "postgresql@16-main.service"));
        assert!(covers("postgresql@.service", "postgresql@16-main.service"));
        assert!(covers("postgresql@16-main", "postgresql@16-main.service"));
        assert!(covers("mysqld", "mysqld"));
        assert!(!covers(
            "postgresql@15-main.service",
            "postgresql@16-main.service"
        ));
        assert!(!covers("mysql.service", "mariadb.service"));
        assert!(!covers("postgres", "postgresql.service"));
        assert!(!covers("postgresql.socket", "postgresql.service"));
    }

    fn p(comm: &str, cgroup: &str, cwd: Option<&str>, files: &[&str], parent: &str) -> Proc {
        Proc {
            comm: comm.into(),
            cgroup: cgroup.into(),
            cwd: cwd.map(str::to_string),
            files: files.iter().map(|s| (*s).to_string()).collect(),
            dirs: Vec::new(),
            parent_comm: parent.into(),
            contained: false,
        }
    }

    #[test]
    fn what_runs() {
        let pg = "0::/system.slice/postgresql@16-main.service\n";
        let procs = [
            p(
                "postgres",
                pg,
                Some("/var/lib/postgresql/16/main"),
                &[],
                "systemd",
            ),
            // Its backends.
            p(
                "postgres",
                pg,
                Some("/var/lib/postgresql/16/main"),
                &[],
                "postgres",
            ),
            p(
                "mariadbd",
                "0::/system.slice/mariadb.service\n",
                Some("/var/lib/mysql"),
                &[],
                "systemd",
            ),
            // In a container: its own namespace's paths.
            Proc {
                contained: true,
                ..p(
                    "mysqld",
                    "0::/system.slice/docker-abc.scope\n",
                    Some("/var/lib/mysql"),
                    &[],
                    "containerd-shim",
                )
            },
            Proc {
                contained: true,
                ..p(
                    "postgres",
                    "0::/machine.slice/systemd-nspawn@web.service/payload/system.slice/postgresql.service\n",
                    Some("/var/lib/postgresql/16/main"),
                    &[],
                    "systemd",
                )
            },
            p(
                "jellyfin",
                "0::/system.slice/jellyfin.service\n",
                None,
                &[
                    "/var/lib/jellyfin/data/library.db-wal",
                    "/var/lib/jellyfin/data/library.db-wal",
                ],
                "systemd",
            ),
            // A user's browser, and a package manager's own.
            p(
                "firefox",
                "0::/user.slice/user-1000.slice/session-2.scope\n",
                None,
                &["/home/m/.mozilla/places.sqlite-wal"],
                "systemd",
            ),
            p(
                "packagekitd",
                "0::/system.slice/packagekit.service\n",
                None,
                &["/usr/lib/sysimage/rpm/rpmdb.sqlite-wal"],
                "systemd",
            ),
            // A server that couldn't be placed.
            p("postgres", pg, Some("/"), &[], "systemd"),
            p("postgres", pg, None, &[], "systemd"),
        ];
        let d = found(&procs);
        let mut boxed = Db::new(Kind::MySql, "mysqld", "/var/lib/mysql");
        boxed.contained = true;
        let mut nspawn = Db::new(
            Kind::PostgreSql,
            "systemd-nspawn@web.service",
            "/var/lib/postgresql/16/main",
        );
        nspawn.contained = true;
        assert_eq!(
            d,
            [
                Db::new(
                    Kind::PostgreSql,
                    "postgresql@16-main.service",
                    "/var/lib/postgresql/16/main"
                ),
                nspawn,
                boxed,
                Db::new(Kind::MariaDb, "mariadb.service", "/var/lib/mysql"),
                Db::new(
                    Kind::Sqlite,
                    "jellyfin.service",
                    "/var/lib/jellyfin/data/library.db"
                ),
            ]
        );
    }

    #[test]
    fn a_server_s_files_elsewhere() {
        let pg = "0::/system.slice/postgresql.service\n";
        let data = "/var/lib/pgsql/data";
        let procs = [
            Proc {
                dirs: vec!["/srv/wal".into(), "/var/lib/pgsql/data/x".into()],
                ..p(
                    "postgres",
                    pg,
                    Some(data),
                    &["/var/lib/pgsql/data/base/1/2"],
                    "systemd",
                )
            },
            // A backend's files: one in a tablespace, one in the data.
            p(
                "postgres",
                pg,
                Some(data),
                &["/srv/ts1/PG_16/5/6", "/var/lib/pgsql/data/base/1/3"],
                "postgres",
            ),
            p(
                "mariadbd",
                "0::/system.slice/mariadb.service\n",
                Some("/var/lib/mysql"),
                &["/var/log/mysql/binlog.000001", "/var/lib/mysql/ibdata1"],
                "systemd",
            ),
        ];
        let d = found(&procs);
        assert_eq!(d[0].kind, Kind::PostgreSql);
        assert_eq!(d[0].extra, ["/srv/ts1/PG_16/5", "/srv/wal"]);
        assert_eq!(d[1].extra, ["/var/log/mysql"]);
        assert!(a_file("/var/lib/x"));
        assert!(!a_file("/var/lib/x (deleted)"));
        assert!(!a_file("socket:[123]"));
        assert!(!a_file("/dev/null"));
    }

    /// A service's sandbox (systemd's `ProtectSystem=`) is a mount namespace
    /// with this system's root folder and PID namespace; a container's
    /// hasn't both.
    #[test]
    fn a_sandbox_is_no_container() {
        use std::os::unix::fs::symlink;
        let t = bko_holt::testutil::TempDir::new("bkob-boxes");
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
            // A process that ended meanwhile.
            "300 mysqld ended.service - - - - -",
            // Not known to be a sandbox.
            "310 mysqld noroot.service 7 1 - cwd /var/lib/mysql",
            "320 mysqld nopid.service 8 - host cwd /var/lib/mysql",
            // A sandbox with its data from elsewhere (`BindPaths=`).
            "330 mysqld bound.service 9 1 host cwd /srv/bound",
        ];
        for row in rows {
            let f: Vec<&str> = row.split(' ').collect();
            let d = proc.join(f[0]);
            std::fs::create_dir_all(d.join("ns")).unwrap();
            std::fs::create_dir_all(d.join("fd")).unwrap();
            std::fs::write(d.join("comm"), format!("{}\n", f[1])).unwrap();
            std::fs::write(d.join("cgroup"), format!("0::/system.slice/{}\n", f[2])).unwrap();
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
                "mariadb.service /var/lib/mysql false",
                "rooted.service /var/lib/mysql true",
                "app.service /var/lib/app.db false",
                "systemd-nspawn@twin.service /var/lib/app.db true",
            ]
        );
        // Init's namespace unknown: nothing taken as a container's.
        std::fs::remove_file(proc.join("1/ns/mnt")).unwrap();
        assert!(found(&read_procs(&proc, 0)).iter().all(|d| !d.contained));
    }

    #[test]
    fn reads_a_proc_tree() {
        let t = bko_holt::testutil::TempDir::new("bkob-procs");
        let proc = t.path();
        let mk = |pid: &str, comm: &str, cgroup: &str, ppid: &str| {
            let d = proc.join(pid);
            std::fs::create_dir_all(d.join("fd")).unwrap();
            std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
            std::fs::write(d.join("cgroup"), cgroup).unwrap();
            std::fs::write(d.join("stat"), format!("{pid} ({comm} x) S {ppid} 1 1\n")).unwrap();
            d
        };
        mk("1", "systemd", "0::/init.scope\n", "0");
        let d = mk(
            "100",
            "postgres",
            "0::/system.slice/postgresql.service\n",
            "1",
        );
        std::os::unix::fs::symlink("/var/lib/pgsql/data", d.join("cwd")).unwrap();
        let d = mk(
            "101",
            "postgres",
            "0::/system.slice/postgresql.service\n",
            "100",
        );
        std::os::unix::fs::symlink("/var/lib/pgsql/data", d.join("cwd")).unwrap();
        let d = mk("200", "gitea", "0::/system.slice/gitea.service\n", "1");
        std::os::unix::fs::symlink("/var/lib/gitea/gitea.db-wal", d.join("fd/7")).unwrap();
        std::os::unix::fs::symlink("/var/lib/gitea/gitea.db", d.join("fd/6")).unwrap();
        // Below a cgroup named in Latin-1.
        let latin1 = b"0::/caf\xe9/system.slice/gitea.service\n";
        std::fs::write(proc.join("200/cgroup"), latin1).unwrap();
        mk("300", "me", "0::/system.slice/gitea.service\n", "1");
        std::fs::write(proc.join("self"), "").unwrap();
        let procs = read_procs(proc, 300);
        assert_eq!(procs.len(), 4);
        assert_eq!(
            found(&procs),
            [
                Db::new(
                    Kind::PostgreSql,
                    "postgresql.service",
                    "/var/lib/pgsql/data"
                ),
                Db::new(Kind::Sqlite, "gitea.service", "/var/lib/gitea/gitea.db"),
            ]
        );
    }
}
