//! The dump's `time` section (holt-json.md, "The dump's new facts (J15)",
//! `time`; rescue-screens.md, "What the screens need from bko-holt", item 7):
//! the machine's time zone, so the stick can show its backups' times in it.
//!
//! ```text
//! "time": {"zone": "Europe/Berlin", "zone_from": "symlink",
//!          "zone_file": "/etc/localtime",
//!          "posix_rule": "CET-1CEST,M3.5.0,M10.5.0/3",
//!          "utc_offset_seconds": 3600, "abbreviation": "CET",
//!          "measured_at": "2026-11-22T01:00:00Z",
//!          "rtc": "utc", "rtc_from": "/etc/adjtime"}
//! ```
//!
//! - `zone`: an Olson name or null; `zone_from` says how it was found:
//!   `symlink` (/etc/localtime's link into a zoneinfo tree), `hint-file`
//!   (a file that names it: Debian's /etc/timezone, Slackware's
//!   /etc/localtime-copied-from, FreeBSD's /var/db/zoneinfo, old Red Hat's
//!   and SUSE's /etc/sysconfig/clock, illumos' `TZ=` in /etc/default/init,
//!   Haiku's Time settings), `content-match` (a copied /etc/localtime
//!   compared with the zoneinfo tree, the names of zone1970.tab first) or
//!   `none`.
//! - `zone_file`: the `TZif` file the rule was read from.  Without a rule,
//!   the file it was looked for in, which needn't be there; or null.
//! - `posix_rule`: that file's footer (`TZif` version 2 and later), read
//!   here: the stick needs no zoneinfo of its own to work out the offset.
//!   On illumos it can be `TZ=` itself, and then isn't from `zone_file`.
//! - `utc_offset_seconds` and `abbreviation`: the rule worked out at
//!   `measured_at` (the dump's `generated`), a last resort only (wrong
//!   across a change to or from summer time).  judge.py ignores these
//!   three, which differ between two dumps of one machine.
//! - `rtc`: whether the hardware clock keeps `utc` or `local` time, or
//!   `unknown` (`rtc_from` null); `rtc_from` is the file that says so, or
//!   `default` when no file does and the system's own default is UTC
//!   (systemd and hwclock(8) without /etc/adjtime, FreeBSD and `DragonFly`
//!   without `/etc/wall_cmos_clock`, NetBSD's rc.conf without
//!   `rtclocaltime`, OpenBSD without `kern.utc_offset`).  Never from the
//!   kernel's `sys_tz`, which stays where it is
//!   (`storage.sys_tz_minuteswest`, for FAT).
//!
//! Files only: nothing is run.

use crate::json::{Obj, Value};
use crate::other::Family;
use crate::sys::Sys;

/// The most of a `TZif` file read (`/etc/localtime`, a zoneinfo file).
pub(crate) const TZIF_MAX: u64 = 256 << 10;

/// The most zoneinfo files compared with a copied /etc/localtime.
pub(crate) const MATCH_MAX: usize = 1200;

/// The zoneinfo tree of the system dumped.
pub(crate) fn zoneinfo_dir(fam: Option<Family>) -> &'static str {
    match fam {
        Some(Family::Illumos) => "/usr/share/lib/zoneinfo",
        _ => "/usr/share/zoneinfo",
    }
}

/// Whether NAME can be an Olson name (bko-rescue's `time::olson`): parts of
/// letters, digits, `_`, `-` and `+` between single slashes, so neither an
/// absolute path nor one with `..`.
pub(crate) fn olson(name: &str) -> bool {
    name.len() <= 64
        && name
            .split('/')
            .all(|part| crate::sys::safe_name(part, b"_-+"))
}

/// The zone a link's target names: what follows its last `zoneinfo/`, less
/// a `posix/` or `right/` (`../usr/share/zoneinfo/Europe/Berlin`, NixOS's
/// `/etc/zoneinfo/Europe/Berlin`).
pub(crate) fn zone_of_target(target: &str) -> Option<String> {
    let (_, name) = target.rsplit_once("zoneinfo/")?;
    let name = name
        .strip_prefix("posix/")
        .or_else(|| name.strip_prefix("right/"))
        .unwrap_or(name);
    olson(name).then(|| name.to_string())
}

