//! Which system it is, where no os-release of the backup says so: what other
//! files say of it, and the user's answer, `--set os=ID:VERSION`.

use super::boot::kernels;
use super::facts::Facts;
use super::make::{Asked, USAGE, Words, Work};
use super::names::{self, DEBIAN_LOADER, DPKG, MX};
use super::refuse::{Family, SYSTEMS, System, major, why_not};
use super::{Bad, Found, OpenKind, Whence};
use crate::entry::show;
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::BTreeSet;

/// The name of the answer.
pub(super) const OS: &str = "os";

/// The user's answer, and why it was needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub answer: String,
    /// What of the layout's `os` is from it.
    pub keys: Vec<&'static str>,
    pub why: String,
}

// `of_name`, `of_debian` and, next to the family, `of_kernel` give the systems of
// `SYSTEMS` that a name can mean.  `None`: it says nothing.  An empty list: it is
// another release, one that isn't taken.

/// Ubuntu and those with its kernels, and for most with its directory on the ESP.
const UBUNTU: [&str; 6] = [
    "ubuntu",
    "linuxmint",
    "zorin",
    "neon",
    "elementary",
    "tuxedo",
];
/// Those with Fedora's kernels, `.fc44`, and with Red Hat's, `.el10`.
const FEDORA: [&str; 3] = ["fedora", "nobara", "ultramarine"];
const RED_HAT: [&str; 3] = ["rocky", "almalinux", "centos"];

/// How the systems call themselves in os-release, `/etc/lsb-release` and
/// `/etc/redhat-release`, and whether the number that comes after it is the release's.
const NAMES: [(&str, &str, bool); 16] = [
    ("Debian GNU/Linux", "debian", true),
    ("Ubuntu", "ubuntu", true),
    ("Linux Mint", "linuxmint", true),
    ("Zorin OS", "zorin", true),
    ("KDE neon", "neon", false),
    ("elementary OS", "elementary", true),
    ("TUXEDO OS", "tuxedo", false),
    ("Devuan GNU/Linux", "devuan", true),
    ("Kali GNU/Linux", "kali", false),
    // In its lsb-release, with a number of its own.
    ("MX", "debian", false),
    ("Rocky Linux", "rocky", true),
    ("AlmaLinux", "almalinux", true),
    ("CentOS Stream", "centos", true),
    ("Fedora", "fedora", true),
    ("Nobara", "nobara", true),
    ("Ultramarine", "ultramarine", true),
];

/// Those of `SYSTEMS` whose ID and release IS takes.
fn systems(is: impl Fn(&str, &str) -> bool) -> Vec<&'static System> {
    SYSTEMS.iter().filter(|s| is(s.0, s.1)).collect()
}

/// Debian N, and the Devuan that is made from it and has its kernels: 6 from 13.
fn debian(n: u32) -> Vec<&'static System> {
    systems(|id, release| match id {
        "debian" => release.parse() == Ok(n),
        "devuan" => release.parse().is_ok_and(|r: u32| r + 7 == n),
        _ => false,
    })
}

/// What TEXT, a name like `Debian GNU/Linux 11 (bullseye)`, says, if it is one of
/// `NAMES`.  OWN: it is from os-release.  In the other files those that are made from
/// Ubuntu and Fedora can have the name of these.
fn of_name(text: &str, own: bool) -> Option<Vec<&'static System>> {
    // autorewritten
    let (id, rest, numbered) = NAMES.iter().find_map(|(name, id, numbered)| {
        let rest = text.strip_prefix(name)?;
        let whole = rest.is_empty() || rest.starts_with(' ');
        whole.then_some((*id, rest, *numbered))
    })?;
    let ids: &[&str] = match id {
        "ubuntu" if !own => &["ubuntu", "tuxedo"],
        "fedora" if !own => &FEDORA,
        _ => &[id],
    };
    let mut words = rest.split(' ');
    let number = words.find(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    let named = number.filter(|_| numbered).map(major);
    // A row with `*` fits any number.
    Some(systems(|id, release| {
        ids.contains(&id) && named.is_none_or(|n| release == "*" || release == n)
    }))
}

/// The same of TEXT in `/etc/debian_version`: `13.8`, or in what is made from Debian
/// before its next release `trixie/sid`.
fn of_debian(text: &str) -> Option<Vec<&'static System>> {
    // autorewritten
    Some(match text {
        "kali-rolling" => systems(|id, _| id == "kali"),
        // Ubuntu 24.04, and all that are made from it.  Of Linux Mint, Zorin, neon and
        // elementary OS any release counts here, and none for 26.04: a row of `SYSTEMS`
        // for a later one has to change that.
        "trixie/sid" => systems(|id, release| match id {
            "ubuntu" | "tuxedo" => release == "24",
            _ => UBUNTU.contains(&id),
        }),
        "forky/sid" => systems(|id, release| match id {
            "debian" => release == "14",
            "ubuntu" | "tuxedo" => release == "26",
            _ => false,
        }),
        // Of one that isn't taken.
        "bookworm/sid" | "bullseye/sid" | "buster/sid" => Vec::new(),
        _ if text.ends_with("/sid") => return None,
        _ => debian(major(text).parse().ok()?),
    })
}

/// Whose kernel is called RELEASE, if a name says that: the family, and which of its
/// systems.
fn of_kernel(release: &str) -> Option<(Family, Vec<&'static System>)> {
    // autorewritten
    // Of `6.12.0-55.12.1.el10_0.x86_64` and `6.12.107+deb13-amd64`.
    let number = |tag: &str| -> Option<u32> {
        let (_, rest) = release.split_once(tag)?;
        let end = rest.find(|c: char| !c.is_ascii_digit());
        rest[..end.unwrap_or(rest.len())].parse().ok()
    };
    for (tag, ids) in [(".el", RED_HAT), (".fc", FEDORA)] {
        if let Some(n) = number(tag) {
            let all = systems(|id, release| ids.contains(&id) && release.parse() == Ok(n));
            return Some((Family::RedHat, all));
        }
    }
    let all = if let Some(n) = number("+deb") {
        debian(n)
    } else if release.ends_with("+kali-amd64") {
        systems(|id, _| id == "kali")
    } else if release.ends_with("-tuxedo") {
        systems(|id, _| id == "tuxedo")
    } else {
        // The first releases here of Ubuntu, and of Debian, have a 6.
        let old = major(release).parse::<u32>().ok()? < 6;
        if release.ends_with("-generic") {
            systems(|id, _| UBUNTU.contains(&id) && !old)
        } else {
            // Without `+deb` up to 12: `6.1.0-58-amd64`.  Not `6.12.8-1-liquorix-amd64`.
            let (_, build) = release.strip_suffix("-amd64")?.split_once('-')?;
            if build.is_empty() || !build.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            debian(if old { 11 } else { 12 })
        }
    };
    Some((Family::Debian, all))
}

