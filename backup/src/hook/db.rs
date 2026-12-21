//! The databases a backup should know of (docs/design/bko-backup.md,
//! "Consistency model", Databases): a running PostgreSQL, MySQL or MariaDB
//! server, and a service holding a SQLite database open in WAL mode (its
//! `-wal` file open: the busy ones), each named by its unit, with where
//! its data is.  Read from `/proc`, as root: a server's data directory is
//! its working folder (both chdir into it), a SQLite database is the file
//! beside its open `-wal`.  A server's other files (those its processes
//! hold open outside its data folder, PostgreSQL's `pg_wal` and
//! tablespace links) are kept with it: the warning looks at each one's file
//! system.  A process of a user's session (`user.slice`: a browser's
//! history) is no service and is passed over; a server with no unit (no
//! systemd) is named by its program.  A process in another mount namespace
//! than init's (a container: docker, podman, systemd-nspawn, LXC) gives
//! paths of its own namespace, not this system's: it is marked so, named by
//! the host's unit it runs under (or its program), and its paths are
//! nobody's to judge.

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
    /// It runs in another mount namespace than init's: `path` is its own
    /// namespace's, not this system's.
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

/// The cgroup path in CGROUP (`/proc/PID/cgroup`): cgroup v2's `0::`
/// line, else v1's `name=systemd`.
fn cgroup_path(cgroup: &str) -> Option<&str> {
    let line = cgroup
        .lines()
        .find(|l| l.starts_with("0::"))
        .or_else(|| cgroup.lines().find(|l| l.contains(":name=systemd:")))?;
    line.splitn(3, ':').nth(2)
}

/// The service a process belongs to, from its `/proc/PID/cgroup`: the
/// systemd unit (`.service`) it runs in (cgroup v2's `0::` line, else v1's
/// `name=systemd`), never one of a user's session; `OpenRC`'s `openrc.NAME`
/// as `NAME`.  None: no service.
pub fn unit_of(cgroup: &str) -> Option<String> {
    let path = cgroup_path(cgroup)?;
    if path.split('/').any(|c| c == "user.slice") {
        return None;
    }
    path.split('/')
        .rev()
        .find_map(|c| {
            if c.ends_with(".service") {
                Some(c.to_string())
            } else {
                c.strip_prefix("openrc.").map(str::to_string)
            }
        })
        .filter(|u| crate::config::unit_ok(u))
}

/// The host's service a container's process runs under, from its
/// CGROUP: the outermost `.service` (podman's Quadlet unit,
/// `systemd-nspawn@NAME.service`), never one of a user's session.
pub fn host_unit_of(cgroup: &str) -> Option<String> {
    let path = cgroup_path(cgroup)?;
    if path.split('/').any(|c| c == "user.slice") {
        return None;
    }
    path.split('/')
        .find(|c| c.ends_with(".service"))
        .map(str::to_string)
        .filter(|u| crate::config::unit_ok(u))
}

/// Whether a hook's `covers` entry COVER names UNIT: the same name, with
/// `.service` taken as said when COVER has no suffix; and for an instance
/// (`postgresql@16-main.service`) its template (`postgresql@.service`) or
/// its base name (`postgresql.service`, Debian's umbrella unit).
pub fn covers(cover: &str, unit: &str) -> bool {
    let full = |u: &str| -> String {
        let suffixed = u
            .rsplit_once('.')
            .is_some_and(|(_, s)| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()));
        if suffixed {
            u.to_string()
        } else {
            format!("{u}.service")
        }
    };
    let (c, u) = (full(cover), full(unit));
    if c == u {
        return true;
    }
    let Some((base, rest)) = u.split_once('@') else {
        return false;
    };
    let suffix = rest.rsplit_once('.').map_or("service", |(_, s)| s);
    c == format!("{base}@.{suffix}") || c == format!("{base}.{suffix}")
}

/// Each process's facts, as `scan` reads them.
#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub comm: String,
    pub cgroup: String,
    pub cwd: Option<String>,
    /// Its open files' paths (a server's: all of them; another's: its
    /// `-wal` files).
    pub files: Vec<String>,
    /// Folders a PostgreSQL server's data folder links to (`pg_wal`,
    /// `pg_tblspc/*`).
    pub dirs: Vec<String>,
    /// Its parent's `comm`.
    pub parent_comm: String,
    /// Its mount namespace (`/proc/PID/ns/mnt`'s link), when read.
    pub mnt_ns: Option<String>,
}

