//! The databases a backup should know of (docs/design/bko-backup.md,
//! "Consistency model", Databases): a running PostgreSQL, MySQL or MariaDB
//! server, and a service holding a SQLite database open in WAL mode (its
//! `-wal` file open: the busy ones), each named by its unit, with where
//! its data is.  Read from `/proc`, as root: a server's data directory is
//! its working folder (both chdir into it), a SQLite database is the file
//! beside its open `-wal`.  A process of a user's session (`user.slice`:
//! a browser's history) is no service and is passed over; a server with
//! no unit (no systemd, a container's) is named by its program.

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
}

/// The service a process belongs to, from its `/proc/PID/cgroup`: the
/// systemd unit (`.service`) it runs in (cgroup v2's `0::` line, else v1's
/// `name=systemd`), never one of a user's session; `OpenRC`'s `openrc.NAME`
/// as `NAME`.  None: no service.
pub fn unit_of(cgroup: &str) -> Option<String> {
    let line = cgroup
        .lines()
        .find(|l| l.starts_with("0::"))
        .or_else(|| cgroup.lines().find(|l| l.contains(":name=systemd:")))?;
    let path = line.splitn(3, ':').nth(2)?;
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
    /// Its open files' paths.
    pub files: Vec<String>,
    /// Its parent's `comm`.
    pub parent_comm: String,
}

/// What PROCS run: the servers (one line per unit and folder) and the
/// SQLite databases services hold open in WAL mode (not a package
/// manager's: the run watches those itself).
pub fn found(procs: &[Proc]) -> Vec<Db> {
    let mut out = Vec::new();
    for p in procs {
        let kind = match p.comm.as_str() {
            "postgres" | "postmaster" => Some(Kind::PostgreSql),
            "mysqld" => Some(Kind::MySql),
            "mariadbd" => Some(Kind::MariaDb),
            _ => None,
        };
        let unit = unit_of(&p.cgroup);
        if let Some(kind) = kind {
            // A PostgreSQL backend is the postmaster's child: the same.
            let child = kind == Kind::PostgreSql
                && matches!(p.parent_comm.as_str(), "postgres" | "postmaster");
            if let (false, Some(cwd)) = (child, &p.cwd) {
                if cwd.starts_with('/') && cwd != "/" {
                    out.push(Db {
                        kind,
                        unit: unit.clone().unwrap_or_else(|| p.comm.clone()),
                        path: cwd.clone(),
                    });
                }
            }
            continue;
        }
        let Some(unit) = unit else { continue };
        for f in &p.files {
            let Some(db) = f.strip_suffix("-wal") else {
                continue;
            };
            let name = db.rsplit('/').next().unwrap_or("");
            if db.starts_with('/') && !name.is_empty() && !PACKAGE_DBS.contains(&name) {
                out.push(Db {
                    kind: Kind::Sqlite,
                    unit: unit.clone(),
                    path: db.to_string(),
                });
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// SQLite databases a package manager keeps: the run checks those itself
/// (Consistency model, the package databases' marks).
const PACKAGE_DBS: &[&str] = &["rpmdb.sqlite"];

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
        let server = matches!(
            comm.as_str(),
            "postgres" | "postmaster" | "mysqld" | "mariadbd"
        );
        // Only a service's open files are of interest.
        let files = if !server && unit_of(&cgroup).is_some() {
            std::fs::read_dir(dir.join("fd"))
                .map(|fds| {
                    fds.flatten()
                        .filter_map(|f| link(&f.path()))
                        .filter(|l| l.ends_with("-wal"))
                        .collect()
                })
                .unwrap_or_default()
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
        out.push(Proc {
            comm,
            cgroup,
            cwd: if server { link(&dir.join("cwd")) } else { None },
            files,
            parent_comm,
        });
    }
    out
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
            parent_comm: parent.into(),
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
            p(
                "mysqld",
                "0::/docker/abc\n",
                Some("/var/lib/mysql"),
                &[],
                "containerd-shim",
            ),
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
        assert_eq!(
            d,
            [
                Db {
                    kind: Kind::PostgreSql,
                    unit: "postgresql@16-main.service".into(),
                    path: "/var/lib/postgresql/16/main".into()
                },
                Db {
                    kind: Kind::MySql,
                    unit: "mysqld".into(),
                    path: "/var/lib/mysql".into()
                },
                Db {
                    kind: Kind::MariaDb,
                    unit: "mariadb.service".into(),
                    path: "/var/lib/mysql".into()
                },
                Db {
                    kind: Kind::Sqlite,
                    unit: "jellyfin.service".into(),
                    path: "/var/lib/jellyfin/data/library.db".into()
                },
            ]
        );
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
            found(&procs),
            [
                Db {
                    kind: Kind::PostgreSql,
                    unit: "postgresql.service".into(),
                    path: "/var/lib/pgsql/data".into()
                },
                Db {
                    kind: Kind::Sqlite,
                    unit: "gitea.service".into(),
                    path: "/var/lib/gitea/gitea.db".into()
                },
            ]
        );
    }
}
