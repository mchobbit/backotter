use std::borrow::Cow;

use super::ASKED;
use super::address::{asked_for, begins_in, in_pieces, redacted};
use super::scrub::PASSWORD_MARK;
use crate::load::plan::{text_repo_redacted, url_end, url_opener, url_passwords};

/// The repositories' addresses that hold a password, by which a bug report
/// finds it in a text however it is written there (quoted, escaped, over
/// two lines): after its login name and before its server, and what an
/// archiver took for a server.  Never replaced as a word, like a name: one
/// that is a word of the report's too would be told by where that is
/// missing.  Nor has it always those: it is found too in the address as it
/// was given, whatever that says, and after an option's name.
#[derive(Clone, Debug, Default)]
pub struct Passwords(Vec<Address>, Vec<Given>);

/// A password by what is around it where it was given: an address, or a
/// remote's option in one (`rclone::smb,pass=...:castle`).
#[derive(Clone, Debug, PartialEq)]
struct Given {
    /// What is before it: the address up to it, or the option's name.
    before: String,
    /// It, and all its words as one, in every form (`Address::letters`).
    forms: Vec<String>,
    letters: Vec<String>,
    /// What is after it, as far as every text has that alike, and whether
    /// a quote is between them.
    after: String,
    quoted: bool,
    /// Whether the run's record has `REDACTED` for it, with nothing after.
    recorded_last: bool,
    reach: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Address {
    /// The login name and the server, each in every form a text may have.
    users: Vec<String>,
    hosts: Vec<String>,
    /// The server's own port, "" for none.
    port: String,
    /// The password up to its first `/`, `#`, `?` or white space, where a
    /// URL's server ends, or an argument with no quotes: digits there are
    /// taken for a port, and the login name for the server (with what is
    /// before the last `:`, by Go before 1.26).  Empty: it isn't known, it
    /// was `REDACTED` when the run was recorded.
    starts: Vec<String>,
    /// Its first word (`words`) in every form, if it has white space or a
    /// quote in it.
    words: Vec<String>,
    /// All its words as one, in every form; none if it isn't known.
    letters: Vec<String>,
    /// Whether it is known to have no line break.
    one_line: bool,
    /// Whether it is only the part that an archiver took for the server and
    /// the folder (`address::taken_for_server`): it has no login name before
    /// it, but what a server has.
    part: bool,
    /// How far in a text such a password may go.
    reach: usize,
}

/// What is there of a password that a rule has hidden.
const HIDDEN: [&str; 2] = ["REDACTED", PASSWORD_MARK];

/// Whether PASSWORD is all there, no rule having hidden any of it.
fn is_known(password: &str) -> bool {
    !HIDDEN.iter().any(|h| password.contains(h))
}

/// Where a login name stands with a `:` after it.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// An address's start (`https://`, or without a slash of it, `rest:`,
    /// `sftp:`).
    Address,
    /// Where a server is asked for (`ASKED`).
    Asked,
    /// The start of a quoted text, or of a flag's value.
    Start,
    Text,
}

/// Where a word ends for `Address::end`.
fn is_break(c: char) -> bool {
    c.is_whitespace() || "\"'`".contains(c)
}

/// The words in S, of letters and digits, without what a quoted text has
/// for a line break or the like (`\n`, `\u{1b}`, `\x1b`).
fn words(mut s: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        loop {
            s = s.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '\\');
            let Some(escape) = s.strip_prefix('\\') else {
                break;
            };
            let escape = escape.trim_start_matches('\\');
            let len = match escape.as_bytes() {
                [b'n' | b'r' | b't', ..] => 1,
                [b'x', ..] => 3,
                [b'u', b'{', ..] => escape.find('}').map_or(0, |k| k + 1),
                [b'u', ..] => 5,
                _ => 0,
            };
            s = escape.get(len..).unwrap_or("");
        }
        let end = s.find(|c: char| !c.is_alphanumeric()).unwrap_or(s.len());
        let (word, rest) = s.split_at(end);
        s = rest;
        (!word.is_empty()).then_some(word)
    })
}

