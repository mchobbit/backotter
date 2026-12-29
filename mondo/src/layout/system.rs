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

/// Ubuntu and those with its kernels, and for most with its directory on the ESP.
const TUXEDO: &str = "tuxedo";
const UBUNTU: [&str; 6] = ["ubuntu", "linuxmint", "zorin", "neon", "elementary", TUXEDO];
/// Those with Fedora's kernels, `.fc44`, and with Red Hat's, `.el10`.
const FEDORA: [&str; 3] = ["fedora", "nobara", "ultramarine"];
const RED_HAT: [&str; 3] = ["rocky", "almalinux", "centos"];

/// How the systems call themselves in os-release, `/etc/lsb-release` and
/// `/etc/redhat-release`, and whether the number that comes after it is the release's.
const NAMES: [(&str, &str, bool); 16] = [
    ("Debian GNU/Linux", "debian", true),
    ("Ubuntu", UBUNTU[0], true),
    ("Linux Mint", "linuxmint", true),
    ("Zorin OS", "zorin", true),
    ("KDE neon", "neon", false),
    ("elementary OS", "elementary", true),
    ("TUXEDO OS", TUXEDO, false),
    ("Devuan GNU/Linux", "devuan", true),
    ("Kali GNU/Linux", "kali", false),
    // In its lsb-release, with a number of its own.
    ("MX", "debian", false),
    ("Rocky Linux", "rocky", true),
    ("AlmaLinux", "almalinux", true),
    ("CentOS Stream", "centos", true),
    ("Fedora", FEDORA[0], true),
    ("Nobara", FEDORA[1], true),
    ("Ultramarine", FEDORA[2], true),
];

/// The systems of `SYSTEMS` that TEXT, a name like `Debian GNU/Linux 11 (bullseye)`,
/// can be, if it is one of `NAMES`.  None of them where it is another release.
/// OWN: it is from os-release.  In the other files those that are made from Ubuntu
/// and Fedora can have the name of these.
fn of_name(text: &str, own: bool) -> Option<Vec<&'static System>> {
    let of = |name: &str| {
        let rest = text.strip_prefix(name)?;
        (rest.is_empty() || rest.starts_with(' ')).then_some(rest)
    };
    let (id, rest) = NAMES
        .iter()
        .find_map(|(name, id, number)| Some((*id, of(name)?, *number)))
        .map(|(id, rest, number)| (id, rest.split(' ').filter(move |_| number)))?;
    let digit = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit());
    let release = rest.into_iter().find(digit).map(major);
    let like: &[&str] = match id {
        "ubuntu" if !own => &[UBUNTU[0], TUXEDO],
        "fedora" if !own => &FEDORA,
        _ => &[],
    };
    let is = |s: &&System| {
        let same = s.0 == id || like.contains(&s.0);
        same && release.is_none_or(|r| s.1 == "*" || s.1 == r)
    };
    Some(SYSTEMS.iter().filter(is).collect())
}

/// The same of TEXT in `/etc/debian_version`: `13.8`, or in what is made from Debian
/// before its next release `trixie/sid`.
fn of_debian(text: &str) -> Option<Vec<&'static System>> {
    let which = |is: &dyn Fn(&str, &str) -> bool| {
        let all = SYSTEMS.iter().filter(|s| is(s.0, s.1));
        Some(all.collect())
    };
    if text == "kali-rolling" {
        return which(&|id, _| id == "kali");
    }
    let ubuntu = |v: &'static str| {
        move |id: &str, own: &str| match id {
            "ubuntu" | TUXEDO => own == v,
            _ => UBUNTU.contains(&id) && v == "24",
        }
    };
    match text.strip_suffix("/sid") {
        Some("trixie") => return which(&ubuntu("24")),
        Some("forky") => {
            let ubuntu = ubuntu("26");
            return which(&|id, v| ubuntu(id, v) || (id, v) == ("debian", "14"));
        }
        // Of one that isn't taken.
        Some("bookworm" | "bullseye" | "buster") => return Some(Vec::new()),
        Some(_) => return None,
        None => {}
    }
    let n: u32 = major(text).parse().ok()?;
    which(&|id, v| match id {
        "debian" => v.parse() == Ok(n),
        "devuan" => v.parse().ok().map(|v: u32| v + 7) == Some(n),
        _ => false,
    })
}

