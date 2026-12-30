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

/// The quota that `zfs` prints as TEXT; None for "-", "none" and 0, which all mean that
/// none is set.  (`add_defaults` uses it too.)
fn quota(text: &str) -> Option<u64> {
    text.parse().ok().filter(|n| *n > 0)
}

/// The quotas in `zfs userspace -Hpn -t all -o type,name,quota,objquota,objused`
/// (users and groups, by number) or `zfs projectspace -Hp -o` the same
/// (projects): each as {"type": "user", "id": 1500, "bytes": 524288000,
/// "objects": 5}, and a Windows user's or group's with `sid` for `id`.  Also
/// how many files and directories the users own between them, where ZFS
/// counts them (not on a pool without `userobj_accounting`).  Lines of
/// type, name and quota alone do too: ZFS before 0.7 has no more fields.
fn space(out: &str) -> (Vec<Value>, Option<u64>) {
    // autorewritten
    let mut quotas = Vec::new();
    let mut owned = None;
    for line in out.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let (ty, name, bytes, objects, used) = match fields[..] {
            [ty, name, bytes, objects, used] => (ty, name, bytes, objects, used),
            [ty, name, bytes] => (ty, name, bytes, "-", "-"),
            _ => continue,
        };
        let (kind, is_windows) = match ty {
            "POSIX User" => ("user", false),
            "POSIX Group" => ("group", false),
            "SMB User" => ("user", true),
            "SMB Group" => ("group", true),
            _ if ty.eq_ignore_ascii_case("project") => ("project", false),
            _ => continue,
        };
        // Whether or not the user has a quota.
        if let ("user", Ok(n)) = (kind, used.parse::<u64>()) {
            owned = Some(owned.unwrap_or(0) + n);
        }
        let (bytes, objects) = (quota(bytes), quota(objects));
        if bytes.is_none() && objects.is_none() {
            continue;
        }
        let whose = Obj::new().set("type", kind);
        let whose = match name.parse::<u64>() {
            Ok(id) if !is_windows => whose.set("id", id),
            _ => whose.set("sid", name),
        };
        quotas.push(whose.set("bytes", bytes).set("objects", objects).build());
    }
    (quotas, owned)
}

/// What `zfs allow DATASET` prints of each dataset in it (DATASET and those
/// above it): dataset -> its rules, each {"scope": "local", "type": "user",
/// "name": "alice", "permissions": "create,mount"}.  `scope` is `set` (a set
/// of permissions, whose name is `name`), `create` (for who makes a dataset
/// below it), `local`, `descendent` or `both`; `type` is `user`, `group` or
/// `everyone`.  One it has given up naming, "(unknown: 1500)", has `id`.
fn rules(out: &str) -> BTreeMap<String, Vec<Value>> {
    // autorewritten
    let mut all: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    // Under which headings the line is; "" for none that is known.
    let (mut dataset, mut scope) = ("", "");
    for line in out.lines() {
        if let Some(heading) = line.strip_prefix("---- Permissions on ") {
            dataset = heading.trim_end_matches('-').trim_end();
            scope = "";
        } else if let Some(text) = line.strip_prefix('\t') {
            if dataset.is_empty() || scope.is_empty() {
                continue;
            }
            if let Some(rule) = rule(scope, text) {
                all.entry(dataset.to_string()).or_default().push(rule);
            }
        } else {
            scope = match line.trim() {
                "Permission sets:" => "set",
                "Create time permissions:" => "create",
                "Local permissions:" => "local",
                "Descendent permissions:" => "descendent",
                "Local+Descendent permissions:" => "both",
                _ => "",
            };
        }
    }
    all
}

/// The rule that `zfs allow` prints as TEXT under the heading SCOPE, in the form that
/// `rules` says; None: a line of no known kind.
fn rule(scope: &str, text: &str) -> Option<Value> {
    // autorewritten
    let rule = Obj::new().set("scope", scope);
    let (rule, permissions) = match scope {
        "create" => (rule, text.trim()),
        "set" => {
            let (name, permissions) = text.trim().split_once(' ')?;
            (rule.set("name", name), permissions.trim())
        }
        _ => {
            // (A name may have spaces; permissions can't.)
            let (who, permissions) = text.trim_end().rsplit_once(' ')?;
            let rule = match who.split_once(' ') {
                None if who == "everyone" => rule.set("type", who),
                Some((ty @ ("user" | "group"), name)) => {
                    let id = name
                        .strip_prefix("(unknown: ")
                        .and_then(|rest| rest.strip_suffix(')')?.parse::<u64>().ok());
                    let rule = rule.set("type", ty);
                    match id {
                        Some(id) => rule.set("id", id),
                        None => rule.set("name", name),
                    }
                }
                _ => return None,
            };
            (rule, permissions)
        }
    };
    Some(rule.set("permissions", permissions).build())
}

