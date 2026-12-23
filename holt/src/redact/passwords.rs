use std::borrow::Cow;
use std::cmp::Reverse;

use super::scrub::PASSWORD_MARK;
use crate::load::plan::text_repo_redacted;

/// The repositories' addresses that hold a password, by which a bug report
/// finds it in a text however it is written there (quoted, escaped, over
/// two lines): after its login name and before its server.  Never replaced
/// as a word, like a name: one that is a word of the report's too would be
/// told by where that is missing.
#[derive(Clone, Debug, Default)]
pub struct Passwords(Vec<Address>);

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
    /// How far in a text the password may go past a line break or a `://`;
    /// 0 for one that has neither.
    reach: usize,
}

impl Passwords {
    pub fn add(&mut self, mut users: Vec<String>, hosts: Vec<String>, port: &str, password: &str) {
        // `HYRULE\zelda` is `HYRULE\\zelda` in quotes, and an email address's
        // server the archiver's: found by its end.
        let ends: Vec<String> = users
            .iter()
            .filter_map(|u| u.rsplit_once(['\\', '"', '\'', '@']))
            .map(|(_, end)| end.to_string())
            .filter(|end| !end.is_empty())
            .collect();
        users.extend(ends);
        let known = !password.starts_with("REDACTED");
        let mut starts = Vec::new();
        if known {
            let end = password.find(|c: char| c.is_whitespace() || "/#?".contains(c));
            let start = &password[..end.unwrap_or(password.len())];
            starts.push(start.to_string());
            if let Some((server, port)) = start.rsplit_once(':') {
                starts.extend([server.to_string(), port.to_string()]);
            }
        }
        let a = Address {
            users,
            hosts,
            port: port.trim_start_matches(':').to_string(),
            starts,
            reach: if !known {
                256
            } else if password.contains('\n') || password.contains("://") {
                8 * password.len() + 64
            } else {
                0
            },
        };
        if !self.0.contains(&a) {
            self.0.push(a);
        }
    }

    /// S with every such password as `REDACTED` where it stands between its
    /// login name and its server.
    pub fn hide<'a>(&self, s: &'a str) -> Cow<'a, str> {
        let mut spans = Vec::new();
        if !self.0.is_empty() {
            for (i, _) in s.match_indices(':') {
                spans.extend(self.0.iter().filter_map(|a| Some((i + 1, a.end(s, i)?))));
            }
        }
        redacted(s, spans)
    }

    /// S, after `hide` and the rule for every URL (`text_repo_redacted`),
    /// with the password's start as `REDACTED` where that is all there is
    /// of it, or an archiver took it for a port.
    pub fn hide_starts<'a>(&self, s: &'a str) -> Cow<'a, str> {
        redacted(s, self.0.iter().flat_map(|a| a.starts(s)).collect())
    }

    /// S with no repository's password in it: all three.
    pub fn hide_all(&self, s: &str) -> String {
        self.hide_starts(&text_repo_redacted(&self.hide(s)))
            .into_owned()
    }
}

impl Address {
    /// Whether the login name ends at the `:` at I in S, and there starts
    /// an address (`https://`, or without a slash of it, `rest:`, `sftp:`).
    fn login(&self, s: &str, i: usize) -> Option<bool> {
        self.users.iter().find_map(|u| {
            let before = s[..i].strip_suffix(u.as_str())?;
            let address = ["//", ":/", "https:", "http:", "rest:", "sftp:"]
                .iter()
                .any(|p| before.ends_with(p));
            let word = !before.ends_with(|c: char| c.is_alphanumeric() || "-_.".contains(c));
            (address || word && !u.is_empty()).then_some(address)
        })
    }

    /// Where the password after the `:` at I in S ends: at the `@` before
    /// the server, the last such in a word (`p@h1/x@h2` may be all of it),
    /// or where load has hidden it together with that (`pass=<password>`).
    /// None if the login name isn't before the `:`.
    fn end(&self, s: &str, i: usize) -> Option<usize> {
        let address = self.login(s, i)?;
        let rest = &s[i + 1..];
        // `zelda: not found`, unless the password may start with a space,
        // and `rest:https://...` for a login `rest`.
        let space = rest.starts_with(char::is_whitespace)
            && self.starts.first().is_some_and(|p| !p.is_empty());
        if rest.starts_with("//") || !address && space {
            return None;
        }
        let line = rest.split('\n').next().unwrap_or("");
        let near = line.split("://").next().unwrap_or("");
        let far = (self.reach..rest.len()).find(|&n| rest.is_char_boundary(n));
        let far = &rest[..far.unwrap_or(rest.len())];
        let end = self
            .server_in(near, rest)
            .or_else(|| near.find(PASSWORD_MARK).filter(|&k| k > 0))
            .or_else(|| self.server_in(far, rest))?;
        (&rest[..end] != "REDACTED").then_some(i + 1 + end)
    }

    /// Where in PART, the start of REST, the `@` before the server is: the
    /// first, or the last that no white space or quote parts from it.
    fn server_in(&self, part: &str, rest: &str) -> Option<usize> {
        let mut end = None;
        for (k, _) in part.match_indices('@') {
            let parted =
                |e: usize| rest[e..k].contains(|c: char| c.is_whitespace() || "\"'`".contains(c));
            if end.is_some_and(parted) {
                break;
            }
            let server = rest[k + 1..].trim_start_matches('[');
            if self.hosts.iter().any(|h| {
                server.strip_prefix(h.as_str()).is_some_and(|after| {
                    !after.starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')
                })
            }) {
                end = Some(k);
            }
        }
        end
    }

    /// Where in S the password's start is, or what may be it: after the
    /// login name, with the rest of its word; and, digits, as a port in
    /// ssh's `port 1234` and `Bad port '1234567'`, Go's `address 1234567:
    /// invalid port` and `dial tcp 192.0.2.7:1234`.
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
        for (i, _) in s.match_indices(':') {
            let rest = &s[i + 1..];
            let may_be = match digits(rest) {
                _ if known => self
                    .starts
                    .iter()
                    .any(|p| !p.is_empty() && rest.starts_with(p.as_str()) && ends(rest, p.len())),
                0 => rest.starts_with(char::is_alphanumeric) && !rest.starts_with("REDACTED"),
                n => is(&rest[..n]) && ends(rest, n),
            };
            if !may_be
                || rest
                    .trim_start_matches(char::is_alphanumeric)
                    .starts_with("://")
            {
                continue;
            }
            if self.login(s, i).is_some_and(|address| address || known) {
                let word = rest.find(|c: char| c.is_whitespace() || "\"'`\\".contains(c));
                spans.push((i + 1, i + 1 + word.unwrap_or(rest.len())));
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

/// S with each of SPANS (start, end) as `REDACTED`, the longest of two that
/// start at one place.
fn redacted(s: &str, mut spans: Vec<(usize, usize)>) -> Cow<'_, str> {
    spans.sort_unstable_by_key(|&(a, e)| (a, Reverse(e)));
    let mut out = String::new();
    let mut done = 0;
    for (a, e) in spans {
        if a >= done && e > a {
            out.push_str(&s[done..a]);
            out.push_str("REDACTED");
            done = e;
        }
    }
    if done == 0 {
        return Cow::Borrowed(s);
    }
    Cow::Owned(out + &s[done..])
}