/// The name in an os-release that has no ID.
fn own_name(facts: &Facts) -> Option<&str> {
    let os = facts.os_release.here()?;
    let get = |k| os.get(k).filter(|v| !v.is_empty());
    Some(get("PRETTY_NAME").or_else(|| get("NAME"))?)
}

/// What the files that say what system it is leave: each, with its words.
fn of_files(facts: &Facts) -> Vec<(String, Vec<&'static System>)> {
    let own = own_name(facts).and_then(|n| {
        let what = format!("the name in its os-release, {},", show(n.as_bytes()));
        Some((what, of_name(n, true)?))
    });
    let others = facts.releases.iter().filter_map(|(path, text)| {
        let text = text.trim();
        let (is, all) = match path.as_str() {
            "/etc/debian_version" => (text, of_debian(text)?),
            "/etc/lsb-release" => {
                let mut lines = text.lines();
                let name = lines.find_map(|l| l.strip_prefix("DISTRIB_DESCRIPTION="))?;
                let name = name.trim_matches('"');
                (name, of_name(name, false)?)
            }
            _ => (text, of_name(text, false)?),
        };
        Some((format!("{path}, {},", show(is.as_bytes())), all))
    });
    own.into_iter().chain(others).collect()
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

/// Every system that `layout` takes: its name, and what `--set os=` takes for it.
pub fn all() -> impl Iterator<Item = (&'static str, String)> {
    SYSTEMS.iter().map(|s| (s.3, offer(s)))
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

/// Whose kernel is called RELEASE, if a name says that: the family, and which of
/// `SYSTEMS`.  None of them where it is another release's.
fn of_kernel(release: &str) -> Option<(Family, Vec<&'static System>)> {
    // Of `6.12.0-55.12.1.el10_0.x86_64` and `6.12.107+deb13-amd64`.
    let number = |tag: &str| {
        let (_, rest) = release.split_once(tag)?;
        let end = rest.find(|c: char| !c.is_ascii_digit());
        rest[..end.unwrap_or(rest.len())].parse::<u32>().ok()
    };
    let which = |family, is: &dyn Fn(&str, Option<u32>) -> bool| {
        let all = SYSTEMS.iter().filter(|s| is(s.0, s.1.parse().ok()));
        Some((family, all.collect()))
    };
    if let Some(n) = number(".el") {
        return which(Family::RedHat, &|id, v| {
            RED_HAT.contains(&id) && v == Some(n)
        });
    }
    if let Some(n) = number(".fc") {
        return which(Family::RedHat, &|id, v| {
            FEDORA.contains(&id) && v == Some(n)
        });
    }
    let debian = |n: u32| {
        // Devuan 6 is made from Debian 13, and has its kernels.
        which(Family::Debian, &|id, v| match id {
            "debian" => v == Some(n),
            "devuan" => v.map(|v| v + 7) == Some(n),
            _ => false,
        })
    };
    if let Some(n) = number("+deb") {
        return debian(n);
    }
    if release.ends_with("+kali-amd64") {
        return which(Family::Debian, &|id, _| id == "kali");
    }
    if release.ends_with("-tuxedo") {
        return which(Family::Debian, &|id, _| id == "tuxedo");
    }
    // The first releases here of Ubuntu, and of Debian, have a 6.
    let old = release.split('.').next()?.parse::<u32>().ok()? < 6;
    if release.ends_with("-generic") {
        return which(Family::Debian, &|id, _| UBUNTU.contains(&id) && !old);
    }
    // Without `+deb` up to 12: `6.1.0-58-amd64`.  Not `6.12.8-1-liquorix-amd64`.
    let (_, build) = release.strip_suffix("-amd64")?.split_once('-')?;
    let own = !build.is_empty() && build.bytes().all(|b| b.is_ascii_digit());
    own.then(|| debian(if old { 11 } else { 12 }))?
}

/// What the systems of FAMILY have, and none of the other has, as far as the backup
/// has it.
fn signs(facts: &Facts, family: Family) -> Vec<String> {
    let files: &[&str] = match family {
        Family::Debian => &[DEBIAN_LOADER, DPKG[0], DPKG[1]],
        Family::RedHat => &["boot/grub2/grub.cfg"],
    };
    let there = files.iter().filter(|n| facts.names.kept.contains_key(**n));
    let mut all: Vec<String> = there.map(|n| format!("/{n}")).collect();
    let own = |k: &String| of_kernel(k).is_some_and(|(f, _)| f == family);
    let kernel = kernels(facts).into_iter().rev().find(own);
    all.extend(kernel.map(|k| format!("the kernel {k}")));
    all
}

/// The systems that the other files leave, and which files say so.
struct Likely {
    fits: Vec<&'static System>,
    by: Vec<String>,
}

fn likely(facts: &Facts) -> Likely {
    let mut out = Likely {
        fits: SYSTEMS.iter().collect(),
        by: Vec::new(),
    };
    for (what, all) in of_files(facts) {
        out.only(what, true, &|s| all.contains(&s));
    }
    // After an upgrade the older ones are the last release's.
    let newest = kernels(facts).into_iter().rev();
    let mut newest = newest.filter_map(|k| Some((of_kernel(&k)?.1, k)));
    if let Some((fits, k)) = newest.next() {
        let k = show(k.as_bytes());
        let what = format!("the name of its newest kernel, {k},");
        out.only(what, true, &|s| fits.contains(&s));
    }
    if facts.names.kept.contains_key(MX) {
        let what = "/etc/mx-version, as MX Linux has it, which calls itself Debian,";
        out.only(what.into(), false, &|s| s.0 == "debian");
    }
    // There can be another system's beside its own.
    let on_esp = facts.names.kept.keys().filter_map(|n| names::esp(n));
    let dirs: BTreeSet<&str> = on_esp.filter_map(|(_, p)| p.split('/').nth(1)).collect();
    let of_dir = |d: &str, s: &System| {
        let shared = [&UBUNTU[..], &FEDORA].into_iter().find(|l| l[0] == d);
        shared.map_or(s.0.eq_ignore_ascii_case(d), |l| l.contains(&s.0))
    };
    let known = |d: &&&str| SYSTEMS.iter().any(|s| of_dir(d, s));
    let known: Vec<&str> = dirs.iter().filter(known).copied().collect();
    let what = format!("what is in EFI/ ({})", known.join(", "));
    out.only(what, false, &|s| known.iter().any(|d| of_dir(d, s)));
    for (family, other) in [
        (Family::Debian, Family::RedHat),
        (Family::RedHat, Family::Debian),
    ] {
        let own = signs(facts, family);
        if let (Some(n), true) = (own.first(), signs(facts, other).is_empty()) {
            out.only(n.clone(), false, &|s| s.2 == family);
        }
    }
    out
}

impl Likely {
    /// WHAT leaves those that IS says.  What would leave none says nothing: MX Linux can
    /// have a kernel of others.  But the first can say that it is a system which isn't
    /// taken, if it is SURE.
    fn only(&mut self, what: String, sure: bool, is: &dyn Fn(&System) -> bool) {
        let left: Vec<_> = self.fits.iter().copied().filter(|s| is(s)).collect();
        let none = left.is_empty() && !(sure && self.by.is_empty());
        if !none && left.len() < self.fits.len() {
            self.fits = left;
            self.by.push(what);
        }
    }

    /// `By the name of its newest kernel, 6.1.0-58-amd64, it looks like Debian 12`.
    fn text(&self, by: &str) -> Option<String> {
        let what = Some(self.by.join(" and ")).filter(|b| !b.is_empty())?;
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
    match &facts.os_release {
        Found::Here(os) => {
            let get = |k| os.get(k).filter(|v| !v.is_empty());
            let name = own_name(facts).map_or_else(String::new, |n| {
                format!(", but the name {}", show(n.as_bytes()))
            });
            get("ID").is_none().then(|| format!("it has no ID{name}"))
        }
        Found::Absent => Some("it isn't in the backup".into()),
        Found::Bad(Bad::Unreadable { why, .. }) => Some(why.clone()),
        Found::Bad(b) => Some(Refusal::from(b.clone()).text),
    }
}

/// The refusal where nothing says what system it is, with the way to say it.
pub(super) fn unknown(facts: &Facts) -> Option<Refusal> {
    let why = lacking(facts)?;
    let (code, start) = match &facts.os_release {
        Found::Bad(Bad::NotUnderstood(_)) => ("not_understood", why),
        found => {
            let why = Some(why).filter(|_| !matches!(found, Found::Absent));
            let why = why.map_or_else(String::new, |w| format!(": {w}"));
            let text = "the backup has no os-release that can be read, so it can't be told what \
                        system this is";
            ("os_unknown", format!("{text}{why}"))
        }
    };
    let likely = likely(facts);
    let all = || {
        let all = offers(&SYSTEMS);
        format!("give --set os=ID:VERSION, which can be {all}")
    };
    let way = match (likely.text("By"), &likely.fits[..]) {
        (Some(it), []) => format!("{it}.  If you know that it is one, {}", all()),
        (Some(it), [one]) => format!("{it}: if that is so, give --set os={}", offer(one)),
        (Some(it), _) => {
            format!("{it}: if you know that it is one of these, give --set os=ID:VERSION")
        }
        (None, _) => format!("If you know it, {}", all()),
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
    let Some(set) = &facts.os_set else {
        return Ok(());
    };
    if !signs(facts, family).is_empty() {
        return Ok(());
    }
    let (other, own, others) = match family {
        Family::Debian => (Family::RedHat, DEBIAN, RED_HATS),
        Family::RedHat => (Family::Debian, RED_HATS, DEBIAN),
    };
    let against = signs(facts, other).join(" and ");
    let why = if against.is_empty() {
        format!("the backup has nothing that {own} have")
    } else {
        format!(
            "the backup has {}, as {others} have",
            show(against.as_bytes())
        )
    };
    Err(not_it(&set.answer, &why))
}

const DEBIAN: &str = "only Debian and the systems made from it";
const RED_HATS: &str = "Fedora, Red Hat's and the systems made from them";

/// FACTS with the system that the user names, where no os-release does.
///
/// # Errors
///
/// `usage`: it can't be that one.
pub(super) fn answered<'a>(
    facts: Cow<'a, Facts>,
    asked: &Asked<'_>,
) -> Result<Cow<'a, Facts>, Refusal> {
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
    let (id, version) = given.split_once(':').unwrap_or((given, ""));
    let mut os = facts.os_release.here().cloned().unwrap_or_default();
    let own = os.get("VERSION_ID").filter(|v| !v.is_empty()).cloned();
    if let Some(own) = own.filter(|v| !version.is_empty() && major(v) != major(version)) {
        let own = show(own.as_bytes());
        return Err(not_it(
            given,
            &format!("its os-release has VERSION_ID={own}"),
        ));
    }
    if let Some(name) = own_name(&facts) {
        if of_name(name, true).is_some_and(|all| !all.contains(&system)) {
            let name = show(name.as_bytes());
            return Err(not_it(
                given,
                &format!("its os-release has the name {name}"),
            ));
        }
    }
    let mut keys = vec!["id"];
    os.insert("ID".into(), id.into());
    if !version.is_empty() {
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
    if UBUNTU.contains(&id) {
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

/// The open point for it, if there is one.
pub(super) fn say(work: &mut Work<'_>) {
    let facts = work.facts;
    let Some(Set {
        answer: given,
        keys,
        why,
    }) = &facts.os_set
    else {
        return;
    };
    let likely = likely(facts);
    let fits = named(given).is_some_and(|s| likely.fits.iter().any(|l| l.0 == s.0 && l.1 == s.1));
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
    let paths = keys.iter().map(|k| format!("/os/{k}")).collect();
    let from = (Whence::User, "--set");
    work.marks
        .open("os_answered", OpenKind::Answer, paths, from, words);
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Answers, NotUnderstood};
    use super::*;
    use crate::json::Value;

    /// A line without a value is as good as none.
    #[test]
    fn an_empty_codename_is_no_codename() {
        for os in [
            &[("VERSION_CODENAME", "")][..],
            &[("NAME", "Kali GNU/Linux"), ("VERSION_CODENAME", "")],
            &[("NAME", "Kali GNU/Linux")],
        ] {
            let v = made(&with(deb(), shell(os)), &["os=kali"]);
            assert_eq!(at(&v, "/os/version_codename"), &Value::from("kali-rolling"));
            assert_eq!(
                told(&v, "os_answered", "what"),
                "the system is kali, as you say"
            );
        }
    }

    /// F, whose os-release is FOUND.
    fn with(f: Facts, found: Found<super::super::conf::Shell>) -> Facts {
        let mut f = f;
        f.os_release = found;
        f
    }

    fn nameless(f: Facts) -> Facts {
        with(f, Found::Absent)
    }

    fn asks(f: &Facts) -> String {
        let s = stopped(f, &[]);
        assert_eq!(s.why.code, "os_unknown", "{}", s.why.text);
        s.why.text
    }

    fn point(v: &Value) -> &Value {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let it = all.find(|o| o.get_str("code") == Some("os_answered"));
        it.expect("no os_answered")
    }

    #[test]
    fn the_answer_is_a_system_that_layout_takes() {
        for s in &SYSTEMS {
            let a = offer(s);
            assert_eq!(form(&a), Ok(a.clone()));
            assert_eq!(named(&a), Some(s), "{a}");
        }
        // The list for programs is the table: the names, and the same words.
        let list: Vec<_> = all().collect();
        let table: Vec<_> = SYSTEMS.iter().map(|s| (s.3, offer(s))).collect();
        assert_eq!(list, table);
        for (value, text) in [
            ("debian", "the version too: debian:12, debian:13, debian:14"),
            ("debian:", "such as debian:12"),
            ("debian:twelve", "such as debian:12"),
            ("debian:12:1", "such as debian:12"),
            ("", "It takes debian:12,"),
            ("debian:11", "can't restore this release"),
            ("ubuntu:22.04", "can't restore this release"),
            ("rocky:9", "It takes debian:12,"),
            ("arch", "not from a Mondo backup yet"),
            ("freebsd:15", "Mondo Rescue is for Linux alone"),
        ] {
            let why = form(value).unwrap_err();
            assert!(why.contains(text), "{value}: {why}");
        }
        assert!(Answers::parse(&["os=ubuntu:24.04"]).is_ok());
        assert!(Answers::parse(&["os.id=ubuntu"]).is_err());
    }

    #[test]
    fn a_kernels_name_says_whose_it_is() {
        let names = |release: &str| {
            let (family, all) = of_kernel(release)?;
            assert!(all.iter().all(|s| s.2 == family), "{release}");
            Some(offers(all))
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
            (
                "6.12.0-55.12.1.el10_0.x86_64",
                "rocky:10, almalinux:10, centos:10",
            ),
            ("7.0.4-200.fc44.x86_64", "fedora:44, nobara:44"),
            ("7.0.4-200.fc45.x86_64", "fedora:45, ultramarine:45"),
            // Of releases that aren't taken.
            ("5.10.0-30-amd64", ""),
            ("5.15.0-91-generic", ""),
            ("5.14.0-503.el9.x86_64", ""),
            ("6.9.4-100.fc43.x86_64", ""),
        ] {
            assert_eq!(names(release).as_deref(), Some(all), "{release}");
        }
        for release in ["6.12.8-1-liquorix-amd64", "6.6.15-amd64", "6.9.0", "x", ""] {
            assert_eq!(names(release), None, "{release}");
        }
    }

    /// The names as they were seen, in os-release and in the other files.
    #[test]
    fn a_systems_name_says_which_it_is() {
        let names = |text: &str, own: bool| of_name(text, own).map(offers);
        for (text, all) in [
            ("Debian GNU/Linux 12 (bookworm)", "debian:12"),
            ("Debian GNU/Linux", "debian:12, debian:13, debian:14"),
            ("Debian GNU/Linux 11 (bullseye)", ""),
            ("Devuan GNU/Linux 6 (excalibur)", "devuan:6"),
            ("Kali GNU/Linux Rolling", "kali"),
            ("Ubuntu 24.04.5 LTS", "ubuntu:24.04"),
            ("Linux Mint 22.3 Zena", "linuxmint:22"),
            ("Zorin OS 18.1", "zorin:18"),
            ("KDE neon User Edition", "neon:24"),
            ("KDE neon 6.8", "neon:24"),
            ("elementary OS 8", "elementary:8"),
            ("TUXEDO OS", "tuxedo:24.04"),
            ("Rocky Linux 10.3 (Red Quartz)", "rocky:10"),
            ("Rocky Linux release 9.4 (Blue Onyx)", ""),
            ("CentOS Stream 10 (Coughlan)", "centos:10"),
            ("AlmaLinux release 10.1 (Heliotrope Lion)", "almalinux:10"),
            ("Fedora Linux 44 (Server Edition)", "fedora:44"),
            ("Ultramarine 45", "ultramarine:45"),
        ] {
            assert_eq!(names(text, true).as_deref(), Some(all), "{text}");
        }
        let beside = [
            ("MX 25.3 Infinity", "debian:12, debian:13, debian:14"),
            ("Ubuntu 24.04.5 LTS", "ubuntu:24.04, tuxedo:24.04"),
            ("Fedora release 45 (x)", "fedora:45, ultramarine:45"),
        ];
        for (text, all) in beside {
            assert_eq!(names(text, false).as_deref(), Some(all), "{text}");
        }
        for text in ["Odd OS 3", "Ubuntuish 24.04", "Debian", "", "MXL"] {
            assert_eq!(names(text, true), None, "{text}");
        }
        let of = "ubuntu:24.04, linuxmint:22, zorin:18, neon:24, elementary:8, tuxedo:24.04";
        for (text, all) in [
            ("12.11", Some("debian:12")),
            ("13.8", Some("debian:13, devuan:6")),
            ("11.7", Some("")),
            ("trixie/sid", Some(of)),
            ("forky/sid", Some("debian:14, ubuntu:26.04")),
            ("bookworm/sid", Some("")),
            ("kali-rolling", Some("kali")),
            ("odd/sid", None),
            ("", None),
        ] {
            assert_eq!(of_debian(text).map(offers).as_deref(), all, "{text}");
        }
    }

    #[test]
    fn the_files_that_name_a_release_come_before_the_kernel() {
        let release = |f: &mut Facts, path: &str, text: &str| {
            f.releases.insert(path.into(), text.into());
        };
        // The kernel is Debian 12's.
        let mut f = nameless(deb());
        release(&mut f, "/etc/debian_version", "11.7\n");
        let text = asks(&f);
        let none = "By /etc/debian_version, 11.7, it looks like none that can be restored";
        assert!(text.contains(none), "{text}");
        let v = made(&f, &["os=debian:12"]);
        let why = point(&v).get_str("why").unwrap();
        assert!(
            why.contains(".  But by /etc/debian_version, 11.7, it"),
            "{why}"
        );
        assert!(point(&v).arr_at(&["change"]).is_empty());
        release(&mut f, "/etc/debian_version", "12.11\n");
        let v = made(&f, &["os=debian:12"]);
        let why = point(&v).get_str("why").unwrap();
        let own = ".  By /etc/debian_version, 12.11, it looks like Debian 12";
        assert!(why.ends_with(own), "{why}");

        // One leaves several, and the next fewer.
        let mut f = nameless(ubuefi());
        release(&mut f, "/etc/debian_version", "trixie/sid\n");
        let mint = "DISTRIB_ID=LinuxMint\nDISTRIB_DESCRIPTION=\"Linux Mint 22.3 Zena\"\n";
        release(&mut f, "/etc/lsb-release", mint);
        let text = asks(&f);
        let own = "By /etc/debian_version, trixie/sid, and /etc/lsb-release, Linux Mint 22.3 \
                   Zena, it looks like Linux Mint 22: if";
        assert!(text.contains(own), "{text}");
        let mut f = nameless(rlvm());
        release(
            &mut f,
            "/etc/redhat-release",
            "Rocky Linux release 10.3 (Red Quartz)\n",
        );
        let own = "(Red Quartz), it looks like Rocky Linux 10: if";
        assert!(asks(&f).contains(own));
    }

    #[test]
    fn an_answer_against_the_name_in_os_release_is_refused() {
        let named = |n: &str| with(deb(), shell(&[("PRETTY_NAME", n)]));
        let f = named("Debian GNU/Linux 11 (bullseye)");
        let text =
            "this isn't Debian 12: its os-release has the name Debian GNU/Linux 11 (bullseye)";
        refused(&f, &["os=debian:12"], USAGE, text);
        let text = asks(&f);
        assert!(
            text.contains("it looks like none that can be restored"),
            "{text}"
        );
        for n in [
            "Debian GNU/Linux 12 (bookworm)",
            "Debian GNU/Linux",
            "Odd OS 3",
        ] {
            made(&named(n), &["os=debian:12"]);
        }
        let f = with(deb(), shell(&[("NAME", "Ubuntu")]));
        refused(&f, &["os=debian:12"], USAGE, "has the name Ubuntu");
    }

    #[test]
    fn the_refusal_says_what_the_other_files_say() {
        let text = asks(&nameless(deb()));
        let own = "By the name of its newest kernel, 6.1.0-";
        assert!(text.contains(own), "{text}");
        let one = "it looks like Debian 12: if that is so, give --set os=debian:12.  The files";
        assert!(text.contains(one), "{text}");
        let text = asks(&nameless(ubuefi()));
        assert!(text.contains("KDE neon (neon:24), "), "{text}");
        assert!(!text.contains("Debian 12"), "{text}");
        let mut f = nameless(rlvm());
        assert!(asks(&f).contains("CentOS Stream 10 (centos:10): if you know that it"));
        // The directory on the EFI system partition is its own.
        keep(&mut f, "boot/efi/EFI/rocky/grubx64.efi");
        let text = asks(&f);
        assert!(text.contains("it looks like Rocky Linux 10:"), "{text}");

        // One without ID can have a name still.
        let f = with(deb(), shell(&[("PRETTY_NAME", "Odd OS 3")]));
        assert!(asks(&f).contains(": it has no ID, but the name Odd OS 3.  By"));
        assert!(asks(&with(deb(), bad("set 3 is damaged"))).contains(": set 3 is damaged.  By"));

        // A kernel of nobody's: only the family is left, and then MX's own file.
        let mut f = nameless(deb());
        f.names.kept.retain(|n, _| !n.contains("6.1.0"));
        let own = "boot/vmlinuz-6.12.8-1-liquorix-amd64 usr/lib/modules/6.12.8-1-liquorix-amd64";
        keep(&mut f, own);
        let l = likely(&f);
        assert!(l.fits.iter().all(|s| s.2 == Family::Debian), "{:?}", l.fits);
        assert!(l.fits.len() > 5);
        assert_eq!(l.by, [format!("/{DEBIAN_LOADER}")]);
        keep(&mut f, "etc/mx-version");
        let l = likely(&f);
        assert!(l.fits.iter().all(|s| s.0 == "debian"), "{:?}", l.fits);
    }

    #[test]
    fn two_systems_on_one_efi_partition_are_both_named() {
        let mut f = nameless(ubuefi());
        f.names.kept.retain(|n, _| !n.contains("-generic"));
        keep(
            &mut f,
            "boot/efi/EFI/debian/grubx64.efi boot/efi/EFI/ubuntu/grubx64.efi",
        );
        let all = offers(likely(&f).fits);
        assert!(
            all.starts_with("debian:12, ") && all.contains("ubuntu:24.04"),
            "{all}"
        );
        assert!(!all.contains("kali") && !all.contains("rocky"), "{all}");
    }

    /// Nothing changes but who says it, and what follows from that.
    #[test]
    fn with_the_right_answer_the_disks_are_the_same() {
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
                let o = point(&v);
                assert_eq!(o.get_str("level"), Some("start"));
                assert_eq!(o.get_str("kind"), Some("answer"));
                assert!(o.arr_at(&["change"]).is_empty());
                let why = o.get_str("why").unwrap();
                assert!(why.contains(".  By the name of its newest kernel"), "{why}");
                assert_eq!(at(&v, "/mondo/grade/name"), &"unsure".into());
            }
        }
    }

    #[test]
    fn a_name_that_only_the_user_knows_is_never_tested() {
        let v = made(&nameless(deb()), &["os=debian:13"]);
        assert_eq!(at(&v, "/mondo/grade/name"), &"unsure".into());
        // Its kernel says another: that is told, and what it would be.
        let o = point(&v);
        let why = o.get_str("why").unwrap();
        assert!(
            why.contains(".  But by the name of its newest kernel"),
            "{why}"
        );
        assert_eq!(o.arr_at(&["change"]), ["os=debian:12".into()]);
        // What the answer doesn't say isn't blamed on a file that is there.
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let unknown = all.find(|o| o.get_str("code") == Some("not_known"));
        let what = unknown.unwrap().get_str("what").unwrap();
        assert!(
            what.contains("VERSION_CODENAME (no os-release says it)"),
            "{what}"
        );
        // Where the kernel is of a release that isn't taken, nothing can be offered.
        let mut f = nameless(rlvm());
        let el9 = |n: &String| n.replace(".el10", ".el9");
        f.names.kept = f.names.kept.iter().map(|(n, s)| (el9(n), *s)).collect();
        f.names.below = f.names.below.iter().map(|(n, s)| (el9(n), *s)).collect();
        assert!(asks(&f).contains("it looks like none that can be restored from a Mondo backup"));
    }

    #[test]
    fn an_answer_that_the_files_rule_out_is_refused() {
        let no = |f: &Facts, set: &str, text: &str| refused(f, &[set], USAGE, text);
        no(&nameless(deb()), "os=rocky:10", "this isn't Rocky Linux 10");
        no(
            &nameless(deb()),
            "os=fedora:44",
            "/usr/lib/x86_64-linux-gnu/",
        );
        no(
            &nameless(rlvm()),
            "os=debian:12",
            "as Fedora, Red Hat's and the systems made from them have",
        );
        let own = with(deb(), shell(&[("VERSION_ID", "12")]));
        no(&own, "os=debian:13", "its os-release has VERSION_ID=12");
        assert_eq!(
            at(&made(&own, &["os=debian:12.4"]), "/os/version_id"),
            &"12.4".into()
        );
    }

    /// As Void is, say: a loader and GRUB where others have them too, and a kernel
    /// whose name says nothing.
    #[test]
    fn a_system_of_neither_family_is_not_called_one_and_can_not_be_named_so() {
        let mut f = nameless(deb());
        let other = |n: &String| !n.contains("6.1.0") && !n.contains("dpkg") && *n != DEBIAN_LOADER;
        f.names.kept.retain(|n, _| other(n));
        let own = "boot/vmlinuz-6.12.30_1 usr/lib/modules/6.12.30_1 usr/lib64/ld-linux-x86-64.so.2";
        keep(&mut f, own);
        let text = asks(&f);
        assert!(
            text.contains("system this is.  If you know it, give"),
            "{text}"
        );
        for (set, why) in [
            ("os=debian:12", "nothing that only Debian and"),
            ("os=rocky:10", "nothing that Fedora, Red Hat's and"),
        ] {
            refused(&f, &[set], USAGE, why);
        }
    }

    #[test]
    fn it_is_no_way_round_what_os_release_says() {
        let unused = "nothing it could set";
        for f in [deb(), rlvm()] {
            refused(&f, &["os=debian:12"], USAGE, "os");
            assert!(stopped(&f, &["os=debian:12"]).why.text.contains(unused));
        }
        let arch = with(deb(), shell(&[("ID", "arch")]));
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
        let odd = Bad::NotUnderstood(NotUnderstood {
            what: "/etc/os-release".into(),
            line: 2,
            text: "?".into(),
        });
        let f = with(deb(), Found::Bad(odd));
        refused(&f, &[], "not_understood", "give --set os=debian:12");
        let v = made(&f, &["os=debian:12"]);
        let why = point(&v).get_str("why").unwrap();
        assert!(why.contains("line 2"), "{why}");
        // Of a system without releases only the name.
        let v = made(&f, &["os=kali"]);
        assert_eq!(from(&v, "/os/id"), "user");
        assert_eq!(from(&v, "/os/version_codename"), "user");
        assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null));
    }
}