/// S as `--set os=` takes it: `ubuntu:24.04`.
fn offer((id, own, _, name): &System) -> String {
    if *own == "*" {
        return (*id).into();
    }
    let last = name.rsplit(' ').next().unwrap_or_default();
    let version = if major(last) == *own { last } else { own };
    format!("{id}:{version}")
}

fn offers<'a>(all: impl IntoIterator<Item = &'a System>) -> String {
    let all: Vec<String> = all.into_iter().map(offer).collect();
    all.join(", ")
}

/// The one of `SYSTEMS` that VALUE, an answer, names.
fn named(value: &str) -> Option<&'static System> {
    let (id, version) = value.split_once(':').unwrap_or((value, ""));
    let is = |s: &&System| s.0 == id && (s.1 == "*" || s.1 == major(version));
    SYSTEMS.iter().find(is)
}

/// VALUE as an answer, if it is a system that `layout` takes.
pub(super) fn form(value: &str) -> Result<String, String> {
    // autoreviewed: original kept
    let (id, version) = value.split_once(':').unwrap_or((value, ""));
    let part = |p: &str| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    if value.ends_with(':') || !version.is_empty() && !version.split('.').all(part) {
        return Err("it needs ID:VERSION, such as debian:12".into());
    }
    if named(value).is_some() {
        return Ok(value.into());
    }
    let own: Vec<&System> = SYSTEMS.iter().filter(|s| s.0 == id).collect();
    if version.is_empty() && !own.is_empty() {
        return Err(format!("it needs the version too: {}", offers(own)));
    }
    let why = why_not(id, major(version));
    Err(format!("{why}.  It takes {}", offers(&SYSTEMS)))
}

/// The name in an os-release that has no ID.
fn own_name(facts: &Facts) -> Option<&str> {
    let os = facts.os_release.here()?;
    let get = |k| os.get(k).filter(|v| !v.is_empty());
    get("PRETTY_NAME")
        .or_else(|| get("NAME"))
        .map(String::as_str)
}

/// What the files that say what system it is leave: each, with its words.
fn of_files(facts: &Facts) -> Vec<(String, Vec<&'static System>)> {
    // autorewritten
    let own = own_name(facts)
        .and_then(|name| Some(("the name in its os-release", name, of_name(name, true)?)));
    let others = facts.releases.iter().filter_map(|(path, text)| {
        let text = text.trim();
        let (words, fits) = match path.as_str() {
            "/etc/debian_version" => (text, of_debian(text)),
            "/etc/lsb-release" => {
                let mut lines = text.lines();
                let name = lines.find_map(|l| l.strip_prefix("DISTRIB_DESCRIPTION="))?;
                let name = name.trim_matches('"');
                (name, of_name(name, false))
            }
            _ => (text, of_name(text, false)),
        };
        Some((path.as_str(), words, fits?))
    });
    let told = |(file, words, fits): (&str, &str, _)| {
        let what = format!("{file}, {},", show(words.as_bytes()));
        (what, fits)
    };
    own.into_iter().chain(others).map(told).collect()
}

/// What the systems of FAMILY have, and none of the other has, as far as the backup
/// has it.
fn signs(facts: &Facts, family: Family) -> Vec<String> {
    // autorewritten
    let files: &[&str] = match family {
        Family::Debian => &[DEBIAN_LOADER, DPKG[0], DPKG[1]],
        Family::RedHat => &["boot/grub2/grub.cfg"],
    };
    let there = files.iter().filter(|n| facts.names.kept.contains_key(**n));
    let of_it = |k: &String| of_kernel(k).is_some_and(|(f, _)| f == family);
    let newest = kernels(facts).into_iter().rfind(of_it);
    there
        .map(|n| format!("/{n}"))
        .chain(newest.map(|k| format!("the kernel {k}")))
        .collect()
}

/// The systems that the other files leave, and which files say so.
struct Likely {
    fits: Vec<&'static System>,
    by: Vec<String>,
}

fn likely(facts: &Facts) -> Likely {
    // autorewritten
    let mut out = Likely {
        fits: SYSTEMS.iter().collect(),
        by: Vec::new(),
    };
    for (what, fits) in of_files(facts) {
        out.only(what, true, |s| fits.contains(&s));
    }
    // After an upgrade the older ones are the last release's.
    let mut newest_first = kernels(facts).into_iter().rev();
    let newest = newest_first.find_map(|k| Some((of_kernel(&k)?.1, k)));
    if let Some((fits, kernel)) = newest {
        let kernel = show(kernel.as_bytes());
        let what = format!("the name of its newest kernel, {kernel},");
        out.only(what, true, |s| fits.contains(&s));
    }
    if facts.names.kept.contains_key(MX) {
        let what = "/etc/mx-version, as MX Linux has it, which calls itself Debian,";
        out.only(what.into(), false, |s| s.0 == "debian");
    }
    // There can be another system's beside its own.
    let on_esp = facts.names.kept.keys().filter_map(|n| names::esp(n));
    let dirs: BTreeSet<&str> = on_esp.filter_map(|(_, p)| p.split('/').nth(1)).collect();
    let known = |d: &&str| SYSTEMS.iter().any(|s| has_dir(s, d));
    let dirs: Vec<&str> = dirs.into_iter().filter(known).collect();
    let what = format!("what is in EFI/ ({})", dirs.join(", "));
    out.only(what, false, |s| dirs.iter().any(|d| has_dir(s, d)));
    // Signs of both say nothing.
    let debian = signs(facts, Family::Debian);
    let red_hat = signs(facts, Family::RedHat);
    match (debian.first(), red_hat.first()) {
        (Some(sign), None) => out.only(sign.clone(), false, |s| s.2 == Family::Debian),
        (None, Some(sign)) => out.only(sign.clone(), false, |s| s.2 == Family::RedHat),
        _ => {}
    }
    out
}