fn server_kind(comm: &str) -> Option<Kind> {
    match comm {
        "postgres" | "postmaster" => Some(Kind::PostgreSql),
        "mysqld" => Some(Kind::MySql),
        "mariadbd" => Some(Kind::MariaDb),
        _ => None,
    }
}

/// What PROCS run: the servers (one line per unit and folder, with the
/// folders of their other files) and the SQLite databases services hold
/// open in WAL mode (not a package manager's: the run watches those
/// itself).  `HOST_NS`: init's mount namespace (None: not known, nothing
/// taken as a container's).
pub fn found(procs: &[Proc], host_ns: Option<&str>) -> Vec<Db> {
    type Key = (Kind, String, String);
    let contained = |p: &Proc| host_ns.is_some_and(|h| p.mnt_ns.as_deref().is_some_and(|m| m != h));
    let unit = |p: &Proc| {
        if contained(p) {
            host_unit_of(&p.cgroup)
        } else {
            unit_of(&p.cgroup)
        }
    };
    let key = |p: &Proc, kind: Kind| -> Option<Key> {
        let cwd = p.cwd.as_ref().filter(|c| c.starts_with('/') && *c != "/")?;
        Some((kind, unit(p).unwrap_or_else(|| p.comm.clone()), cwd.clone()))
    };
    let mut servers: BTreeMap<Key, (bool, BTreeSet<String>)> = BTreeMap::new();
    let mut out = Vec::new();
    for p in procs {
        if let Some(kind) = server_kind(&p.comm) {
            // A PostgreSQL backend is the postmaster's child: the same.
            let child = kind == Kind::PostgreSql
                && matches!(p.parent_comm.as_str(), "postgres" | "postmaster");
            if let (false, Some(k)) = (child, key(p, kind)) {
                servers.entry(k).or_insert((contained(p), BTreeSet::new()));
            }
            continue;
        }
        let Some(unit) = unit(p) else { continue };
        for f in &p.files {
            let Some(db) = f.strip_suffix("-wal") else {
                continue;
            };
            let name = db.rsplit('/').next().unwrap_or("");
            if db.starts_with('/') && !name.is_empty() && !PACKAGE_DBS.contains(&name) {
                out.push(Db {
                    contained: contained(p),
                    ..Db::new(Kind::Sqlite, unit.clone(), db)
                });
            }
        }
    }
    // Every server process's files (a backend's too) with its server's.
    for p in procs {
        let Some(k) = server_kind(&p.comm).and_then(|kind| key(p, kind)) else {
            continue;
        };
        let Some((false, extra)) = servers.get_mut(&k) else {
            continue;
        };
        let cwd = &k.2;
        for f in &p.files {
            if let Some(dir) = Path::new(f).parent().and_then(Path::to_str) {
                if !super::under(f, cwd) && dir.starts_with('/') {
                    extra.insert(dir.to_string());
                }
            }
        }
        for d in &p.dirs {
            if d.starts_with('/') && !super::under(d, cwd) {
                extra.insert(d.clone());
            }
        }
    }
    for ((kind, unit, path), (contained, extra)) in servers {
        out.push(Db {
            extra: extra.into_iter().collect(),
            contained,
            ..Db::new(kind, unit, path)
        });
    }
    out.sort();
    out.dedup();
    out
}

/// SQLite databases a package manager keeps: the run checks those itself
/// (Consistency model, the package databases' marks).
const PACKAGE_DBS: &[&str] = &["rpmdb.sqlite"];

/// Whether an open file's path (`/proc/PID/fd`'s link) is one of a
/// server's files: a path, not deleted, not of a kernel file system.
fn a_file(l: &str) -> bool {
    l.starts_with('/')
        && !l.ends_with(" (deleted)")
        && !["/dev/", "/proc/", "/sys/"]
            .iter()
            .any(|p| l.starts_with(p))
}

