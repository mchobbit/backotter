//! Times as the screens show them (rescue-screens.md, "Conventions",
//! "Times"; "4. Snapshot"): UTC until a machine is chosen, then in that
//! machine's own zone as its backup recorded it, always naming the zone:
//! `22 Nov 2026 02:00 CET`.  Logs, file names and the bug report stay
//! UTC, marked `Z`.
//!
//! Which zone, in this order (open question 6 is on these fallbacks;
//! `ORDER` says it in one place):
//!
//! 1. the `time` section's `zone`, when the image has zoneinfo for it:
//!    the TZif file's footer, its POSIX rule, worked out here;
//! 2. else its `posix_rule`, worked out here;
//! 3. else each time's own offset, as rustic-bko stored it
//!    (`2026-11-22T02:00+01:00`), shown as `02:00 UTC+01:00`.
//!
//! Until the backup tool writes system.json's own `time`, `stick --json`
//! passes its layout's (RT10l); a machine whose layout was dumped by a
//! bko-holt before RT10l has none, so its times are its offsets (a
//! snapshot) or UTC (system.json's `written`).
//! No libc: the rule is evaluated here, so it works the same on all
//! seven platforms, Haiku's (no zoneinfo tree) included.

use crate::json::Value;

// Howard Hinnant's algorithm, both ways.  Its years start on March 1, so
// February 29 is a year's last day, and it counts them in eras of 400
// years, which are all 146,097 days long.  From March on, every five
// months have 153 days.  1970-01-01 is day 719,468 from March 1 of year 0.

/// Days since 1970-01-01 of a civil date.  A day past the month's end
/// runs on into the next month.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let (year, months_since_march) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * i64::from(months_since_march) + 2) / 5 + i64::from(d) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date of a day since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    // autorewritten
    let days = z + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    // The leap days up to here taken out, every year has 365 days.
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let months_since_march = (5 * day_of_year + 2) / 153;
    let d = day_of_year - (153 * months_since_march + 2) / 5 + 1;
    let year = era * 400 + year_of_era;
    let (y, m) = if months_since_march < 10 {
        (year, months_since_march + 3)
    } else {
        (year + 1, months_since_march - 9)
    };
    (y, m as u32, d as u32)
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// An RFC 3339 time (`2026-11-22T01:00:11Z`,
/// `2026-11-22T02:00:00.123456789+01:00`): seconds since 1970 and the
/// offset it was written with, in seconds east of UTC.
pub fn parse_rfc3339(s: &str) -> Option<(i64, i32)> {
    // autorewritten
    let (b, rest) = s.as_bytes().split_at_checked("2026-11-22T01:00:11".len())?;
    let separated = b[4] == b'-'
        && b[7] == b'-'
        && matches!(b[10], b'T' | b't' | b' ')
        && b[13] == b':'
        && b[16] == b':';
    if !separated {
        return None;
    }
    let year = number(&b[..4], 0..=9999)?;
    let month = number(&b[5..7], 1..=12)?;
    let day = number(&b[8..10], 1..=31)?;
    let hour = number(&b[11..13], 0..=23)?;
    let minute = number(&b[14..16], 0..=59)?;
    // A leap second (60) is shown as the second before it.
    let second = number(&b[17..], 0..=60)?.min(59);

    let offset = match after_fraction(rest)? {
        b"Z" | b"z" => 0,
        &[sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let sign = if sign == b'-' { -1 } else { 1 };
            let hours = number(&[h1, h2], 0..=23)?;
            let minutes = number(&[m1, m2], 0..=59)?;
            sign * (hours * 3600 + minutes * 60) as i32
        }
        _ => return None,
    };
    let days = days_from_civil(i64::from(year), month, day);
    let local = days * 86_400 + i64::from(hour * 3600 + minute * 60 + second);
    Some((local - i64::from(offset), offset))
}

/// The number that `digits` writes, if it's in `range`.  Digits only:
/// `str::parse` would take a sign too.
fn number(digits: &[u8], range: std::ops::RangeInclusive<u32>) -> Option<u32> {
    let mut n = 0;
    for c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u32::from(c - b'0');
    }
    range.contains(&n).then_some(n)
}

