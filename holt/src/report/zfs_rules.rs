//! What a ZFS file system has that `zfs get all` doesn't list: its quotas for
//! users, groups and projects (zfsprops(7): "not displayed by `zfs get all`"),
//! and the commands `zfs allow` lets others run.  Also how many files and
//! directories it holds.

use crate::json::{Obj, Value};
use crate::sys::Sys;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long the questions may take between them: three small commands a
/// dataset, 5 to 20 ms each.
const LIMIT: Duration = Duration::from_secs(120);

/// The same on Linux (`warn_not_kept`), where it is for a warning alone.  The README says it.
const SHORT: Duration = Duration::from_secs(20);

/// How many datasets a warning names.
const NAMED: usize = 10;

/// The quotas in `zfs userspace -Hpn -t all -o type,name,quota,objquota,objused`
/// (users and groups, by number) or `zfs projectspace -Hp -o` the same
/// (projects): each as {"type": "user", "id": 1500, "bytes": 524288000,
/// "objects": 5}, and a Windows user's or group's with `sid` for `id`.  Also
/// how many files and directories the users own between them, where ZFS
/// counts them (not on a pool without `userobj_accounting`).  Lines of type, name and
/// quota alone do too: ZFS before 0.7 has no more fields.
fn space(out: &str) -> (Vec<Value>, Option<u64>) {
    let (mut quotas, mut objects) = (Vec::new(), None);
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let (ty, name, bytes, objs, used) = match f[..] {
            [ty, name, bytes, objs, used] => (ty, name, bytes, objs, used),
            [ty, name, bytes] => (ty, name, bytes, "-", "-"),
            _ => continue,
        };
        let (kind, sid) = match ty {
            "POSIX User" => ("user", false),
            "POSIX Group" => ("group", false),
            "SMB User" => ("user", true),
            "SMB Group" => ("group", true),
            _ if ty.eq_ignore_ascii_case("project") => ("project", false),
            _ => continue,
        };
        if kind == "user" {
            if let Ok(n) = used.parse::<u64>() {
                objects = Some(objects.unwrap_or(0) + n);
            }
        }
        // ("-", "none" and 0: none set.)
        let set = |v: &str| v.parse::<u64>().ok().filter(|n| *n > 0);
        let (bytes, objs) = (set(bytes), set(objs));
        if bytes.is_none() && objs.is_none() {
            continue;
        }
        let o = Obj::new().set("type", kind);
        let o = match name.parse::<u64>() {
            Ok(id) if !sid => o.set("id", id),
            _ => o.set("sid", name),
        };
        quotas.push(o.set("bytes", bytes).set("objects", objs).build());
    }
    (quotas, objects)
}

/// What `zfs allow DATASET` prints of each dataset in it (DATASET and those
/// above it): dataset -> its rules, each {"scope": "local", "type": "user",
/// "name": "alice", "permissions": "create,mount"}.  `scope` is `set` (a set
/// of permissions, whose name is `name`), `create` (for who makes a dataset
/// below it), `local`, `descendent` or `both`; `type` is `user`, `group` or
/// `everyone`.  One it has given up naming, "(unknown: 1500)", has `id`.
fn rules(out: &str) -> BTreeMap<String, Vec<Value>> {
    let mut all: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let (mut ds, mut scope) = (String::new(), "");
    for l in out.lines() {
        if let Some(r) = l.strip_prefix("---- Permissions on ") {
            ds = r.trim_end_matches('-').trim_end().to_string();
            scope = "";
            continue;
        }
        let Some(rule) = l.strip_prefix('\t') else {
            scope = match l.trim() {
                "Permission sets:" => "set",
                "Create time permissions:" => "create",
                "Local permissions:" => "local",
                "Descendent permissions:" => "descendent",
                "Local+Descendent permissions:" => "both",
                _ => "",
            };
            continue;
        };
        if scope.is_empty() || ds.is_empty() {
            continue;
        }
        let o = Obj::new().set("scope", scope);
        let o = match scope {
            "create" => o.set("permissions", rule.trim()),
            "set" => {
                let Some((name, perms)) = rule.trim().split_once(' ') else {
                    continue;
                };
                o.set("name", name).set("permissions", perms.trim())
            }
            _ => {
                // (A name may have spaces; permissions can't.)
                let Some((who, perms)) = rule.trim_end().rsplit_once(' ') else {
                    continue;
                };
                let o = match who.split_once(' ') {
                    None if who == "everyone" => o.set("type", who),
                    Some((t @ ("user" | "group"), name)) => {
                        let id = name.strip_prefix("(unknown: ").and_then(|n| n.strip_suffix(')'));
                        match id.and_then(|n| n.parse::<u64>().ok()) {
                            Some(id) => o.set("type", t).set("id", id),
                            None => o.set("type", t).set("name", name),
                        }
                    }
                    _ => continue,
                };
                o.set("permissions", perms)
            }
        };
        all.entry(ds.clone()).or_default().push(o.build());
    }
    all
}