/// The number of the user or group NAME (TY says which) on this system,
/// which load gives to `zfs allow`: the system it runs on has no such name.
fn number(sys: &Sys, ty: &str, name: &str) -> Option<u64> {
    // autorewritten
    let db = if ty == "user" { "passwd" } else { "group" };
    let find = |text: &str| {
        text.lines()
            .find_map(|line| match line.split(':').collect::<Vec<_>>()[..] {
                [n, _, id, ..] if n == name => id.parse().ok(),
                _ => None,
            })
    };
    let own = sys.read(&format!("/etc/{db}")).and_then(|t| find(&t));
    // (NIS, LDAP.)
    own.or_else(|| find(&sys.run("getent", &[db, name])?))
}

/// Why `ask` has no answer on a dataset.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Why {
    /// Its key isn't loaded, so ZFS can't say what quotas it has.
    Locked,
    /// `zfs` failed, or gave no answer in the time that any command has.
    Failed,
    /// `ask`'s LIMIT was over.
    Late,
}

/// The datasets that `ask` has no answer on, in its list's order: on quotas (file systems
/// alone have those), and on what `zfs allow` permits.
#[derive(Default)]
struct Unsaid {
    quotas: Vec<(String, Why)>,
    allow: Vec<(String, Why)>,
}

/// What `zfs` said to a question of `ask`.
enum Said {
    This(String),
    /// This ZFS knows no such command or property (its usage: exit status 2), or no such
    /// field.  For that the status is 255 in every ZFS, as it is for a key that isn't
    /// loaded and for an I/O error, so its words tell (0.6.5 to 2.4, tried on 2.3 and 2.4).
    Unknown,
    Failed,
    /// The limit was over before the question, or while it ran.
    Late,
    /// A test's runner that hasn't been told.
    Untold,
}

impl Said {
    /// The answer, "" where there is none; and why there is none, unless that is as good
    /// as an answer: a ZFS that doesn't know a thing has none of it set.
    fn or_why(self) -> (String, Option<Why>) {
        match self {
            Self::This(out) => (out, None),
            Self::Failed => (String::new(), Some(Why::Failed)),
            Self::Late => (String::new(), Some(Why::Late)),
            Self::Unknown | Self::Untold => (String::new(), None),
        }
    }
}

/// `zfs`, for questions that may take LIMIT between them, from BEGAN on.
struct Zfs<'a> {
    sys: &'a Sys,
    began: Instant,
    limit: Duration,
}

impl Zfs<'_> {
    /// What `zfs` says to QUESTION, words with a space between them, and then MORE, each an
    /// argument as it is, in what is left of the limit.  Once that is over nothing is run:
    /// each question after a `Late` one is `Late` too.
    fn says(&self, question: &str, more: &[&str]) -> Said {
        // autorewritten
        let left = self.limit.saturating_sub(self.began.elapsed());
        if left.is_zero() {
            return Said::Late;
        }
        let args: Vec<&str> = question.split(' ').chain(more.iter().copied()).collect();
        match self.sys.run_code_within("zfs", &args, left) {
            Ok((out, _, 0)) => Said::This(out),
            Ok((_, _, 2)) => Said::Unknown,
            Ok((_, err, _)) if err.contains("invalid type '") => Said::Unknown,
            Err(false) => Said::Untold,
            Err(true) if self.began.elapsed() >= self.limit => Said::Late,
            Ok(_) | Err(true) => Said::Failed,
        }
    }
}

/// ZFS 2.4's quotas for whoever has none of their own.
const DEFAULTS: &str = "defaultuserquota,defaultgroupquota,defaultprojectquota,\
                        defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";