/// The running processes' facts under PROC (`/proc`), but ME's (this
/// process's own) and any that can't be read.
pub fn read_procs(proc: &Path, me: u32) -> Vec<Proc> {
    let Ok(rd) = std::fs::read_dir(proc) else {
        return Vec::new();
    };
    let link = |p: &Path| std::fs::read_link(p).ok().map(|l| l.display().to_string());
    let comm_of = |pid: &str| {
        std::fs::read_to_string(proc.join(pid).join("comm"))
            .map(|s| s.trim_end().to_string())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        if pid.parse::<u32>().ok() == Some(me) {
            continue;
        }
        let dir = proc.join(pid);
        let comm = comm_of(pid);
        let Ok(cgroup) = std::fs::read_to_string(dir.join("cgroup")) else {
            continue;
        };
        let server = server_kind(&comm).is_some();
        let fds = || {
            std::fs::read_dir(dir.join("fd"))
                .map(|fds| {
                    fds.flatten()
                        .filter_map(|f| link(&f.path()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        // Only a server's files, and a service's `-wal` ones, are of
        // interest.
        let files: Vec<String> = if server {
            fds().into_iter().filter(|l| a_file(l)).collect()
        } else if unit_of(&cgroup).is_some() || host_unit_of(&cgroup).is_some() {
            fds().into_iter().filter(|l| l.ends_with("-wal")).collect()
        } else {
            Vec::new()
        };
        // PostgreSQL's WAL and tablespaces may be links to elsewhere.
        let dirs = if server_kind(&comm) == Some(Kind::PostgreSql) {
            let data = dir.join("cwd");
            let mut d: Vec<String> = link(&data.join("pg_wal")).into_iter().collect();
            if let Ok(ts) = std::fs::read_dir(data.join("pg_tblspc")) {
                d.extend(ts.flatten().filter_map(|t| link(&t.path())));
            }
            d
        } else {
            Vec::new()
        };
        let parent_comm = std::fs::read_to_string(dir.join("stat"))
            .ok()
            .and_then(|s| {
                // pid (comm) state ppid ...: comm may hold spaces and ')'.
                let after = s.rsplit_once(')')?.1.to_string();
                after.split_whitespace().nth(1).map(str::to_string)
            })
            .map(|ppid| comm_of(&ppid))
            .unwrap_or_default();
        let mnt_ns = (server || !files.is_empty())
            .then(|| link(&dir.join("ns/mnt")))
            .flatten();
        out.push(Proc {
            comm,
            cgroup,
            cwd: if server { link(&dir.join("cwd")) } else { None },
            files,
            dirs,
            parent_comm,
            mnt_ns,
        });
    }
    out
}

/// The databases running on this machine (`/proc`), init's mount
/// namespace telling a container's apart.
pub fn scan() -> Vec<Db> {
    let host = std::fs::read_link("/proc/1/ns/mnt")
        .ok()
        .map(|l| l.display().to_string());
    found(
        &read_procs(Path::new("/proc"), std::process::id()),
        host.as_deref(),
    )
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
            mnt_ns: Some(HOST.into()),
        }
    }

    const HOST: &str = "mnt:[4026531841]";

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
                mnt_ns: Some("mnt:[4026532999]".into()),
                ..p(
                    "mysqld",
                    "0::/system.slice/docker-abc.scope\n",
                    Some("/var/lib/mysql"),
                    &[],
                    "containerd-shim",
                )
            },
            Proc {
                mnt_ns: Some("mnt:[4026533000]".into()),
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
        let d = found(&procs, Some(HOST));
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
        // Init's namespace unknown: nothing taken as a container's.
        assert!(found(&procs, None).iter().all(|d| !d.contained));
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
        let d = found(&procs, Some(HOST));
        assert_eq!(d[0].kind, Kind::PostgreSql);
        assert_eq!(d[0].extra, ["/srv/ts1/PG_16/5", "/srv/wal"]);
        assert_eq!(d[1].extra, ["/var/log/mysql"]);
        assert!(a_file("/var/lib/x"));
        assert!(!a_file("/var/lib/x (deleted)"));
        assert!(!a_file("socket:[123]"));
        assert!(!a_file("/dev/null"));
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
        mk("300", "me", "0::/system.slice/gitea.service\n", "1");
        std::fs::write(proc.join("self"), "").unwrap();
        let procs = read_procs(proc, 300);
        assert_eq!(procs.len(), 4);
        assert_eq!(
            found(&procs, None),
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
