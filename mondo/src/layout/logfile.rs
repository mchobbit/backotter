//! The sections of Mondo's log, `archives/0.mondoarchive.log`.

use super::{Bad, Found};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Read};

/// `Excluding ...` lines: one for each line of an fstab, at most.
const EXCLUDED_MAX: usize = 4096;
/// And how long one can be.
const EXCLUDED_LINE_MAX: usize = 4096;
/// Sockets that star names.  Of more it isn't known that they are some.
const SOCKETS_MAX: usize = 4096;

/// The sections, unparsed.  `Bad`: cut off, or there twice and different.
#[derive(Debug, Clone, Default)]
pub struct Log {
    pub mounts: Found<Vec<u8>>,
    pub cmdline: Found<Vec<u8>>,
    pub swaps: Found<Vec<u8>>,
    pub mdstat: Found<Vec<u8>>,
    pub partitions: Found<Vec<u8>>,
    pub df: Found<Vec<u8>>,
    pub df_inodes: Found<Vec<u8>>,
    pub fdisk: Found<Vec<u8>>,
    /// What the backup was made of (`-I`): the last `include_paths is now '...'` or
    /// `include_paths = '...'`, and what `Including ... in filelist` adds.
    pub include: Option<String>,
    /// The file that the user named with `-J`: a list of what to save.
    pub own_list: Option<String>,
    pub exclude: Option<String>,
    /// `Excluding paths = '...'`: these, and those that Mondo leaves out itself.
    pub left_out: Option<String>,
    /// `Excluding DEV from mountlist (due to ...)`: device and reason.
    pub excluded: BTreeSet<(String, String)>,
    /// The sockets that star said it can't store, as it names them: `/run/x`.
    pub sockets: BTreeSet<Vec<u8>>,
}

impl Log {
    /// Where the section goes that LINE is the title of, and its name for
    /// people.
    fn section(&mut self, line: &[u8]) -> Option<(&mut Found<Vec<u8>>, &'static str)> {
        // autorewritten
        let title = line.strip_prefix(b"INFO: ").unwrap_or(line);
        Some(match title {
            b"mount result:" => (&mut self.mounts, "the log's mount section"),
            b"cat /proc/cmdline" => (&mut self.cmdline, "the log's cmdline section"),
            b"cat /proc/swaps:" => (&mut self.swaps, "the log's swaps section"),
            b"cat /proc/mdstat:" => (&mut self.mdstat, "the log's mdstat section"),
            b"cat /proc/partitions:" => (&mut self.partitions, "the log's partitions section"),
            b"df result:" => (&mut self.df, "the log's df section"),
            b"df -i result:" => (&mut self.df_inodes, "the log's df -i section"),
            b"Full fdisk info" => (&mut self.fdisk, "the log's fdisk section"),
            _ => return None,
        })
    }

    /// What isn't in a section: only to explain why something is missing.
    fn remark(&mut self, line: &[u8]) {
        // autorewritten
        if let Some(name) = socket(line).filter(|_| self.sockets.len() < SOCKETS_MAX) {
            self.sockets.insert(name.to_vec());
            return;
        }
        let Ok(line) = std::str::from_utf8(line) else {
            return;
        };
        set(&mut self.include, paths(line, "include_paths"));
        set(&mut self.exclude, paths(line, "exclude_paths"));
        set(&mut self.left_out, paths(line, "Excluding paths"));
        if line.len() > EXCLUDED_LINE_MAX {
            return;
        }
        // Of `Using` and `Including` one is there with a lower loglevel (`-K 1`) too.
        let own_list = between(
            line,
            "Using the user-specified filelist - ",
            " - instead of ",
        );
        set(&mut self.own_list, own_list);
        // `Including only '/' in ...` names no path of the user's.
        let path = between(line, "Including ", " in filelist ").filter(|p| p.starts_with('/'));
        if let Some(path) = path {
            let include = self.include.get_or_insert_default();
            if include.len() < EXCLUDED_LINE_MAX && !include.split('|').any(|p| p == path) {
                include.push('|');
                include.push_str(path);
            }
        }
        if self.excluded.len() < EXCLUDED_MAX {
            self.excluded.extend(excluded(line));
        }
    }
}

/// The last line that has a value wins.
fn set(slot: &mut Option<String>, value: Option<&str>) {
    if let Some(value) = value {
        *slot = Some(value.to_owned());
    }
}