/// Where ABS leads when it is itself a symbolic link (links among its
/// folders are left alone): at most 8 links, followed inside the system's
/// own tree (an absolute target is the dumped system's path, not this one's
/// under `--sysroot`).
fn resolve(sys: &Sys, abs: &str) -> String {
    // autorewritten
    let mut path = abs.to_string();
    for _ in 0..8 {
        let Some(target) = sys.readlink(&path) else {
            break;
        };
        path = if target.starts_with('/') {
            target
        } else {
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            without_dots(&format!("{dir}/{target}"))
        };
    }
    path
}

/// An absolute path with its `.` and `..` worked out; the root's `..` is the
/// root.
fn without_dots(path: &str) -> String {
    // autorewritten
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// A `TZif` file's bytes; None when it isn't one or is over `TZIF_MAX`.
fn tzif(sys: &Sys, abs: &str) -> Option<Vec<u8>> {
    let path = resolve(sys, abs);
    if sys.file_size(&path)? > TZIF_MAX {
        return None;
    }
    sys.read_bytes(&path).filter(|b| b.starts_with(b"TZif"))
}

/// A `TZif` file's footer, its POSIX rule (version 2 and later): the text
/// between the file's last two newlines (RFC 8536, section 3.3).
pub(crate) fn tzif_rule(b: &[u8]) -> Option<String> {
    // After the magic the version, a digit; version 1 has a NUL there.
    let [b'T', b'Z', b'i', b'f', b'2'..=u8::MAX, body @ .., b'\n'] = b else {
        return None;
    };
    let newline = body.iter().rposition(|c| *c == b'\n')?;
    let rule = std::str::from_utf8(&body[newline + 1..]).ok()?;
    let printable = rule.bytes().all(|c| matches!(c, b' '..=b'~'));
    (printable && (1..=128).contains(&rule.len())).then(|| rule.to_string())
}

/// The first line of a small file, trimmed, when it is an Olson name.
fn named_in(sys: &Sys, abs: &str) -> Option<String> {
    if sys.file_size(abs)? > 4096 {
        return None;
    }
    let text = sys.read(abs)?;
    let name = text.lines().next()?.trim();
    olson(name).then(|| name.to_string())
}

/// KEY's value (quotes off) in a file of shell assignments: the last one
/// given, the only one `parse_shell_assignments` keeps.
fn assignment(sys: &Sys, abs: &str, key: &str) -> Option<String> {
    crate::boot::parse_shell_assignments(&sys.read(abs)?)
        .into_iter()
        .find_map(|(k, value)| (k == key).then_some(value))
}

/// What libc reads the zone from, on Linux and the BSDs.
const LOCALTIME: &str = "/etc/localtime";

/// Linux's and the BSDs' files that name the zone, in order: Debian's,
/// Slackware's (a link to the zone's file) and FreeBSD's.
const HINTS: [&str; 3] = [
    "/etc/timezone",
    "/etc/localtime-copied-from",
    "/var/db/zoneinfo",
];

/// Where the zone came from: (zone, `zone_from`, `zone_file`).
type Found = (Option<String>, &'static str, Option<String>);

const NOT_FOUND: Found = (None, "none", None);

/// The zone of the system SYS, FAM its family (None: Linux).
fn zone(sys: &Sys, fam: Option<Family>) -> Found {
    // autorewritten
    let tree = zoneinfo_dir(fam);
    match fam {
        Some(Family::Illumos) => illumos_zone(sys, tree),
        // Haiku has no zoneinfo tree, so no `TZif` file and no rule.
        Some(Family::Haiku) => {
            haiku_zone(sys).map_or(NOT_FOUND, |zone| (Some(zone), "hint-file", None))
        }
        _ => localtime_zone(sys, tree),
    }
}

/// Linux's and the BSDs' zone (Redox and Genode are looked at the same way):
/// /etc/localtime's link, then the files that name the zone, then the
/// zoneinfo file /etc/localtime is a copy of.
fn localtime_zone(sys: &Sys, tree: &str) -> Found {
    // autorewritten
    let link = sys.readlink(LOCALTIME);
    if let Some(zone) = link.as_deref().and_then(zone_of_target) {
        return (Some(zone), "symlink", Some(LOCALTIME.to_string()));
    }
    let localtime = || sys.is_file(LOCALTIME).then(|| LOCALTIME.to_string());
    for hint in HINTS {
        // A link names the zone by its target, not by what it leads to.
        let named = match sys.readlink(hint) {
            Some(target) => zone_of_target(&target),
            None => named_in(sys, hint),
        };
        if let Some(zone) = named.filter(|zone| !stale(sys, tree, zone)) {
            let file = localtime().unwrap_or_else(|| format!("{tree}/{zone}"));
            return (Some(zone), "hint-file", Some(file));
        }
    }
    // Old Red Hat's key, then old SUSE's.
    for key in ["ZONE", "TIMEZONE"] {
        let named = assignment(sys, "/etc/sysconfig/clock", key);
        if let Some(zone) = named.filter(|zone| olson(zone) && !stale(sys, tree, zone)) {
            // Without /etc/localtime `json` turns to the tree's file itself.
            return (Some(zone), "hint-file", localtime());
        }
    }
    let Some(file) = localtime() else {
        return NOT_FOUND;
    };
    match content_match(sys, tree) {
        Some(zone) => (Some(zone), "content-match", Some(file)),
        None => (None, "none", Some(file)),
    }
}

/// Whether /etc/localtime is a copy of another zone's file than ZONE's (a
/// Gentoo-style copy beside an old /etc/timezone): the copy is what libc
/// reads, so a hint yields to its bytes (review of `RT10l`).  A hint that
/// can't be checked stands.
fn stale(sys: &Sys, tree: &str, zone: &str) -> bool {
    let file = format!("{tree}/{zone}");
    sys.readlink(LOCALTIME).is_none()
        && sys.is_file(LOCALTIME)
        && sys.is_file(&file)
        && sys.same_bytes(&resolve(sys, LOCALTIME), &file) == Some(false)
}

/// The zone /etc/localtime is a copy of: the first of the zoneinfo tree's
/// whose file has the same bytes.
fn content_match(sys: &Sys, tree: &str) -> Option<String> {
    let zones = listed_zones(sys, tree);
    let localtime = resolve(sys, LOCALTIME);
    let size = sys.file_size(&localtime)?;
    zones.into_iter().take(MATCH_MAX).find(|zone| {
        let file = format!("{tree}/{zone}");
        sys.file_size(&file) == Some(size) && sys.same_bytes(&localtime, &file) == Some(true)
    })
}

/// The zones the zoneinfo tree's own lists name, each once: zone1970.tab's
/// first, then what zone.tab and tzdata.zi add, then UTC, which the first
/// two leave out.
fn listed_zones(sys: &Sys, tree: &str) -> Vec<String> {
    // autorewritten
    let mut zones = Vec::new();
    for list in ["zone1970.tab", "zone.tab", "tzdata.zi"] {
        let text = sys.read(&format!("{tree}/{list}")).unwrap_or_default();
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let zone = if list == "tzdata.zi" {
                // "Z Europe/Berlin 0:53:28 - LMT 1893 Ap"
                let mut words = line.split_whitespace();
                words.next().filter(|word| *word == "Z").and(words.next())
            } else {
                // Countries, coordinates, zone, perhaps a comment.
                line.split('\t').nth(2)
            };
            zones.extend(zone.filter(|zone| olson(zone)).map(str::to_string));
        }
    }
    zones.extend(["UTC", "Etc/UTC"].map(str::to_string));
    let mut seen = std::collections::HashSet::new();
    zones.retain(|zone| seen.insert(zone.clone()));
    zones
}

/// illumos' zone, init(8)'s `TZ=` in /etc/default/init: a name the zoneinfo
/// tree has.  Otherwise it may be a POSIX rule, which `json` reads; some
/// installs write EST5EDT, which can be either.
fn illumos_zone(sys: &Sys, tree: &str) -> Found {
    if let Some(zone) = assignment(sys, "/etc/default/init", "TZ").filter(|tz| olson(tz)) {
        let file = format!("{tree}/{zone}");
        if sys.is_file(&file) {
            return (Some(zone), "hint-file", Some(file));
        }
    }
    NOT_FOUND
}

/// Haiku's zone, from the Time preferences of its one user (home
/// /boot/home): a flattened `BMessage`, read as text (low confidence), the
/// first Olson name with a slash after the field name "timezone".
fn haiku_zone(sys: &Sys) -> Option<String> {
    // autorewritten
    let settings = "/boot/home/config/settings/Time settings";
    if sys.file_size(settings)? > 64 << 10 {
        return None;
    }
    let text = sys.read(settings)?;
    let (_, after) = text.split_once("timezone")?;
    after
        .split(|c: char| !(c.is_ascii_alphanumeric() || "/_-+".contains(c)))
        .find(|word| word.contains('/') && olson(word))
        .map(str::to_string)
}

/// What the hardware clock keeps and what says so: `rtc` and `rtc_from`.
type Said = (&'static str, &'static str);

/// No file says, and the system then takes the clock for UTC.
const UTC_BY_DEFAULT: Said = ("utc", "default");

/// The hardware clock: (`rtc`, `rtc_from`).
fn rtc(sys: &Sys, fam: Option<Family>) -> (&'static str, Option<String>) {
    // autorewritten
    let said = match fam {
        None => Some(linux_rtc(sys)),
        Some(Family::FreeBsd | Family::DragonFly) => Some(freebsd_rtc(sys)),
        Some(Family::NetBsd) => Some(netbsd_rtc(sys)),
        Some(Family::OpenBsd) => Some(openbsd_rtc(sys)),
        Some(Family::Illumos) => illumos_rtc(sys),
        // Neither a file that says nor a default is known.
        Some(Family::Haiku | Family::Redox | Family::Genode) => None,
    };
    match said {
        Some((keeps, from)) => (keeps, Some(from.to_string())),
        None => ("unknown", None),
    }
}

/// hwclock(8)'s /etc/adjtime, whose third line is UTC or LOCAL, then the
/// init systems' settings.
fn linux_rtc(sys: &Sys) -> Said {
    // autorewritten
    let adjtime = "/etc/adjtime";
    let text = sys.read(adjtime).unwrap_or_default();
    match text.lines().nth(2).map(str::trim) {
        Some("UTC") => return ("utc", adjtime),
        Some("LOCAL") => return ("local", adjtime),
        _ => {}
    }
    // Void's, `OpenRC`'s and old Debian's (UTC=yes or no); a value that says
    // neither leaves it to the next file.
    for (file, key) in [
        ("/etc/rc.conf", "HARDWARECLOCK"),
        ("/etc/conf.d/hwclock", "clock"),
        ("/etc/default/rcS", "UTC"),
    ] {
        let value = assignment(sys, file, key).unwrap_or_default();
        match value.to_ascii_lowercase().as_str() {
            "utc" | "yes" => return ("utc", file),
            "local" | "localtime" | "no" => return ("local", file),
            _ => {}
        }
    }
    UTC_BY_DEFAULT
}

/// adjkerntz(8): the file's presence says the clock is local.
fn freebsd_rtc(sys: &Sys) -> Said {
    let file = "/etc/wall_cmos_clock";
    if sys.exists(file) {
        ("local", file)
    } else {
        UTC_BY_DEFAULT
    }
}

/// rc.conf(5)'s `rtclocaltime`, from the first file that sets it: what isn't
/// a yes is a no, as rc.subr's `checkyesno` has it.
fn netbsd_rtc(sys: &Sys) -> Said {
    // autorewritten
    for file in ["/etc/rc.conf", "/etc/defaults/rc.conf"] {
        if let Some(value) = assignment(sys, file, "rtclocaltime") {
            return match value.to_ascii_lowercase().as_str() {
                "yes" | "true" | "on" | "1" => ("local", file),
                _ => ("utc", file),
            };
        }
    }
    UTC_BY_DEFAULT
}

/// sysctl.conf(5)'s last `kern.utc_offset`, minutes west, 0 for UTC; the
/// default when that one is no number.
fn openbsd_rtc(sys: &Sys) -> Said {
    // autorewritten
    let file = "/etc/sysctl.conf";
    let text = sys.read(file).unwrap_or_default();
    let offset = text
        .lines()
        .filter_map(|line| {
            let setting = line.split('#').next()?.trim();
            setting.strip_prefix("kern.utc_offset=")
        })
        .next_back();
    match offset.and_then(|minutes| minutes.trim().parse::<i64>().ok()) {
        Some(0) => ("utc", file),
        Some(_) => ("local", file),
        None => UTC_BY_DEFAULT,
    }
}

/// rtc(8)'s `zone_info=`, the zone the clock keeps; no default is known.
fn illumos_rtc(sys: &Sys) -> Option<Said> {
    let file = "/etc/rtc_config";
    let zone = assignment(sys, file, "zone_info")?;
    Some(match zone.as_str() {
        "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT" | "UTC0" | "GMT0" => ("utc", file),
        _ => ("local", file),
    })
}

/// The `time` section of the system SYS, FAM its family (None: Linux),
/// GENERATED the dump's time (RFC 3339, UTC).
pub(crate) fn json(sys: &Sys, fam: Option<Family>, generated: &str) -> Value {
    // autorewritten
    let rule_in = |file: &str| tzif(sys, file).and_then(|b| tzif_rule(&b));
    let (zone, zone_from, mut zone_file) = zone(sys, fam);
    let mut rule = zone_file.as_deref().and_then(rule_in);
    if rule.is_none()
        && let Some(zone) = &zone
    {
        // The zoneinfo tree's own file, when /etc/localtime is missing, not
        // readable or a version 1 `TZif`.
        let file = format!("{}/{zone}", zoneinfo_dir(fam));
        rule = rule_in(&file);
        if rule.is_some() {
            zone_file = Some(file);
        }
    }
    if rule.is_none() && fam == Some(Family::Illumos) {
        // TZ= set to a POSIX rule rather than a name.
        rule = assignment(sys, "/etc/default/init", "TZ").filter(|tz| Rule::parse(tz).is_some());
    }
    let parsed = rule.as_deref().and_then(Rule::parse);
    let shown = parsed
        .as_ref()
        .zip(parse_utc(generated))
        .map(|(rule, t)| rule.at(t));
    let (rtc, rtc_from) = rtc(sys, fam);
    Obj::new()
        .set("zone", zone)
        .set("zone_from", zone_from)
        .set("zone_file", zone_file)
        .set("posix_rule", rule.as_deref())
        .set("utc_offset_seconds", shown.map(|(offset, _)| offset))
        .set("abbreviation", shown.map(|(_, name)| name))
        .set("measured_at", generated)
        .set("rtc", rtc)
        .set("rtc_from", rtc_from)
        .build()
}

/// Seconds since 1970 of `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn parse_utc(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| -> Option<i64> { s.get(r)?.parse().ok() };
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, se) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + se)
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year of a day since 1970-01-01.
fn year_of_day(z: i64) -> i64 {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let y = yoe + era * 400;
    if mp >= 10 { y + 1 } else { y }
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// When a POSIX rule's change happens in a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Date {
    /// `Jn`: day 1-365, February 29 never counted.
    Julian(u32),
    /// `n`: day 0-365, February 29 counted.
    Zero(u32),
    /// `Mm.w.d`: day d (0 Sunday) of week w (5 the last) of month m.
    Month(u32, u32, u32),
}