/// The number of the user or group NAME (TYPE says which) on this system,
/// which load gives to `zfs allow`: the system it runs on has no such name.
fn number(sys: &Sys, ty: &str, name: &str) -> Option<u64> {
    let (file, db) = if ty == "user" { ("/etc/passwd", "passwd") } else { ("/etc/group", "group") };
    let of = |text: &str| {
        text.lines().find_map(|l| {
            let mut f = l.split(':');
            (f.next() == Some(name)).then(|| f.nth(1)?.parse().ok()).flatten()
        })
    };
    let own = sys.read(file).and_then(|t| of(&t));
    // (NIS, LDAP.)
    own.or_else(|| of(&sys.run("getent", &[db, name])?))
}

/// The datasets that `ask` has no answer on.
#[derive(Default)]
struct Unsaid {
    /// Their key isn't loaded, so ZFS can't say what quotas they have.
    locked: Vec<String>,
    /// `zfs` failed, or gave no answer in the time that any command has.
    failed: Vec<String>,
    /// LIMIT was over.
    unasked: Vec<String>,
}

/// What `zfs` said to a question of `ask`.
enum Said {
    This(String),
    /// This ZFS knows no such command, field or property (its usage: exit status 2).
    Unknown,
    Failed,
    /// LIMIT was over before it, or while it ran.
    Late,
    /// A test's runner that hasn't been told.
    Untold,
}