/// Gives each file system in LIST (`zfs_section`'s `tools.datasets`) its `quotas`,
/// `default_quotas` and `allow`, where it has any, and one that isn't mounted its
/// `objects`: how many files and directories it holds, its own top directory and one of
/// ZFS's own among them.  No command runs past LIMIT, which is for all of them.
fn ask(sys: &Sys, list: &mut [Value], limit: Duration) -> Unsaid {
    // autorewritten
    let began = Instant::now();
    let zfs = Zfs { sys, began, limit };
    // First, as one question asks it of all.
    let get = "get -H -p -t filesystem -o name,property,value";
    let (defaults, no_defaults) = zfs.says(get, &[DEFAULTS]).or_why();

    let name = |d: &Value| d.get_str("name").unwrap_or_default().to_string();
    let names: Vec<String> = list.iter().map(name).collect();
    let is_in = |name: &str, top: &str| {
        name.strip_prefix(top)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut unsaid = Unsaid::default();
    let mut allowed = BTreeMap::new();
    // `zfs allow` prints the datasets above with one, so those with none below say it of
    // all.  These, each with why it said nothing.
    let mut asked: Vec<(&str, Option<Why>)> = Vec::new();
    for (d, name) in list.iter_mut().zip(&names) {
        if names.iter().filter(|n| is_in(n, name)).count() == 1 {
            let (out, why) = zfs.says("allow", &[name]).or_why();
            allowed.extend(rules(&out));
            asked.push((name, why));
        }
        if d.get_str("type") == Some("filesystem") {
            let why = add_quotas(&zfs, d, name).or(no_defaults);
            unsaid.quotas.extend(why.map(|why| (name.clone(), why)));
        }
    }
    // Where one of these said nothing, those above it aren't known either, unless another
    // said it.
    let no_rules = |top: &String| {
        let below = asked.iter().filter(|(name, _)| is_in(name, top));
        let whys: Option<Vec<Why>> = below.map(|(_, why)| *why).collect();
        // (None as soon as one of them did say it.)
        Some((top.clone(), *whys?.last()?))
    };
    unsaid.allow = names.iter().filter_map(no_rules).collect();

    add_defaults(list, &defaults);
    for (d, name) in list.iter_mut().zip(&names) {
        if let Some(rules) = allowed.remove(name) {
            append(d, "allow", rules);
        }
    }
    unsaid
}

/// Gives the file system D, whose name is NAME, its `quotas` and `objects` as `ask` says.
/// Returns why ZFS didn't say all its quotas, if it didn't.
fn add_quotas(zfs: &Zfs<'_>, d: &mut Value, name: &str) -> Option<Why> {
    // autorewritten
    const FIELDS: &str = "type,name,quota,objquota,objused";
    let users = |fields: &str| zfs.says("userspace -H -p -n -t all -o", &[fields, name]);
    let mut said = users(FIELDS);
    // (Only then: after a failure that has gone, the answer would lack the quotas on
    // the number of files, and nothing would say so.)
    if matches!(said, Said::Unknown) {
        said = users("type,name,quota");
    }
    let out = match said {
        Said::This(out) => out,
        Said::Late => return Some(Why::Late),
        _ if d.get_str("keystatus") == Some("unavailable") => return Some(Why::Locked),
        Said::Failed | Said::Unknown => return Some(Why::Failed),
        Said::Untold => return None,
    };
    let (mut quotas, objects) = space(&out);
    // (ZFS before 0.8 has no projects.)
    let projects = zfs.says("projectspace -H -p -o", &[FIELDS, name]);
    let (out, why) = projects.or_why();
    quotas.extend(space(&out).0);
    if !quotas.is_empty() {
        append(d, "quotas", quotas);
    }
    if let (Some("no"), Some(n)) = (d.get_str("mounted"), objects) {
        append(d, "objects", n);
    }
    why
}

/// Gives the datasets in LIST the `default_quotas` that OUT, `zfs get`'s answer on
/// `DEFAULTS`, has for them.
fn add_defaults(list: &mut [Value], out: &str) {
    // autorewritten
    for line in out.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, property, value] = fields[..] else {
            continue;
        };
        let Some(value) = quota(value) else {
            continue;
        };
        let Some(d) = list.iter_mut().find(|d| d.get_str("name") == Some(name)) else {
            continue;
        };
        let one = Obj::new().set("property", property).set("value", value);
        if let Some(Value::Arr(all)) = d.get_mut("default_quotas") {
            all.push(one.build());
        } else {
            append(d, "default_quotas", vec![one]);
        }
    }
}