/// The name in star's complaint about a socket.  star 1.6 has these words in
/// create.c, for every kind of file that its format has no place for.
fn socket(line: &[u8]) -> Option<&[u8]> {
    line.strip_prefix(b"star: '")?
        .strip_suffix(b"' unsupported file type 'socket'. Not dumped.")
}

/// The value in `NAME is now '...'` or `NAME = '...'`, at the end of LINE.
fn paths<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = line.split_once(name)?;
    rest.strip_prefix(" is now '")
        .or_else(|| rest.strip_prefix(" = '"))?
        .strip_suffix('\'')
}

/// What stands between BEFORE and the last AFTER: a path may have AFTER in it.
fn between<'a>(line: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let (_, rest) = line.split_once(before)?;
    let (value, _) = rest.rsplit_once(after)?;
    Some(value)
}

/// Device and reason in `Excluding DEV from mountlist (due to ...)`.
fn excluded(line: &str) -> Option<(String, String)> {
    let (_, rest) = line.split_once("Excluding ")?;
    let (device, why) = rest.split_once(" from mountlist (due to ")?;
    Some((device.to_owned(), why.strip_suffix(')')?.to_owned()))
}

/// R is the log, unpacked.
///
/// # Errors
///
/// It can't be read to its end.
pub fn read(r: &mut dyn BufRead) -> io::Result<Log> {
    // autorewritten
    let mut log = Log::default();
    let mut open: Option<Open> = None;
    let mut line = Vec::new();
    // The line before, for a title is one by the dashes below it.
    let mut before = Vec::new();
    while let Some(whole) = next_line(r, &mut line)? {
        match &mut open {
            Some(section) if ends(&line) => {
                section.close(&mut log, None);
                open = None;
            }
            Some(section) => section.add(&line, whole),
            None if dashes(&line) && log.section(&before).is_some() => {
                open = Some(Open {
                    title: std::mem::take(&mut before),
                    text: Vec::new(),
                    bad: None,
                });
            }
            None => log.remark(&line),
        }
        // Both buffers are used again: a log can have a gigabyte of lines.
        std::mem::swap(&mut before, &mut line);
    }
    if let Some(mut section) = open {
        section.close(&mut log, Some("the log ends in it"));
    }
    Ok(log)
}

fn dashes(line: &[u8]) -> bool {
    line.len() >= 10 && line.iter().all(|&b| b == b'-')
}

/// Mindi writes the next section's title in place of its dashes where there
/// is nothing to show: `No file /etc/raidtab`.
fn ends(line: &[u8]) -> bool {
    dashes(line) || line.starts_with(b"No file /") || line.starts_with(b"No pseudo file /")
}

/// What is kept of one section.
const SECTION_MAX: usize = 4 << 20;

/// A section while it is read.
struct Open {
    title: Vec<u8>,
    text: Vec<u8>,
    /// Why it can't be used: the last reason, if there are more.
    bad: Option<&'static str>,
}

impl Open {
    fn add(&mut self, line: &[u8], whole: bool) {
        if !whole {
            self.bad = Some("a line in it is too long");
        } else if self.text.len() + line.len() >= SECTION_MAX {
            self.bad = Some("it is too long");
        } else {
            self.text.extend_from_slice(line);
            self.text.push(b'\n');
        }
    }

    /// CUT: why it has no end.
    fn close(&mut self, log: &mut Log, cut: Option<&str>) {
        // autorewritten
        let Some((slot, what)) = log.section(&self.title) else {
            return;
        };
        let text = std::mem::take(&mut self.text);
        let why = match (cut.or(self.bad), &*slot) {
            (Some(why), _) => why,
            (None, Found::Absent) => {
                *slot = Found::Here(text);
                return;
            }
            // Mindi writes each section once.  Of two that differ nothing says
            // which is right.
            (None, Found::Here(first)) if *first != text => "it is there twice, and the two differ",
            // The same again, or a bad one, which nothing makes good.
            (None, _) => return,
        };
        *slot = Found::Bad(Bad::Unreadable {
            what: what.into(),
            why: why.into(),
        });
    }
}

/// A longer line is cut, and spoils the section it is in.  Elsewhere its
/// beginning still counts.
const LINE_MAX: usize = 64 << 10;

