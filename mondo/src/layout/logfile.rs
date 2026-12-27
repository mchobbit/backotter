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
    use super::{EXCLUDED_LINE_MAX, EXCLUDED_MAX, LINE_MAX, Log, SECTION_MAX, SOCKETS_MAX, read};
    use crate::layout::gather::fixture;
    use crate::layout::{Bad, Found};
    use std::io::{self, BufReader, Read};

    const DASHES: &str = "----------\n";

    fn log(text: impl AsRef<[u8]>) -> Log {
        read(&mut text.as_ref()).unwrap()
    }

    /// A df section with TEXT in it.
    fn df(text: &str) -> String {
        format!("df result:\n{DASHES}{text}{DASHES}")
    }

    fn here(text: &str) -> Found<Vec<u8>> {
        Found::Here(text.into())
    }

    fn why(f: &Found<Vec<u8>>) -> &str {
        match f {
            Found::Bad(Bad::Unreadable { why, .. }) => why,
            // Not what is in it: that can be megabytes.
            Found::Here(text) => panic!("{} good bytes", text.len()),
            other => panic!("{other:?}"),
        }
    }

    fn socket(name: &str) -> String {
        format!("star: '{name}' unsupported file type 'socket'. Not dumped.\n")
    }

    fn excluding(device: &str, why: &str) -> String {
        format!("INFO: Excluding {device} from mountlist (due to {why})\n")
    }

    fn including(path: &str) -> String {
        format!(
            "DBG1: [Main] libmondo-filelist.c->mondo_makefilelist#1587: Including {path} in \
             filelist /tmp/x/filelist.full\n"
        )
    }

    #[test]
    fn the_real_logs_have_every_section() {
        // autorewritten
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
    fn each_title_has_its_own_section_and_name() {
        // autorewritten
        type Section = fn(&Log) -> &Found<Vec<u8>>;
        let all: [(&str, &str, Section); 8] = [
            ("mount result:", "mount", |l| &l.mounts),
            ("cat /proc/cmdline", "cmdline", |l| &l.cmdline),
            ("cat /proc/swaps:", "swaps", |l| &l.swaps),
            ("cat /proc/mdstat:", "mdstat", |l| &l.mdstat),
            ("cat /proc/partitions:", "partitions", |l| &l.partitions),
            ("df result:", "df", |l| &l.df),
            ("df -i result:", "df -i", |l| &l.df_inodes),
            ("Full fdisk info", "fdisk", |l| &l.fdisk),
        ];
        for (title, name, section) in all {
            let one = |before: &str| log(format!("{before}{title}\n{DASHES}x\n{DASHES}"));
            assert_eq!(section(&one("")), &here("x\n"), "{title}");
            assert_eq!(section(&one("INFO: ")), &here("x\n"), "{title}");
            for not in ["INFO: INFO: ", "INFO:", " "] {
                assert_eq!(section(&one(not)), &Found::Absent, "{not}{title}");
            }
            let cut_off = log(format!("{title}\n{DASHES}x\n"));
            let bad = Bad::Unreadable {
                what: format!("the log's {name} section"),
                why: "the log ends in it".into(),
            };
            assert_eq!(section(&cut_off), &Found::Bad(bad));
        }
    }

    #[test]
    fn a_section_is_told_by_its_title_and_the_dashes() {
        // autorewritten
        let l = log(
            "df result:\nno dashes\ncat /proc/cmdline\n-------------\nro a\nb\n-------------\n\
             INFO: df result:\n----------\nx\r\nNo file /etc/raidtab\n-------------\n\
             mount result: x\n----------\ny\n----------\n\
             mount result:\n---------\nz\n",
        );
        assert_eq!(l.cmdline, here("ro a\nb\n"));
        assert_eq!(l.df, here("x\n"));
        assert_eq!((l.mounts, l.fdisk), (Found::Absent, Found::Absent));
        // One's end isn't the next one's beginning.
        let l = log("df result:\n----------\ndf -i result:\n----------\nx\n----------\n");
        assert_eq!(l.df, here("df -i result:\n"));
        assert_eq!(l.df_inodes, Found::Absent);
        // Nothing in it isn't the same as not there.
        assert_eq!(log(df("")).df, here(""));
        assert_eq!(log("df result:\n").df, Found::Absent);
    }

    #[test]
    fn a_section_ends_at_dashes_or_at_a_file_that_is_not_there() {
        // autorewritten
        for end in ["----------", "No file /etc/raidtab", "No pseudo file /x"] {
            let l = log(format!("df result:\n{DASHES}a\n{end}\nb\n"));
            assert_eq!(l.df, here("a\n"), "{end}");
        }
        for text in [
            "---------\n",
            "----------x\n",
            "No file x\n",
            " No file /x\n",
        ] {
            assert_eq!(log(df(text)).df, here(text));
        }
    }

    #[test]
    fn a_line_ends_with_or_without_a_carriage_return() {
        let l = log("df result:\r\n----------\r\na\r\n\r\nb\r\r\n----------\r");
        assert_eq!(l.df, here("a\n\nb\r\n"));
        for end in ["", "\n", "\r", "\r\n"] {
            let l = log(format!("include_paths = '/'{end}"));
            assert_eq!(l.include.as_deref(), Some("/"), "{end:?}");
        }
    }

    #[test]
    fn what_is_in_a_section_is_no_remark() {
        // autorewritten
        let remarks = [
            socket("/run/x"),
            "include_paths = '/'\n".into(),
            excluding("/dev/sdb1", "noauto"),
        ]
        .concat();
        let l = log(df(&remarks));
        assert_eq!(l.df, here(&remarks));
        assert!(l.sockets.is_empty() && l.include.is_none() && l.excluded.is_empty());
        // Nor is the line that ends it.
        let l = log(format!(
            "df result:\n{DASHES}No file /include_paths = '/'\n"
        ));
        assert_eq!((l.df, l.include), (here(""), None));
        // The next one is.
        let l = log(df("") + &remarks);
        assert_eq!(l.include.as_deref(), Some("/"));
        assert_eq!((l.sockets.len(), l.excluded.len()), (1, 1));
    }

    #[test]
    fn twice_and_different_or_cut_off_is_bad_and_stays_so() {
        // autorewritten
        let differ = "it is there twice, and the two differ";
        let cut_off = "the log ends in it";
        let (one, two) = (df("a\n"), df("b\n"));
        let open = format!("df result:\n{DASHES}a\n");
        assert_eq!(log([&*one, &one].concat()).df, here("a\n"));
        for (text, reason) in [
            ([&*one, &two, ""], differ),
            // A third can't make it good again.
            ([&one, &two, &one], differ),
            ([&one, &two, &two], differ),
            ([&open, "", ""], cut_off),
            ([&one, &open, ""], cut_off),
            // Of two reasons the later one.
            ([&one, &two, &open], cut_off),
        ] {
            assert_eq!(why(&log(text.concat()).df), reason, "{text:?}");
        }
    }

    #[test]
    fn a_line_has_a_longest_length() {
        // autorewritten
        let too_long = "a line in it is too long";
        // It and its end are LINE_MAX + 2 bytes at most.
        for (len, end) in [(LINE_MAX, "\r\n"), (LINE_MAX + 1, "\n")] {
            let line = "x".repeat(len);
            assert!(log(df(&format!("{line}{end}"))).df == here(&format!("{line}\n")));
            let l = log(df(&format!("{line}x{end}")));
            assert_eq!(why(&l.df), too_long);
        }
        let long = "x".repeat(3 * LINE_MAX) + "\n";
        assert_eq!(why(&log(df(&long)).df), too_long);
        // The same section, whole this time, doesn't help, nor does one before.
        assert_eq!(why(&log(df(&long) + &df("b\n")).df), too_long);
        assert_eq!(why(&log(df("b\n") + &df(&long)).df), too_long);
        // Being cut off weighs more.
        let l = log(format!("df result:\n{DASHES}{long}"));
        assert_eq!(why(&l.df), "the log ends in it");
        // Outside it spoils nothing.
        assert_eq!(log(long + &df("a\n")).df, here("a\n"));
    }

    #[test]
    fn of_a_long_line_only_the_beginning_counts() {
        let list = "include_paths = '";
        let path = "x".repeat(LINE_MAX + 2 - list.len() - 1);
        let l = log(format!("{list}{path}' and more\n"));
        assert!(l.include == Some(path));
        // The rest is skipped, and is no line of its own.
        let start = "x".repeat(LINE_MAX + 2);
        let l = log(format!("{start}include_paths = '/'\n{}", df("a\n")));
        assert_eq!((l.include, l.df), (None, here("a\n")));
    }

    #[test]
    fn a_section_has_a_greatest_size() {
        // autorewritten
        let line = "x".repeat(LINE_MAX - 1) + "\n";
        let full = line.repeat(SECTION_MAX / LINE_MAX);
        let long = "x".repeat(2 * LINE_MAX) + "\n";
        assert!(log(df(&full)).df == here(&full));
        // An empty line has an end too.
        for (text, last) in [
            ([&*full, "\n", ""], "it is too long"),
            ([&full, &line, ""], "it is too long"),
            // Of two reasons the last.
            ([&long, &full, "\n"], "it is too long"),
            ([&full, "\n", &long], "a line in it is too long"),
        ] {
            assert_eq!(why(&log(df(&text.concat())).df), last);
        }
    }

    #[test]
    fn the_last_list_of_paths_wins() {
        // autorewritten
        let l = log(
            "x: include_paths is now '/a|/b'\ninclude_paths = '/'\nexclude_paths is now '|/x'\n\
             exclude_paths is now ''\nexclude_paths is now 'z\n",
        );
        assert_eq!(l.include.as_deref(), Some("/"));
        assert_eq!(l.exclude.as_deref(), Some(""));
        for none in [
            "include_paths = '\n",
            "include_paths='/'\n",
            "include_paths = '/' \n",
            // Only the first place in the line counts.
            "include_paths, include_paths = '/'\n",
        ] {
            assert_eq!(log(none).include, None, "{none}");
        }
        assert_eq!(log(b"\xff\xfe include_paths = '/'\n").include, None);
        // These lines can be longer than the others.
        let long = "/x".repeat(EXCLUDED_LINE_MAX);
        let l = log(format!("include_paths = '{long}'\n"));
        assert!(l.include == Some(long));
        // One line can have more than one.
        let l = log("include_paths = 'exclude_paths = 'Excluding paths = '/a'\n");
        assert_eq!(
            l.include.as_deref(),
            Some("exclude_paths = 'Excluding paths = '/a")
        );
        assert_eq!(l.exclude.as_deref(), Some("Excluding paths = '/a"));
        assert_eq!(l.left_out.as_deref(), Some("/a"));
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

    /// The lines of a backup with `-I /etc|/srv/a`, of one with a lower loglevel, and
    /// of one with `-J`.
    #[test]
    fn what_it_was_made_of() {
        // autorewritten
        let all = ["", "/etc", "/srv/a"].map(including).concat();
        let list = "a#1549: include_paths = '|/etc|/srv/a'\n";
        for (text, include, own) in [
            (format!("{list}{all}"), Some("|/etc|/srv/a"), None),
            (all.clone(), Some("|/etc|/srv/a"), None),
            // The list replaces what was added before.
            (
                format!("{all}include_paths = '/b'\n"),
                Some("/b"),
                None,
            ),
            (including("/"), Some("|/"), None),
            // Only a whole path is there already.
            (
                ["/srv/a", "/srv", "/a"].map(including).concat(),
                Some("|/srv/a|/srv|/a"),
                None,
            ),
            // The first of the one and the last of the other.
            (
                "Including /a Including /b in filelist c in filelist d\n".into(),
                Some("|/a Including /b in filelist c"),
                None,
            ),
            // `include_paths` was empty.
            ("a#1: Including only '/' in /tmp/x\n".into(), None, None),
            (
                "a#1: Including only '/' in filelist /tmp/x\n".into(),
                None,
                None,
            ),
            // Both in one line.
            (
                "include_paths = '/a' Including /b in filelist '\n".into(),
                Some("/a' Including /b in filelist |/b"),
                None,
            ),
            (
                "a#1: include_paths is now '/root/files'\na#1: Using the user-specified filelist - \
                 /root/files - instead of calculating one\n"
                    .into(),
                Some("/root/files"),
                Some("/root/files"),
            ),
            (
                "Using the user-specified filelist - /a - instead of x\n\
                 Using the user-specified filelist - /b - instead of c - instead of x\n"
                    .into(),
                None,
                Some("/b - instead of c"),
            ),
        ] {
            let l = log(&text);
            assert_eq!(l.include.as_deref(), include, "{text}");
            assert_eq!(l.own_list.as_deref(), own, "{text}");
        }
    }

    #[test]
    fn what_including_adds_has_an_end() {
        let many: String = (0..5000).map(|i| including(&format!("/{i}"))).collect();
        assert!(log(many).include.unwrap().len() < 5000);
        // What is there counts, not what it would grow to.
        for (len, added) in [(EXCLUDED_LINE_MAX - 1, 3), (EXCLUDED_LINE_MAX, 0)] {
            let list = format!("include_paths = '{}'\n", "x".repeat(len));
            let l = log(list + &including("/a"));
            assert_eq!(l.include.unwrap().len(), len + added);
        }
    }

    #[test]
    fn what_was_left_out_and_why() {
        // autorewritten
        let l = log([
            &*excluding("/dev/sdb1", "noauto"),
            &excluding("/dev/sdb1", "noauto"),
            &excluding("/dev/sdc1", "x (y)"),
            // The first of each text is the one that counts.
            &excluding("Excluding a", "b from mountlist (due to c"),
            "INFO: Excluding a from b\n",
            "INFO: Excluding /dev/sdd1 from mountlist (due to noauto\n",
        ]
        .concat());
        let want = [
            ("/dev/sdb1", "noauto"),
            ("/dev/sdc1", "x (y)"),
            ("Excluding a", "b from mountlist (due to c"),
        ];
        assert_eq!(l.excluded, want.map(|(d, w)| (d.into(), w.into())).into());
    }

    #[test]
    fn only_so_many_exclusions_are_kept_and_none_that_is_too_long() {
        // autorewritten
        let many: String = (0..5000).map(|i| excluding(&i.to_string(), "x")).collect();
        let excluded = log(many).excluded;
        assert_eq!(excluded.len(), EXCLUDED_MAX);
        // The first ones.
        let last = |i: usize| excluded.contains(&(i.to_string(), "x".into()));
        assert!(last(EXCLUDED_MAX - 1) && !last(EXCLUDED_MAX));
        let around = excluding("", "x").trim_end().len();
        for (len, kept) in [(EXCLUDED_LINE_MAX, 1), (EXCLUDED_LINE_MAX + 1, 0)] {
            let device = "a".repeat(len - around);
            assert_eq!(log(excluding(&device, "x")).excluded.len(), kept);
        }
    }

    /// The first line is a real one: `rocky9`, 2026-12-27.
    #[test]
    fn the_sockets_that_star_names_are_read_and_nothing_else() {
        // autorewritten
        let real = "star: '/var/lib/gssproxy/default.sock' unsupported file type 'socket'. Not \
                    dumped.\n";
        let l = log([
            real,
            real,
            &socket("/srv/it's' unsupported file type 'x"),
            &socket("/srv/door").replace("'socket'", "'door'"),
            &socket("/srv/cut").replace(" Not dumped.", ""),
            &format!("x{}", socket("/srv/later in a line")),
            "star: '/srv/big' file too big for current mode. Not dumped.\n",
        ]
        .concat());
        let want = [
            &b"/srv/it's' unsupported file type 'x"[..],
            b"/var/lib/gssproxy/default.sock",
        ];
        assert!(l.sockets.iter().eq(want));
        // A name needn't be UTF-8.
        let odd = b"star: '/\xff' unsupported file type 'socket'. Not dumped.\n";
        assert!(log(odd).sockets.contains(&b"/\xff"[..]));
    }

    #[test]
    fn a_socket_is_no_other_remark_until_there_are_too_many() {
        let odd = socket("Including /a in filelist ");
        let l = log(&odd);
        assert_eq!((l.sockets.len(), l.include), (1, None));
        let many: String = (0..5000).map(|i| socket(&format!("/{i}"))).collect();
        let l = log(many + &odd);
        assert_eq!(l.sockets.len(), SOCKETS_MAX);
        assert_eq!(l.include.as_deref(), Some("|/a"));
    }

    #[test]
    fn a_log_that_cannot_be_read_on_is_an_error() {
        // autorewritten
        /// Only once: an error that is passed over isn't made again.
        struct Damaged(bool);
        impl Read for Damaged {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    return Ok(0);
                }
                Err(io::Error::other("damaged"))
            }
        }
        // At its start, after a line, in one, and in what is skipped of one.
        let long = "x".repeat(2 * LINE_MAX);
        for text in ["", &df("a\n"), "df result:\n----------\na", &long] {
            let mut r = BufReader::new(text.as_bytes().chain(Damaged(false)));
            assert_eq!(read(&mut r).unwrap_err().to_string(), "damaged");
        }
    }
}