/// Whether SYSTEM can have the directory DIR in `EFI/`.  Most of those that are made
/// from Ubuntu and Fedora have the directory of these.
fn has_dir(system: &System, dir: &str) -> bool {
    match dir {
        "ubuntu" => UBUNTU.contains(&system.0),
        "fedora" => FEDORA.contains(&system.0),
        _ => system.0.eq_ignore_ascii_case(dir),
    }
}

impl Likely {
    /// WHAT leaves those that IS says.  What would leave none says nothing: MX Linux can
    /// have a kernel of others.  But the first can say that it is a system which isn't
    /// taken, if it is SURE.
    fn only(&mut self, what: String, sure: bool, is: impl Fn(&System) -> bool) {
        let mut left = self.fits.clone();
        left.retain(|s| is(s));
        let counts = !left.is_empty() || sure && self.by.is_empty();
        if counts && left.len() < self.fits.len() {
            self.fits = left;
            self.by.push(what);
        }
    }

    /// `By the name of its newest kernel, 6.1.0-58-amd64, it looks like Debian 12`.
    /// `None`: nothing says anything.
    fn text(&self, by: &str) -> Option<String> {
        // autorewritten
        if self.by.is_empty() {
            return None;
        }
        let what = self.by.join(" and ");
        let is = match &self.fits[..] {
            [] => "looks like none that can be restored from a Mondo backup".into(),
            [one] => format!("looks like {}", one.3),
            all => {
                let one = |s: &&System| format!("{} ({})", s.3, offer(s));
                let all: Vec<String> = all.iter().map(one).collect();
                format!("can be {}", all.join(", "))
            }
        };
        Some(format!("{by} {what} it {is}"))
    }
}

/// Why no os-release says what system it is; `None` if one does.
fn lacking(facts: &Facts) -> Option<String> {
    // autorewritten
    match &facts.os_release {
        Found::Here(os) if os.get("ID").is_some_and(|v| !v.is_empty()) => None,
        Found::Here(_) => Some(match own_name(facts) {
            Some(name) => format!("it has no ID, but the name {}", show(name.as_bytes())),
            None => "it has no ID".into(),
        }),
        Found::Absent => Some("it isn't in the backup".into()),
        Found::Bad(Bad::Unreadable { why, .. }) => Some(why.clone()),
        Found::Bad(b) => Some(Refusal::from(b.clone()).text),
    }
}

/// The refusal where nothing says what system it is, with the way to say it.
pub(super) fn unknown(facts: &Facts) -> Option<Refusal> {
    // autorewritten
    let why = lacking(facts)?;
    let none = "the backup has no os-release that can be read, so it can't be told what system \
                this is";
    let (code, start) = match &facts.os_release {
        Found::Bad(Bad::NotUnderstood(_)) => ("not_understood", why),
        Found::Absent => ("os_unknown", none.into()),
        _ => ("os_unknown", format!("{none}: {why}")),
    };
    let likely = likely(facts);
    let any = || {
        let all = offers(&SYSTEMS);
        format!("give --set os=ID:VERSION, which can be {all}")
    };
    let way = match (likely.text("By"), &likely.fits[..]) {
        (None, _) => format!("If you know it, {}", any()),
        (Some(it), []) => format!("{it}.  If you know that it is one, {}", any()),
        (Some(it), [one]) => format!("{it}: if that is so, give --set os={}", offer(one)),
        (Some(it), _) => {
            format!("{it}: if you know that it is one of these, give --set os=ID:VERSION")
        }
    };
    Some(Refusal::new(code, format!("{start}.  {way}")))
}

/// The answer GIVEN can't be true, for WHY.
fn not_it(given: &str, why: &str) -> Refusal {
    let name = named(given).map_or(given, |s| s.3);
    Refusal::new(USAGE, format!("--set os={given}: this isn't {name}: {why}"))
}

/// Whether the user has named a system of a family that this one isn't of.  Only
/// after `refuse::check`: a backup can lack what tells it, and that says more.
///
/// # Errors
///
/// `usage`.
pub(super) fn ruled_out(facts: &Facts, family: Family) -> Result<(), Refusal> {
    // autorewritten
    let Some(set) = &facts.os_set else {
        return Ok(());
    };
    if !signs(facts, family).is_empty() {
        return Ok(());
    }
    let debian = "only Debian and the systems made from it";
    let red_hat = "Fedora, Red Hat's and the systems made from them";
    let (own, other, others) = match family {
        Family::Debian => (debian, Family::RedHat, red_hat),
        Family::RedHat => (red_hat, Family::Debian, debian),
    };
    let against = signs(facts, other).join(" and ");
    let why = if against.is_empty() {
        format!("the backup has nothing that {own} have")
    } else {
        let against = show(against.as_bytes());
        format!("the backup has {against}, as {others} have")
    };
    Err(not_it(&set.answer, &why))
}

/// FACTS with the system that the user names, where no os-release does.
///
/// # Errors
///
/// `usage`: it can't be that one.
pub(super) fn answered<'a>(
    facts: Cow<'a, Facts>,
    asked: &Asked<'_>,
) -> Result<Cow<'a, Facts>, Refusal> {
    // autorewritten
    // The answer is asked for only where it is needed: one that nobody asks for is refused
    // later, as one that could set nothing.
    let Some(why) = lacking(&facts) else {
        return Ok(facts);
    };
    let Some(given) = asked.get(OS) else {
        return Ok(facts);
    };
    // `form` has let nothing else pass.
    let Some(system) = named(given) else {
        return Ok(facts);
    };
    let version = given.split_once(':').map(|(_, version)| version);
    if let Some(why) = denied(&facts, system, version) {
        return Err(not_it(given, &why));
    }

    let mut os = facts.os_release.here().cloned().unwrap_or_default();
    let mut keys = vec!["id"];
    os.insert("ID".into(), system.0.into());
    if let Some(version) = version {
        os.insert("VERSION_ID".into(), version.into());
        keys.push("version_id");
    }
    // The layout needs one of the two, and Kali has no other codename.
    let codename = "VERSION_CODENAME";
    // An empty line is as good as none.
    if system.1 == "*" && os.get(codename).is_none_or(String::is_empty) {
        os.insert(codename.into(), "kali-rolling".into());
        keys.push("version_codename");
    }
    if UBUNTU.contains(&system.0) {
        os.insert("ID_LIKE".into(), UBUNTU[0].into());
    }
    let mut facts = facts.into_owned();
    facts.os_release = Found::Here(os);
    facts.os_set = Some(Set {
        answer: given.into(),
        keys,
        why,
    });
    Ok(Cow::Owned(facts))
}