/// The next line into LINE, without its end: `None` at the end of the log,
/// else whether it is the whole line.
fn next_line(r: &mut dyn BufRead, line: &mut Vec<u8>) -> io::Result<Option<bool>> {
    // autorewritten
    // With its `\r\n`.
    const MAX: usize = LINE_MAX + 2;
    line.clear();
    let got = Read::take(&mut *r, MAX as u64).read_until(b'\n', line)?;
    if got == 0 {
        return Ok(None);
    }
    let ended = line.ends_with(b"\n");
    if ended {
        line.pop();
    }
    if line.ends_with(b"\r") {
        line.pop();
    }
    // The log's last line may have no end.
    let whole = ended || got < MAX;
    if !whole {
        r.skip_until(b'\n')?;
    }
    Ok(Some(whole))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::gather::fixture;

    fn log(text: &str) -> Log {
        read(&mut text.as_bytes()).unwrap()
    }

    fn why(f: &Found<Vec<u8>>) -> &str {
        match f {
            Found::Bad(Bad::Unreadable { why, .. }) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_real_logs_have_every_section() {
        for name in fixture::ALL {
            let l = fixture::load(name).log;
            let all = [
                &l.mounts,
                &l.cmdline,
                &l.swaps,
                &l.mdstat,
                &l.partitions,
                &l.df,
                &l.df_inodes,
                &l.fdisk,
            ];
            for s in all {
                let s = s.here().unwrap_or_else(|| panic!("{name}: {l:?}"));
                assert!(s.ends_with(b"\n") && !s.starts_with(b"--"));
            }
            assert_eq!(l.include.as_deref(), Some("/"));
            assert_eq!(l.exclude.as_deref(), Some("|/mnt/work"));
            assert!(l.excluded.is_empty());
        }
    }

    #[test]
    fn a_section_is_told_by_its_title_and_the_dashes() {
        let l = log(
            "df result:\nno dashes\ncat /proc/cmdline\n-------------\nro a\nb\n-------------\n\
             INFO: df result:\n----------\nx\r\nNo file /etc/raidtab\n-------------\n\
             mount result: x\n----------\ny\n----------\n\
             mount result:\n---------\nz\n",
        );
        assert_eq!(l.cmdline, Found::Here(b"ro a\nb\n".to_vec()));
        assert_eq!(l.df, Found::Here(b"x\n".to_vec()));
        assert_eq!((l.mounts, l.fdisk), (Found::Absent, Found::Absent));
        // One's end isn't the next one's beginning.
        let l = log("df result:\n----------\ndf -i result:\n----------\nx\n----------\n");
        assert_eq!(l.df, Found::Here(b"df -i result:\n".to_vec()));
        assert_eq!(l.df_inodes, Found::Absent);
        assert_eq!(
            log("df result:\n----------\n----------\n").df,
            Found::Here(vec![])
        );
    }

    #[test]
    fn twice_cut_off_or_too_long_is_bad_and_not_absent() {
        let one = "df result:\n----------\na\n----------\n";
        let two = "df result:\n----------\nb\n----------\n";
        assert_eq!(log(&[one, one].concat()).df, Found::Here(b"a\n".to_vec()));
        assert!(why(&log(&[one, two].concat()).df).contains("differ"));
        // A third can't make it good again.
        assert!(why(&log(&[one, two, one].concat()).df).contains("differ"));
        assert!(why(&log("df result:\n----------\na\n").df).contains("ends in it"));
        assert!(
            why(&log(&[one, "df result:\n----------\na\n"].concat()).df).contains("ends in it")
        );
        let line = "x".repeat(LINE_MAX);
        let long = |l: &str| log(&format!("df result:\n----------\n{l}\n----------\n{two}")).df;
        assert!(why(&long(&line.repeat(3))).contains("line"));
        assert!(why(&long(&format!("{line}\n").repeat(65))).contains("too long"));
        let l = log(&format!("{}\n{one}", line.repeat(5)));
        assert_eq!(l.df, Found::Here(b"a\n".to_vec()));
    }

    #[test]
    fn what_was_left_out_and_why() {
        let l = log(
            "x: include_paths is now '/a|/b'\ninclude_paths = '/'\nexclude_paths is now '|/x'\n\
             exclude_paths is now ''\nexclude_paths is now 'z\n\
             INFO: Excluding /dev/sdb1 from mountlist (due to noauto)\n\
             INFO: Excluding /dev/sdb1 from mountlist (due to noauto)\n\
             INFO: Excluding a from b\n",
        );
        assert_eq!(
            (l.include.as_deref(), l.exclude.as_deref()),
            (Some("/"), Some(""))
        );
        assert_eq!(l.excluded, [("/dev/sdb1".into(), "noauto".into())].into());
        let one = |n| format!("Excluding {n} from mountlist (due to x)\n");
        let many = (0..5000).map(one).collect::<Vec<_>>().concat();
        assert_eq!(log(&many).excluded.len(), EXCLUDED_MAX);
        // One that is too long is none.
        let long = format!("Excluding {} from mountlist (due to x)\n", "a".repeat(5000));
        assert!(log(&long).excluded.is_empty());
        assert!(
            read(&mut &b"\xff\xfe include_paths = '/'\n"[..])
                .unwrap()
                .include
                .is_none()
        );
    }

    /// The lines of a backup with `-I /etc|/srv/a`, of one with a lower loglevel, and
    /// of one with `-J`.
    #[test]
    fn what_it_was_made_of() {
        let at = "DBG1: [Main] libmondo-filelist.c->mondo_makefilelist#1587: ";
        let including = |p: &str| format!("{at}Including {p} in filelist /tmp/x/filelist.full\n");
        let all = ["", "/etc", "/srv/a"].map(including).concat();
        let list = "a#1549: include_paths = '|/etc|/srv/a'\n";
        for (text, include, own) in [
            (format!("{list}{all}"), Some("|/etc|/srv/a"), None),
            (all, Some("|/etc|/srv/a"), None),
            (including("/"), Some("|/"), None),
            // `include_paths` was empty.
            ("a#1: Including only '/' in /tmp/x\n".into(), None, None),
            (
                "a#1: include_paths is now '/root/files'\na#1: Using the user-specified filelist - \
                 /root/files - instead of calculating one\n"
                    .into(),
                Some("/root/files"),
                Some("/root/files"),
            ),
        ] {
            let l = log(&text);
            assert_eq!(l.include.as_deref(), include, "{text}");
            assert_eq!(l.own_list.as_deref(), own, "{text}");
        }
        let many = (0..5000).map(|i| including(&format!("/{i}")));
        assert!(log(&many.collect::<String>()).include.unwrap().len() < 5000);
    }

    /// The list that Mondo worked with: its own paths, and the user's.
    #[test]
    fn all_that_was_left_out_is_read() {
        let l = log("a#1: Excluding paths = '/media|/tmp||/srv/films|'\n");
        assert_eq!(l.left_out.as_deref(), Some("/media|/tmp||/srv/films|"));
        assert_eq!(l.exclude, None);
        assert!(l.excluded.is_empty());
        assert_eq!(log("Excluding /dev/x from mountlist\n").left_out, None);
    }

    /// The first line is a real one: `rocky9`, 2026-12-27.
    #[test]
    fn the_sockets_that_star_names_are_read_and_nothing_else() {
        let says = |name: &str, kind: &str| {
            format!("star: '{name}' unsupported file type '{kind}'. Not dumped.\n")
        };
        let real = "star: '/var/lib/gssproxy/default.sock' unsupported file type 'socket'. Not \
                    dumped.\n";
        let all = [
            real.to_owned(),
            real.to_owned(),
            says("/srv/it's' unsupported file type 'x", "socket"),
            says("/srv/door", "door"),
            says("/srv/cut", "socket").replace(" Not dumped.", ""),
            format!("x{}", says("/srv/later in a line", "socket")),
            "star: '/srv/big' file too big for current mode. Not dumped.\n".into(),
        ];
        let want = [
            &b"/srv/it's' unsupported file type 'x"[..],
            b"/var/lib/gssproxy/default.sock",
        ];
        assert!(log(&all.concat()).sockets.iter().eq(want));
        // A name needn't be UTF-8.
        let odd = b"star: '/\xff' unsupported file type 'socket'. Not dumped.\n";
        assert!(read(&mut &odd[..]).unwrap().sockets.contains(&b"/\xff"[..]));
        let many = (0..5000).map(|i| says(&format!("/{i}"), "socket"));
        assert_eq!(log(&many.collect::<String>()).sockets.len(), SOCKETS_MAX);
    }

    #[test]
    fn a_log_that_cannot_be_read_on_is_an_error() {
        struct Bad;
        impl Read for Bad {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("damaged"))
            }
        }
        let mut r = io::BufReader::new("df result:\n----------\na\n".as_bytes().chain(Bad));
        assert!(read(&mut r).is_err());
    }
}