/// Adds KEY at the end of the object D.  Not `Value::put`: a KEY that D came with stays
/// as it is, and stays the one that is found.
fn append(d: &mut Value, key: &str, v: impl Into<Value>) {
    if let Value::Obj(d) = d {
        d.push((key.to_string(), v.into()));
    }
}

/// ALL in words, for a warning: at most `NAMED` of them, and how many more there are.
fn some(all: &[&str]) -> String {
    let named = all[..all.len().min(NAMED)].join(", ");
    match all.len().saturating_sub(NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// The names of those in ALL, a list of `Unsaid`'s, that are there for WHY.
fn unsaid_for(all: &[(String, Why)], why: Why) -> Vec<&str> {
    let of = all.iter().filter(|(_, w)| *w == why);
    of.map(|(name, _)| name.as_str()).collect()
}

/// Warnings on the datasets that `ask` couldn't say for WHY, in words REASON: one on those
/// where it is both the quotas and the permissions, and one on each of the two alone.
fn warn_unsaid(sys: &Sys, unsaid: &Unsaid, why: Why, reason: &str) {
    // autorewritten
    let mut quotas = unsaid_for(&unsaid.quotas, why);
    let allow = unsaid_for(&unsaid.allow, why);
    let (both, allow): (Vec<&str>, Vec<&str>) =
        allow.into_iter().partition(|name| quotas.contains(name));
    quotas.retain(|name| !both.contains(name));
    for (names, what) in [
        (
            both,
            "quotas for users, groups and projects, or for permissions (`zfs allow`)",
        ),
        (quotas, "quotas for users, groups and projects"),
        (allow, "permissions (`zfs allow`)"),
    ] {
        if !names.is_empty() {
            sys.warn(format!(
                "ZFS: the dump couldn't check these for {what}, as {reason}: {}. \
                 A restore doesn't bring those back: \
                 look for them yourself, and set them by hand after a restore",
                some(&names)
            ));
        }
    }
}

/// `warn_unsaid`'s REASON for `Why::Failed`.
const FAILED: &str = "`zfs` failed or gave no answer";

/// `ask` of the datasets in ZFS (`zfs_section`'s), for load, which sets it all again.
pub(crate) fn add(sys: &Sys, zfs: &mut Value) {
    // autorewritten
    let datasets = zfs.at_mut(&["tools", "datasets"]);
    let Some(list) = datasets.and_then(Value::as_array_mut) else {
        return;
    };
    let unsaid = ask(sys, list, LIMIT);
    let unknown = add_numbers(sys, list);

    let mut whys = unsaid.quotas.iter().chain(&unsaid.allow);
    if whys.any(|(_, why)| *why == Why::Late) {
        sys.warn(format!(
            "ZFS: the quotas for users, groups and projects and what `zfs allow` permits \
             aren't all recorded: the {} datasets took more than {} minutes to ask; \
             set the missing ones by hand after a restore",
            list.len(),
            LIMIT.as_secs() / 60
        ));
    }
    let locked = unsaid_for(&unsaid.quotas, Why::Locked);
    if !locked.is_empty() {
        sys.warn(format!(
            "ZFS: any quotas for users, groups and projects aren't recorded for {}, \
             whose key isn't loaded: `zfs load-key` and dump again to have them",
            locked.join(", ")
        ));
    }
    warn_unsaid(sys, &unsaid, Why::Failed, FAILED);
    if !unknown.is_empty() {
        sys.warn(format!(
            "ZFS: `zfs allow` names {}, whose number this system can't tell: \
             bko-holt load leaves that permission out",
            unknown.join(", ")
        ));
    }
}

/// Gives each rule in the `allow` of LIST's datasets that names a user or a group their
/// `id`.  Returns those whose number this system can't tell, each once: "user alice".
fn add_numbers(sys: &Sys, list: &mut [Value]) -> Vec<String> {
    // autorewritten
    let mut unknown = Vec::new();
    let allows = list.iter_mut().filter_map(|d| d.get_mut("allow"));
    for rule in allows.filter_map(Value::as_array_mut).flatten() {
        let (Some(ty), Some(name)) = (rule.get_str("type"), rule.get_str("name")) else {
            continue;
        };
        if let Some(id) = number(sys, ty, name) {
            rule.put("id", id);
            continue;
        }
        let who = format!("{ty} {name}");
        if !unknown.contains(&who) {
            unknown.push(who);
        }
    }
    unknown
}

/// A warning on what ZFS (`zfs_section`'s) has of all that on Linux, where load sets none
/// of it again (docs/audit-ledger.md, r2fields-3).  The dump doesn't have it either:
/// load would set what it finds there.
pub(super) fn warn_not_kept(sys: &Sys, zfs: &Value) {
    warn_within(sys, zfs, SHORT);
}

/// `warn_not_kept`, its questions within LIMIT.
fn warn_within(sys: &Sys, zfs: &Value, limit: Duration) {
    // autorewritten
    // DECISION(zfs-user-quotas-linux): on Linux, quotas for users, groups and projects and what
    // `zfs allow` permits aren't restored, and the dump warns. Alternative: set them again, as on
    // FreeBSD. Default, not asked.
    let mut list = zfs.arr_at(&["tools", "datasets"]).to_vec();
    if list.is_empty() {
        return;
    }
    let unsaid = ask(sys, &mut list, limit);
    // The datasets that have something under one of KEYS, in words.
    let having = |keys: &[&str]| {
        let has = |d: &&Value| keys.iter().any(|key| !d.arr_at(&[*key]).is_empty());
        let with = list.iter().filter(has);
        let names: Vec<&str> = with.filter_map(|d| d.get_str("name")).collect();
        (!names.is_empty()).then(|| some(&names))
    };
    let mut lost = Vec::new();
    if let Some(on) = having(&["quotas", "default_quotas"]) {
        lost.push(format!(
            "the quotas for users, groups or projects on {on} \
             (`zfs userspace`, `zfs groupspace`, `zfs projectspace`; \
             ZFS 2.4: `zfs get defaultuserquota`, and the like)"
        ));
    }
    if let Some(on) = having(&["allow"]) {
        lost.push(format!("the permissions on {on} (`zfs allow`)"));
    }
    if !lost.is_empty() {
        sys.warn(format!(
            "ZFS: a restore doesn't bring back {}, and the dump doesn't record them: \
             note them now, and set them by hand after a restore",
            lost.join(", nor ")
        ));
    }
    let locked = "their key isn't loaded (`zfs load-key`, then dump again)";
    let late = format!(
        "asking all {} datasets takes more than {} seconds",
        list.len(),
        limit.as_secs()
    );
    warn_unsaid(sys, &unsaid, Why::Locked, locked);
    warn_unsaid(sys, &unsaid, Why::Failed, FAILED);
    warn_unsaid(sys, &unsaid, Why::Late, &late);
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
        for cmd in [user(F, "p/a"), format!("zfs projectspace -H -p -o {F} p/a")] {
            let w = said(failing(&cmd, 1).exits(&user("type,name,quota", "p/a"), 1), SHORT);
            assert!(w.len() == 1 && w[0].contains("as `zfs` failed or gave no answer: p/a. A restore"), "{cmd}: {w:?}");
        }
        // ZFS 0.6: asked again without the fields it doesn't know.
        let mut r = failing(&user(F, "p/a"), 255).with(&user("type,name,quota", "p/a"), "POSIX User\t0\tnone\nPOSIX User\t1500\t524288000\n");
        r.errs.insert(user(F, "p/a"), "invalid type 'objquota' for '-o' option\n".into());
        let w = said(r, SHORT);
        assert!(w.len() == 1 && w[0].starts_with("ZFS: a restore doesn't bring back the quotas for users, groups or projects on p/a ("), "{w:?}");
        // No time left.
        let w = said(none(), Duration::ZERO);
        assert!(w.len() == 1 && w[0].contains("as asking all 3 datasets takes more than 0 seconds: p, p/a, p/key. A restore"), "{w:?}");
    }

    /// Second review, 2026-12-29, on Linux and on `FreeBSD`: a failure is told from a field
    /// that ZFS doesn't know, is said once for a dataset, and never for quotas on a volume.
    #[test]
    fn a_failure_is_said_once_and_of_what_it_is() {
        const F: &str = "type,name,quota,objquota,objused";
        const DEFAULTS: &str = "zfs get -H -p -t filesystem -o name,property,value defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";
        const QUOTAS: &str = "couldn't check these for quotas for users, groups and projects, as `zfs` failed or gave no answer: ";
        const PERMS: &str = "couldn't check these for permissions (`zfs allow`), as `zfs` failed or gave no answer: ";
        const BOTH: &str = "couldn't check these for quotas for users, groups and projects, or for permissions (`zfs allow`), as `zfs` failed or gave no answer: ";
        let user = |f: &str, n: &str| format!("zfs userspace -H -p -n -t all -o {f} {n}");
        let t = crate::testutil::Tree::new("zfs-rules-failures");
        // FAILS, each with the status and standard error that ZFS 2.3 gives.
        let said = |linux: bool, fails: &[&str]| {
            let mut r = crate::sys::FakeRunner::default().with("zfs allow p/a", "").with("zfs allow p/key", "").with("zfs allow p/vm", "").with(DEFAULTS, "");
            for n in ["p", "p/a"] {
                // (Asked again without them, it answers: one failure that has gone.)
                r = r.with(&user(F, n), "POSIX User\t0\t0\t0\t2\n").with(&user("type,name,quota", n), "POSIX User\t1500\t9\n");
            }
            r = r.exits(&user(F, "p/key"), 255);
            for f in fails {
                r.answers.remove(*f);
                r = r.exits(f, 255);
                r.errs.insert((*f).into(), "cannot open 'p': I/O error\n".into());
            }
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut v = crate::json::parse(
                r#"{"tools": {"datasets": [{"name": "p", "type": "filesystem"}, {"name": "p/a", "type": "filesystem"},
                    {"name": "p/key", "type": "filesystem", "keystatus": "unavailable"}, {"name": "p/vm", "type": "volume"}]}}"#,
            )
            .unwrap();
            if linux { warn_not_kept(&sys, &v) } else { add(&sys, &mut v) }
            // The locked one is always said, once, in the words of each.
            let (key, rest): (Vec<_>, Vec<_>) = sys.warnings().into_iter().partition(|w| w.contains("key isn't loaded"));
            assert!(key.len() == 1 && key[0].contains("p/key") && !key[0].contains("p/a"), "{key:?}");
            rest
        };
        for linux in [true, false] {
            let one = |fails: &[&str], what: &str, names: &str| {
                let w = said(linux, fails);
                assert!(w.len() == 1 && w[0].contains(&format!("{what}{names}. A restore doesn't bring those back: look for them yourself")), "{linux} {fails:?}: {w:?}");
            };
            assert_eq!(said(linux, &[]), [""; 0]);
            // Not asked again: the object quotas would be left out without a word.
            one(&[&user(F, "p/a")], QUOTAS, "p/a");
            one(&[&format!("zfs projectspace -H -p -o {F} p/a")], QUOTAS, "p/a");
            // No volume, and not the locked one, which has been said.
            one(&[DEFAULTS], QUOTAS, "p, p/a");
            // `zfs allow` of a dataset says those above it too: p's have been said by another's.
            one(&["zfs allow p/vm"], PERMS, "p/vm");
            one(&["zfs allow p/a", "zfs allow p/key", "zfs allow p/vm"], PERMS, "p, p/a, p/key, p/vm");
            one(&["zfs allow p/a", &user(F, "p/a")], BOTH, "p/a");
        }
    }

    /// The limit is for all the commands together: each gets what is left of it.
    #[test]
    fn no_question_runs_past_the_limit() {
        struct Slow(std::rc::Rc<std::cell::RefCell<Vec<Duration>>>);
        impl crate::sys::Runner for Slow {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                None
            }
            fn run_code_within(&self, _: &str, _: &[&str], limit: Duration) -> Option<(String, String, i32)> {
                self.0.borrow_mut().push(limit);
                let all = Duration::from_millis(80);
                std::thread::sleep(all.min(limit));
                (limit > all).then(|| (String::new(), String::new(), 0))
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
        for un in [un.quotas, un.allow] {
            assert!(un.len() > 45 && un.last().is_some_and(|(n, _)| n == "p49") && un.iter().all(|(_, why)| *why == Why::Late), "{un:?}");
        }
    }
}