/// Gives each file system in LIST (`zfs_section`'s `tools.datasets`) its `quotas`,
/// `default_quotas` and `allow`, where it has any, and one that isn't mounted its
/// `objects`: how many files and directories it holds, its own top directory and one of
/// ZFS's own among them.  No command runs past LIMIT, which is for all of them.
fn ask(sys: &Sys, list: &mut [Value], limit: Duration) -> Unsaid {
    let began = Instant::now();
    let zfs = |args: &[&str]| {
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return Said::Late;
        }
        match sys.run_code_within("zfs", args, left) {
            Ok((out, 0)) => Said::This(out),
            Ok((_, 2)) => Said::Unknown,
            Err(false) => Said::Untold,
            Err(true) if began.elapsed() >= limit => Said::Late,
            _ => Said::Failed,
        }
    };
    let names: Vec<String> = list.iter().filter_map(|d| d.get_str("name")).map(str::to_string).collect();
    let mut un = Unsaid::default();
    let mut of: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    // ZFS 2.4's quotas for whoever has none of their own.  First, as one question asks
    // it of all.
    const DEFAULTS: &str = "defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";
    let defaults = match zfs(&["get", "-H", "-p", "-t", "filesystem", "-o", "name,property,value", DEFAULTS]) {
        Said::This(out) => out,
        Said::Failed | Said::Late => {
            un.failed.clone_from(&names);
            String::new()
        }
        Said::Unknown | Said::Untold => String::new(),
    };
    for (at, d) in list.iter_mut().enumerate() {
        let Some(name) = d.get_str("name").map(str::to_string) else {
            continue;
        };
        let late = |un: &mut Unsaid| {
            un.unasked = names.get(at..).unwrap_or_default().to_vec();
            un.failed.retain(|n| !un.unasked.contains(n));
        };
        let failed = |un: &mut Unsaid| {
            if !un.failed.contains(&name) {
                un.failed.push(name.clone());
            }
        };
        // `zfs allow` prints the datasets above with one, so those with none
        // below say it of all.
        if !names.iter().any(|n| n.strip_prefix(&name).is_some_and(|r| r.starts_with('/'))) {
            match zfs(&["allow", &name]) {
                Said::This(out) => of.extend(rules(&out)),
                Said::Late => {
                    late(&mut un);
                    break;
                }
                Said::Failed => failed(&mut un),
                Said::Unknown | Said::Untold => {}
            }
        }
        if d.get_str("type") != Some("filesystem") {
            continue;
        }
        const FIELDS: &str = "type,name,quota,objquota,objused";
        let mut said = zfs(&["userspace", "-H", "-p", "-n", "-t", "all", "-o", FIELDS, &name]);
        let locked = d.get_str("keystatus") == Some("unavailable");
        if matches!(said, Said::Unknown) || (matches!(said, Said::Failed) && !locked) {
            said = zfs(&["userspace", "-H", "-p", "-n", "-t", "all", "-o", "type,name,quota", &name]);
        }
        let out = match said {
            Said::This(out) => out,
            Said::Late => {
                late(&mut un);
                break;
            }
            _ if locked => {
                un.locked.push(name);
                continue;
            }
            Said::Failed | Said::Unknown => {
                failed(&mut un);
                continue;
            }
            Said::Untold => continue,
        };
        let (mut quotas, objects) = space(&out);
        // (ZFS before 0.8 has no projects.)
        match zfs(&["projectspace", "-H", "-p", "-o", FIELDS, &name]) {
            Said::This(out) => quotas.extend(space(&out).0),
            Said::Late => late(&mut un),
            Said::Failed => failed(&mut un),
            Said::Unknown | Said::Untold => {}
        }
        let idle = d.get_str("mounted") == Some("no");
        if let Value::Obj(d) = d {
            if !quotas.is_empty() {
                d.push(("quotas".into(), quotas.into()));
            }
            if let Some(n) = objects.filter(|_| idle) {
                d.push(("objects".into(), n.into()));
            }
        }
        if !un.unasked.is_empty() {
            break;
        }
    }
    for l in defaults.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [name, prop, value] = f[..] else { continue };
        let Some(n) = value.parse::<u64>().ok().filter(|n| *n > 0) else { continue };
        let d = list.iter_mut().find(|d| d.get_str("name") == Some(name));
        if let Some(Value::Obj(d)) = d {
            let one = Obj::new().set("property", prop).set("value", n).build();
            match d.iter_mut().find(|(k, _)| k == "default_quotas") {
                Some((_, Value::Arr(a))) => a.push(one),
                _ => d.push(("default_quotas".into(), vec![one].into())),
            }
        }
    }
    for d in list {
        let rules = d.get_str("name").and_then(|n| of.remove(n));
        if let (Some(rules), Value::Obj(d)) = (rules, d) {
            d.push(("allow".into(), rules.into()));
        }
    }
    un
}

/// `ask` of the datasets in ZFS (`zfs_section`'s), for load, which sets it all again.
pub(crate) fn add(sys: &Sys, zfs: &mut Value) {
    let Some(list) = zfs.at_mut(&["tools", "datasets"]).and_then(Value::as_array_mut) else {
        return;
    };
    let count = list.len();
    let Unsaid { locked, unasked, .. } = ask(sys, list, LIMIT);
    let mut unknown = Vec::new();
    for d in list {
        for r in d.at_mut(&["allow"]).and_then(Value::as_array_mut).into_iter().flatten() {
            let Some((ty, name)) = r.get_str("type").zip(r.get_str("name")) else {
                continue;
            };
            match (number(sys, ty, name), format!("{ty} {name}")) {
                (Some(id), _) => r.put("id", id),
                (None, who) if !unknown.contains(&who) => unknown.push(who),
                _ => {}
            }
        }
    }
    if !unasked.is_empty() {
        sys.warn(format!("ZFS: the quotas for users, groups and projects and what `zfs allow` permits aren't all recorded: the {count} datasets took more than {} minutes to ask; set the missing ones by hand after a restore", LIMIT.as_secs() / 60));
    }
    if !locked.is_empty() {
        sys.warn(format!("ZFS: any quotas for users, groups and projects aren't recorded for {}, whose key isn't loaded: `zfs load-key` and dump again to have them", locked.join(", ")));
    }
    if !unknown.is_empty() {
        sys.warn(format!("ZFS: `zfs allow` names {}, whose number this system can't tell: bko-holt load leaves that permission out", unknown.join(", ")));
    }
}