/// A POSIX TZ rule (`CET-1CEST,M3.5.0,M10.5.0/3`), as a TZif file's footer
/// holds it: bko-rescue's `time::Rule`, which reads the same text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    std: String,
    /// Seconds east of UTC (POSIX writes west).
    std_off: i32,
    dst: Option<Dst>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Dst {
    name: String,
    off: i32,
    start: (Date, i32),
    end: (Date, i32),
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn name(&mut self) -> Option<String> {
        let (start, end);
        if self.peek() == Some(b'<') {
            self.i += 1;
            start = self.i;
            while self
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'-')
            {
                self.i += 1;
            }
            end = self.i;
            if self.peek() != Some(b'>') {
                return None;
            }
            self.i += 1;
        } else {
            start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
            end = self.i;
        }
        (end - start >= 3 && end - start <= 16)
            .then(|| String::from_utf8_lossy(&self.b[start..end]).to_string())
    }

    fn num(&mut self, max: u32) -> Option<u32> {
        let start = self.i;
        let mut n: u32 = 0;
        while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
            n = n.checked_mul(10)?.checked_add(u32::from(c - b'0'))?;
            self.i += 1;
        }
        (self.i > start && n <= max).then_some(n)
    }

    /// `[+-]hh[:mm[:ss]]`, in seconds; hours up to `max_h`.
    fn time(&mut self, max_h: u32) -> Option<i32> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.i += 1;
                -1
            }
            Some(b'+') => {
                self.i += 1;
                1
            }
            _ => 1,
        };
        let h = self.num(max_h)?;
        let mut s = h * 3600;
        for unit in [60, 1] {
            if self.peek() != Some(b':') {
                break;
            }
            self.i += 1;
            s += self.num(59)? * unit;
        }
        Some(sign * i32::try_from(s).ok()?)
    }

    fn date(&mut self) -> Option<(Date, i32)> {
        let d = match self.peek()? {
            b'J' => {
                self.i += 1;
                Date::Julian(self.num(365).filter(|n| *n >= 1)?)
            }
            b'M' => {
                self.i += 1;
                let m = self.num(12).filter(|n| *n >= 1)?;
                if self.peek() != Some(b'.') {
                    return None;
                }
                self.i += 1;
                let w = self.num(5).filter(|n| *n >= 1)?;
                if self.peek() != Some(b'.') {
                    return None;
                }
                self.i += 1;
                Date::Month(m, w, self.num(6)?)
            }
            _ => Date::Zero(self.num(365)?),
        };
        let at = if self.peek() == Some(b'/') {
            self.i += 1;
            // RFC 8536's extension: -167 to 167 hours.
            self.time(167)?
        } else {
            7200
        };
        Some((d, at))
    }
}

