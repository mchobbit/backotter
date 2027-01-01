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

/// The seconds of a day.
const DAY: i64 = 86_400;

/// Seconds since 1970 of `YYYY-MM-DDTHH:MM:SSZ`, as `report::rfc3339` writes
/// it; not a check of it (a wrong colon, a sign or February 31 passes).
pub(crate) fn parse_utc(s: &str) -> Option<i64> {
    // autorewritten
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    let number = |at: std::ops::Range<usize>| s.get(at)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let (month, day) = (u32::try_from(month).ok()?, u32::try_from(day).ok()?);
    // Second 60 is a leap second.
    let sane = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 60;
    sane.then(|| days_from_civil(year, month, day) * DAY + hour * 3600 + minute * 60 + second)
}

/// Days since 1970-01-01 of a civil date (after Howard Hinnant's algorithm).
/// Month 13 is the next year's January.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    // Years from March 1, so that a leap day is a year's last.
    let (year, months) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    // From March on, every five months have 153 days.
    let day_of_year = (153 * i64::from(months) + 2) / 5 + i64::from(d) - 1;
    // 1970-01-01 is day 719,468 from March 1 of year 0.
    year * 365 + leap_days + day_of_year - 719_468
}

/// The year of a day since 1970-01-01.
fn year_of_day(z: i64) -> i64 {
    // autorewritten
    // Counted in mean years (400 are 146,097 days), a January 1 comes up to
    // a day early.  So the mean year of the day after Z is Z's year or, in
    // its last days, the next one.
    let year = 1970 + ((z + 1) * 400).div_euclid(146_097);
    if z < days_from_civil(year, 1, 1) {
        year - 1
    } else {
        year
    }
}

/// A POSIX TZ rule (`CET-1CEST,M3.5.0,M10.5.0/3`), as a `TZif` file's footer
/// holds it.  bko-rescue's `time::Rule` reads the same text: the two must
/// agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    standard: Clock,
    summer: Option<Summer>,
}

/// What the clocks show for a part of the year.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Clock {
    abbreviation: String,
    /// Seconds east of UTC (POSIX writes west).
    offset: i32,
}

/// Summer time, from one change of a year to the other: across the new year
/// in the south, and in Ireland, whose `IST-1GMT0` has the winter here.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Summer {
    clock: Clock,
    start: Change,
    end: Change,
}

/// A change to or from summer time: its date, and the seconds after that
/// day's midnight, by the clock in force before the change.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    date: Date,
    time: i32,
}

/// The day of the year a change happens on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Date {
    /// `Jn`: day 1-365, February 29 never counted.
    Julian(i64),
    /// `n`: day 0-365, February 29 counted.
    Zero(i64),
    /// `Mm.w.d`: day d (0 Sunday) of week w (5 the last) of month m.
    Month(u32, i64, i64),
}

impl Rule {
    /// The rule S holds, white space around it aside; None when it is none
    /// or is over 128 bytes.
    pub(crate) fn parse(s: &str) -> Option<Rule> {
        // autorewritten
        let s = s.trim();
        if s.len() > 128 {
            return None;
        }
        let mut text = Text(s);
        let standard = Clock {
            abbreviation: text.abbreviation()?,
            offset: text.offset()?,
        };
        let summer = if text.0.is_empty() {
            None
        } else {
            Some(text.summer(standard.offset)?)
        };
        text.0.is_empty().then_some(Rule { standard, summer })
    }

    /// The offset (seconds east) and the abbreviation at time T.
    pub(crate) fn at(&self, t: i64) -> (i32, &str) {
        let standard = &self.standard;
        let clock = match &self.summer {
            Some(summer) if summer.holds(t, standard.offset) => &summer.clock,
            _ => standard,
        };
        (clock.offset, &clock.abbreviation)
    }
}

impl Summer {
    /// Whether it is summer time at time T, STANDARD the offset outside it.
    fn holds(&self, t: i64, standard: i32) -> bool {
        let year = year_of_day((t + i64::from(standard)).div_euclid(DAY));
        let start = self.start.in_year(year, standard);
        let end = self.end.in_year(year, self.clock.offset);
        if start < end {
            (start..end).contains(&t)
        } else {
            !(end..start).contains(&t)
        }
    }
}

impl Change {
    /// When it happens in YEAR, in seconds since 1970; OFFSET is that of the
    /// clock in force before it.
    fn in_year(&self, year: i64, offset: i32) -> i64 {
        self.date.in_year(year) * DAY + i64::from(self.time) - i64::from(offset)
    }
}

impl Date {
    /// The day since 1970-01-01 it is in YEAR.
    fn in_year(&self, year: i64) -> i64 {
        // autorewritten
        match *self {
            // Day 60 is March 1, in a leap year too.
            Date::Julian(n) if n >= 60 => days_from_civil(year, 3, 1) + n - 60,
            Date::Julian(n) => days_from_civil(year, 1, 1) + n - 1,
            Date::Zero(n) => days_from_civil(year, 1, 1) + n,
            Date::Month(month, week, weekday) => {
                let first = days_from_civil(year, month, 1);
                // 1970-01-01 was a Thursday (4).
                let day = first + (weekday - (first + 4)).rem_euclid(7) + (week - 1) * 7;
                // The last week is the fourth in a month without a fifth.
                if day < days_from_civil(year, month + 1, 1) {
                    day
                } else {
                    day - 7
                }
            }
        }
    }
}

/// What is left of a rule's text.  Each method takes its piece off the
/// front; None: there is no such piece.
struct Text<'a>(&'a str);

impl<'a> Text<'a> {
    /// Takes C, if it is next.
    fn eat(&mut self, c: char) -> bool {
        self.expect(c).is_some()
    }

    fn expect(&mut self, c: char) -> Option<()> {
        self.0 = self.0.strip_prefix(c)?;
        Some(())
    }