/// What an os-release without ID has against SYSTEM, of which the user gave VERSION.
fn denied(facts: &Facts, system: &System, version: Option<&str>) -> Option<String> {
    // autorewritten
    let os = facts.os_release.here()?;
    let own = os.get("VERSION_ID").filter(|v| !v.is_empty());
    if let Some(own) = own.filter(|own| version.is_some_and(|v| major(v) != major(own))) {
        let own = show(own.as_bytes());
        return Some(format!("its os-release has VERSION_ID={own}"));
    }
    let name = own_name(facts)?;
    let another = !of_name(name, true)?.contains(&system);
    another.then(|| format!("its os-release has the name {}", show(name.as_bytes())))
}

/// The open point for it, if there is one.
pub(super) fn say(work: &mut Work<'_>) {
    // autorewritten
    let facts = work.facts;
    let Some(set) = &facts.os_set else {
        return;
    };
    let (given, why) = (&set.answer, &set.why);
    let likely = likely(facts);
    let fits = named(given).is_some_and(|s| likely.fits.contains(&s));
    let hint = likely.text(if fits { "By" } else { "But by" });
    let hint = hint.unwrap_or_else(|| "Nothing else in the backup says which it is".into());
    let words = Words {
        what: format!("the system is {}, as you say", given.replace(':', " ")),
        why: format!("no os-release says it ({why}), and you gave --set os={given}.  {hint}"),
        risk: "GRUB is put back in the way of the system that you named, and another one may not \
               start with that.  The restored system has no os-release that says what it is, \
               until the package with that file is installed again"
            .into(),
        change: match &likely.fits[..] {
            [one] if !fits => vec![format!("{OS}={}", offer(one))],
            _ => Vec::new(),
        },
        ..Words::default()
    };
    let paths = set.keys.iter().map(|k| format!("/os/{k}")).collect();
    let from = (Whence::User, "--set");
    work.marks
        .open("os_answered", OpenKind::Answer, paths, from, words);
}

#[cfg(test)]
mod tests {
    use super::super::conf::Shell;
    use super::super::testing::*;
    use super::super::{Answers, NotUnderstood};
    use super::*;
    use crate::json::Value;

    /// F, whose os-release is FOUND.
    fn with(mut f: Facts, found: Found<Shell>) -> Facts {
        f.os_release = found;
        f
    }

    fn nameless(f: Facts) -> Facts {
        with(f, Found::Absent)
    }

    /// Debian 12 with ALL as its whole os-release.
    fn deb_with(all: &[(&str, &str)]) -> Facts {
        with(deb(), shell(all))
    }

    /// F with these kernels alone.
    fn with_kernels(mut f: Facts, all: &[&str]) -> Facts {
        let of_one = |n: &str| n.starts_with("boot/vmlinuz-") || n.starts_with("usr/lib/modules/");
        f.names.kept.retain(|n, _| !of_one(n));
        for k in all {
            keep(&mut f, &format!("boot/vmlinuz-{k} usr/lib/modules/{k}"));
        }
        f
    }

    fn release(f: &mut Facts, path: &str, text: &str) {
        f.releases.insert(path.into(), text.into());
    }

    /// What is said where nothing says which system F is.
    fn asks(f: &Facts) -> String {
        let s = stopped(f, &[]);
        assert_eq!(s.why.code, "os_unknown", "{}", s.why.text);
        s.why.text
    }

    #[track_caller]
    fn has(text: &str, part: &str) {
        assert!(text.contains(part), "{part:?} isn't in: {text}");
    }

    /// The `why` of the open point, if F is what SET says.
    fn reason(f: &Facts, set: &str) -> String {
        told(&made(f, &[set]), "os_answered", "why").into()
    }

    /// The other answer that the open point offers.
    fn change(v: &Value) -> &[Value] {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let point = all.find(|o| o.get_str("code") == Some("os_answered"));
        point.expect("no os_answered").arr_at(&["change"])
    }

    #[test]
    fn the_answer_is_a_system_that_layout_takes() {
        // autorewritten
        for s in &SYSTEMS {
            let a = offer(s);
            assert_eq!(form(&a), Ok(a.clone()));
            assert_eq!(named(&a), Some(s), "{a}");
        }
        for value in ["debian:12.4", "ubuntu:24", "kali:2026.4", "kali:12345678"] {
            assert_eq!(form(value), Ok(value.into()));
        }
        let bad_form = "it needs ID:VERSION, such as debian:12";
        for (value, text) in [
            ("debian", "the version too: debian:12, debian:13, debian:14"),
            ("debian:", bad_form),
            ("debian:twelve", bad_form),
            ("debian:12:1", bad_form),
            ("debian:12.", bad_form),
            ("debian:12..1", bad_form),
            // Whatever the ID is.
            ("kali:", bad_form),
            ("kali:123456789", bad_form),
            ("arch:x", bad_form),
            ("", "It takes debian:12,"),
            ("debian:11", "can't restore this release"),
            ("debian:012", "can't restore this release"),
            ("ubuntu:22.04", "can't restore this release"),
            ("rocky:9", "It takes debian:12,"),
            (
                "Debian:12",
                "bko-holt can't restore it.  It takes debian:12,",
            ),
            ("arch", "not from a Mondo backup yet"),
            ("freebsd:15", "Mondo Rescue is for Linux alone"),
        ] {
            has(&form(value).expect_err(value), text);
        }
        assert!(Answers::parse(&["os=ubuntu:24.04"]).is_ok());
        assert!(Answers::parse(&["os.id=ubuntu"]).is_err());
    }

