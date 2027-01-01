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
    use crate::json::{Obj, Value};
    use crate::sys::Sys;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::time::Duration;

    /// What the fake `zfs` does when it's asked.
    #[derive(Clone, Copy)]
    enum Does {
        /// Prints this and exits with 0.
        Says(&'static str),
        /// Exits with this status and says this on standard error.
        Exits(i32, &'static str),
        /// Gives no answer, at once.
        Dies,
        /// Gives no answer in the time it has.
        Hangs,
        /// Prints this and exits with 0, just after the time it has.
        SaysLate(&'static str),
    }
    use Does::{Dies, Exits, Hangs, Says, SaysLate};

    /// The questions asked, and the time each was given.
    type Asked = Rc<RefCell<Vec<(String, Duration)>>>;

    /// A runner for `zfs` and `getent`: a question that isn't in `does` is one it hasn't
    /// been told of.  A question is its words with `|` between them.
    #[derive(Default)]
    struct Fake {
        does: BTreeMap<String, Does>,
        asked: Asked,
    }

    impl crate::sys::Runner for Fake {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            let question = [&[prog], args].concat().join("|");
            self.asked
                .borrow_mut()
                .push((question.clone(), Duration::ZERO));
            match self.does.get(&question) {
                Some(Says(out)) => Some((*out).to_string()),
                _ => None,
            }
        }

        fn run_code_within(
            &self,
            prog: &str,
            args: &[&str],
            limit: Duration,
        ) -> Option<(String, String, i32)> {
            let question = [&[prog], args].concat().join("|");
            self.asked.borrow_mut().push((question.clone(), limit));
            let noise = "zfs: invalid type 'noise'\n".to_string();
            match *self.does.get(&question)? {
                Says(out) => Some((out.into(), noise, 0)),
                // (What it printed before it failed is no answer.)
                Exits(status, err) => {
                    let part = "POSIX User\t66\t66\t66\t66\n---- Permissions on p ---\nLocal permissions:\n\tuser mallory mount\np\tdefaultuserquota\t66\n";
                    Some((part.into(), err.into(), status))
                }
                Dies => None,
                Hangs => {
                    std::thread::sleep(limit);
                    None
                }
                SaysLate(out) => {
                    std::thread::sleep(limit);
                    Some((out.into(), noise, 0))
                }
            }
        }

        fn no_answer_fails(&self, prog: &str, args: &[&str]) -> bool {
            self.does.contains_key(&[&[prog], args].concat().join("|"))
        }

        fn time_limit(&self) -> Duration {
            Duration::from_secs(3600)
        }
    }

    const GET: &str = "zfs|get|-H|-p|-t|filesystem|-o|name,property,value|defaultuserquota,defaultgroupquota,defaultprojectquota,defaultuserobjquota,defaultgroupobjquota,defaultprojectobjquota";
    /// Each question on a dataset as a test names it, and as it is before the dataset.
    const QUESTIONS: [(&str, &str); 4] = [
        ("allow", "zfs|allow|"),
        (
            "users",
            "zfs|userspace|-H|-p|-n|-t|all|-o|type,name,quota,objquota,objused|",
        ),
        ("few", "zfs|userspace|-H|-p|-n|-t|all|-o|type,name,quota|"),
        (
            "projects",
            "zfs|projectspace|-H|-p|-o|type,name,quota,objquota,objused|",
        ),
    ];

    /// The question that a test names "get", "allow p/a" or the like.
    fn question(named: &str) -> String {
        let Some((what, name)) = named.split_once(' ') else {
            return GET.to_string();
        };
        let (_, words) = QUESTIONS.iter().find(|(q, _)| *q == what).unwrap();
        format!("{words}{name}")
    }

    /// `question` the other way round; any other command stays as it is.
    fn name_of(question: &str) -> String {
        if question == GET {
            return "get".into();
        }
        let named = |(what, words): &(&str, &str)| {
            Some(format!("{what} {}", question.strip_prefix(words)?))
        };
        QUESTIONS
            .iter()
            .find_map(named)
            .unwrap_or_else(|| question.to_string())
    }

    /// A system where `zfs` does DOES, and what it's asked.
    fn system(tree: &Tree, does: &[(&str, Does)]) -> (Sys, Asked) {
        let asked = Asked::default();
        let does = does.iter().map(|(q, does)| (question(q), *does)).collect();
        let fake = Fake {
            does,
            asked: Rc::clone(&asked),
        };
        (Sys::new(tree.root(), Box::new(fake), true), asked)
    }

    fn names(asked: &Asked) -> String {
        let all: Vec<String> = asked.borrow().iter().map(|(q, _)| name_of(q)).collect();
        all.join(", ")
    }

    fn list(json: &str) -> Vec<Value> {
        crate::json::parse(json)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }

    /// File systems by these names, mounted.
    fn file_systems(names: &[&str]) -> Vec<Value> {
        let one = |n: &&str| Obj::new().set("name", *n).set("type", "filesystem").build();
        names.iter().map(one).collect()
    }

    fn compact(list: &[Value]) -> String {
        list.iter()
            .map(Value::compact)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// "p Failed, p/a Late".
    fn whys(unsaid: &[(String, Why)]) -> String {
        unsaid
            .iter()
            .map(|(n, why)| format!("{n} {why:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// LIST under tools.datasets, as `add` and `warn_not_kept` take it.
    fn section(list: Vec<Value>) -> Value {
        Obj::new()
            .set("tools", Obj::new().set("datasets", list))
            .build()
    }

    /// `zfs userspace`'s and `projectspace`'s own output (FreeBSD 15.1), and odd ones.
    #[test]
    fn quotas_are_told_and_files_counted() {
        for (out, quotas, owned) in [
            ("", "", None),
            (
                "POSIX Group\t0\t0\t0\t3\nPOSIX Group\t1700\t629145600\t4\t-\nPOSIX User\t0\t0\t0\t3\n\
                 POSIX User\t1234\t-\t1000\t2\nPOSIX User\t1500\t524288000\t5\t-\n",
                r#"{"type":"group","id":1700,"bytes":629145600,"objects":4}
{"type":"user","id":1234,"bytes":null,"objects":1000}
{"type":"user","id":1500,"bytes":524288000,"objects":5}"#,
                Some(5),
            ),
            // Windows' are never by number, and their users' files count too.
            (
                "SMB User\tS-1-5-21-1001\t7\t-\t40\nSMB Group\t1002\t-\t8\t100\nPOSIX User\t1\tnone\tnone\t2\n",
                r#"{"type":"user","sid":"S-1-5-21-1001","bytes":7,"objects":null}
{"type":"group","sid":"1002","bytes":null,"objects":8}"#,
                Some(42),
            ),
            // One that ZFS gives by name after all.
            (
                "POSIX User\talice\t7\t-\t-\n",
                r#"{"type":"user","sid":"alice","bytes":7,"objects":null}"#,
                None,
            ),
            // Projects' files are their users' as well.
            (
                "project\t77\t314572800\t0\t2\nPROJECT\t78\t-\t1\t2\nProject\t0\tnone\tnone\t-\n",
                r#"{"type":"project","id":77,"bytes":314572800,"objects":null}
{"type":"project","id":78,"bytes":null,"objects":1}"#,
                None,
            ),
            // ZFS before 0.7.
            (
                "POSIX User\t0\tnone\nPOSIX User\t1500\t9\r\nPOSIX Group\t0\t0\n",
                r#"{"type":"user","id":1500,"bytes":9,"objects":null}"#,
                None,
            ),
            ("POSIX User\t5\t0\t0\t0\n", "", Some(0)),
            // The largest number there is, and one more.
            (
                "POSIX User\t18446744073709551615\t18446744073709551615\t18446744073709551616\t-\n",
                r#"{"type":"user","id":18446744073709551615,"bytes":18446744073709551615,"objects":null}"#,
                None,
            ),
            // No such lines.
            (
                "\nTYPE\tNAME\tQUOTA\nPOSIX User\t1\nPOSIX User\t1\t2\t3\nPOSIX User\t1\t2\t3\t4\t5\n\
                 posix user\t1\t2\t3\t4\nPOSIX User \t1\t2\t3\t4\nprojects\t1\t2\t3\t4\nPOSIX User 1 2 3 4\n",
                "",
                None,
            ),
        ] {
            let (found, n) = space(out);
            assert_eq!((&*compact(&found), n), (quotas, owned), "{out:?}");
        }
    }

    #[test]
    fn delegations_are_told_with_their_dataset() {
        const P: &str = "---- Permissions on p ---\n";
        for (head, out, want) in [
            ("", "", ""),
            (
                "",
                "---- Permissions on zroot/quo/kid ------------------------------------\nCreate time permissions:\n\tdestroy\n\
                 ---- Permissions on zroot/quo ----------------------------------------\nPermission sets:\n\t@set1 hold,send\n\
                 Local permissions:\n\tuser bob compression\nDescendent permissions:\n\tuser alice destroy\n\
                 Local+Descendent permissions:\n\tuser (unknown: 1999) send\n\tgroup domain users snapshot,userprop\n\teveryone rename\n",
                r#"zroot/quo {"scope":"set","name":"@set1","permissions":"hold,send"}
zroot/quo {"scope":"local","type":"user","name":"bob","permissions":"compression"}
zroot/quo {"scope":"descendent","type":"user","name":"alice","permissions":"destroy"}
zroot/quo {"scope":"both","type":"user","id":1999,"permissions":"send"}
zroot/quo {"scope":"both","type":"group","name":"domain users","permissions":"snapshot,userprop"}
zroot/quo {"scope":"both","type":"everyone","permissions":"rename"}
zroot/quo/kid {"scope":"create","permissions":"destroy"}"#,
            ),
            // Headings: none, one without a name, with odd names, of a dataset for the
            // second time.
            ("", "Local permissions:\n\tuser bob mount\n", ""),
            (
                "",
                "---- Permissions on ------\nLocal permissions:\n\tuser bob mount\n",
                "",
            ),
            (
                "",
                "---- Permissions on p/my data-1- ---\nCreate time permissions:\n\ta\n---- Permissions on p/long \nCreate time permissions:\n\tb\n\
                 ---- Permissions on p/my data-1- ---\nCreate time permissions:\n\tc\n",
                r#"p/long {"scope":"create","permissions":"b"}
p/my data-1- {"scope":"create","permissions":"a"}
p/my data-1- {"scope":"create","permissions":"c"}"#,
            ),
            // What isn't under a heading that is known is left out: at the start, after
            // another heading, and after another dataset's.
            (P, "\tuser bob mount\n", ""),
            (
                P,
                "Local permissions:\nSpecial permissions:\n\tuser bob mount\n",
                "",
            ),
            (P, "Local permissions:\n\n\tuser bob mount\n", ""),
            (
                P,
                "Local permissions:\n---- Permissions on q ---\n\tuser bob mount\n",
                "",
            ),
            (P, "local permissions:\n\tuser bob mount\n", ""),
            (
                P,
                "  Local permissions:  \n\tuser bob mount\n",
                r#"p {"scope":"local","type":"user","name":"bob","permissions":"mount"}"#,
            ),
            // Spaces.
            (
                P,
                "Create time permissions:\n\t mount,create \n",
                r#"p {"scope":"create","permissions":"mount,create"}"#,
            ),
            (
                P,
                "Create time permissions:\n\tmount create\n",
                r#"p {"scope":"create","permissions":"mount create"}"#,
            ),
            (
                P,
                "Create time permissions:\n\t\n",
                r#"p {"scope":"create","permissions":""}"#,
            ),
            (
                P,
                "Permission sets:\n\t @s  hold send \n",
                r#"p {"scope":"set","name":"@s","permissions":"hold send"}"#,
            ),
            (
                P,
                "Permission sets:\n\t@s\n\t@t send\n",
                r#"p {"scope":"set","name":"@t","permissions":"send"}"#,
            ),
            (
                P,
                "Local permissions:\n\tgroup a b  c mount \n",
                r#"p {"scope":"local","type":"group","name":"a b  c","permissions":"mount"}"#,
            ),
            // Whose: nobody's, or a kind that isn't known.
            (
                P,
                "Local permissions:\n\tmount\n\tuser mount\n\teveryone\n\teveryone else mount\n\trole a mount\n\t user a mount\n\tUser a mount\n",
                "",
            ),
            // Numbers, and what only looks like one.
            (
                P,
                "Local permissions:\n\tgroup (unknown: 7) a\n\tuser (unknown: x) b\n\tuser (unknown: 7 c\n\tuser unknown: 7) d\n\tuser 7 e\n",
                r#"p {"scope":"local","type":"group","id":7,"permissions":"a"}
p {"scope":"local","type":"user","name":"(unknown: x)","permissions":"b"}
p {"scope":"local","type":"user","name":"(unknown: 7","permissions":"c"}
p {"scope":"local","type":"user","name":"unknown: 7)","permissions":"d"}
p {"scope":"local","type":"user","name":"7","permissions":"e"}"#,
            ),
        ] {
            let all = rules(&format!("{head}{out}"));
            let lines = all
                .iter()
                .flat_map(|(ds, rules)| rules.iter().map(move |r| format!("{ds} {}", r.compact())));
            assert_eq!(lines.collect::<Vec<_>>().join("\n"), want, "{out:?}");
            assert!(all.values().all(|rules| !rules.is_empty()), "{out:?}");
        }
    }

    /// The system's own files first, then `getent`, once and only where they don't tell.
    #[test]
    fn a_number_is_looked_up_by_name() {
        let t = Tree::new("zfs-rules-number");
        t.file(
            "/etc/passwd",
            "root:*:0:0::/root:/bin/sh\nal:*:1:9\nalice:*:1500:1600::/home/alice:/bin/sh\nalice:*:1501:1600\n\
             odd:*:x:5\nodd:*:7:5\nshort:*\nbad:*:-1:5\nldap:*::\n",
        );
        t.file(
            "/etc/group",
            "wheel:*:0:root\nalice:*:1700:\nstaff:*:20:root,alice\n",
        );
        let bare = Tree::new("zfs-rules-nofiles");
        for (tree, ty, name, id, getent) in [
            (&t, "user", "alice", Some(1500), false),
            (&t, "group", "alice", Some(1700), false),
            (&t, "group", "staff", Some(20), false),
            (&t, "user", "root", Some(0), false),
            // A line without a number is passed over.
            (&t, "user", "odd", Some(7), false),
            (&t, "user", "short", None, true),
            (&t, "user", "bad", None, true),
            (&t, "user", "ldap", Some(3000), true),
            (&t, "group", "ldap", Some(4000), true),
            (&t, "user", "lic", None, true),
            (&t, "user", "Alice", None, true),
            (&t, "user", "", None, true),
            // `getent` tells of another, or of nobody.
            (&t, "user", "other", None, true),
            (&bare, "user", "alice", None, true),
            (&bare, "group", "ldap", Some(4000), true),
        ] {
            let asked = Asked::default();
            let does = [
                ("getent|passwd|ldap", Says("ldap:*:3000:3000::/:/bin/sh\n")),
                ("getent|group|ldap", Says("other:*:1:\nldap:*:4000:\n")),
                (
                    "getent|passwd|other",
                    Says("another:*:5000:5000::/:/bin/sh\n"),
                ),
            ];
            let does = does.map(|(q, does)| (q.to_string(), does)).into();
            let fake = Fake {
                does,
                asked: Rc::clone(&asked),
            };
            let sys = Sys::new(tree.root(), Box::new(fake), true);
            assert_eq!(number(&sys, ty, name), id, "{ty} {name}");
            let db = if ty == "user" { "passwd" } else { "group" };
            let want = if getent {
                format!("getent|{db}|{name}")
            } else {
                String::new()
            };
            assert_eq!(names(&asked), want, "{ty} {name}");
        }
    }

    /// Each question, once, on what it's for: `zfs allow` on datasets with none below
    /// them, the others on file systems.
    #[test]
    fn the_questions_and_their_order() {
        let t = Tree::new("zfs-rules-order");
        for (datasets, want) in [
            ("[]", "get"),
            (
                r#"[{"name": "p", "type": "filesystem"}, {"name": "p/a", "type": "filesystem"}, {"name": "p/a/my x", "type": "filesystem"},
                    {"name": "p/vm", "type": "volume"}, {"name": "pq", "type": "filesystem"}]"#,
                "get, users p, projects p, users p/a, projects p/a, allow p/a/my x, users p/a/my x, projects p/a/my x, \
                 allow p/vm, allow pq, users pq, projects pq",
            ),
            // Listed in another order; one of them twice; without a type, or an odd one.
            (
                r#"[{"name": "p/b", "type": "filesystem"}, {"name": "p"}, {"name": "q", "type": "filesystem"},
                    {"name": "q", "type": ["filesystem"]}, {"name": "r", "type": "FILESYSTEM"}]"#,
                "get, allow p/b, users p/b, projects p/b, users q, projects q, allow r",
            ),
        ] {
            let mut list = list(datasets);
            let names_of = |d: &Value| d.get_str("name").map(str::to_string);
            let all: Vec<String> = list.iter().filter_map(names_of).collect();
            let mut does = vec![("get".to_string(), Says(""))];
            does.extend(
                all.iter()
                    .map(|n| (format!("users {n}"), Says("POSIX User\t0\t0\t0\t2\n"))),
            );
            let does: Vec<(&str, Does)> = does.iter().map(|(q, does)| (&**q, *does)).collect();
            let (sys, asked) = system(&t, &does);
            let before = compact(&list);
            let un = ask(&sys, &mut list, SHORT);
            assert_eq!(names(&asked), want);
            assert_eq!(compact(&list), before);
            assert_eq!((whys(&un.quotas), whys(&un.allow)), Default::default());
        }
    }

    /// What each answer on one file system comes to.
    #[test]
    fn an_answer_or_why_there_is_none() {
        const NO_FIELD: Does = Exits(255, "invalid type 'objquota' for '-o' option\n");
        const NO_IO: Does = Exits(255, "cannot open 'p': I/O error\n");
        const USAGE: Does = Exits(2, "unrecognized command\n");
        const NINE: Does = Says("POSIX User\t5\t9\n");
        const Q: &str = r#","quotas":[{"type":"user","id":5,"bytes":9,"objects":null}]"#;
        let t = Tree::new("zfs-rules-answers");
        let asks = |more: &str| format!("get, allow p, users p{more}");
        let (whole, few) = (asks(", projects p"), asks(", few p"));
        let few_too = asks(", few p, projects p");
        // What `zfs` does; what it was asked; why there is nothing on quotas and on
        // permissions; and what P got.  Then the same of one whose key isn't loaded, if
        // that differs.
        type Row<'a> = (&'a [(&'a str, Does)], &'a str, [&'a str; 2], &'a str);
        let rows: [Row<'_>; 22] = [
            (
                &[("users p", NINE), ("projects p", NO_FIELD)],
                &whole,
                ["", ""],
                Q,
            ),
            (
                &[("allow p", NO_FIELD), ("users p", NINE)],
                &whole,
                ["", ""],
                Q,
            ),
            (&[("users p", NINE)], &whole, ["", ""], Q),
            // Nothing told of: not a failure.
            (&[], &asks(""), ["", ""], ""),
            // `zfs get`.
            (&[("get", USAGE), ("users p", NINE)], &whole, ["", ""], Q),
            (
                &[("get", Exits(1, "invalid type 'x'")), ("users p", NINE)],
                &whole,
                ["", ""],
                Q,
            ),
            (
                &[("get", NO_IO), ("users p", NINE)],
                &whole,
                ["p Failed", ""],
                Q,
            ),
            (
                &[("get", Dies), ("users p", NINE)],
                &whole,
                ["p Failed", ""],
                Q,
            ),
            (&[("get", Dies)], &asks(""), ["p Failed", ""], ""),
            // `zfs allow`.
            (
                &[("allow p", USAGE), ("users p", NINE)],
                &whole,
                ["", ""],
                Q,
            ),
            (
                &[("allow p", NO_IO), ("users p", NINE)],
                &whole,
                ["", "p Failed"],
                Q,
            ),
            (
                &[("allow p", Dies), ("users p", NINE)],
                &whole,
                ["", "p Failed"],
                Q,
            ),
            // `zfs userspace`: asked again only where it doesn't know a field.
            (
                &[("users p", NO_IO), ("few p", NINE)],
                &asks(""),
                ["p Failed", ""],
                "",
            ),
            (
                &[("users p", Exits(1, "")), ("few p", NINE)],
                &asks(""),
                ["p Failed", ""],
                "",
            ),
            (
                &[("users p", Dies), ("few p", NINE)],
                &asks(""),
                ["p Failed", ""],
                "",
            ),
            (
                &[("users p", NO_FIELD), ("few p", NINE)],
                &few_too,
                ["", ""],
                Q,
            ),
            (
                &[("users p", USAGE), ("few p", NINE)],
                &few_too,
                ["", ""],
                Q,
            ),
            (
                &[("users p", NO_FIELD), ("few p", NO_FIELD)],
                &few,
                ["p Failed", ""],
                "",
            ),
            (
                &[("users p", USAGE), ("few p", Dies)],
                &few,
                ["p Failed", ""],
                "",
            ),
            // `zfs projectspace`: the users' quotas are there all the same.
            (
                &[("users p", NINE), ("projects p", USAGE)],
                &whole,
                ["", ""],
                Q,
            ),
            (
                &[("users p", NINE), ("projects p", NO_IO)],
                &whole,
                ["p Failed", ""],
                Q,
            ),
            (
                &[("users p", NINE), ("projects p", Dies)],
                &whole,
                ["p Failed", ""],
                Q,
            ),
        ];
        for (does, want, [quotas, allow], got) in rows {
            for key in ["available", "unavailable"] {
                let case: Vec<String> = does
                    .iter()
                    .map(|(q, does)| match does {
                        Says(_) => format!("{q}: says"),
                        Exits(status, err) => format!("{q}: {status} {err}"),
                        _ => format!("{q}: nothing"),
                    })
                    .collect();
                let case = format!("{case:?} {key}");
                let is = format!(r#"{{"name":"p","type":"filesystem","keystatus":"{key}""#);
                let mut list = list(&format!("[{is}}}]"));
                let (sys, asked) = system(&t, does);
                let un = ask(&sys, &mut list, SHORT);
                assert_eq!(names(&asked), want, "{case}");
                assert_eq!(compact(&list), format!("{is}{got}}}"), "{case}");
                // (Only where `zfs userspace` said nothing is it for the key.)
                let is_locked = key == "unavailable" && !want.ends_with("projects p");
                let quotas = if is_locked { "p Locked" } else { quotas };
                assert_eq!(
                    (&*whys(&un.quotas), &*whys(&un.allow)),
                    (quotas, allow),
                    "{case}"
                );
                assert_eq!(sys.warnings(), [""; 0], "{case}");
            }
        }
    }

    /// A volume has no such quotas: nothing is said of it, even when `zfs get` fails.
    #[test]
    fn a_volume_has_no_quotas_to_miss() {
        let t = Tree::new("zfs-rules-volume");
        let (sys, _asked) = system(&t, &[("get", Exits(255, "cannot open 'p': I/O error\n"))]);
        let mut datasets =
            list(r#"[{"name": "p", "type": "filesystem"}, {"name": "p/vm", "type": "volume"}]"#);
        let unsaid = ask(&sys, &mut datasets, LIMIT);
        assert_eq!(
            (whys(&unsaid.quotas), whys(&unsaid.allow)),
            ("p Failed".to_string(), String::new())
        );
    }

    /// What goes where, and in which order; `objects` only on one that isn't mounted.
    #[test]
    fn each_dataset_gets_its_own() {
        let t = Tree::new("zfs-rules-own");
        let mut datasets = list(
            r#"[{"name": "p", "type": "filesystem", "mounted": "yes"}, {"name": "p/a", "type": "filesystem", "mounted": "no"},
                {"name": "p/b", "type": "filesystem", "mounted": "no"}, {"name": "p/vm", "type": "volume", "mounted": "no"}, {"name": "p/c", "type": "filesystem"}]"#,
        );
        let (sys, _) = system(
            &t,
            &[
                (
                    "get",
                    Says(
                        "p\tdefaultuserquota\t0\np\tdefaultgroupquota\t-\np\tdefaultprojectquota\tnone\np/a\tdefaultuserquota\t700\np/b\tdefaultuserquota\n\
                    p/b\tdefaultuserquota\t8\tlocal\np/x\tdefaultuserquota\t9\n\tdefaultuserquota\t9\np/a\tdefaultuserobjquota\t5\np/vm\tdefaultgroupquota\t3\n",
                    ),
                ),
                ("users p", Says("POSIX User\t0\t0\t0\t2\n")),
                (
                    "users p/a",
                    Says("POSIX User\t0\t0\t0\t3\nPOSIX User\t1500\t9\t-\t1\n"),
                ),
                ("projects p/a", Says("project\t7\t8\t-\t50\n")),
                ("users p/b", Says("POSIX User\t0\t0\t0\t6\n")),
                ("projects p/b", Says("project\t9\t-\t1\t-\n")),
                (
                    "users p/c",
                    Says("POSIX User\t0\t0\t0\t7\nPOSIX Group\t4\t3\t-\t1\n"),
                ),
                // (The last to say it of p counts; one that isn't in the list is nobody's.)
                (
                    "allow p/a",
                    Says(
                        "---- Permissions on p/a ---\nLocal permissions:\n\tuser a mount\n\tuser b mount\n---- Permissions on p ---\nCreate time permissions:\n\tcreate\n",
                    ),
                ),
                (
                    "allow p/b",
                    Says(
                        "---- Permissions on p ---\nCreate time permissions:\n\tdestroy\n---- Permissions on o ---\nCreate time permissions:\n\tmount\n",
                    ),
                ),
                (
                    "allow p/vm",
                    Says("---- Permissions on p/vm ---\nCreate time permissions:\n\tsend\n"),
                ),
            ],
        );
        let un = ask(&sys, &mut datasets, SHORT);
        assert_eq!(
            compact(&datasets),
            r#"{"name":"p","type":"filesystem","mounted":"yes","allow":[{"scope":"create","permissions":"destroy"}]}
{"name":"p/a","type":"filesystem","mounted":"no","quotas":[{"type":"user","id":1500,"bytes":9,"objects":null},{"type":"project","id":7,"bytes":8,"objects":null}],"objects":4,"default_quotas":[{"property":"defaultuserquota","value":700},{"property":"defaultuserobjquota","value":5}],"allow":[{"scope":"local","type":"user","name":"a","permissions":"mount"},{"scope":"local","type":"user","name":"b","permissions":"mount"}]}
{"name":"p/b","type":"filesystem","mounted":"no","quotas":[{"type":"project","id":9,"bytes":null,"objects":1}],"objects":6}
{"name":"p/vm","type":"volume","mounted":"no","default_quotas":[{"property":"defaultgroupquota","value":3}],"allow":[{"scope":"create","permissions":"send"}]}
{"name":"p/c","type":"filesystem","quotas":[{"type":"group","id":4,"bytes":3,"objects":null}]}"#
        );
        assert_eq!((whys(&un.quotas), whys(&un.allow)), Default::default());
    }

    /// A list that isn't as `zfs_section` makes it: what is no dataset is passed over, and
    /// a key that is there already stays, with the new one after it.
    #[test]
    fn an_odd_list_is_gone_through() {
        let t = Tree::new("zfs-rules-odd");
        let mut datasets = list(
            r#"["p", null, [1], {"type": "filesystem", "mounted": "no"}, {"name": 5},
                {"name": "p", "type": "filesystem", "mounted": "no", "quotas": 1, "objects": 2, "allow": 3, "default_quotas": 4},
                {"name": "p", "type": "filesystem"},
                {"name": "q", "default_quotas": [6]}]"#,
        );
        let (sys, asked) = system(
            &t,
            &[
                ("get", Says("p\ta\t1\np\tb\t2\nq\tc\t3\n\td\t4\n")),
                ("users ", Says("POSIX User\t1\t1\t1\t1\n")),
                ("users p", Says("POSIX User\t2\t2\t2\t2\n")),
                (
                    "allow q",
                    Says(
                        "---- Permissions on p ---\nCreate time permissions:\n\tmount\n---- Permissions on q ---\nCreate time permissions:\n\tsend\n",
                    ),
                ),
            ],
        );
        let un = ask(&sys, &mut datasets, SHORT);
        assert_eq!(
            names(&asked),
            "get, users , projects , users p, projects p, users p, projects p, allow q"
        );
        assert_eq!(
            compact(&datasets),
            r#""p"
null
[1]
{"type":"filesystem","mounted":"no","quotas":[{"type":"user","id":1,"bytes":1,"objects":1}],"objects":1}
{"name":5}
{"name":"p","type":"filesystem","mounted":"no","quotas":1,"objects":2,"allow":3,"default_quotas":4,"quotas":[{"type":"user","id":2,"bytes":2,"objects":2}],"objects":2,"default_quotas":[{"property":"a","value":1}],"default_quotas":[{"property":"b","value":2}],"allow":[{"scope":"create","permissions":"mount"}]}
{"name":"p","type":"filesystem","quotas":[{"type":"user","id":2,"bytes":2,"objects":2}]}
{"name":"q","default_quotas":[6,{"property":"c","value":3}],"allow":[{"scope":"create","permissions":"send"}]}"#
        );
        assert_eq!((whys(&un.quotas), whys(&un.allow)), Default::default());
    }

    /// `zfs allow` of a dataset says those above it too: they are unknown only where every
    /// one below them that was asked said nothing.
    #[test]
    fn permissions_are_known_from_any_dataset_below() {
        let t = Tree::new("zfs-rules-above");
        for (fails, want) in [
            (&[][..], ""),
            (&["allow p/a/x"], "p/a Failed, p/a/x Failed"),
            (
                &["allow p/a/x", "allow p/b"],
                "p Failed, p/a Failed, p/a/x Failed, p/b Failed",
            ),
            (&["allow p/b"], "p/b Failed"),
            (&["allow pq"], "pq Failed"),
        ] {
            let does: Vec<(&str, Does)> = fails.iter().map(|q| (*q, Dies)).collect();
            let (sys, _) = system(&t, &does);
            let mut list = file_systems(&["p", "p/a", "p/a/x", "p/b", "pq"]);
            let un = ask(&sys, &mut list, SHORT);
            assert_eq!(
                (&*whys(&un.allow), &*whys(&un.quotas)),
                (want, ""),
                "{fails:?}"
            );
        }
        // Twice in the list, a dataset isn't asked for its permissions, and that isn't said.
        let (sys, _) = system(&t, &[]);
        let un = ask(&sys, &mut file_systems(&["p", "p"]), SHORT);
        assert_eq!(whys(&un.allow), "");
    }

    /// The limit is over at each question in turn: nothing is asked after it, and what is
    /// known by then stays.  (All at once, as each takes the limit.)
    #[test]
    fn the_limit_ends_the_questions() {
        const ALL: &str = "get, users p, projects p, allow p/a, users p/a, few p/a, projects p/a, allow p/b, users p/b, projects p/b";
        const USERS: Does = Says("POSIX User\t5\t9\t-\t2\n");
        let last = |at: &str| &ALL[..ALL.find(&format!("{at},")).unwrap() + at.len()];
        let (all_late, none) = ("p Late, p/a Late, p/b Late", "");
        // The question; what is unknown of quotas and of permissions; and which datasets
        // have quotas.
        let rows = [
            ("get", Hangs, all_late, all_late, none),
            ("get", SaysLate("p\tx\t1\n"), all_late, all_late, none),
            ("users p", Hangs, all_late, all_late, none),
            ("projects p", Hangs, all_late, all_late, "p"),
            (
                "projects p",
                SaysLate(""),
                "p/a Late, p/b Late",
                all_late,
                "p",
            ),
            ("allow p/a", Hangs, "p/a Late, p/b Late", all_late, "p"),
            ("users p/a", Hangs, "p/a Late, p/b Late", "p/b Late", "p"),
            ("few p/a", Hangs, "p/a Late, p/b Late", "p/b Late", "p"),
            (
                "projects p/a",
                Hangs,
                "p/a Late, p/b Late",
                "p/b Late",
                "p p/a",
            ),
            ("allow p/b", Hangs, "p/b Late", "p/b Late", "p p/a"),
            ("allow p/b", SaysLate(""), "p/b Late", none, "p p/a"),
            ("users p/b", Hangs, "p/b Late", none, "p p/a"),
        ];
        std::thread::scope(|threads| {
            for (at, how, quotas, allow, having) in rows {
                threads.spawn(move || {
                    let t = Tree::new("zfs-rules-late");
                    let mut does = vec![
                        ("get", Says("")),
                        ("allow p/a", Says("")),
                        ("allow p/b", Says("")),
                        ("users p", USERS),
                        ("users p/a", Exits(2, "")),
                        ("few p/a", USERS),
                        ("users p/b", USERS),
                    ];
                    does.push((at, how));
                    let (sys, asked) = system(&t, &does);
                    // (The last one's key isn't loaded: too late is too late all the same.)
                    let mut list = file_systems(&["p", "p/a", "p/b"]);
                    list[2].put("keystatus", "unavailable");
                    let limit = Duration::from_secs(1);
                    let un = ask(&sys, &mut list, limit);
                    let case = format!(
                        "{at} {}",
                        if matches!(how, Hangs) {
                            "hangs"
                        } else {
                            "is slow"
                        }
                    );
                    assert_eq!(names(&asked), last(at), "{case}");
                    assert_eq!(
                        (&*whys(&un.quotas), &*whys(&un.allow)),
                        (quotas, allow),
                        "{case}"
                    );
                    let with = list.iter().filter(|d| !d.arr_at(&["quotas"]).is_empty());
                    let with: Vec<&str> = with.filter_map(|d| d.get_str("name")).collect();
                    assert_eq!(with.join(" "), having, "{case}");
                    let has_default = list[0].get("default_quotas").is_some();
                    let answers = matches!(how, SaysLate(_));
                    assert_eq!(has_default, at == "get" && answers, "{case}");
                });
            }
        });
        // None at all: nothing is run.
        let t = Tree::new("zfs-rules-no-time");
        let (sys, asked) = system(&t, &[]);
        let un = ask(&sys, &mut file_systems(&["p", "p/a"]), Duration::ZERO);
        assert_eq!(names(&asked), "");
        assert_eq!(
            (&*whys(&un.quotas), &*whys(&un.allow)),
            ("p Late, p/a Late", "p Late, p/a Late")
        );
    }

    /// Two kinds of silence below one dataset: it has the last one's.
    #[test]
    fn a_failure_and_no_time_left() {
        let t = Tree::new("zfs-rules-both");
        let (sys, _) = system(
            &t,
            &[
                ("allow p/a", Dies),
                ("users p/a", Dies),
                ("allow p/b", Hangs),
            ],
        );
        let un = ask(
            &sys,
            &mut file_systems(&["p", "p/a", "p/b"]),
            Duration::from_secs(1),
        );
        assert_eq!(whys(&un.quotas), "p/a Failed, p/b Late");
        assert_eq!(whys(&un.allow), "p Late, p/a Failed, p/b Late");
    }

    /// The limit is for all the commands together: each gets what is left of it, 120 s for
    /// what load sets again, and 20 s for a warning alone.
    #[test]
    fn each_question_gets_what_is_left() {
        const NAP: Duration = Duration::from_millis(30);
        /// Each answer takes a NAP.
        struct Slow(Asked);
        impl crate::sys::Runner for Slow {
            fn run(&self, _: &str, _: &[&str]) -> Option<String> {
                None
            }
            fn run_code_within(
                &self,
                prog: &str,
                _: &[&str],
                limit: Duration,
            ) -> Option<(String, String, i32)> {
                self.0.borrow_mut().push((prog.into(), limit));
                std::thread::sleep(NAP);
                Some((String::new(), String::new(), 0))
            }
            fn time_limit(&self) -> Duration {
                Duration::from_secs(3600)
            }
        }
        let t = Tree::new("zfs-rules-left");
        for (is_linux, secs) in [(false, 120), (true, 20)] {
            let asked = Asked::default();
            let sys = Sys::new(t.root(), Box::new(Slow(Rc::clone(&asked))), true);
            let mut zfs = section(file_systems(&["p", "p/a"]));
            if is_linux {
                warn_not_kept(&sys, &zfs);
            } else {
                add(&sys, &mut zfs);
            }
            let left: Vec<Duration> = asked.borrow().iter().map(|(_, left)| *left).collect();
            assert_eq!(left.len(), 6);
            let limit = Duration::from_secs(secs);
            // (Room for a machine that is busy.)
            assert!(
                left[0] <= limit && left[0] > limit - Duration::from_secs(10),
                "{left:?}"
            );
            assert!(left.windows(2).all(|w| w[1] + NAP <= w[0]), "{left:?}");
        }
    }

    const QUOTAS: &str = "quotas for users, groups and projects";
    const PERMS: &str = "permissions (`zfs allow`)";
    const BOTH: &str = "quotas for users, groups and projects, or for permissions (`zfs allow`)";
    const FAILS: &str = "`zfs` failed or gave no answer";
    const LOCKED: &str = "their key isn't loaded (`zfs load-key`, then dump again)";

    /// The warning that NAMES couldn't be checked for WHAT.
    fn unchecked(what: &str, why: &str, names: &str) -> String {
        format!(
            "ZFS: the dump couldn't check these for {what}, as {why}: {names}. A restore doesn't bring those back: look for them yourself, and set them by hand after a restore"
        )
    }

    /// The warning on what a restore doesn't bring back.
    fn lost(what: &str) -> String {
        format!(
            "ZFS: a restore doesn't bring back {what}, and the dump doesn't record them: note them now, and set them by hand after a restore"
        )
    }

    fn lost_quotas(on: &str) -> String {
        format!(
            "the quotas for users, groups or projects on {on} (`zfs userspace`, `zfs groupspace`, `zfs projectspace`; ZFS 2.4: `zfs get defaultuserquota`, and the like)"
        )
    }

    /// On Linux load sets none of it again: the dump warns, and names what has any.
    #[test]
    fn linux_says_what_a_restore_doesnt_bring_back() {
        const QUOTA: Does = Says("POSIX User\t1500\t9\t-\t1\n");
        const ALLOW: Does =
            Says("---- Permissions on p/a ---\nLocal permissions:\n\tuser alice mount\n");
        const DEFAULT: Does = Says("p/b\tdefaultuserquota\t700\n");
        let t = Tree::new("zfs-rules-linux");
        let perms = "the permissions on p/a (`zfs allow`)";
        for (does, want) in [
            (&[][..], None),
            (
                &[
                    ("users p", Says("POSIX User\t0\t0\t0\t2\n")),
                    ("allow p/a", Says("")),
                    ("get", Says("p\tx\t0\n")),
                ],
                None,
            ),
            (&[("users p/a", QUOTA)], Some(lost_quotas("p/a"))),
            (&[("get", DEFAULT)], Some(lost_quotas("p/b"))),
            (
                &[("users p/b", QUOTA), ("get", DEFAULT), ("users p", QUOTA)],
                Some(lost_quotas("p, p/b")),
            ),
            (&[("allow p/a", ALLOW)], Some(perms.into())),
            (
                &[("allow p/a", ALLOW), ("users p/a", QUOTA), ("get", DEFAULT)],
                Some(format!("{}, nor {perms}", lost_quotas("p/a, p/b"))),
            ),
        ] {
            let (sys, _) = system(&t, does);
            warn_not_kept(&sys, &section(file_systems(&["p", "p/a", "p/b"])));
            assert_eq!(
                sys.warnings(),
                want.iter().map(|w| lost(w)).collect::<Vec<_>>(),
                "{want:?}"
            );
        }
        // What the list had already counts too; one without a name can't be told.
        let (sys, _) = system(&t, &[]);
        let had = r#"[{"name": "p", "quotas": [1]}, {"allow": [1]}, {"name": "q", "allow": []}, {"name": "r", "default_quotas": 1}]"#;
        warn_not_kept(&sys, &section(list(had)));
        assert_eq!(sys.warnings(), [lost(&lost_quotas("p"))]);
    }

    /// Nothing is asked where there are no datasets on Linux; elsewhere it's one question
    /// where the list is there.
    #[test]
    fn no_datasets_no_warnings() {
        let t = Tree::new("zfs-rules-none");
        for (json, asks) in [
            ("{}", ""),
            ("null", ""),
            (r#"{"tools": []}"#, ""),
            (r#"{"tools": {"datasets": {"name": "p"}}}"#, ""),
            (r#"{"tools": {"datasets": null}}"#, ""),
            (r#"{"tools": {"datasets": []}}"#, "get"),
        ] {
            let mut zfs = crate::json::parse(json).unwrap();
            let before = zfs.compact();
            let (sys, asked) = system(&t, &[("get", Dies)]);
            warn_not_kept(&sys, &zfs);
            assert_eq!(names(&asked), "", "{json}");
            add(&sys, &mut zfs);
            assert_eq!(names(&asked), asks, "{json}");
            assert_eq!(
                (zfs.compact(), sys.warnings()),
                (before, Vec::new()),
                "{json}"
            );
        }
    }

    /// Ten names, and how many more there are.
    #[test]
    fn a_warning_names_ten() {
        let t = Tree::new("zfs-rules-ten");
        let names: Vec<String> = (1..=12).map(|n| format!("p{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let ten = "p1, p2, p3, p4, p5, p6, p7, p8, p9, p10";
        for (n, want) in [
            (9, "p1, p2, p3, p4, p5, p6, p7, p8, p9".to_string()),
            (10, ten.into()),
            (11, format!("{ten} and 1 more")),
            (12, format!("{ten} and 2 more")),
        ] {
            // (Of the permissions `zfs` says nothing, of the quotas something.)
            let allow: Vec<String> = names.iter().map(|n| format!("allow {n}")).collect();
            let users: Vec<String> = names.iter().map(|n| format!("users {n}")).collect();
            let mut does: Vec<(&str, Does)> = allow.iter().map(|q| (&**q, Dies)).collect();
            does.extend(users.iter().map(|q| (&**q, Says("POSIX User\t1\t1\n"))));
            let (sys, _) = system(&t, &does);
            warn_not_kept(&sys, &section(file_systems(&names[..n])));
            assert_eq!(
                sys.warnings(),
                [lost(&lost_quotas(&want)), unchecked(PERMS, FAILS, &want)]
            );
        }
        // Those whose key isn't loaded are all named, on FreeBSD.
        let mut list = file_systems(&names);
        for d in &mut list {
            d.put("keystatus", "unavailable");
        }
        let users: Vec<String> = names.iter().map(|n| format!("users {n}")).collect();
        let does: Vec<(&str, Does)> = users.iter().map(|q| (&**q, Dies)).collect();
        let (sys, _) = system(&t, &does);
        add(&sys, &mut section(list));
        assert_eq!(
            sys.warnings(),
            [format!(
                "ZFS: any quotas for users, groups and projects aren't recorded for {ten}, p11, p12, whose key isn't loaded: `zfs load-key` and dump again to have them"
            )]
        );
    }

    /// What wasn't told, each dataset once: those with neither, with no quotas, and with no
    /// permissions; first for a key, then for a failure, then for the time.
    #[test]
    fn linux_says_what_it_couldnt_check() {
        let t = Tree::new("zfs-rules-unsaid");
        let names = ["a", "b", "c", "d", "key", "late", "z"];
        let mut list = file_systems(&names);
        list[4].put("keystatus", "unavailable");
        let does = [
            ("allow a", Dies),
            ("users b", Dies),
            ("projects c", Exits(1, "")),
            ("users c", Says("")),
            ("allow c", Dies),
            ("allow d", Exits(255, "cannot open 'd': I/O error\n")),
            ("allow key", Dies),
            ("users key", Dies),
            ("users late", Hangs),
        ];
        let (sys, _) = system(&t, &does);
        warn_within(&sys, &section(list.clone()), Duration::from_secs(1));
        let late = "asking all 7 datasets takes more than 1 seconds";
        assert_eq!(
            sys.warnings(),
            [
                unchecked(QUOTAS, LOCKED, "key"),
                unchecked(BOTH, FAILS, "c"),
                unchecked(QUOTAS, FAILS, "b"),
                unchecked(PERMS, FAILS, "a, d, key"),
                unchecked(BOTH, late, "z"),
                unchecked(QUOTAS, late, "late"),
            ]
        );
        // No time at all.
        let (sys, asked) = system(&t, &does);
        warn_within(&sys, &section(list), Duration::ZERO);
        let late = "asking all 7 datasets takes more than 0 seconds";
        assert_eq!(sys.warnings(), [unchecked(BOTH, late, &names.join(", "))]);
        assert_eq!(asked.borrow().len(), 0);
    }

    /// FreeBSD's: the numbers of the users and groups that `zfs allow` names, and all the
    /// warnings but the one that takes two minutes.
    #[test]
    fn rules_get_numbers_and_the_rest_is_said() {
        let t = Tree::new("zfs-rules-add");
        t.file("/etc/passwd", "alice:*:1500:1600::/home/alice:/bin/sh\n");
        t.file("/etc/group", "staff:*:20:\nalice:*:1700:\n");
        let (sys, asked) = system(
            &t,
            &[
                (
                    "allow p/a",
                    Says(
                        "---- Permissions on p/a ---\nPermission sets:\n\t@alice send\nCreate time permissions:\n\tmount\nLocal permissions:\n\tuser alice mount\n\
                    \tuser ghost send\n\tgroup alice send\n\tgroup ghost send\n\tuser (unknown: 7) send\n\teveryone send\n\
                    ---- Permissions on p ---\nLocal+Descendent permissions:\n\tuser ghost hold\n\tgroup staff hold\n",
                    ),
                ),
                ("allow p/b", Dies),
                ("allow p/key", Says("")),
                ("users p", Says("POSIX User\t1\t1\t-\t1\n")),
                ("users p/b", Dies),
                ("users p/key", Dies),
            ],
        );
        let mut zfs = section(list(
            r#"[{"name": "p", "type": "filesystem"}, {"name": "p/a", "type": "filesystem"}, {"name": "p/b", "type": "filesystem"},
                {"name": "p/key", "type": "filesystem", "keystatus": "unavailable"},
                {"allow": ["x", {"type": "user", "name": 5}, {"type": 5, "name": "alice"}, {"name": "alice"}, {"type": "user"}, {"id": 1, "type": "user", "name": "alice", "z": 2}, {"type": "role", "name": "staff"}]}]"#,
        ));
        add(&sys, &mut zfs);
        assert_eq!(
            compact(zfs.arr_at(&["tools", "datasets"])),
            r#"{"name":"p","type":"filesystem","quotas":[{"type":"user","id":1,"bytes":1,"objects":null}],"allow":[{"scope":"both","type":"user","name":"ghost","permissions":"hold"},{"scope":"both","type":"group","name":"staff","permissions":"hold","id":20}]}
{"name":"p/a","type":"filesystem","allow":[{"scope":"set","name":"@alice","permissions":"send"},{"scope":"create","permissions":"mount"},{"scope":"local","type":"user","name":"alice","permissions":"mount","id":1500},{"scope":"local","type":"user","name":"ghost","permissions":"send"},{"scope":"local","type":"group","name":"alice","permissions":"send","id":1700},{"scope":"local","type":"group","name":"ghost","permissions":"send"},{"scope":"local","type":"user","id":7,"permissions":"send"},{"scope":"local","type":"everyone","permissions":"send"}]}
{"name":"p/b","type":"filesystem"}
{"name":"p/key","type":"filesystem","keystatus":"unavailable"}
{"allow":["x",{"type":"user","name":5},{"type":5,"name":"alice"},{"name":"alice"},{"type":"user"},{"id":1500,"type":"user","name":"alice","z":2},{"type":"role","name":"staff","id":20}]}"#
        );
        // Asked after all the questions to `zfs`, each time it's named.
        let asked = names(&asked);
        assert!(
            asked.ends_with(
                ", users p/key, allow , getent|passwd|ghost, getent|passwd|ghost, getent|group|ghost"
            ),
            "{asked}"
        );
        assert_eq!(
            sys.warnings(),
            [
                "ZFS: any quotas for users, groups and projects aren't recorded for p/key, whose key isn't loaded: `zfs load-key` and dump again to have them".to_string(),
                unchecked(BOTH, FAILS, "p/b"),
                "ZFS: `zfs allow` names user ghost, group ghost, whose number this system can't tell: bko-holt load leaves that permission out".into(),
            ]
        );
    }
}