impl Rule {
    pub(crate) fn parse(s: &str) -> Option<Rule> {
        let s = s.trim();
        if s.len() > 128 {
            return None;
        }
        let mut p = P {
            b: s.as_bytes(),
            i: 0,
        };
        let std = p.name()?;
        let std_off = -p.time(24)?;
        if p.peek().is_none() {
            return Some(Rule {
                std,
                std_off,
                dst: None,
            });
        }
        let name = p.name()?;
        let off = if matches!(p.peek(), Some(b',') | None) {
            std_off + 3600
        } else {
            -p.time(24)?
        };
        // No dates given: the US's, as glibc takes them.
        let (start, end) = if p.peek() == Some(b',') {
            p.i += 1;
            let a = p.date()?;
            if p.peek() != Some(b',') {
                return None;
            }
            p.i += 1;
            (a, p.date()?)
        } else {
            ((Date::Month(3, 2, 0), 7200), (Date::Month(11, 1, 0), 7200))
        };
        if p.peek().is_some() {
            return None;
        }
        Some(Rule {
            std,
            std_off,
            dst: Some(Dst {
                name,
                off,
                start,
                end,
            }),
        })
    }

    /// The offset (seconds east) and the abbreviation at time `t`.
    pub(crate) fn at(&self, t: i64) -> (i32, &str) {
        let Some(d) = &self.dst else {
            return (self.std_off, &self.std);
        };
        let y = year_of_day((t + i64::from(self.std_off)).div_euclid(86_400));
        // The changes in this year, in UTC: the start is given in standard
        // time, the end in summer time.
        let start = day_of(y, d.start.0) * 86_400 + i64::from(d.start.1) - i64::from(self.std_off);
        let end = day_of(y, d.end.0) * 86_400 + i64::from(d.end.1) - i64::from(d.off);
        let summer = if start < end {
            t >= start && t < end
        } else {
            !(t >= end && t < start)
        };
        if summer {
            (d.off, &d.name)
        } else {
            (self.std_off, &self.std)
        }
    }
}