    #[test]
    fn a_kernels_name_says_whose_it_is() {
        // autorewritten
        let names = |release: &str| {
            let (family, all) = of_kernel(release)?;
            assert!(all.iter().all(|s| s.2 == family), "{release}");
            Some((family, offers(all)))
        };
        let ubuntu = "ubuntu:24.04, ubuntu:26.04, linuxmint:22, zorin:18, neon:24, elementary:8, \
                      tuxedo:24.04";
        for (release, all) in [
            ("6.1.0-58-amd64", "debian:12"),
            ("6.12.107+deb13-amd64", "debian:13, devuan:6"),
            ("6.12.107+deb13.1-amd64", "debian:13, devuan:6"),
            ("7.1.3+deb14-amd64", "debian:14"),
            ("6.18.9+kali-amd64", "kali"),
            ("6.8.0-149-generic", ubuntu),
            ("6.17.0-1-tuxedo", "tuxedo:24.04"),
            // Of releases that aren't taken.
            ("5.10.0-30-amd64", ""),
            ("5.15.0-91-generic", ""),
        ] {
            let want = Some((Family::Debian, all.into()));
            assert_eq!(names(release), want, "{release}");
        }
        let el10 = "rocky:10, almalinux:10, centos:10";
        for (release, all) in [
            ("6.12.0-55.12.1.el10_0.x86_64", el10),
            ("7.0.4-200.fc44.x86_64", "fedora:44, nobara:44"),
            ("7.0.4-200.fc45.x86_64", "fedora:45, ultramarine:45"),
            // A tag without a number is none.
            ("6.1.el.fc44", "fedora:44, nobara:44"),
            ("5.14.0-503.el9.x86_64", ""),
            ("6.9.4-100.fc43.x86_64", ""),
        ] {
            let want = Some((Family::RedHat, all.into()));
            assert_eq!(names(release), want, "{release}");
        }
        for release in [
            "6.12.8-1-liquorix-amd64",
            "6.6.15-amd64",
            "6.6.15--amd64",
            "6.9.0",
            "6-generic",
            "x-generic",
            "x",
            "",
        ] {
            assert_eq!(names(release), None, "{release}");
        }
    }

    /// The names as they were seen, in os-release and in the other files.
    #[test]
    fn a_systems_name_says_which_it_is() {
        // autorewritten
        let names = |text: &str, own: bool| of_name(text, own).map(offers);
        for (text, all) in [
            ("Debian GNU/Linux 12 (bookworm)", "debian:12"),
            ("Debian GNU/Linux", "debian:12, debian:13, debian:14"),
            ("Debian GNU/Linux 11 (bullseye)", ""),
            ("Devuan GNU/Linux 6 (excalibur)", "devuan:6"),
            ("Kali GNU/Linux Rolling", "kali"),
            ("Kali GNU/Linux 2026.4", "kali"),
            ("Ubuntu 24.04.5 LTS", "ubuntu:24.04"),
            ("Ubuntu LTS 24.04", "ubuntu:24.04"),
            ("Linux Mint 22.3 Zena", "linuxmint:22"),
            ("Zorin OS 18.1", "zorin:18"),
            ("KDE neon User Edition", "neon:24"),
            ("KDE neon 6.8", "neon:24"),
            ("elementary OS 8", "elementary:8"),
            ("TUXEDO OS", "tuxedo:24.04"),
            ("TUXEDO OS 4", "tuxedo:24.04"),
            ("Rocky Linux 10.3 (Red Quartz)", "rocky:10"),
            ("Rocky Linux release 9.4 (Blue Onyx)", ""),
            ("CentOS Stream 10 (Coughlan)", "centos:10"),
            ("AlmaLinux release 10.1 (Heliotrope Lion)", "almalinux:10"),
            ("Fedora Linux 44 (Server Edition)", "fedora:44"),
            ("Fedora 44x", ""),
            ("Nobara Linux 44 (KDE)", "nobara:44"),
            ("Ultramarine 45", "ultramarine:45"),
        ] {
            assert_eq!(names(text, true).as_deref(), Some(all), "{text}");
        }
        for (text, all) in [
            ("MX 25.3 Infinity", "debian:12, debian:13, debian:14"),
            ("Ubuntu 24.04.5 LTS", "ubuntu:24.04, tuxedo:24.04"),
            ("Fedora release 44 (x)", "fedora:44, nobara:44"),
            ("Fedora release 45 (x)", "fedora:45, ultramarine:45"),
        ] {
            assert_eq!(names(text, false).as_deref(), Some(all), "{text}");
        }
        for text in [
            "Odd OS 3",
            "Ubuntuish 24.04",
            "Ubuntu\t24.04",
            "Debian",
            "",
            "MXL",
        ] {
            assert_eq!(names(text, true), None, "{text}");
        }
    }

    #[test]
    fn debian_version_says_which_it_is() {
        // autorewritten
        let noble = "ubuntu:24.04, linuxmint:22, zorin:18, neon:24, elementary:8, tuxedo:24.04";
        for (text, all) in [
            ("12.11", Some("debian:12")),
            ("13.8", Some("debian:13, devuan:6")),
            ("14", Some("debian:14")),
            ("11.7", Some("")),
            ("trixie/sid", Some(noble)),
            ("forky/sid", Some("debian:14, ubuntu:26.04")),
            ("bookworm/sid", Some("")),
            ("bullseye/sid", Some("")),
            ("buster/sid", Some("")),
            ("kali-rolling", Some("kali")),
            ("odd/sid", None),
            ("12.1/sid", None),
            ("trixie", None),
            ("", None),
        ] {
            assert_eq!(of_debian(text).map(offers).as_deref(), all, "{text}");
        }
    }

    #[test]
    fn the_files_that_name_a_release_come_before_the_kernel() {
        // autorewritten
        // The kernel is Debian 12's.
        let mut f = nameless(deb());
        release(&mut f, "/etc/debian_version", "11.7\n");
        let none = "By /etc/debian_version, 11.7, it looks like none that can be restored from a \
                    Mondo backup.  If you know that it is one, give --set os=ID:VERSION, which \
                    can be debian:12, debian:13, ";
        has(&asks(&f), none);
        let v = made(&f, &["os=debian:12"]);
        let against = ".  But by /etc/debian_version, 11.7, it";
        has(told(&v, "os_answered", "why"), against);
        assert!(change(&v).is_empty());
        release(&mut f, "/etc/debian_version", "12.11\n");
        let why = reason(&f, "os=debian:12");
        let own = ".  By /etc/debian_version, 12.11, it looks like Debian 12";
        assert!(why.ends_with(own), "{why}");

        // One leaves several, and the next fewer.
        let mut f = nameless(ubuefi());
        release(&mut f, "/etc/debian_version", "trixie/sid\n");
        let mint = "DISTRIB_ID=LinuxMint\nDISTRIB_DESCRIPTION=\"Linux Mint 22.3 Zena\"\n";
        release(&mut f, "/etc/lsb-release", mint);
        let own = "By /etc/debian_version, trixie/sid, and /etc/lsb-release, Linux Mint 22.3 \
                   Zena, it looks like Linux Mint 22: if";
        has(&asks(&f), own);
        let mut f = nameless(rlvm());
        let rocky = "Rocky Linux release 10.3 (Red Quartz)\n";
        release(&mut f, "/etc/redhat-release", rocky);
        has(&asks(&f), "(Red Quartz), it looks like Rocky Linux 10: if");
    }