    /// The characters up to the first that isn't WANTED, maybe none.
    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let end = self.0.find(|c| !wanted(c)).unwrap_or(self.0.len());
        let (taken, rest) = self.0.split_at(end);
        self.0 = rest;
        taken
    }

    /// A number without a sign, within LIMITS.
    fn number<T>(&mut self, limits: std::ops::RangeInclusive<T>) -> Option<T>
    where
        T: std::str::FromStr + PartialOrd,
    {
        let digits = self.take_while(|c| c.is_ascii_digit());
        digits.parse().ok().filter(|n| limits.contains(n))
    }

    /// `CET`, or `<+0530>` where it isn't all letters.
    fn abbreviation(&mut self) -> Option<String> {
        let name = if self.eat('<') {
            let name = self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'));
            self.expect('>')?;
            name
        } else {
            self.take_while(|c| c.is_ascii_alphabetic())
        };
        (3..=16).contains(&name.len()).then(|| name.to_string())
    }

    /// `[+-]hh[:mm[:ss]]`, in seconds; hours up to `max_hours`.
    fn time(&mut self, max_hours: i32) -> Option<i32> {
        // autorewritten
        let negative = self.eat('-');
        if !negative {
            self.eat('+');
        }
        let mut seconds = self.number(0..=max_hours)? * 3600;
        for unit in [60, 1] {
            if !self.eat(':') {
                break;
            }
            seconds += self.number(0..=59)? * unit;
        }
        Some(if negative { -seconds } else { seconds })
    }

    /// An offset, written west of UTC, in seconds east.
    fn offset(&mut self) -> Option<i32> {
        self.time(24).map(|west| -west)
    }

    /// `CEST[-2][,M3.5.0,M10.5.0/3]`, STANDARD the offset outside it.
    fn summer(&mut self, standard: i32) -> Option<Summer> {
        // autorewritten
        let abbreviation = self.abbreviation()?;
        let offset = if self.0.is_empty() || self.0.starts_with(',') {
            standard + 3600
        } else {
            self.offset()?
        };
        let (start, end) = if self.0.is_empty() {
            // No dates given: the US's, as glibc takes them.
            let at_two = |date| Change { date, time: 7200 };
            (at_two(Date::Month(3, 2, 0)), at_two(Date::Month(11, 1, 0)))
        } else {
            self.expect(',')?;
            let start = self.change()?;
            self.expect(',')?;
            (start, self.change()?)
        };
        let clock = Clock {
            abbreviation,
            offset,
        };
        Some(Summer { clock, start, end })
    }

    /// `M10.5.0/3`: a date, and the time of the change, 2:00 if not given.
    fn change(&mut self) -> Option<Change> {
        // autorewritten
        let date = if self.eat('J') {
            Date::Julian(self.number(1..=365)?)
        } else if self.eat('M') {
            let month = self.number(1..=12)?;
            self.expect('.')?;
            let week = self.number(1..=5)?;
            self.expect('.')?;
            Date::Month(month, week, self.number(0..=6)?)
        } else {
            Date::Zero(self.number(0..=365)?)
        };
        let time = if self.eat('/') {
            // RFC 8536's extension: -167 to 167 hours.
            self.time(167)?
        } else {
            7200
        };
        Some(Change { date, time })
    }
}