/// The day since 1970 of a rule's date in year `y`.
fn day_of(y: i64, d: Date) -> i64 {
    let jan1 = days_from_civil(y, 1, 1);
    match d {
        Date::Julian(n) => {
            let n = i64::from(n) - 1;
            // February 29 isn't counted: from March on, a leap year's day
            // is one later.
            jan1 + n + i64::from(leap(y) && n >= 59)
        }
        Date::Zero(n) => jan1 + i64::from(n),
        Date::Month(m, w, wd) => {
            let first = days_from_civil(y, m, 1);
            // 1970-01-01 was a Thursday (4).
            let first_wd = (first + 4).rem_euclid(7);
            let mut day = first + (i64::from(wd) - first_wd).rem_euclid(7) + (i64::from(w) - 1) * 7;
            let next = if m == 12 {
                days_from_civil(y + 1, 1, 1)
            } else {
                days_from_civil(y, m + 1, 1)
            };
            while day >= next {
                day -= 7;
            }
            day
        }
    }
}

/// A TZif version 2 file with no transitions and FOOTER, for the tests:
/// enough for `tzif_rule` (the v1 and v2 blocks each one ttinfo and its
/// abbreviation).
#[cfg(test)]
pub(crate) fn tzif_fixture(footer: &str) -> Vec<u8> {
    let mut b = Vec::new();
    for _ in 0..2 {
        b.extend_from_slice(b"TZif2");
        b.extend_from_slice(&[0; 15]);
        // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
        for n in [0u32, 0, 0, 0, 1, 4] {
            b.extend_from_slice(&n.to_be_bytes());
        }
        b.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        b.extend_from_slice(b"UTC\0");
    }
    b.push(b'\n');
    b.extend_from_slice(footer.as_bytes());
    b.push(b'\n');
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tzif(footer: &str) -> Vec<u8> {
        tzif_fixture(footer)
    }

    #[test]
    fn rules_worked_out() {
        let r = Rule::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-11-22T01:00:00Z: winter.
        let t = parse_utc("2026-11-22T01:00:00Z").unwrap();
        assert_eq!(r.at(t), (3600, "CET"));
        // 2026-07-01: summer.
        assert_eq!(r.at(parse_utc("2026-07-01T12:00:00Z").unwrap()), (7200, "CEST"));
        // The change in 2026: 29 March 01:00 UTC.
        assert_eq!(r.at(parse_utc("2026-03-29T00:59:59Z").unwrap()).0, 3600);
        assert_eq!(r.at(parse_utc("2026-03-29T01:00:00Z").unwrap()).0, 7200);
        // The southern hemisphere: summer across the new year.
        let nz = Rule::parse("NZST-12NZDT,M9.5.0,M4.1.0/3").unwrap();
        assert_eq!(nz.at(parse_utc("2026-01-10T00:00:00Z").unwrap()), (46800, "NZDT"));
        assert_eq!(nz.at(parse_utc("2026-06-10T00:00:00Z").unwrap()), (43200, "NZST"));
        assert_eq!(Rule::parse("<+0530>-5:30").unwrap().at(0), (19800, "+0530"));
        assert_eq!(Rule::parse("UTC0").unwrap().at(0), (0, "UTC"));
        for bad in ["", "C-1", "CET-1CEST,M3.5.0", "CET-1CEST,M13.5.0,M10.5.0", "CET-1 x"] {
            assert!(Rule::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn footers_and_names() {
        assert_eq!(tzif_rule(&tzif("EST5EDT,M3.2.0,M11.1.0")).as_deref(), Some("EST5EDT,M3.2.0,M11.1.0"));
        let mut v1 = tzif("X");
        v1[4] = 0;
        assert_eq!(tzif_rule(&v1), None);
        assert_eq!(tzif_rule(b"not a tzif\nCET-1\n"), None);
        assert_eq!(zone_of_target("../usr/share/zoneinfo/Europe/Berlin").as_deref(), Some("Europe/Berlin"));
        assert_eq!(zone_of_target("/etc/zoneinfo/America/New_York").as_deref(), Some("America/New_York"));
        assert_eq!(zone_of_target("/usr/share/zoneinfo/posix/Asia/Tokyo").as_deref(), Some("Asia/Tokyo"));
        assert_eq!(zone_of_target("/usr/share/zoneinfo/../../etc/passwd"), None);
        assert_eq!(zone_of_target("/etc/elsewhere"), None);
        assert_eq!(parse_utc("2026-11-22T01:00:11Z"), Some(1_795_309_211));
        assert_eq!(parse_utc("2026-11-22 01:00:11"), None);
    }

    /// Review of RT10l: a hint file that disagrees with a copied
    /// /etc/localtime (a stale /etc/timezone) yields to its bytes.
    #[test]
    fn stale_hint_yields_to_the_copy() {
        let t = crate::testutil::Tree::new("tz-stale");
        let ny = tzif("EST5EDT,M3.2.0,M11.1.0");
        t.file("/etc/timezone", "Europe/Berlin\n")
            .file("/etc/localtime", &ny)
            .file("/usr/share/zoneinfo/zone1970.tab", "US\t+404251-0740023\tAmerica/New_York\n")
            .file("/usr/share/zoneinfo/America/New_York", &ny)
            .file("/usr/share/zoneinfo/Europe/Berlin", tzif("CET-1CEST,M3.5.0,M10.5.0/3"));
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        assert_eq!(
            zone(&sys, None),
            (Some("America/New_York".to_string()), "content-match", Some("/etc/localtime".to_string()))
        );
        // A hint that agrees stays the answer.
        t.file("/etc/timezone", "America/New_York\n");
        assert_eq!(zone(&sys, None).1, "hint-file");
        // One whose zone file isn't there can't be checked: kept.
        t.file("/etc/timezone", "Asia/Tokyo\n");
        assert_eq!(zone(&sys, None).0.as_deref(), Some("Asia/Tokyo"));
    }
}