    /// TUXEDO OS can have Ubuntu's name in the other files, but not in os-release.
    #[test]
    fn a_name_in_os_release_is_the_systems_own() {
        // autorewritten
        let mut f = nameless(ubuefi());
        let text = "DISTRIB_DESCRIPTION=\"Ubuntu 24.04.5 LTS\"\n";
        release(&mut f, "/etc/lsb-release", text);
        assert_eq!(offers(likely(&f).fits), "ubuntu:24.04, tuxedo:24.04");
        made(&f, &["os=tuxedo:24.04"]);
        f.os_release = shell(&[("NAME", "Ubuntu 24.04")]);
        let l = likely(&f);
        assert_eq!(offers(l.fits), "ubuntu:24.04");
        assert_eq!(l.by, ["the name in its os-release, Ubuntu 24.04,"]);
        let text = "this isn't TUXEDO OS 24.04: its os-release has the name Ubuntu 24.04";
        refused(&f, &["os=tuxedo:24.04"], USAGE, text);
    }

    #[test]
    fn a_file_of_a_release_is_told_as_it_is() {
        // autorewritten
        // Only the first description counts, understood or not.
        let mut f = nameless(deb());
        let two = "DISTRIB_DESCRIPTION=\"Odd OS\"\nDISTRIB_DESCRIPTION=\"Ubuntu 24.04\"\n";
        release(&mut f, "/etc/lsb-release", two);
        assert!(!asks(&f).contains("lsb-release"));
        // What can't be seen, or is a line of its own, can't forge anything.
        release(&mut f, "/etc/redhat-release", "Fedora 44 \x1b[2J\nmore\n");
        let odd = "By /etc/redhat-release, Fedora 44 \\033[2J\\012more, it can be Fedora 44 \
                   (fedora:44), Nobara 44 (nobara:44): if you know that it is one of these, give \
                   --set os=ID:VERSION.  The files";
        has(&asks(&f), odd);
        // Its own name comes before all of them.
        f.os_release = shell(&[("NAME", "Debian GNU/Linux 12 \x07")]);
        let text = asks(&f);
        has(
            &text,
            ": it has no ID, but the name Debian GNU/Linux 12 \\007.",
        );
        let own = "By the name in its os-release, Debian GNU/Linux 12 \\007, it looks like Debian";
        has(&text, own);
    }

    #[test]
    fn an_answer_against_the_name_in_os_release_is_refused() {
        // autorewritten
        let f = deb_with(&[("PRETTY_NAME", "Debian GNU/Linux 11 (bullseye)")]);
        let text = "--set os=debian:12: this isn't Debian 12: its os-release has the name Debian \
                    GNU/Linux 11 (bullseye)";
        refused(&f, &["os=debian:12"], USAGE, text);
        has(&asks(&f), "it looks like none that can be restored");
        for name in [
            "Debian GNU/Linux 12 (bookworm)",
            "Debian GNU/Linux",
            "Odd OS 3",
        ] {
            made(&deb_with(&[("PRETTY_NAME", name)]), &["os=debian:12"]);
        }
        let f = deb_with(&[("PRETTY_NAME", ""), ("NAME", "Ubuntu")]);
        refused(&f, &["os=debian:12"], USAGE, "has the name Ubuntu");
        let f = deb_with(&[("PRETTY_NAME", "Debian GNU/Linux"), ("NAME", "Ubuntu")]);
        made(&f, &["os=debian:12"]);
    }

    #[test]
    fn an_answer_against_the_version_in_os_release_is_refused() {
        // autorewritten
        // Both are wrong: the version is told.
        let f = deb_with(&[("VERSION_ID", "12.1"), ("NAME", "Ubuntu")]);
        let text = "this isn't Debian 13: its os-release has VERSION_ID=12.1";
        refused(&f, &["os=debian:13"], USAGE, text);
        let v = made(&deb_with(&[("VERSION_ID", "12")]), &["os=debian:12.4"]);
        assert_eq!(at(&v, "/os/version_id"), &"12.4".into());
        made(&deb_with(&[("VERSION_ID", "")]), &["os=debian:12"]);
        // An answer without one leaves the old, which isn't the user's then.
        let v = made(&deb_with(&[("VERSION_ID", "2026.4")]), &["os=kali"]);
        assert_eq!(at(&v, "/os/version_id"), &"2026.4".into());
        assert_eq!(from(&v, "/os/version_id"), "file");
    }

    #[test]
    fn the_refusal_says_what_the_other_files_say() {
        // autorewritten
        let text = asks(&nameless(deb()));
        let all = "the backup has no os-release that can be read, so it can't be told what system \
                   this is.  By the name of its newest kernel, 6.1.0-58-amd64, it looks like \
                   Debian 12: if that is so, give --set os=debian:12.  The files";
        assert!(text.starts_with(all), "{text}");
        let text = asks(&nameless(ubuefi()));
        has(&text, "KDE neon (neon:24), ");
        assert!(!text.contains("Debian 12"), "{text}");
        let mut f = nameless(rlvm());
        has(
            &asks(&f),
            "CentOS Stream 10 (centos:10): if you know that it",
        );
        // The directory on the EFI system partition is its own.
        keep(&mut f, "boot/efi/EFI/rocky/grubx64.efi");
        has(
            &asks(&f),
            " and what is in EFI/ (rocky) it looks like Rocky Linux 10:",
        );

        // One without ID can have a name still, and an empty ID is none.
        let odd = [("ID", ""), ("PRETTY_NAME", "Odd OS 3")];
        let own = "system this is: it has no ID, but the name Odd OS 3.  By";
        has(&asks(&deb_with(&odd)), own);
        has(&asks(&deb_with(&[])), "system this is: it has no ID.  By");
        let f = with(deb(), bad("set 3 is damaged"));
        has(&asks(&f), "system this is: set 3 is damaged.  By");
    }