/// A warning on what ZFS (`zfs_section`'s) has of all that on Linux, where load sets none
/// of it again (docs/audit-ledger.md, r2fields-3).  The dump doesn't have it either:
/// load would set what it finds there.
pub(super) fn warn_not_kept(sys: &Sys, zfs: &Value) {
    warn_within(sys, zfs, SHORT);
}

fn warn_within(sys: &Sys, zfs: &Value, limit: Duration) {
    // DECISION(zfs-user-quotas-linux): on Linux, quotas for users, groups and projects and what
    // `zfs allow` permits aren't restored, and the dump warns. Alternative: set them again, as on
    // FreeBSD. Default, not asked.
    let mut list = zfs.arr_at(&["tools", "datasets"]).to_vec();
    if list.is_empty() {
        return;
    }
    let un = ask(sys, &mut list, limit);
    let some = |all: &[&str]| {
        let more = all.len().saturating_sub(NAMED);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("{}{more}", all[..all.len().min(NAMED)].join(", "))
    };
    let having = |keys: &[&str]| -> Option<String> {
        let has = |d: &&Value| keys.iter().any(|k| !d.arr_at(&[*k]).is_empty());
        let all: Vec<&str> = list.iter().filter(has).filter_map(|d| d.get_str("name")).collect();
        (!all.is_empty()).then(|| some(&all))
    };
    let quotas = having(&["quotas", "default_quotas"]).map(|on| {
        format!("the quotas for users, groups or projects on {on} (`zfs userspace`, `zfs groupspace`, `zfs projectspace`; ZFS 2.4: `zfs get defaultuserquota`, and the like)")
    });
    let allow = having(&["allow"]).map(|on| format!("the permissions on {on} (`zfs allow`)"));
    let found: Vec<String> = quotas.into_iter().chain(allow).collect();
    if !found.is_empty() {
        sys.warn(format!(
            "ZFS: a restore doesn't bring back {}, and the dump doesn't record them: note them now, and set them by hand after a restore",
            found.join(", nor ")
        ));
    }
    let both = "quotas for users, groups and projects, or for permissions (`zfs allow`)";
    let secs = format!("asking all {} datasets takes more than {} seconds", list.len(), limit.as_secs());
    for (names, what, why) in [
        (&un.locked, "quotas for users, groups and projects", "their key isn't loaded (`zfs load-key`, then dump again)"),
        (&un.failed, both, "`zfs` failed or gave no answer"),
        (&un.unasked, both, &secs),
    ] {
        if !names.is_empty() {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            sys.warn(format!(
                "ZFS: the dump couldn't check these for {what}, as {why}: {}. A restore doesn't bring those back: look for them yourself, and set them by hand after a restore",
                some(&names)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `zfs userspace`'s and `projectspace`'s own output, FreeBSD 15.1.
    #[test]
    fn quotas_are_read_and_files_counted() {
        let (q, n) = space(
            "POSIX Group\t0\t0\t0\t3\nPOSIX Group\t1700\t629145600\t4\t-\nPOSIX User\t0\t0\t0\t3\n\
             POSIX User\t1234\t-\t1000\t2\nPOSIX User\t1500\t524288000\t5\t-\nSMB User\tS-1-5-21-1-2-3-1001\t7\t-\t-\n",
        );
        let q: Vec<String> = q.iter().map(Value::compact).collect();
        assert_eq!(
            q,
            [
                r#"{"type":"group","id":1700,"bytes":629145600,"objects":4}"#,
                r#"{"type":"user","id":1234,"bytes":null,"objects":1000}"#,
                r#"{"type":"user","id":1500,"bytes":524288000,"objects":5}"#,
                r#"{"type":"user","sid":"S-1-5-21-1-2-3-1001","bytes":7,"objects":null}"#,
            ]
        );
        assert_eq!(n, Some(5));
        let (q, n) = space("project\t77\t314572800\t0\t2\nproject\t0\tnone\tnone\t-\n");
        assert_eq!(q.len(), 1);
        assert_eq!((q[0].get_str("type"), q[0].get("id").and_then(Value::as_u64)), (Some("project"), Some(77)));
        assert_eq!(n, None);
    }

    #[test]
    fn delegations_are_read_with_their_dataset() {
        let all = rules(
            "---- Permissions on zroot/quo/kid ------------------------------------\nCreate time permissions:\n\tdestroy\n\
             ---- Permissions on zroot/quo ----------------------------------------\nPermission sets:\n\t@set1 hold,send\n\
             Local permissions:\n\tuser bob compression\nDescendent permissions:\n\tuser alice destroy\n\
             Local+Descendent permissions:\n\tuser (unknown: 1999) send\n\tgroup domain users snapshot,userprop\n\teveryone rename\n",
        );
        assert_eq!(all.len(), 2);
        assert_eq!(all["zroot/quo/kid"][0].compact(), r#"{"scope":"create","permissions":"destroy"}"#);
        let q: Vec<String> = all["zroot/quo"].iter().map(Value::compact).collect();
        assert_eq!(
            q,
            [
                r#"{"scope":"set","name":"@set1","permissions":"hold,send"}"#,
                r#"{"scope":"local","type":"user","name":"bob","permissions":"compression"}"#,
                r#"{"scope":"descendent","type":"user","name":"alice","permissions":"destroy"}"#,
                r#"{"scope":"both","type":"user","id":1999,"permissions":"send"}"#,
                r#"{"scope":"both","type":"group","name":"domain users","permissions":"snapshot,userprop"}"#,
                r#"{"scope":"both","type":"everyone","permissions":"rename"}"#,
            ]
        );
    }

    /// The whole of it: what goes on which dataset, and what is said.
    /// BSD night Z's w15: ZFS 2.4's default quotas came back as 0, unsaid.
    #[test]
    fn default_quotas_are_recorded() {
        let t = crate::testutil::Tree::new("zfs-default-quotas");
        let r = crate::sys::FakeRunner::default().with(
            "zfs get -H -p -t filesystem -o name,property,value defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota",
            "t\tdefaultuserquota\t0\nt\tdefaultgroupquota\t-\nt/a\tdefaultuserquota\t700\nt/a\tdefaultuserobjquota\t5\n",
        );
        let s = Sys::new(t.root(), Box::new(r), true);
        let mut v = crate::json::parse(r#"{"tools": {"datasets": [{"name": "t", "type": "filesystem"}, {"name": "t/a", "type": "filesystem"}]}}"#).unwrap();
        add(&s, &mut v);
        let of = |i: usize| v.arr_at(&["tools", "datasets"])[i].get("default_quotas").map(Value::compact);
        assert_eq!(of(0), None);
        assert_eq!(of(1).as_deref(), Some(r#"[{"property":"defaultuserquota","value":700},{"property":"defaultuserobjquota","value":5}]"#));
    }

    #[test]
    fn a_dataset_gets_its_own_rules_with_numbers() {
        let t = crate::testutil::Tree::new("zfs-rules");
        t.file("/etc/passwd", b"root:*:0:0::/root:/bin/sh\nalice:*:1500:1500::/home/alice:/bin/sh\n");
        const F: &str = "type,name,quota,objquota,objused";
        let r = crate::sys::FakeRunner::default()
            .with("zfs allow p/a", "---- Permissions on p/a ---\nLocal permissions:\n\tuser alice mount\n---- Permissions on p ---\nLocal+Descendent permissions:\n\tuser ghost send\n")
            .with(&format!("zfs userspace -H -p -n -t all -o {F} p"), "POSIX User\t0\t0\t0\t2\n")
            .with(&format!("zfs userspace -H -p -n -t all -o {F} p/a"), "POSIX User\t0\t0\t0\t3\nPOSIX User\t1500\t9\t-\t1\n")
            .with(&format!("zfs projectspace -H -p -o {F} p/a"), "project\t7\t8\t-\t-\n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut v = crate::json::parse(
            r#"{"tools": {"datasets": [{"name": "p", "type": "filesystem", "mounted": "yes"},
                {"name": "p/a", "type": "filesystem", "mounted": "no"},
                {"name": "p/key", "type": "filesystem", "mounted": "no", "keystatus": "unavailable"}]}}"#,
        )
        .unwrap();
        add(&sys, &mut v);
        let d = v.arr_at(&["tools", "datasets"]);
        assert_eq!(d[0].get("quotas"), None);
        assert_eq!(d[0].get("objects"), None);
        assert_eq!(d[0].get("allow").unwrap().compact(), r#"[{"scope":"both","type":"user","name":"ghost","permissions":"send"}]"#);
        assert_eq!(d[1].get("quotas").unwrap().compact(), r#"[{"type":"user","id":1500,"bytes":9,"objects":null},{"type":"project","id":7,"bytes":8,"objects":null}]"#);
        assert_eq!(d[1].get("objects").and_then(Value::as_u64), Some(4));
        assert_eq!(d[1].get("allow").unwrap().compact(), r#"[{"scope":"local","type":"user","name":"alice","permissions":"mount","id":1500}]"#);
        let w = sys.warnings();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].contains(" p/key, whose key isn't loaded") && w[1].contains("names user ghost, whose number"), "{w:?}");
    }

    /// On Linux load sets none of it again, and nothing said so: the dump warns, names
    /// what has any, and records nothing that load would set.
    #[test]
    fn linux_says_what_a_restore_doesnt_bring_back() {
        const F: &str = "type,name,quota,objquota,objused";
        const NONE: &str = "POSIX User\t0\t0\t0\t2\n";
        let t = crate::testutil::Tree::new("zfs-rules-linux");
        let said = |r: crate::sys::FakeRunner| {
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = crate::json::parse(
                r#"{"tools": {"datasets": [{"name": "p", "type": "filesystem"}, {"name": "p/a", "type": "filesystem"},
                    {"name": "p/b", "type": "filesystem"}, {"name": "p/vm", "type": "volume"}]}}"#,
            )
            .unwrap();
            warn_not_kept(&sys, &v);
            sys.warnings()
        };
        let runner = |of_a: &str, allow: &str, defaults: &str| {
            crate::sys::FakeRunner::default()
                .with("zfs allow p/a", allow)
                .with(&format!("zfs userspace -H -p -n -t all -o {F} p"), NONE)
                .with(&format!("zfs userspace -H -p -n -t all -o {F} p/a"), of_a)
                .with("zfs get -H -p -t filesystem -o name,property,value defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota", defaults)
        };
        // None there; a ZFS from before default quotas (2.4) and projects (0.8).
        assert!(said(runner(NONE, "", "")).is_empty());
        const DEFAULTS: &str = "zfs get -H -p -t filesystem -o name,property,value defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";
        let old = |r: crate::sys::FakeRunner| {
            let mut r = r.exits(DEFAULTS, 2);
            r.answers.remove(DEFAULTS);
            for n in ["p", "p/a", "p/b"] {
                r = r.exits(&format!("zfs projectspace -H -p -o {F} {n}"), 2);
            }
            r
        };
        assert!(said(old(runner(NONE, "", ""))).is_empty());
        assert!(said(crate::sys::FakeRunner::default()).is_empty());
        let allow = "---- Permissions on p/a ---\nLocal permissions:\n\tuser alice mount\n";
        let w = said(runner("POSIX User\t1500\t9\t-\t1\n", allow, "p/b\tdefaultuserquota\t700\n"));
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the quotas for users, groups or projects on p/a, p/b ("), "{w:?}");
        assert!(w[0].contains(", nor the permissions on p/a (`zfs allow`), and the dump doesn't record them"), "{w:?}");
        let w = said(runner(NONE, allow, ""));
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the permissions on p/a (`zfs allow`), and"), "{w:?}");
    }
    /// Review, 2026-12-29: what ZFS couldn't say (a key that isn't loaded, a failure, no
    /// time left) was silence, as if there were no quotas; and so was every quota of a ZFS
    /// before 0.7, which knows no `objquota` and failed for that.
    #[test]
    fn linux_says_what_it_couldnt_check() {
        const F: &str = "type,name,quota,objquota,objused";
        let user = |f: &str, n: &str| format!("zfs userspace -H -p -n -t all -o {f} {n}");
        let t = crate::testutil::Tree::new("zfs-rules-unsaid");
        let said = |r: crate::sys::FakeRunner, limit: Duration| {
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = crate::json::parse(
                r#"{"tools": {"datasets": [{"name": "p", "type": "filesystem"}, {"name": "p/a", "type": "filesystem"},
                    {"name": "p/key", "type": "filesystem", "keystatus": "unavailable"}]}}"#,
            )
            .unwrap();
            warn_within(&sys, &v, limit);
            sys.warnings()
        };
        let none = || {
            let r = crate::sys::FakeRunner::default().with("zfs allow p/a", "").with("zfs allow p/key", "");
            ["p", "p/a", "p/key"].iter().fold(r, |r, n| r.with(&user(F, n), "POSIX User\t0\t0\t0\t2\n"))
        };
        let failing = |cmd: &str, status: i32| {
            let mut r = none().exits(cmd, status);
            r.answers.remove(cmd);
            r
        };
        assert!(said(none(), SHORT).is_empty());
        let w = said(failing(&user(F, "p/key"), 1), SHORT);
        assert!(w.len() == 1 && w[0].contains("their key isn't loaded (`zfs load-key`, then dump again): p/key. A restore"), "{w:?}");
        for cmd in [user(F, "p/a"), "zfs allow p/a".into(), format!("zfs projectspace -H -p -o {F} p/a")] {
            let w = said(failing(&cmd, 1).exits(&user("type,name,quota", "p/a"), 1), SHORT);
            assert!(w.len() == 1 && w[0].contains("as `zfs` failed or gave no answer: p/a. A restore"), "{cmd}: {w:?}");
        }
        // ZFS 0.6: asked again without the fields it doesn't know.
        let w = said(failing(&user(F, "p/a"), 2).with(&user("type,name,quota", "p/a"), "POSIX User\t0\tnone\nPOSIX User\t1500\t524288000\n"), SHORT);
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the quotas for users, groups or projects on p/a ("), "{w:?}");
        // No time left.
        let w = said(none(), Duration::ZERO);
        assert!(w.len() == 1 && w[0].contains("as asking all 3 datasets takes more than 0 seconds: p, p/a, p/key. A restore"), "{w:?}");
    }

    /// The limit is for all the commands together: each gets what is left of it.
    #[test]
    fn no_question_runs_past_the_limit() {
        struct Slow(std::rc::Rc<std::cell::RefCell<Vec<Duration>>>);
        impl crate::sys::Runner for Slow {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                None
            }
            fn run_code_within(&self, _: &str, _: &[&str], limit: Duration) -> Option<(String, i32)> {
                self.0.borrow_mut().push(limit);
                let all = Duration::from_millis(80);
                std::thread::sleep(all.min(limit));
                (limit > all).then(|| (String::new(), 0))
            }
        }
        let given = std::rc::Rc::default();
        let t = crate::testutil::Tree::new("zfs-rules-limit");
        let sys = Sys::new(t.root(), Box::new(Slow(std::rc::Rc::clone(&given))), true);
        let mut list: Vec<Value> = (0..50).map(|i| Obj::new().set("name", format!("p{i}")).set("type", "filesystem").build()).collect();
        let (began, limit) = (Instant::now(), Duration::from_millis(300));
        let un = ask(&sys, &mut list, limit);
        assert!(began.elapsed() < limit * 3, "{:?}", began.elapsed());
        let given = given.borrow();
        assert!(given.windows(2).all(|w| w[1] < w[0]) && given[0] <= limit && given.len() < 6, "{given:?}");
        assert!(un.failed.is_empty() && un.unasked.len() > 45 && un.unasked.last().is_some_and(|n| n == "p49"), "{:?}", un.unasked);
    }
}
