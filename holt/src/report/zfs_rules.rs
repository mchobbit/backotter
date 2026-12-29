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

/// The same on Linux (`warn_not_kept`), where it is for a warning alone.
const SHORT: Duration = Duration::from_secs(20);

/// How many datasets a warning names.
const NAMED: usize = 10;

/// The quotas in `zfs userspace -Hpn -t all -o type,name,quota,objquota,objused`
/// (users and groups, by number) or `zfs projectspace -Hp -o` the same
/// (projects): each as {"type": "user", "id": 1500, "bytes": 524288000,
/// "objects": 5}, and a Windows user's or group's with `sid` for `id`.  Also
/// how many files and directories the users own between them, where ZFS
/// counts them (not on a pool without `userobj_accounting`).
fn space(out: &str) -> (Vec<Value>, Option<u64>) {
    let (mut quotas, mut objects) = (Vec::new(), None);
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [ty, name, bytes, objs, used] = f[..] else {
            continue;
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

/// Gives each file system in LIST (`zfs_section`'s `tools.datasets`) its `quotas`,
/// `default_quotas` and `allow`, where it has any, and one that isn't mounted its
/// `objects`: how many files and directories it holds, its own top directory and one of
/// ZFS's own among them.  Which have their key not loaded, so that ZFS can't say, and
/// whether LIMIT was too short.
fn ask(sys: &Sys, list: &mut [Value], limit: Duration) -> (Vec<String>, bool) {
    let began = Instant::now();
    let names: Vec<String> = list.iter().filter_map(|d| d.get_str("name")).map(str::to_string).collect();
    let (mut locked, mut late) = (Vec::new(), false);
    let mut of: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for d in list.iter_mut() {
        let Some(name) = d.get_str("name").map(str::to_string) else {
            continue;
        };
        if began.elapsed() >= limit {
            late = true;
            break;
        }
        // `zfs allow` prints the datasets above with one, so those with none
        // below say it of all.
        if !names.iter().any(|n| n.strip_prefix(&name).is_some_and(|r| r.starts_with('/'))) {
            if let Some(out) = sys.run("zfs", &["allow", &name]) {
                of.extend(rules(&out));
            }
        }
        if d.get_str("type") != Some("filesystem") {
            continue;
        }
        const FIELDS: &str = "type,name,quota,objquota,objused";
        let Some(out) = sys.run("zfs", &["userspace", "-H", "-p", "-n", "-t", "all", "-o", FIELDS, &name]) else {
            if d.get_str("keystatus") == Some("unavailable") {
                locked.push(name);
            }
            continue;
        };
        let (mut quotas, objects) = space(&out);
        if let Some(out) = sys.run("zfs", &["projectspace", "-H", "-p", "-o", FIELDS, &name]) {
            quotas.extend(space(&out).0);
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
    }
    // ZFS 2.4's quotas for whoever has none of their own (an older one knows
    // no such property, and answers nothing).
    const DEFAULTS: &str = "defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";
    let defaults = sys.run("zfs", &["get", "-H", "-p", "-t", "filesystem", "-o", "name,property,value", DEFAULTS]);
    for l in defaults.unwrap_or_default().lines() {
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
    (locked, late)
}

/// `ask` of the datasets in ZFS (`zfs_section`'s), for load, which sets it all again.
pub(crate) fn add(sys: &Sys, zfs: &mut Value) {
    let Some(list) = zfs.at_mut(&["tools", "datasets"]).and_then(Value::as_array_mut) else {
        return;
    };
    let count = list.len();
    let (locked, late) = ask(sys, list, LIMIT);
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
    if late {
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
    // DECISION(zfs-user-quotas-linux): on Linux, quotas for users, groups and projects and what
    // `zfs allow` permits aren't restored, and the dump warns. Alternative: set them again, as on
    // FreeBSD. Default, not asked.
    let mut list = zfs.arr_at(&["tools", "datasets"]).to_vec();
    if list.is_empty() {
        return;
    }
    let (_, late) = ask(sys, &mut list, SHORT);
    let having = |keys: &[&str]| -> Option<String> {
        let has = |d: &&Value| keys.iter().any(|k| !d.arr_at(&[*k]).is_empty());
        let all: Vec<&str> = list.iter().filter(has).filter_map(|d| d.get_str("name")).collect();
        let more = all.len().saturating_sub(NAMED);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        (!all.is_empty()).then(|| format!("{}{more}", all[..all.len().min(NAMED)].join(", ")))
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
    if late {
        sys.warn(format!(
            "ZFS: a restore doesn't bring back quotas for users, groups and projects, nor permissions (`zfs allow`), and asking all {} datasets whether they have any took more than {} seconds, so not all were asked: look yourself, and set them by hand after a restore",
            list.len(),
            SHORT.as_secs()
        ));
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
        // None there, no ZFS tool that answers (an old one, no right to ask), no pool.
        assert!(said(runner(NONE, "", "")).is_empty());
        assert!(said(crate::sys::FakeRunner::default()).is_empty());
        let allow = "---- Permissions on p/a ---\nLocal permissions:\n\tuser alice mount\n";
        let w = said(runner("POSIX User\t1500\t9\t-\t1\n", allow, "p/b\tdefaultuserquota\t700\n"));
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the quotas for users, groups or projects on p/a, p/b ("), "{w:?}");
        assert!(w[0].contains(", nor the permissions on p/a (`zfs allow`), and the dump doesn't record them"), "{w:?}");
        let w = said(runner(NONE, allow, ""));
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the permissions on p/a (`zfs allow`), and"), "{w:?}");
    }
}