    #[test]
    fn only_the_newest_kernel_that_says_something_counts() {
        // autorewritten
        let of_both = ["6.1.0-58-amd64", "6.12.9+deb13-amd64", "6.13.1_1"];
        let f = with_kernels(nameless(deb()), &of_both);
        let l = likely(&f);
        assert_eq!(offers(l.fits), "debian:13, devuan:6");
        let own = "the name of its newest kernel, 6.12.9+deb13-amd64,";
        assert_eq!(l.by, [own]);
        // It says so too where it is of a release that isn't taken, and then nothing
        // can be offered.
        let f = with_kernels(nameless(rlvm()), &["5.14.0-503.el9.x86_64"]);
        has(
            &asks(&f),
            "it looks like none that can be restored from a Mondo backup",
        );
        // But not against a file that has named a release: MX has kernels of others.
        let mut f = with_kernels(nameless(deb()), &["7.0.4-200.fc44.x86_64"]);
        release(&mut f, "/etc/debian_version", "13.8");
        let l = likely(&f);
        assert_eq!(offers(l.fits), "debian:13, devuan:6");
        assert_eq!(l.by, ["/etc/debian_version, 13.8,"]);
    }

    /// Of a kernel of nobody's only the family is left, and then MX's own file.
    #[test]
    fn without_a_name_the_family_is_left() {
        // autorewritten
        let mut f = with_kernels(nameless(deb()), &["6.12.8-1-liquorix-amd64"]);
        let l = likely(&f);
        let debians = SYSTEMS.iter().filter(|s| s.2 == Family::Debian);
        assert_eq!(offers(l.fits), offers(debians));
        assert_eq!(l.by, [format!("/{DEBIAN_LOADER}")]);
        // With something of the other family it is neither.
        keep(&mut f, "boot/grub2/grub.cfg");
        let l = likely(&f);
        assert_eq!((l.fits.len(), l.by.len()), (SYSTEMS.len(), 0));
        f.names.kept.remove("boot/grub2/grub.cfg");
        keep(&mut f, "etc/mx-version");
        let l = likely(&f);
        assert_eq!(offers(l.fits), "debian:12, debian:13, debian:14");
        let own = "/etc/mx-version, as MX Linux has it, which calls itself Debian,";
        assert_eq!(l.by, [own]);

        let l = likely(&with_kernels(nameless(rlvm()), &[]));
        assert!(l.fits.iter().all(|s| s.2 == Family::RedHat));
        assert_eq!(
            (l.fits.len(), &l.by[..]),
            (7, &["/boot/grub2/grub.cfg".into()][..])
        );
    }

    #[test]
    fn the_directories_on_the_efi_partition_say_which_it_can_be() {
        // autorewritten
        let debians = "debian:12, debian:13, debian:14";
        let ubuntus = "ubuntu:24.04, ubuntu:26.04";
        let like = "linuxmint:22, zorin:18, neon:24, elementary:8, tuxedo:24.04";
        for (names, dirs, all) in [
            // Two systems on one partition are both named.
            (
                "boot/efi/EFI/ubuntu/grubx64.efi boot/efi/EFI/debian/grubx64.efi",
                "debian, ubuntu",
                format!("{debians}, {ubuntus}, {like}"),
            ),
            // Ubuntu's GRUB makes `ubuntu`, for those made from it too.  In this spelling
            // it counts for Ubuntu alone.
            ("efi/EFI/Ubuntu/x", "Ubuntu", ubuntus.into()),
            // Those of no system here aren't told of.
            (
                "boot/EFI/BOOT/x boot/EFI/Microsoft/x boot/EFI/Debian/x",
                "Debian",
                debians.into(),
            ),
            (
                "boot/efi/EFI/fedora/shimx64.efi",
                "fedora",
                "fedora:44, fedora:45, nobara:44, ultramarine:45".into(),
            ),
        ] {
            let mut f = with_kernels(nameless(deb()), &[]);
            f.names.kept.remove(DEBIAN_LOADER);
            keep(&mut f, names);
            let l = likely(&f);
            assert_eq!(offers(l.fits), all, "{names}");
            assert_eq!(l.by[0], format!("what is in EFI/ ({dirs})"));
        }
    }

    /// Nothing changes but who says it, and what follows from that.
    #[test]
    fn with_the_right_answer_the_disks_are_the_same() {
        // autorewritten
        for (f, given) in [
            (deb(), "os=debian:12"),
            (ubuefi(), "os=ubuntu:24.04"),
            (rlvm(), "os=rocky:10"),
        ] {
            let was = made(&f, &[]);
            for found in [Found::Absent, bad("set 3"), shell(&[("NAME", "x")])] {
                let v = made(&with(f.clone(), found), &[given]);
                for part in ["storage", "boot", "firmware"] {
                    assert_eq!(v.get(part), was.get(part), "{given}: {part}");
                }
                assert_eq!(at(&v, "/os/id"), at(&was, "/os/id"));
                assert_eq!(from(&v, "/os/id"), "user");
                assert_eq!(from(&v, "/os/version_id"), "user");
                assert_eq!(told(&v, "os_answered", "level"), "start");
                assert_eq!(told(&v, "os_answered", "kind"), "answer");
                assert!(change(&v).is_empty());
                let why = told(&v, "os_answered", "why");
                has(why, ".  By the name of its newest kernel");
                assert_eq!(at(&v, "/mondo/grade/name"), &"unsure".into());
            }
        }
    }

    #[test]
    fn the_open_point_says_whose_word_it_is() {
        // autorewritten
        let v = made(&nameless(deb()), &["os=debian:12"]);
        let told = |key| told(&v, "os_answered", key);
        assert_eq!(told("what"), "the system is debian 12, as you say");
        let why = "no os-release says it (it isn't in the backup), and you gave --set \
                   os=debian:12.  By the name of its newest kernel, 6.1.0-58-amd64, it looks like \
                   Debian 12";
        assert_eq!(told("why"), why);
        let risk = "GRUB is put back in the way of the system that you named, and another one may \
                    not start with that.  The restored system has no os-release that says what it \
                    is, until the package with that file is installed again";
        assert_eq!(told("risk"), risk);
        // Signs of both families, and no more.
        let mut f = with_kernels(nameless(deb()), &["6.12.30_1"]);
        keep(&mut f, "boot/grub2/grub.cfg");
        let why = reason(&f, "os=debian:12");
        let nothing = ".  Nothing else in the backup says which it is";
        assert!(why.ends_with(nothing), "{why}");
    }