/// Where in S a password may begin, or what an archiver took for a server.
fn beginnings(s: &str) -> impl Iterator<Item = usize> {
    let after = [":", "//"].into_iter().chain(ASKED);
    after.flat_map(|w| s.match_indices(w).map(|(i, w)| i + w.len()))
}

impl Passwords {
    /// The PASSWORD in an address, in every form a text may have (the first
    /// as the address does), by its login name's and server's; or the PART
    /// of it that an archiver took for the server and the folder.
    pub fn add(
        &mut self,
        mut users: Vec<String>,
        hosts: Vec<String>,
        port: &str,
        password: &[String],
        part: bool,
    ) {
        // `HYRULE\zelda` is `HYRULE\\zelda` in quotes, and an email address's
        // server the archiver's: found by its end.
        let ends: Vec<String> = users
            .iter()
            .filter_map(|u| u.rsplit_once(['\\', '"', '\'', '@']))
            .map(|(_, end)| end.to_string())
            .filter(|end| !end.is_empty())
            .collect();
        users.extend(ends);
        let typed = password.first().map_or("", String::as_str);
        let known = is_known(typed);
        let mut starts = Vec::new();
        if known {
            let end = typed.find(|c: char| c.is_whitespace() || "/#?".contains(c));
            let start = &typed[..end.unwrap_or(typed.len())];
            starts.push(start.to_string());
            if let Some((server, port)) = start.rsplit_once(':') {
                starts.extend([server.to_string(), port.to_string()]);
            }
        }
        let broken = known && password.iter().any(|p| p.contains(is_break));
        let first = |p: &String| words(p).next().unwrap_or("").to_string();
        let forms = || password.iter().filter(|_| known);
        let a = Address {
            users,
            hosts,
            port: port.trim_start_matches(':').to_string(),
            starts,
            words: forms().filter(|_| broken).map(first).collect(),
            letters: forms().map(|p| words(p).collect()).collect(),
            one_line: known && !typed.contains('\n'),
            reach: if known { 8 * typed.len() + 64 } else { 256 },
            part,
        };
        if !self.0.contains(&a) {
            self.0.push(a);
        }
    }

    /// The PASSWORD, in every form a text may have, by what was given
    /// BEFORE it and AFTER it; but not one that `scrub_passwords` ended, as
    /// that takes what was after it too.
    pub fn add_given(&mut self, before: &str, password: &[String], after: &str) {
        let typed = password.first().map_or("", String::as_str);
        if after.is_empty() && typed.ends_with(PASSWORD_MARK) {
            return;
        }
        let known = is_known(typed);
        let quoted = after.starts_with(['"', '\'']);
        let after = after.trim_start_matches(['"', '\'']);
        let alike = after.find(|c: char| !c.is_ascii_graphic() || "\"'\\%".contains(c));
        let forms: Vec<String> = password.iter().filter(|_| known).cloned().collect();
        let given = Given {
            before: before.to_string(),
            letters: forms.iter().map(|p| words(p).collect()).collect(),
            forms,
            after: after[..alike.unwrap_or(after.len())].to_string(),
            quoted,
            recorded_last: typed == "REDACTED" && after.is_empty(),
            reach: if known { 8 * typed.len() + 64 } else { 256 },
        };
        if !before.is_empty() && !self.1.contains(&given) {
            self.1.push(given);
        }
    }