/// A `TZif` version 2 file with no transitions and FOOTER, for the tests:
/// enough for `tzif_rule` (the v1 and v2 blocks each one ttinfo and its
/// abbreviation).
#[cfg(test)]
pub(crate) fn tzif_fixture(footer: &str) -> Vec<u8> {
    let mut block = b"TZif2".to_vec();
    block.extend([0; 15]);
    // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
    block.extend([0u32, 0, 0, 0, 1, 4].into_iter().flat_map(u32::to_be_bytes));
    block.extend([0; 6]);
    block.extend(b"UTC\0");
    [&block, &block, &b"\n"[..], footer.as_bytes(), b"\n"].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const BERLIN: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
    const NEW_YORK: &str = "EST5EDT,M3.2.0,M11.1.0";
    const WINTER: &str = "2026-11-22T01:00:00Z";
    const SUMMER: &str = "2026-07-01T12:00:00Z";

    const FREEBSD: Option<Family> = Some(Family::FreeBsd);
    const NETBSD: Option<Family> = Some(Family::NetBsd);
    const OPENBSD: Option<Family> = Some(Family::OpenBsd);
    const DRAGONFLY: Option<Family> = Some(Family::DragonFly);
    const ILLUMOS: Option<Family> = Some(Family::Illumos);
    const HAIKU: Option<Family> = Some(Family::Haiku);
    const REDOX: Option<Family> = Some(Family::Redox);
    const GENODE: Option<Family> = Some(Family::Genode);
    /// Those whose zone is /etc/localtime's.
    const LOCALTIMES: [Option<Family>; 7] =
        [None, FREEBSD, NETBSD, OPENBSD, DRAGONFLY, REDOX, GENODE];

    /// Paths and contents: `-> TARGET` makes a link, `TZ RULE` a `TZif` file.
    type Files<'a> = &'a [(&'a str, &'a str)];

    fn tree(files: Files<'_>) -> Tree {
        let t = Tree::new("tz");
        for (path, text) in files {
            if let Some(target) = text.strip_prefix("-> ") {
                t.symlink(path, target);
            } else if let Some(rule) = text.strip_prefix("TZ ") {
                t.file(path, tzif_fixture(rule));
            } else {
                t.file(path, text);
            }
        }
        t
    }

    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    fn time(s: &str) -> i64 {
        parse_utc(s).unwrap_or_else(|| panic!("{s}"))
    }

    fn rule(s: &str) -> Rule {
        Rule::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    // --- Names and files ----------------------------------------------------

    #[test]
    fn zoneinfo_is_elsewhere_on_illumos() {
        assert_eq!(zoneinfo_dir(ILLUMOS), "/usr/share/lib/zoneinfo");
        for fam in LOCALTIMES.into_iter().chain([HAIKU]) {
            assert_eq!(zoneinfo_dir(fam), "/usr/share/zoneinfo", "{fam:?}");
        }
    }

    #[test]
    fn olson_names() {
        let longest = "a".repeat(64);
        let good = "UTC EST5EDT Europe/Berlin America/Argentina/Buenos_Aires Etc/GMT+5 \
                    America/Port-au-Prince";
        for name in good.split(' ').chain([&*longest]) {
            assert!(olson(name), "{name}");
        }
        let too_long = "a".repeat(65);
        let bad = "|/|/Europe/Berlin|Europe/|Europe//Berlin|..|../etc/passwd|Europe/../Berlin|\
                   ./UTC|zone.tab|Europe/Berlin |Europe\\Berlin|CET-1CEST,M3.5.0,M10.5.0/3|\
                   <+05>-5|Europe/Zürich|UTC\n";
        for name in bad.split('|').chain([&*too_long]) {
            assert!(!olson(name), "{name:?}");
        }
    }

    #[test]
    fn a_links_target_names_the_zone() {
        for (target, zone) in [
            ("../usr/share/zoneinfo/Europe/Berlin", Some("Europe/Berlin")),
            ("/etc/zoneinfo/America/New_York", Some("America/New_York")),
            ("zoneinfo/UTC", Some("UTC")),
            ("/usr/share/zoneinfo/posix/Asia/Tokyo", Some("Asia/Tokyo")),
            ("/usr/share/zoneinfo/right/Asia/Tokyo", Some("Asia/Tokyo")),
            // Only one of them, and only in front.
            ("/zoneinfo/right/posix/UTC", Some("posix/UTC")),
            ("/zoneinfo/posix/right/UTC", Some("right/UTC")),
            ("/zoneinfo/Asia/posix/Tokyo", Some("Asia/posix/Tokyo")),
            // The last tree counts.
            ("/a/zoneinfo/b/zoneinfo/UTC", Some("UTC")),
            ("/usr/share/zoneinfo/../../etc/passwd", None),
            ("/usr/share/zoneinfo//UTC", None),
            ("/usr/share/zoneinfo/", None),
            ("/usr/share/zoneinfo/posix/", None),
            ("/usr/share/zoneinfo", None),
            ("/etc/elsewhere", None),
            ("", None),
        ] {
            assert_eq!(zone_of_target(target).as_deref(), zone, "{target}");
        }
    }

    #[test]
    fn links_are_followed_in_the_tree() {
        let t = tree(&[("/srv/a", "x")]);
        // Each link's target, and where it ends.
        let links = [
            ("/srv/b", "a", "/srv/a"),
            ("/a/b/link", "../c", "/a/c"),
            ("/etc/up", ".././/var/../srv/a", "/srv/a"),
            // The root's `..` is the root.
            ("/etc/over", "../../../srv/a", "/srv/a"),
            ("/top", "../srv/b", "/srv/a"),
            ("/etc/absolute", "/srv/b", "/srv/a"),
            // An absolute target is taken as it is written.
            ("/etc/untidy", "/srv/./a", "/srv/./a"),
            ("/etc/dangling", "../none", "/none"),
            ("/loop", "loop", "/loop"),
        ];
        for (path, target, _) in links {
            t.symlink(path, target);
        }
        let s = sys(&t);
        for (path, _, end) in links {
            assert_eq!(resolve(&s, path), end, "{path}");
        }
        for path in ["/srv/a", "/none"] {
            assert_eq!(resolve(&s, path), path);
        }
        // Eight links and no more.
        for i in 0..9 {
            t.symlink(&format!("/{i}"), &format!("{}", i + 1));
        }
        assert_eq!(resolve(&s, "/1"), "/9");
        assert_eq!(resolve(&s, "/0"), "/8");
    }

    #[test]
    fn a_tzif_file_by_its_magic_and_size() {
        let t = tree(&[
            ("/link", "-> /dir/file"),
            ("/text", "Europe/Berlin\n"),
            ("/short", "TZi"),
            ("/magic", "TZif"),
        ]);
        let mut b = tzif_fixture(BERLIN);
        t.file("/dir/file", &b);
        b.resize(256 << 10, 0);
        t.file("/largest", &b);
        b.push(0);
        t.file("/larger", &b);
        let s = sys(&t);
        // An absolute link leads into the tree, not the host's root.
        assert_eq!(tzif(&s, "/link"), Some(tzif_fixture(BERLIN)));
        assert_eq!(tzif(&s, "/magic").as_deref(), Some(&b"TZif"[..]));
        assert_eq!(tzif(&s, "/largest").map(|b| b.len()), Some(256 << 10));
        for path in ["/larger", "/text", "/short", "/dir", "/none"] {
            assert_eq!(tzif(&s, path), None, "{path}");
        }
        assert_eq!(s.warnings(), Vec::<String>::new());
    }

    #[test]
    fn a_tzif_files_footer() {
        let longest = "a".repeat(128);
        for good in [BERLIN, "<+0530>-5:30", " ", "~", &longest] {
            assert_eq!(tzif_rule(&tzif_fixture(good)).as_deref(), Some(good));
        }
        let too_long = "a".repeat(129);
        for bad in ["", "UTC\t0", "UTC0\r", "UTC0\x7f", "É0", &too_long] {
            assert_eq!(tzif_rule(&tzif_fixture(bad)), None, "{bad:?}");
        }
        for (file, rule) in [
            (&b"TZif2\nUTC0\n"[..], Some("UTC0")),
            (b"TZif4\nUTC0\n", Some("UTC0")),
            (b"TZif\xff\nUTC0\n", Some("UTC0")),
            (b"TZif2\nA\nUTC0\n", Some("UTC0")),
            // Version 1 has no footer.
            (b"TZif\0\nUTC0\n", None),
            (b"TZif1\nUTC0\n", None),
            // Cut short.
            (b"TZif2\nUTC0", None),
            (b"TZif2UTC0\n", None),
            (b"TZif2\n", None),
            (b"TZif2", None),
            (b"TZif\n", None),
            (b"TZif", None),
            (b"", None),
            (b"TZif2\nUTC0\n\n", None),
            (b"TZIF2\nUTC0\n", None),
            (b"TZif2\nUTC\xff0\n", None),
        ] {
            assert_eq!(tzif_rule(file).as_deref(), rule, "{file:?}");
        }
    }

    #[test]
    fn a_files_first_line_names_the_zone() {
        let largest = format!("UTC\n{}", " ".repeat(4092));
        let larger = format!("{largest} ");
        for (text, zone) in [
            ("Europe/Berlin\n", Some("Europe/Berlin")),
            ("Europe/Berlin", Some("Europe/Berlin")),
            (" \tEurope/Berlin \r\nUTC\n", Some("Europe/Berlin")),
            (&largest, Some("UTC")),
            (&larger, None),
            ("\nUTC\n", None),
            ("# UTC\nUTC\n", None),
            ("Europe/Berlin UTC\n", None),
            ("", None),
        ] {
            let t = tree(&[("/f", text)]);
            assert_eq!(named_in(&sys(&t), "/f").as_deref(), zone, "{text:.40?}");
        }
        assert_eq!(named_in(&sys(&tree(&[])), "/f"), None);
    }

    #[test]
    fn assignments() {
        // Names that only begin alike stand before and after the one wanted.
        let text = "#TZ=0\nT=x\nTZDIR=/x\nTZ=1\nexport TZ=\"2 3\" # why\nTZX=y\nB='b'\nC=\nD\n";
        let t = tree(&[("/f", text)]);
        let s = sys(&t);
        for (key, value) in [
            ("TZ", Some("2 3")),
            ("TZDIR", Some("/x")),
            ("B", Some("b")),
            ("C", Some("")),
            ("TZD", None),
            ("tz", None),
        ] {
            assert_eq!(assignment(&s, "/f", key).as_deref(), value, "{key}");
        }
        assert_eq!(assignment(&s, "/none", "TZ"), None);
    }

    // --- Where the zone comes from --------------------------------------------

    /// Checks `zone` of a tree: "zone `zone_from` `zone_file`", "-" for null.
    #[track_caller]
    fn found_in(t: &Tree, fam: Option<Family>, want: &str) {
        let (zone, from, file) = zone(&sys(t), fam);
        let [zone, file] = [&zone, &file].map(|s| s.as_deref().unwrap_or("-"));
        assert_eq!(format!("{zone} {from} {file}"), want, "{fam:?}");
    }

    #[track_caller]
    fn found(fam: Option<Family>, files: Files<'_>, want: &str) {
        found_in(&tree(files), fam, want);
    }

    const LT: &str = "/etc/localtime";
    const TIMEZONE: &str = "/etc/timezone";
    const COPIED_FROM: &str = "/etc/localtime-copied-from";
    const VAR_DB: &str = "/var/db/zoneinfo";
    const CLOCK: &str = "/etc/sysconfig/clock";
    const TAB: &str = "/usr/share/zoneinfo/zone.tab";
    const UTC: &str = "/usr/share/zoneinfo/UTC";
    const ETC_UTC: &str = "/usr/share/zoneinfo/Etc/UTC";
    /// Two zones' files, of one length.
    const B: (&str, &str) = ("/usr/share/zoneinfo/Europe/Berlin", "bbb");
    const N: (&str, &str) = ("/usr/share/zoneinfo/America/New_York", "nnn");
    /// A list with both.
    const BN: (&str, &str) = (TAB, "DE\t+5\tEurope/Berlin\nUS\t+4\tAmerica/New_York\n");
    /// A hint that names the first.
    const HINT: (&str, &str) = (TIMEZONE, "Europe/Berlin\n");

    #[test]
    fn localtimes_link_comes_first() {
        // The second leads nowhere: its text is enough.
        for target in ["../usr/share", "/no/such"] {
            let link = format!("-> {target}/zoneinfo/Europe/Berlin");
            let files = [(LT, &*link), (TIMEZONE, "UTC"), (CLOCK, "ZONE=UTC"), B];
            for fam in LOCALTIMES {
                found(fam, &files, "Europe/Berlin symlink /etc/localtime");
            }
        }
    }

    #[test]
    fn a_link_to_elsewhere_leaves_it_to_the_others() {
        let link = (LT, "-> ../srv/clock");
        let chain = ("/srv/clock", "-> copy");
        let copy = ("/srv/copy", "nnn");
        // Only a copy makes a hint stale, not a link.
        let hinted = "Europe/Berlin hint-file /etc/localtime";
        found(None, &[link, chain, copy, HINT, B, N], hinted);
        let hinted = "Europe/Berlin hint-file /usr/share/zoneinfo/Europe/Berlin";
        found(None, &[link, HINT, B], hinted);
        let matched = "America/New_York content-match /etc/localtime";
        found(None, &[link, chain, copy, BN, B, N], matched);
        found(None, &[link, BN, B, N], "- none -");
        // Its `..` is worked out as text: /etc/x, though libc reads /other/x.
        let folder = [("/etc/zd", "-> ../other/dir"), ("/other/dir/f", "")];
        let link = [(LT, "-> zd/../x"), ("/etc/x", "bbb"), ("/other/x", "nnn")];
        let matched = "Europe/Berlin content-match /etc/localtime";
        found(None, &[&folder[..], &link, &[BN, B, N]].concat(), matched);
    }

    #[test]
    fn the_hint_files_in_order() {
        let all = [
            (TIMEZONE, "A/One\n"),
            (COPIED_FROM, "-> /usr/share/zoneinfo/A/Two"),
            (VAR_DB, "A/Three\n"),
            (CLOCK, "TIMEZONE=A/Five\nZONE=\"A/Four\"\n"),
        ];
        for (from, zone) in ["A/One", "A/Two", "A/Three"].iter().enumerate() {
            let want = format!("{zone} hint-file /usr/share/zoneinfo/{zone}");
            for fam in LOCALTIMES {
                found(fam, &all[from..], &want);
            }
            // With a copy that can't be compared, that is the file.
            let files = [&all[from..], &[(LT, "x")]].concat();
            found(None, &files, &format!("{zone} hint-file /etc/localtime"));
        }
        // /etc/sysconfig/clock's has no file but /etc/localtime.
        found(None, &all[3..], "A/Four hint-file -");
        let files = [all[3], (LT, "x")];
        found(None, &files, "A/Four hint-file /etc/localtime");
        for (clock, want) in [
            ("TIMEZONE=A/Five", "A/Five hint-file -"),
            ("ZONE=a.b\nTIMEZONE=A/Five", "A/Five hint-file -"),
            ("ZONE=\nTIMEZONE=A/Five", "A/Five hint-file -"),
            ("ZONE=/A/B\nTIMEZONE=../A", "- none -"),
            ("UTC=true\n", "- none -"),
        ] {
            found(None, &[(CLOCK, clock)], want);
        }
    }

    #[test]
    fn a_hint_that_names_no_zone_is_passed_over() {
        let next = (VAR_DB, "A/Three");
        let want = "A/Three hint-file /usr/share/zoneinfo/A/Three";
        found(None, &[(TIMEZONE, "# none\n"), next], want);
        // A link is taken by its target, never by what it leads to.
        let link = (TIMEZONE, "-> name");
        let name = ("/etc/name", "A/One\n");
        found(None, &[link, name, next], want);
        found(None, &[link, name], "- none -");
    }

    /// Review of RT10l: a hint that disagrees with a copied /etc/localtime
    /// (a stale /etc/timezone) yields to its bytes.
    #[test]
    fn a_stale_hint_yields_to_the_copy() {
        let copy = (LT, "nnn");
        for hint in [
            HINT,
            (COPIED_FROM, "-> /usr/share/zoneinfo/Europe/Berlin"),
            (VAR_DB, "Europe/Berlin\n"),
            (CLOCK, "ZONE=Europe/Berlin\nTIMEZONE=Europe/Berlin\n"),
        ] {
            let matched = "America/New_York content-match /etc/localtime";
            found(None, &[copy, hint, B, N, BN], matched);
            // One whose zone the tree lacks can't be checked: it stands.
            let hinted = "Europe/Berlin hint-file /etc/localtime";
            found(None, &[copy, hint, N, BN], hinted);
        }
        // Nor can one that names a folder of the tree.
        let folder = (TIMEZONE, "Europe\n");
        let hinted = "Europe hint-file /etc/localtime";
        found(None, &[copy, folder, B, N, BN], hinted);
        // One that agrees, after one that doesn't.
        for good in [
            (VAR_DB, "America/New_York\n"),
            (CLOCK, "ZONE=America/New_York\n"),
            (CLOCK, "ZONE=Europe/Berlin\nTIMEZONE=America/New_York\n"),
        ] {
            let hinted = "America/New_York hint-file /etc/localtime";
            found(None, &[copy, HINT, good, B, N, BN], hinted);
        }
    }

    /// It is no copy's match, and makes no hint stale.
    #[test]
    fn a_zone_file_that_cannot_be_read() {
        use std::os::unix::fs::PermissionsExt;
        for (files, want) in [
            (
                &[(LT, "same"), (B.0, "same"), (N.0, "same"), BN][..],
                "America/New_York content-match /etc/localtime",
            ),
            (
                &[(LT, "nnn"), B, N, BN, HINT],
                "Europe/Berlin hint-file /etc/localtime",
            ),
        ] {
            let t = tree(files);
            let closed = std::fs::Permissions::from_mode(0);
            std::fs::set_permissions(t.p(B.0), closed).unwrap();
            // Root reads it all the same.
            if std::fs::File::open(t.p(B.0)).is_err() {
                found_in(&t, None, want);
            }
        }
    }

    #[test]
    fn a_copy_is_matched_in_the_lists_order() {
        let zones = ["A/One", "A/Two", "A/Three", "UTC", "Etc/UTC"];
        // A/No's file is a match, but no line names it as its list should.
        let lists = [
            (
                "zone1970.tab",
                "#DE\t+5\tA/No\nDE\t+5\nDE,DK\t+5\tA/One\tmost #1\n",
            ),
            ("zone.tab", "Z A/No 1\nDE\t+5\t../No\nDE\t+5\tA/Two\n"),
            (
                "tzdata.zi",
                "# 2026a\nR A/No 1 o\nZone A/No 1\nL A/No A/No\nDE\t+5\tA/No\nZ\nZ A/Three 1 -\n",
            ),
        ];
        // Each zone's file ("" for none), and the zone "same" is matched with.
        for (contents, zone) in [
            (["same", "same", "same", "same", "same"], "A/One"),
            (["else", "same", "same", "same", "same"], "A/Two"),
            (["else", "same+", "same", "same", "same"], "A/Three"),
            (["else", "same+", "", "same", "same"], "UTC"),
            (["", "", "", "", "same"], "Etc/UTC"),
        ] {
            let t = tree(&[(LT, "same")]);
            let zone_files = zones.into_iter().zip(contents);
            let others = [("A/No", "same"), ("../No", "same")];
            for (name, text) in zone_files.chain(lists).chain(others) {
                if !text.is_empty() {
                    t.file(&format!("/usr/share/zoneinfo/{name}"), text);
                }
            }
            found_in(&t, None, &format!("{zone} content-match /etc/localtime"));
        }
        // UTC needs no list; listed, it keeps its place there.
        let (copy, utc, etc_utc) = ((LT, "u"), (UTC, "u"), (ETC_UTC, "u"));
        let matched = "UTC content-match /etc/localtime";
        found(None, &[copy, utc, etc_utc], matched);
        let matched = "Etc/UTC content-match /etc/localtime";
        found(None, &[copy, etc_utc], matched);
        let tab = (TAB, "x\t+1\tEtc/UTC\n");
        found(None, &[copy, tab, utc, etc_utc], matched);
        // No match, and no copy.
        found(FREEBSD, &[(LT, "xxx"), BN, B, N], "- none /etc/localtime");
        found(None, &[(TIMEZONE, "\n"), BN, B, N], "- none -");
        found(None, &[("/etc/localtime/dir", "")], "- none -");
    }

    #[test]
    fn so_many_zones_are_compared_and_no_more() {
        for (others, want) in [
            (1199, "Europe/Berlin content-match /etc/localtime"),
            (1200, "- none /etc/localtime"),
        ] {
            // Each twice in a list, and 700 in both lists, but counted once.
            let tab = |n: usize| -> String {
                let lines = (0..n).map(|i| format!("AA\t+1\tA/{i}\nAA\t+1\tA/{i}\n"));
                lines.collect()
            };
            let first = ("/usr/share/zoneinfo/zone1970.tab", &*tab(700));
            let then = (TAB, &*(tab(others) + BN.1));
            found(None, &[(LT, "bbb"), B, first, then], want);
        }
    }

    #[test]
    fn illumos_zone_is_init_defaults() {
        let init = "/etc/default/init";
        let file = ("/usr/share/lib/zoneinfo/Europe/Berlin", "bbb");
        let named = (init, "CMASK=022\nTZDIR=UTC\nTZ=Europe/Berlin\n");
        let want = "Europe/Berlin hint-file /usr/share/lib/zoneinfo/Europe/Berlin";
        found(ILLUMOS, &[named, file], want);
        // Neither Linux's tree nor its files count.
        found(ILLUMOS, &[(LT, "bbb"), HINT, B], "- none -");
        found(ILLUMOS, &[named, B], "- none -");
        for tz in ["../zoneinfo/Europe/Berlin", "Europe", "UTC0", ""] {
            let text = format!("TZ={tz}");
            found(ILLUMOS, &[(init, &text), file], "- none -");
        }
        // On Linux that file says nothing.
        found(None, &[named, B], "- none -");
    }

    #[test]
    fn haikus_zone_is_in_its_time_settings() {
        let settings = "/boot/home/config/settings/Time settings";
        let sized = |len: usize| {
            let text = "timezone\0Europe/Berlin\0";
            format!("{text}{}", "\0".repeat(len - text.len()))
        };
        for (text, zone) in [
            (
                "1BOF\0\u{8}timezone\0\0\u{e}Europe/Berlin\0Asia/Tokyo\0",
                "Europe/Berlin",
            ),
            // Before the field, without a slash, or no name.
            ("Asia/Tokyo\0timezone\0Europe/Berlin\0", "Europe/Berlin"),
            ("timezone\0UTC\0/a/\0Etc/GMT+5é", "Etc/GMT+5"),
            ("timezone\0A/One\0timezone\0A/Two", "A/One"),
            // Straight after it.
            ("timezoneAmerica/New_York\0", "America/New_York"),
            ("timezone\0America/Port-au-Prince", "America/Port-au-Prince"),
            (&sized(64 << 10), "Europe/Berlin"),
            (&sized((64 << 10) + 1), "-"),
            ("timezone\0UTC\0", "-"),
            ("timezon\0Europe/Berlin", "-"),
            ("", "-"),
        ] {
            let from = if zone == "-" { "none" } else { "hint-file" };
            found(HAIKU, &[(settings, text)], &format!("{zone} {from} -"));
        }
        let t = Tree::new("tz");
        t.file(settings, b"\xff\xc3timezone\xe2\x82Europe/Berlin\xc3");
        found_in(&t, HAIKU, "Europe/Berlin hint-file -");
        found(HAIKU, &[(TIMEZONE, "UTC")], "- none -");
    }

    // --- The hardware clock ---------------------------------------------------

    /// Checks `rtc` of a tree: "`rtc` `rtc_from`", "-" for null.
    #[track_caller]
    fn clock(fam: Option<Family>, files: Files<'_>, want: &str) {
        let (rtc, from) = rtc(&sys(&tree(files)), fam);
        let got = format!("{rtc} {}", from.as_deref().unwrap_or("-"));
        assert_eq!(got, want, "{fam:?} {files:?}");
    }

    /// `clock` of FILE alone, with each text what the clock then keeps; ""
    /// where that is the system's default, as it is without the file.
    #[track_caller]
    fn clocks(fam: Option<Family>, file: &str, default: &str, texts: Files<'_>) {
        clock(fam, &[], default);
        for (text, keeps) in texts {
            let said = format!("{keeps} {file}");
            let want = if keeps.is_empty() { default } else { &said };
            clock(fam, &[(file, text)], want);
        }
    }

    const UNSAID: &str = "utc default";
    const ADJTIME: &str = "/etc/adjtime";
    const RC_CONF: &str = "/etc/rc.conf";
    const CMOS: &str = "/etc/wall_cmos_clock";

    #[test]
    fn linux_clock_is_adjtimes_then_the_init_systems() {
        let confd = "/etc/conf.d/hwclock";
        let rcs = "/etc/default/rcS";
        let adjtimes = [
            ("0.0 0 0.0\n0\nUTC\n", "utc"),
            ("0.0 0 0.0\n0\n LOCAL \n", "local"),
            // Not the third line, or neither word.
            ("0.0 0 0.0\nUTC\n", ""),
            ("UTC\nUTC\n\nUTC\n", ""),
            ("0.0 0 0.0\n0\nutc\n", ""),
            ("", ""),
        ];
        clocks(None, ADJTIME, UNSAID, &adjtimes);
        let values = [
            ("UTC=UTC", "utc"),
            ("UTC=Yes", "utc"),
            ("UTC=LOCAL", "local"),
            ("UTC=LocalTime", "local"),
            ("UTC=NO", "local"),
            ("UTC=", ""),
            ("UTC=true", ""),
            ("UTC=gmt", ""),
        ];
        clocks(None, rcs, UNSAID, &values);
        // The first file that says something counts.
        let all = [
            (ADJTIME, "0\n0\nUTC\n"),
            (RC_CONF, "HARDWARECLOCK=local"),
            (confd, "clock=\"UTC\""),
            (rcs, "UTC=no"),
        ];
        clock(None, &all, "utc /etc/adjtime");
        clock(None, &all[1..], "local /etc/rc.conf");
        clock(None, &all[2..], "utc /etc/conf.d/hwclock");
        clock(None, &all[3..], "local /etc/default/rcS");
        let unclear = [(ADJTIME, "0\n0\n?\n"), (RC_CONF, "HARDWARECLOCK=x")];
        let files = [&unclear, &all[2..]].concat();
        clock(None, &files, "utc /etc/conf.d/hwclock");
        // The BSDs' files say nothing here.
        clock(None, &[(CMOS, ""), (RC_CONF, "rtclocaltime=yes")], UNSAID);
    }

    #[test]
    fn freebsds_and_dragonflys_clock_is_a_files_presence() {
        for fam in [FREEBSD, DRAGONFLY] {
            clocks(fam, CMOS, UNSAID, &[("", "local"), ("-> nowhere", "local")]);
            clock(fam, &[(ADJTIME, "0\n0\nLOCAL\n")], UNSAID);
        }
    }

    #[test]
    fn netbsds_clock_is_rc_confs() {
        let values = [
            ("rtclocaltime=YES", "local"),
            ("rtclocaltime=true", "local"),
            ("rtclocaltime=On", "local"),
            ("rtclocaltime=1", "local"),
            ("rtclocaltime=NO", "utc"),
            ("rtclocaltime=0", "utc"),
            ("rtclocaltime=", "utc"),
            ("sshd=YES", ""),
        ];
        let defaults = "/etc/defaults/rc.conf";
        clocks(NETBSD, RC_CONF, UNSAID, &values);
        clocks(NETBSD, defaults, UNSAID, &values);
        // The machine's own file decides, whatever it says.
        for (own, keeps) in &values[..7] {
            for default in ["rtclocaltime=NO", "rtclocaltime=YES"] {
                let files = [(RC_CONF, *own), (defaults, default)];
                clock(NETBSD, &files, &format!("{keeps} /etc/rc.conf"));
            }
        }
    }

    #[test]
    fn openbsds_clock_is_sysctl_confs() {
        let texts = [
            ("kern.utc_offset=0\n", "utc"),
            ("x.y=1\n  kern.utc_offset= 60 # CET\n", "local"),
            ("kern.utc_offset=-300", "local"),
            ("kern.utc_offset=60\nkern.utc_offset=0\n", "utc"),
            ("kern.utc_offset=0\nkern.utc_offset=60\nx=0\n", "local"),
            // The last one counts, even when it is no number.
            ("kern.utc_offset=60\nkern.utc_offset=x\n", ""),
            ("kern.utc_offset=\n", ""),
            ("#kern.utc_offset=60\n", ""),
            ("xkern.utc_offset=60\nkern.utc_offsets=60\n", ""),
        ];
        clocks(OPENBSD, "/etc/sysctl.conf", UNSAID, &texts);
    }

    #[test]
    fn illumos_clock_is_rtc_configs() {
        let texts = [
            ("zone_info=UTC\nzone_lag=0\n", "utc"),
            ("zone_info=GMT", "utc"),
            ("zone_info=Etc/UTC", "utc"),
            ("zone_info=Etc/GMT", "utc"),
            ("zone_info=UTC0", "utc"),
            ("zone_info=GMT0", "utc"),
            ("zone_info=Europe/Berlin", "local"),
            ("zone_info=utc", "local"),
            ("zone_info=GMT+1", "local"),
            ("zone_info=", "local"),
            ("zone_lag=0", ""),
        ];
        clocks(ILLUMOS, "/etc/rtc_config", "unknown -", &texts);
    }

    #[test]
    fn the_others_clock_is_unknown() {
        for fam in [HAIKU, REDOX, GENODE] {
            clock(fam, &[(ADJTIME, "0\n0\nUTC\n"), (CMOS, "")], "unknown -");
        }
    }

    // --- The section ------------------------------------------------------------

    #[test]
    fn the_whole_section() {
        let rule = format!("TZ {BERLIN}");
        let t = tree(&[
            (LT, "-> /usr/share/zoneinfo/Europe/Berlin"),
            (B.0, &rule),
            (ADJTIME, "0.0 0 0.0\n0\nLOCAL\n"),
        ]);
        for (generated, offset, name) in [
            (WINTER, "3600", "\"CET\""),
            (SUMMER, "7200", "\"CEST\""),
            // The rule stands without a time to work it out at.
            ("today", "null", "null"),
        ] {
            let want = format!(
                r#"{{
  "zone": "Europe/Berlin",
  "zone_from": "symlink",
  "zone_file": "/etc/localtime",
  "posix_rule": "CET-1CEST,M3.5.0,M10.5.0/3",
  "utc_offset_seconds": {offset},
  "abbreviation": {name},
  "measured_at": "{generated}",
  "rtc": "local",
  "rtc_from": "/etc/adjtime"
}}
"#
            );
            assert_eq!(json(&sys(&t), None, generated).pretty(), want);
        }
        let empty = r#"{
  "zone": null,
  "zone_from": "none",
  "zone_file": null,
  "posix_rule": null,
  "utc_offset_seconds": null,
  "abbreviation": null,
  "measured_at": "2026-11-22T01:00:00Z",
  "rtc": "unknown",
  "rtc_from": null
}
"#;
        assert_eq!(json(&sys(&tree(&[])), HAIKU, WINTER).pretty(), empty);
    }

    /// Checks "`zone_file` `posix_rule` `abbreviation`" of a tree in winter,
    /// "-" for null.
    #[track_caller]
    fn rule_of(fam: Option<Family>, files: Files<'_>, want: &str) {
        let section = json(&sys(&tree(files)), fam, WINTER);
        let got = ["zone_file", "posix_rule", "abbreviation"]
            .map(|key| section.get(key).and_then(Value::as_str).unwrap_or("-"));
        assert_eq!(got.join(" "), want, "{files:?}");
    }

    /// A `TZif` file of version 1: it has no rule.
    const V1: &str = "TZif\0\nUTC0\n";

    #[test]
    fn the_rule_is_localtimes_or_else_the_zoneinfo_trees() {
        let (berlin, new_york) = (&*format!("TZ {BERLIN}"), &*format!("TZ {NEW_YORK}"));
        let trees = format!("{} {BERLIN} CET", B.0);
        // Neither file there: it still says where one was looked for.
        rule_of(None, &[HINT], &format!("{} - -", B.0));
        rule_of(None, &[HINT, (LT, V1)], "/etc/localtime - -");
        // A link elsewhere keeps the hint from being taken for stale.
        let link = (LT, "-> ../srv/clock");
        let files = [HINT, link, ("/srv/clock", V1), (B.0, berlin)];
        rule_of(None, &files, &trees);
        let files = [HINT, link, ("/srv/clock", V1), (B.0, V1)];
        rule_of(None, &files, "/etc/localtime - -");
        // /etc/localtime's own comes first.
        let files = [HINT, link, ("/srv/clock", new_york), (B.0, berlin)];
        rule_of(None, &files, &format!("/etc/localtime {NEW_YORK} EST"));
        // A footer that is no rule is told all the same.
        let files = [HINT, link, ("/srv/clock", "TZ what?"), (B.0, berlin)];
        rule_of(None, &files, "/etc/localtime what? -");
        // A copy of no known zone still has its rule.
        let want = format!("/etc/localtime {BERLIN} CET");
        rule_of(FREEBSD, &[(LT, berlin)], &want);
        // /etc/sysconfig/clock's zone, without /etc/localtime.
        let clock = (CLOCK, "ZONE=Europe/Berlin\n");
        rule_of(None, &[clock, (B.0, berlin)], &trees);
        rule_of(None, &[clock], "- - -");
    }

    #[test]
    fn illumos_tz_may_be_the_rule() {
        let tz = ("/etc/default/init", "TZ=EST5EDT\n");
        let file = "/usr/share/lib/zoneinfo/EST5EDT";
        rule_of(ILLUMOS, &[tz], "- EST5EDT EST");
        // As a name, when the tree has it.
        let files = [tz, (file, "TZ EST5")];
        rule_of(ILLUMOS, &files, &format!("{file} EST5 EST"));
        let files = [tz, (file, "no TZif")];
        rule_of(ILLUMOS, &files, &format!("{file} EST5EDT EST"));
        rule_of(ILLUMOS, &[(tz.0, "TZ=Europe/Berlin\n")], "- - -");
        rule_of(FREEBSD, &[tz], "- - -");
    }

    // --- Civil time ---------------------------------------------------------------

    #[test]
    fn utc_times() {
        for (s, t) in [
            ("1970-01-01T00:00:00Z", 0),
            ("1969-12-31T23:59:59Z", -1),
            ("2000-02-29T00:00:00Z", 951_782_400),
            ("2026-11-22T01:00:11Z", 1_795_309_211),
            ("2016-12-31T23:59:60Z", 1_483_228_800),
            ("0000-03-01T00:00:00Z", -62_162_035_200),
            ("9999-12-31T23:59:59Z", 253_402_300_799),
        ] {
            assert_eq!(parse_utc(s), Some(t), "{s}");
        }
        for bad in "|2026-11-22|2026-11-22 01:00:11Z|2026-11-22T01:00:11|\
             2026-11-22T01:00:11z|2026-11-22T01:00:11ZZ|2026-11-22T01:00:11Z |\
             2026-11-22T01:00:1Z|2026-11-22T01:00:11.5Z|2026/11-22T01:00:11Z|2026-11/22T01:00:11Z|\
             2026-00-22T01:00:11Z|2026-13-22T01:00:11Z|2026-11-00T01:00:11Z|\
             2026-11-32T01:00:11Z|2026-11-22T24:00:11Z|2026-11-22T01:60:11Z|\
             2026-11-22T01:00:61Z|2O26-11-22T01:00:11Z|2026-1x-22T01:00:11Z|\
             2026-11-2 T01:00:11Z|2026-11-22Tab:00:11Z|2026-11-22T01:é:00Z|\
             202é-11-22T01:00:1Z"
            .split('|')
        {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
    }

    #[test]
    fn days_and_years_count_on_without_a_gap() {
        let mut day = days_from_civil(1599, 1, 1);
        assert_eq!(day, -135_505);
        for y in 1599..2410 {
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let february = if leap { 29 } else { 28 };
            let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (m, length) in (1..).zip(lengths) {
                for d in 1..=length {
                    assert_eq!(days_from_civil(y, m, d), day, "{y}-{m}-{d}");
                    assert_eq!(year_of_day(day), y, "{y}-{m}-{d}");
                    day += 1;
                }
            }
        }
        // Before the year 0 too.
        assert_eq!(days_from_civil(-1, 12, 31) + 1, days_from_civil(0, 1, 1));
        assert_eq!(year_of_day(days_from_civil(-1, 12, 31)), -1);
        assert_eq!(year_of_day(days_from_civil(-401, 3, 1)), -401);
        for (y, day) in [(-5, -721_295), (-101, -756_358), (-401, -865_931)] {
            assert_eq!(days_from_civil(y, 3, 1), day, "{y}");
        }
    }

    // --- POSIX rules ----------------------------------------------------------------

    #[test]
    fn rules_without_summer_time() {
        for (text, offset, name) in [
            ("UTC0", 0, "UTC"),
            (" CET-1\n", 3600, "CET"),
            ("EST+5", -18_000, "EST"),
            ("EST05", -18_000, "EST"),
            ("<+0530>-5:30", 19_800, "+0530"),
            ("<-03>3", -10_800, "-03"),
            ("LMT-0:53:28", 3208, "LMT"),
            ("XXX24:59:59", -89_999, "XXX"),
            ("abcdefghijklmnop0", 0, "abcdefghijklmnop"),
        ] {
            for t in [0, time(WINTER), time(SUMMER)] {
                assert_eq!(rule(text).at(t), (offset, name), "{text}");
            }
        }
    }

    #[test]
    fn what_is_no_rule() {
        let long = |n: usize| format!("AAA{}0", "0".repeat(n - 4));
        assert!(Rule::parse(&long(128)).is_some());
        assert!(Rule::parse(&long(129)).is_none());
        for bad in "|0|CET|CE-1|abcdefghijklmnopq0|<+0530-5:30|<+5>-5|<+05 0>-5|+05-5|\
             <ABC|<ABC0|<ABC,0|<ABC 0|CET-1<ABC|CET-1<ABC,M3.5.0,M10.5.0|\
             CÉT-1|CET--1|CET-+1|CET- 1|CET25|CET4294967296|CET1:|CET1:60|CET1:00:60|\
             CET1:00:00:00|CET-1 x|CET-1,M3.5.0,M10.5.0|CET-1CE|CET-1CEST-25|\
             CET-1CEST-|CET-1CEST,|CET-1CEST,M3.5.0|CET-1CEST,M3.5.0,|\
             CET-1CEST,M3.5.0/2M10.5.0|CET-1CEST,M3.5.0,M10.5.0,|\
             CET-1CEST,M3.5.0,M10.5.0/|CET-1CEST;M3.5.0,M10.5.0"
            .split('|')
        {
            assert!(Rule::parse(bad).is_none(), "{bad}");
        }
        // Each date and time at its limits, as the first and as the second.
        let good = "M1.1.0 M12.5.6 J1 J365 0 365 1/167:59:59 1/-167 1/+2";
        let bad = "M0.1.0 M13.1.0 M1.0.0 M1.6.0 M1.1.7 M1.1 M1 M1,1.0 M1.1,0 \
                   J0 J366 J 366 -1 j1 1/168 1/-168";
        let good = good.split_whitespace().map(|date| (date, true));
        let bad = bad.split_whitespace().map(|date| (date, false));
        for (date, good) in good.chain(bad) {
            for text in [format!("AAA0BBB,{date},J2"), format!("AAA0BBB,J2,{date}")] {
                assert_eq!(Rule::parse(&text).is_some(), good, "{text}");
            }
        }
    }

    /// Each change to the second: what a rule says before it and from then on.
    #[test]
    fn summer_time_begins_and_ends() {
        let (cet, cest) = ((3600, "CET"), (7200, "CEST"));
        let (est, edt) = ((-18_000, "EST"), (-14_400, "EDT"));
        let (nzst, nzdt) = ((43_200, "NZST"), (46_800, "NZDT"));
        let (lhst, lhdt) = ((37_800, "+1030"), (39_600, "+11"));
        let (ist, gmt) = ((3600, "IST"), (0, "GMT"));
        let (west, east) = ((-7200, "-02"), (-3600, "-01"));
        let zealand = "NZST-12NZDT,M9.5.0,M4.1.0/3";
        let lord_howe = "<+1030>-10:30<+11>-11,M10.1.0,M4.1.0";
        let ireland = "IST-1GMT0,M10.5.0,M3.5.0/1";
        let greenland = "<-02>2<-01>,M3.5.0/-1,M10.5.0/0";
        for (text, when, before, after) in [
            (BERLIN, "2026-03-29T01:00:00Z", cet, cest),
            (BERLIN, "2026-10-25T01:00:00Z", cest, cet),
            // Without dates the US's; without an offset an hour ahead.
            (NEW_YORK, "2026-03-08T07:00:00Z", est, edt),
            (NEW_YORK, "2026-11-01T06:00:00Z", edt, est),
            ("EST5EDT", "2026-03-08T07:00:00Z", est, edt),
            ("EST5EDT", "2026-11-01T06:00:00Z", edt, est),
            ("EST5EDT4", "2026-03-08T07:00:00Z", est, edt),
            ("EST5EDT4", "2026-11-01T06:00:00Z", edt, est),
            // The southern hemisphere's, across the new year.
            (zealand, "2026-09-26T14:00:00Z", nzst, nzdt),
            (zealand, "2026-12-31T12:00:00Z", nzdt, nzdt),
            (zealand, "2027-01-01T00:00:00Z", nzdt, nzdt),
            (zealand, "2026-04-04T14:00:00Z", nzdt, nzst),
            // Half an hour.
            (lord_howe, "2026-10-03T15:30:00Z", lhst, lhdt),
            (lord_howe, "2026-04-04T15:00:00Z", lhdt, lhst),
            // An hour back, in winter.
            (ireland, "2026-10-25T01:00:00Z", ist, gmt),
            (ireland, "2026-03-29T01:00:00Z", gmt, ist),
            // Before 1970, and a change on the day before its date.
            (greenland, "1962-03-25T01:00:00Z", west, east),
            (greenland, "1962-10-28T01:00:00Z", east, west),
        ] {
            let (rule, t) = (rule(text), time(when));
            assert_eq!(rule.at(t - 1), before, "{text} before {when}");
            assert_eq!(rule.at(t), after, "{text} {when}");
        }
    }

    #[test]
    fn the_dates_of_a_change() {
        for (date, day) in [
            // Day 60 is March 1 with J, in a leap year too; not without.
            ("J1", "2024-01-01"),
            ("J59", "2024-02-28"),
            ("J60", "2024-03-01"),
            ("J60", "2026-03-01"),
            ("J365", "2024-12-31"),
            ("J365", "2026-12-31"),
            ("J365", "1965-12-31"),
            ("0", "2024-01-01"),
            ("59", "2024-02-29"),
            ("59", "2026-03-01"),
            ("365", "2024-12-31"),
            ("364", "2026-12-31"),
            // Of the full centuries only 2000 is a leap year.
            ("59", "1900-03-01"),
            ("59", "2000-02-29"),
            ("59", "2100-03-01"),
            ("364", "1900-12-31"),
            ("365", "2000-12-31"),
            ("364", "2100-12-31"),
            ("J60", "1900-03-01"),
            ("J60", "2000-03-01"),
            ("J60", "2100-03-01"),
            ("M2.5.3", "1900-02-28"),
            ("M2.5.2", "2000-02-29"),
            ("M2.5.0", "2100-02-28"),
            // 2026-02-01 is a Sunday, and February has four weeks.
            ("M2.1.0", "2026-02-01"),
            ("M2.1.6", "2026-02-07"),
            ("M2.4.0", "2026-02-22"),
            ("M2.5.0", "2026-02-22"),
            ("M2.5.6", "2026-02-28"),
            ("M2.5.4", "2024-02-29"),
            ("M3.5.2", "2026-03-31"),
            ("M3.5.3", "2026-03-25"),
            ("M12.5.4", "2026-12-31"),
            ("M12.5.5", "2026-12-25"),
            ("M1.1.4", "2026-01-01"),
            ("M1.1.3", "2026-01-07"),
        ] {
            // Summer time for that hour alone.
            let rule = rule(&format!("AAA0BBB,{date}/12,{date}/14"));
            for (hour, name) in [
                ("11:59:59", "AAA"),
                ("12:00:00", "BBB"),
                ("12:59:59", "BBB"),
                ("13:00:00", "AAA"),
            ] {
                let t = format!("{day}T{hour}Z");
                assert_eq!(rule.at(time(&t)).1, name, "{date} {t}");
            }
        }
    }

    #[test]
    fn the_year_is_that_of_standard_time() {
        // Summer time all year round (RFC 8536, section 3.3.1's example).
        let always = rule("XXX3EDT4,0/0,J365/23");
        // The new year's first hour, standard time, east and west of UTC.
        let east = rule("AAA-10BBB,J1/0,J1/2");
        let west = rule("AAA10BBB,J1/0,J1/2");
        for y in 2023..2027 {
            let new_year = time(&format!("{y}-01-01T00:00:00Z"));
            for hour in -12..12 {
                let t = new_year + hour * 3600;
                assert_eq!(always.at(t), (-14_400, "EDT"), "{y} {hour}");
                assert_eq!(east.at(t).1 == "BBB", hour == -10, "{y} {hour}");
                assert_eq!(west.at(t).1 == "BBB", hour == 10, "{y} {hour}");
            }
        }
        // Both changes at one moment: summer time.
        assert_eq!(rule("AAA0BBB,J9/1,J9/2").at(0).1, "BBB");
    }
}