/// What follows the seconds' fraction, if there is one: the zone.  The
/// screens show no fractions, so its digits are dropped.
fn after_fraction(rest: &[u8]) -> Option<&[u8]> {
    let Some(fraction) = rest.strip_prefix(b".") else {
        return Some(rest);
    };
    let end = fraction.iter().position(|c| !c.is_ascii_digit())?;
    (end > 0).then(|| &fraction[end..])
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The date (year, month, day) and the clock (hours, minutes, seconds)
/// of a time.
fn date_and_clock(t: i64) -> ((i64, u32, u32), (i64, i64, i64)) {
    let secs = t.rem_euclid(86_400);
    (
        civil_from_days(t.div_euclid(86_400)),
        (secs / 3600, secs / 60 % 60, secs % 60),
    )
}

/// `22 Nov 2026 02:00` for a time at `offset` seconds east of UTC.
pub fn civil(t: i64, offset: i32) -> String {
    let ((y, m, d), (hour, min, _)) = date_and_clock(t + i64::from(offset));
    let month = MONTHS[m as usize - 1];
    format!("{d:02} {month} {y} {hour:02}:{min:02}")
}

/// `UTC+01:00`, `UTC-05:30`, `UTC` for 0.
pub fn offset_name(offset: i32) -> String {
    if offset == 0 {
        return "UTC".to_string();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let mins = offset.unsigned_abs() / 60;
    format!("UTC{sign}{:02}:{:02}", mins / 60, mins % 60)
}

/// `20261123-142630`, UTC, for file names (report-bug's own default).
pub fn stamp(t: i64) -> String {
    let ((y, m, d), (hour, min, sec)) = date_and_clock(t);
    format!("{y:04}{m:02}{d:02}-{hour:02}{min:02}{sec:02}")
}

/// `20261123T141812Z`, UTC, for restore logs (stick-config.md, "Restore
/// logs": `restore-logs/<UTC timestamp>.log.gz`).
pub fn stamp_z(t: i64) -> String {
    let ((y, m, d), (hour, min, sec)) = date_and_clock(t);
    format!("{y:04}{m:02}{d:02}T{hour:02}{min:02}{sec:02}Z")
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

/// A POSIX TZ rule (`CET-1CEST,M3.5.0,M10.5.0/3`), as a TZif file's
/// footer and system.json's `posix_rule` hold it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub std: String,
    /// Seconds east of UTC (POSIX writes west).
    pub std_off: i32,
    pub dst: Option<Dst>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dst {
    pub name: String,
    pub off: i32,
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
        // autoreviewed: original kept
        let start;
        let end;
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
        // autoreviewed: original kept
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
        Some(sign * s as i32)
    }

    fn date(&mut self) -> Option<(Date, i32)> {
        // autoreviewed: original kept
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
    pub fn parse(s: &str) -> Option<Rule> {
        // autoreviewed: original kept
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
        // No rule given: the US's, as POSIX says the default is
        // implementation-defined; glibc uses M3.2.0,M11.1.0.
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

    /// The offset and the zone's abbreviation at time `t`.
    pub fn at(&self, t: i64) -> (i32, &str) {
        // autoreviewed: original kept
        let Some(d) = &self.dst else {
            return (self.std_off, &self.std);
        };
        let local_std = t + i64::from(self.std_off);
        let (y, _, _) = civil_from_days(local_std.div_euclid(86_400));
        // The changes in this year, in UTC: the start is given in
        // standard time, the end in summer time.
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

    /// `CET in winter, CEST in summer`, or `CET` alone.
    pub fn names(&self) -> (String, Option<String>) {
        (self.std.clone(), self.dst.as_ref().map(|d| d.name.clone()))
    }
}

/// The day since 1970 of a rule's date in year `y`.
fn day_of(y: i64, d: Date) -> i64 {
    // autoreviewed: original kept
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

/// The fallbacks, in order (rescue-screens.md's open question 6).
pub const ORDER: [Way; 3] = [Way::Zoneinfo, Way::Rule, Way::Offset];

/// Where zoneinfo is on this platform.
pub fn zoneinfo_dir() -> &'static str {
    if cfg!(target_os = "illumos") {
        "/usr/share/lib/zoneinfo"
    } else {
        "/usr/share/zoneinfo"
    }
}

/// The most of a TZif file read.
pub const TZIF_MAX: usize = 256 * 1024;

/// Where a machine's zone comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The image's zoneinfo, by the zone's name.
    Zoneinfo,
    /// The `time` section's `posix_rule`.
    Rule,
    /// Nowhere: each time's own offset.
    Offset,
}

/// A TZif file's footer, its POSIX rule (version 2 and later): the text
/// between the file's last two newlines.
pub fn tzif_rule(b: &[u8]) -> Option<String> {
    let version = b.strip_prefix(b"TZif")?.first()?;
    if *version < b'2' {
        return None;
    }
    let body = b.strip_suffix(b"\n")?;
    let newline = body.iter().rposition(|c| *c == b'\n')?;
    let rule = std::str::from_utf8(&body[newline + 1..]).ok()?;
    (!rule.is_empty() && rule.is_ascii()).then(|| rule.to_string())
}

/// How one machine's times are shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Zone {
    /// No machine chosen yet, or none of its zone is known and the times
    /// have no offset of their own (system.json's `written`).
    Utc,
    /// The zone's rule: its name (`Europe/Berlin`) when known.
    Rule {
        name: Option<String>,
        rule: Rule,
        way: Way,
    },
    /// Each time's own offset.
    Offset,
}

/// A valid Olson name: letters, digits, `_`, `-` and `+`, in parts split
/// by single `/`s.  It goes into a path, so it can't start with a `/`,
/// and with no `.` at all it has no `..`.
fn olson(name: &str) -> bool {
    let valid = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+');
    name.len() <= 64
        && name
            .split('/')
            .all(|part| !part.is_empty() && part.bytes().all(valid))
}

impl Zone {
    /// From a machine's `time` section (null before RT10l), reading
    /// zoneinfo through `read`.
    pub fn of(time: Option<&Value>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Zone {
        // autorewritten
        let Some(time) = time else {
            return Zone::Offset;
        };
        let name = time.get_str("zone").filter(|n| olson(n));
        for way in ORDER {
            let rule = match way {
                Way::Zoneinfo => name
                    .and_then(|n| read(&format!("{}/{n}", zoneinfo_dir())))
                    .and_then(|file| tzif_rule(&file))
                    .and_then(|footer| Rule::parse(&footer)),
                Way::Rule => time.get_str("posix_rule").and_then(Rule::parse),
                Way::Offset => break,
            };
            if let Some(rule) = rule {
                let name = name.map(str::to_string);
                return Zone::Rule { name, rule, way };
            }
        }
        Zone::Offset
    }

    /// A time as shown: `22 Nov 2026 02:00 CET`; `offset` is the one it
    /// was written with (0 for a `Z` time).
    pub fn show(&self, t: i64, offset: i32) -> String {
        match self {
            Zone::Utc => format!("{} UTC", civil(t, 0)),
            Zone::Rule { rule, .. } => {
                let (rule_offset, name) = rule.at(t);
                format!("{} {name}", civil(t, rule_offset))
            }
            Zone::Offset => format!("{} {}", civil(t, offset), offset_name(offset)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const BERLIN: &str = "CET-1CEST,M3.5.0,M10.5.0/3";

    fn t(s: &str) -> i64 {
        parse_rfc3339(s).unwrap().0
    }

    fn rule(s: &str) -> Rule {
        Rule::parse(s).unwrap_or_else(|| panic!("{s} is refused"))
    }

    #[test]
    fn dates_both_ways() {
        // autorewritten
        for (days, date) in [
            (0, (1970, 1, 1)),
            (-1, (1969, 12, 31)),
            (-25_509, (1900, 2, 28)),
            (-25_508, (1900, 3, 1)),
            (11_016, (2000, 2, 29)),
            (11_017, (2000, 3, 1)),
            (19_782, (2024, 2, 29)),
            (2_932_896, (9999, 12, 31)),
            (-719_528, (0, 1, 1)),
            (-719_529, (-1, 12, 31)),
            (-800_000, (-221, 9, 4)),
        ] {
            let (y, m, d) = date;
            assert_eq!(days_from_civil(y, m, d), days, "{date:?}");
            assert_eq!(civil_from_days(days), date, "{days}");
        }
        // Every day of 800 years, counted one by one.
        let mut day = days_from_civil(1600, 1, 1);
        for y in 1600..2400 {
            let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
            let february = if leap { 29 } else { 28 };
            let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (m, length) in (1..).zip(lengths) {
                for d in 1..=length {
                    assert_eq!(days_from_civil(y, m, d), day, "{y}-{m}-{d}");
                    assert_eq!(civil_from_days(day), (y, m, d), "{day}");
                    day += 1;
                }
            }
        }
        // Days and months out of range aren't refused, they run on.
        assert_eq!(days_from_civil(2026, 2, 31), days_from_civil(2026, 3, 3));
        assert_eq!(days_from_civil(2026, 0, 0), 20_422);
        assert_eq!(days_from_civil(2026, 13, 40), 20_858);
    }

    #[test]
    fn rfc3339() {
        // autorewritten
        let x = 1_795_309_211;
        for (s, want) in [
            ("2026-11-22T01:00:11Z", (x, 0)),
            ("2026-11-22t01:00:11z", (x, 0)),
            ("2026-11-22 01:00:11Z", (x, 0)),
            ("2026-11-22T01:00:11.9Z", (x, 0)),
            ("2026-11-22T02:00:11.123456789+01:00", (x, 3600)),
            ("2026-11-21T20:00:11-05:00", (x, -18_000)),
            ("2026-11-21T19:30:11-05:30", (x, -19_800)),
            ("2026-11-23T00:59:11+23:59", (x, 86_340)),
            ("2026-11-22T01:00:11-00:00", (x, 0)),
            ("1969-12-31T23:59:59Z", (-1, 0)),
            ("0000-01-01T00:00:00Z", (-62_167_219_200, 0)),
            ("9999-12-31T23:59:59Z", (253_402_300_799, 0)),
            // A leap second is the one before it.
            ("1972-06-30T23:59:60Z", (78_796_799, 0)),
            // No month is too short for a day 31.
            ("1970-02-31T00:00:00Z", (61 * 86_400, 0)),
        ] {
            assert_eq!(parse_rfc3339(s), Some(want), "{s}");
        }
        for bad in [
            "",
            "2026-11-22",
            "2026-11-22T01:00:1",
            "2026-11-22T01:00:11",
            // The date and the clock.
            "x026-11-22T01:00:11Z",
            "+026-11-22T01:00:11Z",
            "2026-00-22T01:00:11Z",
            "2026-13-01T00:00:00Z",
            "2026-+1-22T01:00:11Z",
            "2026-11-00T01:00:11Z",
            "2026-11-32T01:00:11Z",
            "2026-11-22T24:00:11Z",
            "2026-11-22T01:60:11Z",
            "2026-11-22T01:00:61Z",
            "2026-11-22T01:00:-1Z",
            // What stands between them.
            "2026/11-22T01:00:11Z",
            "2026-11/22T01:00:11Z",
            "2026-11-22_01:00:11Z",
            "2026-11-22T01.00:11Z",
            "2026-11-22T01:00.11Z",
            // The fraction.
            "2026-11-22T01:00:11.Z",
            "2026-11-22T01:00:11.5",
            "2026-11-22T01:00:11,5Z",
            "2026-11-22T01:00:11.5.5Z",
            // The zone.
            "2026-11-22T01:00:11Zjunk",
            "2026-11-22T01:00:11+0100",
            "2026-11-22T01:00:11+01-00",
            "2026-11-22T01:00:11+01",
            "2026-11-22T01:00:11+01:0",
            "2026-11-22T01:00:11+01:000",
            "2026-11-22T01:00:11+24:00",
            "2026-11-22T01:00:11+01:60",
            "2026-11-22T01:00:11++1:00",
            "2026-11-22T01:00:11 01:00",
            // Not trimmed.
            " 2026-11-22T01:00:11Z",
            "2026-11-22T01:00:11Z\n",
            // Characters of several bytes, across the places looked at.
            "202é-11-22T01:00:11Z",
            "2026-11-2é01:00:11Z",
            "2026-11-22T01:00:1é",
            "2026-11-22T01:00:11+0é:0",
            "2026-11-22T01:00:11+٣:00",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates_and_offsets_as_shown() {
        // autorewritten
        for (time, offset, want) in [
            ("2026-11-22T01:00:59Z", 0, "22 Nov 2026 01:00"),
            ("2026-01-02T23:59:59Z", 0, "02 Jan 2026 23:59"),
            ("2026-12-31T22:59:59Z", 3600, "31 Dec 2026 23:59"),
            ("2026-12-31T23:00:00Z", 3600, "01 Jan 2027 00:00"),
            ("2026-11-22T00:00:59Z", -60, "21 Nov 2026 23:59"),
            // An offset's odd seconds count.
            ("2026-11-22T00:00:30Z", 30, "22 Nov 2026 00:01"),
            // Below 0 too, minutes are cut off, not rounded.
            ("1969-12-31T23:59:59Z", 0, "31 Dec 1969 23:59"),
            // Years aren't padded.
            ("0000-01-01T00:00:00Z", -1, "31 Dec -1 23:59"),
            ("9999-12-31T23:59:59Z", 1, "01 Jan 10000 00:00"),
        ] {
            assert_eq!(civil(t(time), offset), want);
        }
        for (offset, want) in [
            (0, "UTC"),
            (3600, "UTC+01:00"),
            (-19_800, "UTC-05:30"),
            (45_900, "UTC+12:45"),
            // Seconds are cut off; the sign stays.
            (3599, "UTC+00:59"),
            (30, "UTC+00:00"),
            (-30, "UTC-00:00"),
            (i32::MIN, "UTC-596523:14"),
        ] {
            assert_eq!(offset_name(offset), want, "{offset}");
        }
    }

    #[test]
    fn stamps() {
        // autorewritten
        for (time, date, clock) in [
            ("2026-11-23T14:26:30Z", "20261123", "142630"),
            ("2026-01-02T03:04:05Z", "20260102", "030405"),
            ("1969-12-31T23:59:59Z", "19691231", "235959"),
            ("0033-04-03T23:00:00Z", "00330403", "230000"),
            // The minus sign is one of the year's four places.
            ("0000-01-01T00:00:00+00:01", "-0011231", "235900"),
        ] {
            assert_eq!(stamp(t(time)), format!("{date}-{clock}"));
            assert_eq!(stamp_z(t(time)), format!("{date}T{clock}Z"));
        }
    }

    #[test]
    fn no_time_is_too_far() {
        for time in [i64::MIN, i64::MAX] {
            assert!(!civil(time, 0).is_empty());
            assert_eq!(
                stamp(time).replace('-', ""),
                stamp_z(time).replace(['-', 'T', 'Z'], "")
            );
        }
    }

    #[test]
    fn names_and_offsets_in_a_rule() {
        // autorewritten
        for (s, std, std_off, dst) in [
            ("IST-5:30", "IST", 19_800, None),
            ("EST5", "EST", -18_000, None),
            ("EST+5", "EST", -18_000, None),
            ("LMT-0:53:28", "LMT", 3208, None),
            ("<+0330>-3:30", "+0330", 12_600, None),
            ("<-03>3", "-03", -10_800, None),
            ("AAA24:59:59", "AAA", -89_999, None),
            ("ABCDEFGHIJKLMNOP0", "ABCDEFGHIJKLMNOP", 0, None),
            (" \tCET-1\n", "CET", 3600, None),
            // An hour more than standard time, unless it says otherwise.
            ("EST5EDT", "EST", -18_000, Some(("EDT", -14_400))),
            (BERLIN, "CET", 3600, Some(("CEST", 7200))),
            ("LHST-10:30LHDT-11", "LHST", 37_800, Some(("LHDT", 39_600))),
            ("IST-1GMT0", "IST", 3600, Some(("GMT", 0))),
            ("AAA0BBB-24:59:59", "AAA", 0, Some(("BBB", 89_999))),
            ("<-03>3<-02>", "-03", -10_800, Some(("-02", -7200))),
        ] {
            let r = rule(s);
            let r_dst = r.dst.as_ref().map(|d| (d.name.as_str(), d.off));
            assert_eq!((r.std.as_str(), r.std_off, r_dst), (std, std_off, dst));
            let (std_name, dst_name) = r.names();
            assert_eq!(std_name, std);
            assert_eq!(dst_name.as_deref(), dst.map(|(name, _)| name));
        }
        for bad in [
            "",
            "C",
            "CE-1",
            "ABCDEFGHIJKLMNOPQ0",
            "<+3>-3",
            "<+0330-3:30",
            "<+03:0>-3",
            "CE1-1",
            "ČET-1",
            // The offset must be there, and in range.
            "CET",
            "CET-",
            "CET--1",
            "CET+-1",
            "CET-25",
            "CET-99",
            "CET-1:60",
            "CET-1:00:60",
            "CET-1:",
            "CET-1:00:",
            "CET-1:00:00:00",
            "CET-4294967297",
            // Junk, and white space within.
            "CET -1",
            "CET-1 CEST",
            "CET-1CE",
            "CET-1CEST;",
            "CET-1CEST-25",
            "CET-1CEST-2junk",
        ] {
            assert_eq!(Rule::parse(bad), None, "{bad}");
        }
        // At most 128 bytes, the space around them not counted.
        let long = |zeros| format!("  CET-{}1  ", "0".repeat(zeros));
        assert_eq!(Rule::parse(&long(123)), Rule::parse("CET-1"));
        assert_eq!(Rule::parse(&long(124)), None);
    }

    #[test]
    fn dates_in_a_rule() {
        // autorewritten
        let good = "J1 J365 0 365 M1.1.0 M12.5.6 M003.05.00 0/0 0/+1 0/167:59:59 0/-167:59:59";
        for good in good.split(' ') {
            rule(&format!("AAA0BBB,{good},J9"));
            rule(&format!("AAA0BBB,J9,{good}"));
        }
        let bad = "J J0 J366 j1 366 -1 4294967297 M M1 M1.1 M1.1. M1,1,0 M1.1,0 M0.1.0 M13.1.0 \
                   M1.0.0 M1.6.0 M1.1.7 m1.1.0 0/ 0/- 0/168 0/-168 0/1:60 0junk";
        for bad in bad.split(' ') {
            assert_eq!(Rule::parse(&format!("AAA0BBB,{bad},J9")), None, "{bad}");
            assert_eq!(Rule::parse(&format!("AAA0BBB,J9,{bad}")), None, "{bad}");
        }
        for bad in [
            "",
            ",J9",
            "J9",
            "J9,",
            "J9 ,J99",
            "J9, J99",
            "J9;J99",
            "J9,J99,J9",
        ] {
            assert_eq!(Rule::parse(&format!("AAA0BBB,{bad}")), None, "{bad}");
        }
        // Different texts of one rule, and rules that only look alike.
        assert_eq!(
            rule("AAA0BBB,M3.5.0,J9"),
            rule("AAA0BBB-1,M3.5.0/2,J9/2:00:00")
        );
        assert_eq!(rule("EST5EDT"), rule("EST5EDT,M3.2.0,M11.1.0"));
        assert_ne!(rule("AAA0BBB,J1,J9"), rule("AAA0BBB,0,J9"));
        assert_ne!(rule("AAA0BBB,J1,J9"), rule("AAA0BBB,J1,J9/3"));
    }

    #[test]
    fn the_day_of_a_change() {
        // autorewritten
        for (date, day) in [
            ("J1", "2026-01-01"),
            // February 29 isn't counted ...
            ("J59", "2024-02-28"),
            ("J60", "2024-03-01"),
            ("J60", "2026-03-01"),
            ("J60", "2000-03-01"),
            ("J60", "2100-03-01"),
            ("J365", "2024-12-31"),
            ("J365", "2026-12-31"),
            // ... and here it is.
            ("0", "2026-01-01"),
            ("59", "2024-02-29"),
            ("59", "2026-03-01"),
            ("59", "2100-03-01"),
            ("365", "2024-12-31"),
            // 1 March 2026 is a Sunday.
            ("M3.1.0", "2026-03-01"),
            ("M3.1.6", "2026-03-07"),
            ("M3.2.0", "2026-03-08"),
            ("M3.4.1", "2026-03-23"),
            // The last one is the fifth or the fourth.
            ("M3.5.0", "2026-03-29"),
            ("M2.5.0", "2026-02-22"),
            ("M2.5.4", "2024-02-29"),
            ("M4.5.5", "2026-04-24"),
            ("M11.5.3", "2026-11-25"),
            ("M12.5.4", "2026-12-31"),
            ("M12.5.5", "2026-12-25"),
            ("M1.1.0", "1969-01-05"),
        ] {
            // BBB is as far from UTC as AAA, so days are UTC's; it ends in July.
            let r = rule(&format!("AAA0BBB0,{date}/0,J200/0"));
            let midnight = t(&format!("{day}T00:00:00Z"));
            assert_eq!(r.at(midnight - 1).1, "AAA", "before {date}, {day}");
            assert_eq!(r.at(midnight).1, "BBB", "{date}, {day}");
        }
    }

    #[test]
    fn the_second_of_a_change() {
        // autorewritten
        for (s, summer_from, winter_from) in [
            (BERLIN, "2026-03-29 01:00", "2026-10-25 01:00"),
            // No dates: the US's.
            ("EST5EDT", "2026-03-08 07:00", "2026-11-01 06:00"),
            // The south: summer across the new year.
            (
                "AEST-10AEDT,M10.1.0,M4.1.0/3",
                "2026-10-03 16:00",
                "2026-04-04 16:00",
            ),
            // Summer time only half an hour on.
            (
                "LHST-10:30LHDT-11,M10.1.0,M4.1.0",
                "2026-10-03 15:30",
                "2026-04-04 15:00",
            ),
            // Ireland's "summer" is the winter, an hour back.
            (
                "IST-1GMT0,M10.5.0,M3.5.0/1",
                "2026-10-25 01:00",
                "2026-03-29 01:00",
            ),
            // Hours before the day, and after it.
            (
                "<-03>3<-02>,M3.5.0/-2,M10.5.0/-1",
                "2023-03-26 01:00",
                "2023-10-29 01:00",
            ),
            (
                "IST-2IDT,M3.4.4/26,M10.5.0",
                "2026-03-27 00:00",
                "2026-10-24 23:00",
            ),
            // The year is the local one: in UTC this is still 2025.
            (
                "AAA-10BBB,J1/0,J100/0",
                "2025-12-31 14:00",
                "2026-04-09 13:00",
            ),
        ] {
            let r = rule(s);
            let summer_from = t(&format!("{summer_from}:00Z"));
            let winter_from = t(&format!("{winter_from}:00Z"));
            let dst = r.dst.as_ref().unwrap();
            let (winter, summer) = ((r.std_off, r.std.as_str()), (dst.off, dst.name.as_str()));
            assert_eq!(r.at(summer_from - 1), winter, "{s}");
            assert_eq!(r.at(summer_from), summer, "{s}");
            assert_eq!(r.at(winter_from - 1), summer, "{s}");
            assert_eq!(r.at(winter_from), winter, "{s}");
        }
    }

    #[test]
    fn rules_without_two_changes_in_a_year() {
        // autorewritten
        let ist = rule("IST-5:30");
        assert_eq!(ist.at(0), (19_800, "IST"));
        // Both changes in the same second: summer all year.
        let summer = rule("AAA0BBB,M7.1.0/2,M7.1.0/3");
        for time in [
            "2026-01-01T00:00:00Z",
            "2026-07-05T02:00:00Z",
            "2026-12-31T23:59:59Z",
        ] {
            assert_eq!(summer.at(t(time)), (3600, "BBB"), "{time}");
        }
        // Only the year's own changes are looked at: this one, moved to
        // 2 January, is seen from the new year on.
        let late = rule("AAA0BBB,J365/48,J100");
        for new_year in ["1970-01-01T00:00:00Z", "2027-01-01T00:00:00Z"] {
            assert_eq!(late.at(t(new_year) - 1).1, "AAA", "before {new_year}");
            assert_eq!(late.at(t(new_year)).1, "BBB", "{new_year}");
        }
    }

    #[test]
    fn shown_in_each_way() {
        // autorewritten
        let x = t("2026-11-22T01:00:59Z");
        assert_eq!(Zone::Offset.show(x, 0), "22 Nov 2026 01:00 UTC");
        assert_eq!(Zone::Offset.show(x, 3600), "22 Nov 2026 02:00 UTC+01:00");
        assert_eq!(Zone::Offset.show(x, -19_800), "21 Nov 2026 19:30 UTC-05:30");
        // The time's own offset is for that way only.
        for offset in [0, -19_800] {
            assert_eq!(Zone::Utc.show(x, offset), "22 Nov 2026 01:00 UTC");
            let shown = |r, time| {
                let name = Some("Europe/Berlin".to_string());
                let (rule, way) = (rule(r), Way::Rule);
                Zone::Rule { name, rule, way }.show(t(time), offset)
            };
            assert_eq!(
                shown(BERLIN, "2026-11-22T01:00:11Z"),
                "22 Nov 2026 02:00 CET"
            );
            assert_eq!(
                shown(BERLIN, "2026-10-01T00:00:00Z"),
                "01 Oct 2026 02:00 CEST"
            );
            assert_eq!(
                shown("EST5EDT", "2026-11-21T08:00:00Z"),
                "21 Nov 2026 03:00 EST"
            );
        }
    }

    #[test]
    fn a_tzif_files_footer() {
        // autorewritten
        for (file, want) in [
            (&b"TZif2\0\0\0junk\nCET-1\n"[..], Some("CET-1")),
            (b"TZif3\n\n\xff\nCET-1\n", Some("CET-1")),
            // Taken as it is: checking is for Rule::parse.
            (b"TZif2\n U 0\r\n", Some(" U 0\r")),
            (b"TZif1...\nX\n", None), // version 1 has no footer
            (b"TZif\0...\nX\n", None),
            (b"TZif", None),
            (b"TZif2", None),
            (b"TZif2\n", None),
            (b"TZif2\n\n", None),
            (b"TZif2\nCET-1", None),
            (b"TZif2\nC\xc3\x89T-1\n", None),
            (b"TZif2\nC\xffT-1\n", None),
            (b"tzif2\nCET-1\n", None),
            (b"", None),
        ] {
            let shown = file.escape_ascii();
            assert_eq!(tzif_rule(file).as_deref(), want, "{shown}");
        }
        assert_eq!(TZIF_MAX, 262_144);
    }

    /// A `time` section's zone, and the files read for it, which all hold
    /// `file`.
    fn zone_of(section: &str, file: Option<&str>) -> (Zone, Vec<String>) {
        let time = crate::json::parse(section).unwrap();
        let seen = RefCell::new(Vec::new());
        let read = |path: &str| {
            seen.borrow_mut().push(path.to_string());
            file.map(|f| f.as_bytes().to_vec())
        };
        let zone = Zone::of(Some(&time), &read);
        (zone, seen.into_inner())
    }

    #[test]
    fn zoneinfo_then_the_rule_then_offsets() {
        // autorewritten
        let berlin = |r, way| Zone::Rule {
            name: Some("Europe/Berlin".to_string()),
            rule: rule(r),
            way,
        };
        let path = vec![format!("{}/Europe/Berlin", zoneinfo_dir())];
        let both = r#"{"zone": "Europe/Berlin", "posix_rule": "EET-2"}"#;
        let only_zone = r#"{"zone": "Europe/Berlin", "posix_rule": "junk"}"#;
        let good = format!("TZif2\0\0\0junk\n{BERLIN}\n");
        let from_file = berlin(BERLIN, Way::Zoneinfo);
        assert_eq!(
            zone_of(both, Some(&good)),
            (from_file.clone(), path.clone())
        );
        assert_eq!(zone_of(only_zone, Some(&good)), (from_file, path.clone()));
        // No file, one without a footer, one with a bad rule.
        for file in [None, Some("TZif1\nCET-1\n"), Some("TZif2\njunk\n")] {
            assert_eq!(
                zone_of(both, file),
                (berlin("EET-2", Way::Rule), path.clone())
            );
            assert_eq!(zone_of(only_zone, file), (Zone::Offset, path.clone()));
        }
        for nothing in [
            "null",
            "[]",
            "{}",
            r#""Europe/Berlin""#,
            r#"[{"zone": "UTC"}]"#,
        ] {
            assert_eq!(
                zone_of(nothing, Some(&good)),
                (Zone::Offset, vec![]),
                "{nothing}"
            );
        }
        let never = |path: &str| -> Option<Vec<u8>> { panic!("read {path}") };
        assert_eq!(Zone::of(None, &never), Zone::Offset);
        if cfg!(target_os = "linux") {
            assert_eq!(zoneinfo_dir(), "/usr/share/zoneinfo");
        }
    }

    /// The name goes into a path, so a bad one is never read; the rule
    /// beside it still counts.
    #[test]
    fn only_a_zones_name_is_read() {
        // autorewritten
        let section = |name: &str| format!(r#"{{"zone": {name}, "posix_rule": "EET-2"}}"#);
        let longest = "a".repeat(64);
        for good in [
            "UTC",
            "America/Port-au-Prince",
            "Etc/GMT+1",
            "a/b_c/D/9",
            &longest,
        ] {
            let (_, read) = zone_of(&section(&format!("\"{good}\"")), None);
            assert_eq!(read, [format!("{}/{good}", zoneinfo_dir())]);
        }
        let nameless = Zone::Rule {
            name: None,
            rule: rule("EET-2"),
            way: Way::Rule,
        };
        let too_long = format!("\"{longest}a\"");
        for bad in [
            r#""../../etc/passwd""#,
            r#""..""#,
            r#""a/../b""#,
            r#"".""#,
            r#""a.b""#,
            r#""/etc/passwd""#,
            r#""a//b""#,
            r#""a/""#,
            r#""/""#,
            r#""""#,
            r#"" UTC""#,
            r#""UTC\n""#,
            r#""a\\b""#,
            r#""Zürich""#,
            &too_long,
            "null",
            "5",
            r#"["UTC"]"#,
        ] {
            let file = Some("TZif2\nCET-1\n");
            assert_eq!(
                zone_of(&section(bad), file),
                (nameless.clone(), vec![]),
                "{bad}"
            );
        }
    }
}