    /// S with every such password as `REDACTED` where it stands between its
    /// login name and its server.
    pub fn hide<'a>(&self, s: &'a str) -> Cow<'a, str> {
        let mut spans = in_pieces(s, |s| self.places(s));
        spans.extend(asked_for(s, &spans));
        redacted(s, spans)
    }

    /// Where in S those are.  With one, also what an archiver reads as one
    /// in every URL in S: the rule for those (`text_repo_redacted`) may not
    /// find it any more in what is left.
    pub fn places(&self, s: &str) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        if !self.0.is_empty() {
            for from in beginnings(s) {
                let ends = self.0.iter().filter_map(|a| a.end(s, from));
                spans.extend(ends.map(|e| (from, e)));
            }
        }
        spans.extend(self.1.iter().flat_map(|g| g.places(s)));
        if !spans.is_empty() {
            spans = url_passwords(s, Vec::new(), &mut spans, None);
        }
        spans
    }

    /// S, after `hide` and the rule for every URL (`text_repo_redacted`),
    /// with the password's start as `REDACTED` where that is all there is
    /// of it, or an archiver took it for a port or a server.
    pub fn hide_starts<'a>(&self, s: &'a str) -> Cow<'a, str> {
        let starts = |s: &str| self.0.iter().flat_map(|a| a.starts(s)).collect();
        let starts = in_pieces(s, starts).into_iter();
        redacted(s, starts.filter(|(from, to)| to > from).collect())
    }

    /// S with no repository's password in it: all three.
    pub fn hide_all(&self, s: &str) -> String {
        self.hide_starts(&text_repo_redacted(&self.hide(s)))
            .into_owned()
    }
}

impl Given {
    /// Where in S the password is, each time what is before it is there.
    fn places(&self, s: &str) -> Vec<(usize, usize)> {
        let quotes = ['"', '\'', '\\'];
        let mut spans = Vec::new();
        for (k, before) in s.match_indices(&self.before) {
            let rest = &s[k + before.len()..];
            let as_given = |p: &&String| {
                let after = rest
                    .strip_prefix(p.as_str())
                    .map(|s| s.trim_start_matches(quotes));
                after.is_some_and(|after| after.starts_with(&self.after))
            };
            if let Some(password) = self.forms.iter().find(as_given) {
                let from = s.len() - rest.len();
                spans.push((from, from + password.len()));
                continue;
            }
            // Its last sign may be a quote, but for its own quotes.
            let quoted = self.quoted || rest.starts_with(quotes);
            let rest = rest.trim_start_matches(quotes);
            let mut value = &rest[..self.end(rest).unwrap_or(0)];
            if quoted {
                value = value.trim_end_matches(quotes);
            }
            if !HIDDEN.contains(&value) {
                let from = s.len() - rest.len();
                spans.push((from, from + value.len()));
            }
        }
        spans.retain(|(from, to)| to > from);
        spans
    }

    /// Where the password ends that REST begins with: with the last of its
    /// words and the signs after it; or, if those aren't there, at what was
    /// given after it, the last in the line or the quoted text, or else the
    /// next one.  Not after what was given before it is there again.  Of one
    /// that is `HIDDEN` already, what is left of it there too (`pass=<password>
    /// w0rd:castle`: `scrub_passwords` ends it at a space), or all in the
    /// line, if it is a recorded address's end (`recorded_last`).
    fn end(&self, rest: &str) -> Option<usize> {
        let next = rest.find(&self.before).unwrap_or(rest.len());
        let ends = rest.char_indices().map(|(k, _)| k).chain([rest.len()]);
        let ends: Vec<usize> = ends.take_while(|&k| k <= next.min(self.reach)).collect();
        let near = &rest[..*ends.last()?];
        let first = words(near).next().unwrap_or("");
        let begins = self.letters.iter().any(|l| l.starts_with(first));
        let its_end = |said: &String| {
            let mut ends = self
                .forms
                .iter()
                .flat_map(|p| p.match_indices(is_break).map(|(k, _)| &p[k..]));
            !said.is_empty() && ends.any(|end| words(end).collect::<String>() == *said)
        };
        let whole = |k: &&usize| {
            let (said, left) = rest.split_at(**k);
            !left.starts_with(char::is_alphanumeric)
                && match said.strip_prefix(PASSWORD_MARK) {
                    Some(said) => its_end(&words(said).collect()),
                    None => begins && self.letters.contains(&words(said).collect()),
                }
        };
        if let Some(&k) = ends.iter().find(whole) {
            let word = |c: char| c.is_alphanumeric();
            let signs = &rest[k..k + rest[k..].find(word).unwrap_or(rest.len() - k)];
            let after = signs.char_indices().map(|(n, _)| n);
            let after = after
                .filter(|_| !self.after.is_empty())
                .find(|n| rest[k + n..].starts_with(&self.after));
            let end = signs.find(|c: char| is_break(c) || "@:,/".contains(c));
            return Some(k + after.or(end).unwrap_or(signs.len()));
        }
        let line = ["\n", "\\n", "\""]
            .iter()
            .filter_map(|e| near.find(e))
            .min();
        let line = line.unwrap_or(near.len());
        let hidden = HIDDEN.iter().any(|h| rest.starts_with(h));
        if self.after.is_empty() {
            let left = rest.strip_prefix(PASSWORD_MARK).unwrap_or("");
            let more = self.recorded_last && left.starts_with(char::is_whitespace);
            return (!hidden || more).then_some(line);
        }
        let mut afters = ends
            .iter()
            .copied()
            .filter(|&k| rest[k..].starts_with(&self.after));
        let after = afters.next()?;
        // One may have a line's end in it, not the lines between two.
        let lines = ["\n", "\\n"].iter().any(|n| rest[..after].contains(n));
        let over = lines && rest[..after].matches(is_break).count() > 1;
        if hidden {
            let left: String = words(&rest[..after]).skip(1).collect();
            let its = self.letters.is_empty() || self.letters.iter().any(|l| l.ends_with(&left));
            // Its own closing quote ends no line.
            let closed = rest[..after].trim_end_matches(['"', '\'', '\\']).len();
            let in_line = after < line || self.quoted && closed <= line;
            return Some(after).filter(|_| its && in_line);
        }
        let last = afters.take_while(|&k| k < line).last();
        last.or(Some(after).filter(|_| !over))
    }
}