    #[test]
    fn a_name_that_only_the_user_knows_is_never_tested() {
        // autorewritten
        let v = made(&nameless(deb()), &["os=debian:13"]);
        assert_eq!(at(&v, "/mondo/grade/name"), &"unsure".into());
        // Its kernel says another: that is told, and what it would be.
        let why = told(&v, "os_answered", "why");
        has(why, ".  But by the name of its newest kernel");
        assert_eq!(change(&v), ["os=debian:12".into()]);
        // What the answer doesn't say isn't blamed on a file that is there.
        let what = told(&v, "not_known", "what");
        has(what, "VERSION_CODENAME (no os-release says it)");
        // Of several none is offered.
        let v = made(&nameless(ubuefi()), &["os=debian:12"]);
        has(told(&v, "os_answered", "why"), ".  But by the name of its");
        assert!(change(&v).is_empty());
    }

    #[test]
    fn an_answer_that_the_files_rule_out_is_refused() {
        // autorewritten
        let no = |f: Facts, set: &str, text: &str| refused(&nameless(f), &[set], USAGE, text);
        no(deb(), "os=rocky:10", "this isn't Rocky Linux 10");
        // Of its kernels the newest is enough.
        let text = "this isn't Fedora 44: the backup has \
                    /usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 and \
                    /var/lib/dpkg/info/initramfs-tools.md5sums and the kernel 6.1.0-58-amd64, as \
                    only Debian and the systems made from it have";
        no(deb(), "os=fedora:44", text);
        let text = "this isn't Debian 12: the backup has /boot/grub2/grub.cfg and the kernel \
                    6.12.0-264.25.1.el10_3.x86_64, as Fedora, Red Hat's and the systems made from \
                    them have";
        no(rlvm(), "os=debian:12", text);
        let odd = with_kernels(deb(), &["6.12.9\x07+deb13-amd64"]);
        no(odd, "os=rocky:10", "the kernel 6.12.9\\007+deb13-amd64, as");
    }

    /// As Void is, say: a loader and GRUB where others have them too, and a kernel
    /// whose name says nothing.
    #[test]
    fn a_system_of_neither_family_is_not_called_one_and_can_not_be_named_so() {
        // autorewritten
        let mut f = with_kernels(nameless(deb()), &["6.12.30_1"]);
        let debians = |n: &str| n.contains("dpkg") || n == DEBIAN_LOADER;
        f.names.kept.retain(|n, _| !debians(n));
        keep(&mut f, "usr/lib64/ld-linux-x86-64.so.2");
        let any =
            "system this is.  If you know it, give --set os=ID:VERSION, which can be debian:12,";
        has(&asks(&f), any);
        for (set, why) in [
            (
                "os=debian:12",
                "the backup has nothing that only Debian and the systems made from it have",
            ),
            (
                "os=rocky:10",
                "the backup has nothing that Fedora, Red Hat's and the systems made from them have",
            ),
        ] {
            refused(&f, &[set], USAGE, why);
        }
    }

    #[test]
    fn it_is_no_way_round_what_os_release_says() {
        // autorewritten
        for f in [deb(), rlvm()] {
            refused(&f, &["os=debian:12"], USAGE, "os");
            refused(&f, &["os=debian:12"], USAGE, "nothing it could set");
        }
        let arch = deb_with(&[("ID", "arch")]);
        refused(&arch, &["os=debian:12"], "os_unsupported", "arch");
        // Nor round what is no Debian, or what isn't taken for another reason.
        for (keeps, text) in [
            ("usr/bin/pveversion", "the system is Proxmox VE; bko-holt"),
            ("ostree", "image-based"),
        ] {
            let mut f = nameless(deb());
            keep(&mut f, keeps);
            refused(&f, &[], "os_unsupported", text);
            refused(&f, &["os=debian:12"], "os_unsupported", text);
        }
        let mut f = nameless(deb());
        f.crypttab = Found::Here(vec!["root".into()]);
        refused(&f, &["os=debian:12"], "luks", "root");
    }

    #[test]
    fn an_os_release_that_is_not_understood_can_be_answered_for() {
        // autorewritten
        let odd = Bad::NotUnderstood(NotUnderstood {
            what: "/etc/os-release".into(),
            line: 2,
            text: "?".into(),
        });
        let f = with(deb(), Found::Bad(odd));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "not_understood");
        let start = "/etc/os-release, line 2 isn't understood: ?.  By the name";
        assert!(s.why.text.starts_with(start), "{}", s.why.text);
        has(&s.why.text, "give --set os=debian:12");
        has(&reason(&f, "os=debian:12"), "line 2");
        // Of a system without releases only the name.
        let v = made(&f, &["os=kali"]);
        assert_eq!(from(&v, "/os/id"), "user");
        assert_eq!(from(&v, "/os/version_codename"), "user");
        assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null));
    }

    /// The GRUB of all that are made from Ubuntu looks into its directory, `EFI/ubuntu`.
    #[test]
    fn one_that_is_named_is_made_from_ubuntu_all_the_same() {
        // autorewritten
        let mut f = nameless(ubuefi());
        for file in &mut f.esps[0].files {
            file.path = file.path.replace("EFI/ubuntu", "EFI/neon");
        }
        f.esps[0].csv.clear();
        keep(&mut f, "boot/efi/EFI/ubuntu");
        for (set, asks_for_it) in [
            ("os=ubuntu:24.04", true),
            ("os=linuxmint:22", true),
            ("os=zorin:18", true),
            ("os=neon:24", true),
            ("os=elementary:8", true),
            ("os=tuxedo:24.04", true),
            ("os=debian:13", false),
            ("os=kali", false),
        ] {
            let v = made(&f, &[set]);
            assert_eq!(all_open(&v).contains(&"efi_grub"), asks_for_it, "{set}");
        }
    }

    /// A line without a value is as good as none.
    #[test]
    fn an_empty_codename_is_no_codename() {
        // autorewritten
        for os in [
            &[("VERSION_CODENAME", "")][..],
            &[("NAME", "Kali GNU/Linux"), ("VERSION_CODENAME", "")],
            &[("NAME", "Kali GNU/Linux")],
        ] {
            let v = made(&deb_with(os), &["os=kali"]);
            assert_eq!(at(&v, "/os/version_codename"), &"kali-rolling".into());
            let what = "the system is kali, as you say";
            assert_eq!(told(&v, "os_answered", "what"), what);
        }
        // One with a value stays, and is the file's.
        let v = made(&deb_with(&[("VERSION_CODENAME", "own")]), &["os=kali"]);
        assert_eq!(at(&v, "/os/version_codename"), &"own".into());
        assert_eq!(from(&v, "/os/version_codename"), "file");
    }
}