impl Address {
    /// Where the login name stands that is before FROM in S with its `:`,
    /// if one is; for a part, the server.
    fn login(&self, s: &str, from: usize) -> Option<Place> {
        const ADDRESS: [&str; 6] = ["//", ":/", "https:", "http:", "rest:", "sftp:"];
        if self.part {
            let asked = ASKED.iter().any(|w| s[..from].ends_with(w));
            let address = s[..from].ends_with("//").then_some(Place::Address);
            return address.or(asked.then_some(Place::Asked));
        }
        let before = s[..from].strip_suffix(':')?;
        self.users.iter().find_map(|u| {
            let before = before.strip_suffix(u.as_str())?;
            let after = |said: &[&str]| said.iter().any(|s| before.ends_with(s));
            if after(&ADDRESS) {
                return Some(Place::Address);
            }
            let word = if u.is_empty() {
                before.is_empty() || before.ends_with(|c| is_break(c) || c == '=')
            } else {
                !before.ends_with(|c: char| c.is_alphanumeric() || "-_.".contains(c))
            };
            word.then(|| {
                if after(&ASKED) {
                    Place::Asked
                } else if after(&["\"", "'", "`", "="]) {
                    Place::Start
                } else {
                    Place::Text
                }
            })
        })
    }

    /// Where the password from FROM on in S ends: at the `@` before the
    /// server, the last such in a word (`p@h1/x@h2` may be all of it), or
    /// where load has hidden it together with that (`pass=<password>`).
    /// None if the login name isn't before it.
    fn end(&self, s: &str, from: usize) -> Option<usize> {
        let place = self.login(s, from)?;
        let rest = &s[from..];
        // `rest:https://...` for a login `rest`.
        if rest.starts_with("//") {
            return None;
        }
        // All of it, however it is quoted, or what a rule for any text left
        // of it after an `@` in it (a log's `zelda:REDACTED@ss w0rd@hyrule`).
        let all = |said: &str| {
            let said: String = words(said).collect();
            let end = said.strip_prefix("REDACTED").filter(|end| !end.is_empty());
            let left = |l: &String| end.is_some_and(|end| l.ends_with(end));
            self.letters.iter().any(|l| *l == said || left(l))
        };
        let ats = rest.match_indices('@').map(|(k, _)| k);
        let whole = ats
            .take_while(|&k| k <= self.reach && !self.letters.is_empty())
            .filter(|&k| all(&rest[..k]))
            .last();
        if let Some(k) = whole {
            return Some(from + k);
        }
        if self.part && !self.letters.is_empty() {
            return None;
        }
        let mut end = None;
        for (k, _) in rest.match_indices('@') {
            if !self.may_be(&rest[..k], place) || end.is_some_and(|e| rest[e..k].contains(is_break))
            {
                break;
            }
            let server = rest[k + 1..].trim_start_matches('[');
            // An archiver takes one with no `/` in it for a login name.
            let may_end = !self.part || rest[..k].contains(['/', '?', '#']);
            if may_end
                && self.hosts.iter().any(|h| {
                    server.strip_prefix(h.as_str()).is_some_and(|after| {
                        !after.starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')
                    })
                })
            {
                end = Some(k);
            }
        }
        let hidden = || {
            rest.find(PASSWORD_MARK)
                .filter(|&k| k > 0 && !self.part && self.may_be(&rest[..k], place))
        };
        let end = end.or_else(hidden).or_else(|| self.cut(s, from, place))?;
        (&rest[..end] != "REDACTED").then_some(from + end)
    }

    /// Where the password's start after FROM in S ends, for an archiver
    /// that takes a `#` in it for the end of the URL it names (`parse
    /// "https://zelda:p@ss w": invalid ...`): the longest that is one, of
    /// more than a word if no quote ends it (`starts` has one).  If it isn't
    /// known, all of what Go can't parse.
    fn cut(&self, s: &str, from: usize, place: Place) -> Option<usize> {
        let rest = &s[from..];
        let opener = url_opener(s, 0, from);
        let close = opener.map(|_| {
            let url = &s[from..url_end(s, opener, from)];
            url.trim_end_matches('\\').len()
        });
        if self.letters.is_empty() {
            let before = s[..opener?.0].trim_end_matches('\\');
            let wrong = before.ends_with("parse ") && !self.its_port(rest);
            return close.filter(|&close| wrong && close > 0);
        }
        let word = |c: char| c.is_alphanumeric();
        let ends = rest.char_indices().map(|(k, _)| k).chain([rest.len()]);
        let ends = ends.filter(|&k| rest[..k].ends_with(word) && !rest[k..].starts_with(word));
        let is_start = |&k: &usize| {
            let said: String = words(&rest[..k]).collect();
            k <= self.reach && self.letters.iter().any(|l| l.starts_with(&said))
        };
        let (more, end) = ends.take_while(is_start).enumerate().last()?;
        let signs = &rest[end..];
        let signs = &signs[..signs.find(word).unwrap_or(signs.len())];
        let quoted = close.filter(|&close| close <= end + signs.len());
        if let Some(close) = quoted.filter(|_| more > 0 || place == Place::Address) {
            return Some(close.max(end));
        }
        let to = signs.find(|c: char| is_break(c) || "@:,/".contains(c));
        (more > 0).then(|| end + to.unwrap_or(signs.len()))
    }

    /// Whether TEXT, after the `:` of the login name at PLACE, may all be
    /// the password.  One word may, for a part that isn't known only one
    /// without the login name.  With white space or a quote in it
    /// (`zelda: not found; epona@hyrule`) it has to start as the password
    /// does, if that is known, and to be one line if that is.  If not, it
    /// may have one, a line's end too, or several in one line, unless it
    /// starts with a space in a sentence; but never another address, nor the
    /// port of a login name that is the server's too
    /// (`https://backup:8000/x: refused`).
    fn may_be(&self, text: &str, place: Place) -> bool {
        let breaks = text.matches(is_break).count();
        if self.part {
            let login = |u: &String| {
                let after = text.strip_prefix(u.as_str());
                after.is_some_and(|after| after.starts_with([':', '@']))
            };
            return breaks == 0 && !self.users.iter().any(login);
        }
        if breaks == 0 {
            return true;
        }
        if text.len() > self.reach {
            return false;
        }
        if !self.starts.is_empty() {
            let first = words(text).next().unwrap_or("");
            let lines = ["\n", "\\n"].iter().any(|n| text.contains(n));
            return self.words.iter().any(|w| w == first) && !(lines && self.one_line);
        }
        let begins = matches!(place, Place::Address | Place::Start)
            || !text.starts_with(char::is_whitespace);
        !begins_in(text) && !self.its_port(text) && (breaks == 1 || begins && !text.contains('\n'))
    }

    /// Whether TEXT, after the `:` of the login name, begins with a port of
    /// the server's, the two having one name.
    fn its_port(&self, text: &str) -> bool {
        let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let port = digits > 0 && !text[digits..].starts_with(char::is_alphanumeric);
        let server = |h: &String| {
            let short = h.split('.').next();
            self.users.iter().any(|u| u == h || short == Some(u))
        };
        port && self.hosts.iter().any(server)
    }

    /// Where in S the password's start is, or what may be it: after the
    /// login name (a part's, where the server is), with the rest of its
    /// word; and, digits, as a port in ssh's `port 1234` and `Bad port
    /// '1234567'`, Go's `address 1234567: invalid port` and `dial tcp
    /// 192.0.2.7:1234`.
    fn starts(&self, s: &str) -> Vec<(usize, usize)> {
        let digits = |t: &str| t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let known = !self.starts.is_empty();
        let is = |t: &str| {
            if known {
                self.starts.iter().any(|p| p == t)
            } else {
                t != self.port && !["22", "53", "80", "443"].contains(&t)
            }
        };
        let ends = |rest: &str, n: usize| !rest[n..].starts_with(char::is_alphanumeric);
        let mut spans = Vec::new();
        if self.part && !known {
            return spans;
        }
        for from in beginnings(s) {
            let rest = &s[from..];
            let may_be = match digits(rest) {
                _ if known => self
                    .starts
                    .iter()
                    .any(|p| !p.is_empty() && rest.starts_with(p.as_str()) && ends(rest, p.len())),
                0 => {
                    let not = |c: char| is_break(c) || "/\\~.@:,;)]}>".contains(c);
                    !rest.is_empty()
                        && !rest.starts_with(not)
                        && !HIDDEN.iter().any(|h| rest.starts_with(h))
                }
                n => is(&rest[..n]) && ends(rest, n),
            };
            if !may_be
                || rest
                    .trim_start_matches(char::is_alphanumeric)
                    .starts_with("://")
            {
                continue;
            }
            if self
                .login(s, from)
                .is_some_and(|p| known || matches!(p, Place::Address | Place::Asked))
            {
                // To the quote its word opens with, or one that closes it.
                let opener = url_opener(s, 0, from).map(|(_, q)| q);
                let closes = |s: &str| !s.starts_with(|c: char| c.is_alphanumeric() || c == '@');
                let ends = |&(k, c): &(usize, char)| {
                    let quote = "\"'`".contains(c);
                    c.is_whitespace()
                        || c == '\\'
                        || quote && opener.map_or_else(|| closes(&rest[k + 1..]), |q| q == c)
                };
                let end = rest.char_indices().find(ends);
                spans.push((from, from + end.map_or(rest.len(), |(k, _)| k)));
            }
        }
        let port = |p: &String| !p.is_empty() && digits(p) == p.len();
        if known && !self.starts.iter().any(port) {
            return spans;
        }
        let mut at = 0;
        while let Some(k) = s[at..].find(|c: char| c.is_ascii_digit()) {
            let from = at + k;
            at = from + digits(&s[from..]);
            let (before, after) = (&s[..from], &s[at..]);
            let ip = before.strip_suffix(':').is_some_and(|host| {
                let ip = host
                    .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
                    .next();
                host.ends_with(']') || ip.is_some_and(|ip| ip.matches('.').count() == 3)
            });
            if (ip
                || before.ends_with(" port ")
                || before.ends_with("Bad port '")
                || before.ends_with(" address ") && after.starts_with(": invalid port"))
                && !after.starts_with(char::is_alphanumeric)
                && is(&s[from..at])
            {
                spans.push((from, at));
            }
        }
        spans
    }
}
