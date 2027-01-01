//! Lines on a terminal: folded at words, and in pages.

/// What the terminal is taken for when it doesn't say how wide it is.
pub(super) const COLS: usize = 80;

/// The line L in lines of WIDTH columns at most, folded at blanks; those of a
/// list two columns further in.  Never within a path, the name of a device or
/// a command: one that is longer than a line has a line of its own.  WHOLE:
/// names with a blank in them.
pub(super) fn fold(l: &str, width: usize, whole: &[String]) -> Vec<String> {
    l.split('\n').flat_map(|l| one(l, width, whole)).collect()
}

fn one(l: &str, width: usize, whole: &[String]) -> Vec<String> {
    let text = l.trim_start_matches(' ');
    let lead = l.len() - text.len();
    // (A command on a line of its own is typed as it stands.)
    let command = ["bko-stick-backup ", "bko-holt "];
    if l.chars().count() <= width || lead > 0 && command.iter().any(|c| text.starts_with(c)) {
        return vec![l.to_string()];
    }
    let kept = kept(text, lead > 0, whole);
    let indent = " ".repeat(if lead > 0 { lead + 2 } else { 0 });
    let (mut out, mut line) = (Vec::new(), " ".repeat(lead));
    // The blanks before the word that comes next.
    let (mut gap, mut first) = ("", true);
    let mut at = 0;
    while at < text.len() {
        let blank = |i: usize, c: char| c == ' ' && !kept.iter().any(|k| k.contains(&i));
        let end = |from: usize, want: bool| {
            let mut i = text[from..].char_indices();
            i.find(|(i, c)| blank(from + i, *c) == want)
                .map_or(text.len(), |(i, _)| from + i)
        };
        let to = end(at, true);
        let word = &text[at..to];
        let long = line.chars().count() + gap.len() + word.chars().count();
        if !first && long > width {
            out.push(std::mem::replace(&mut line, format!("{indent}{word}")));
        } else {
            line.push_str(gap);
            line.push_str(word);
        }
        first = false;
        at = end(to, false);
        gap = &text[to..at];
    }
    out.push(line);
    out
}

/// Where in T no line may end.  LIST: T is an item of a list, which may begin
/// with a path: "/a path: why".
fn kept(t: &str, list: bool, whole: &[String]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for n in whole.iter().filter(|n| !n.is_empty()) {
        out.extend(t.match_indices(n.as_str()).map(|(i, _)| i..i + n.len()));
    }
    if list && t.starts_with('/') && !t.starts_with("/dev/") {
        out.extend(t.find(": ").map(|i| 0..i));
    }
    // `a command`
    let ticks: Vec<usize> = t.match_indices('`').map(|(i, _)| i).collect();
    out.extend(ticks.chunks_exact(2).map(|c| c[0]..c[1]));
    // --option VALUE
    for (i, _) in t.match_indices("--") {
        let rest = &t[i..];
        let Some(b) = rest.find(' ') else { continue };
        let name = rest[2..b]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '-');
        if name && b > 2 && !rest[b + 1..].starts_with(['-', ' ']) {
            out.push(i..i + b + 1);
        }
    }
    out
}

/// The rows that the line L takes: a word or a command longer than WIDTH goes
/// on in the next one.
pub(super) fn height(l: &str, width: usize) -> usize {
    l.chars().count().div_ceil(width.max(1)).max(1)
}

/// LINES in pages for a terminal of ROWS, one row of which is for the
/// question: each ends at its last blank line, unless that makes it a short
/// one.  HEIGHT: the rows of a line.
pub(super) fn pages<'a>(
    lines: &'a [String],
    rows: usize,
    height: &dyn Fn(&str) -> usize,
) -> Vec<&'a [String]> {
    let (mut out, mut rest) = (Vec::new(), lines);
    let most = rows.saturating_sub(2).max(1);
    loop {
        // How many lines fit, at least one; and how high those before each are.
        let (mut high, mut n) = (Vec::new(), 0);
        for l in rest {
            high.push(n);
            n += height(l);
            if n > most {
                break;
            }
        }
        if n <= most {
            break;
        }
        let fit = (high.len() - 1).max(1);
        let long = |i: &usize| high.get(*i).is_some_and(|h| *h > rows / 2);
        let blank = (1..=fit).rev().filter(long).find(|i| rest[*i].is_empty());
        let (page, more) = rest.split_at(blank.unwrap_or(fit));
        out.push(page);
        rest = more;
    }
    out.push(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folded(l: &str, width: usize, whole: &[&str]) -> Vec<String> {
        let whole: Vec<String> = whole.iter().map(ToString::to_string).collect();
        let t = fold(l, width, &whole);
        // Nothing is lost, and nothing is added but blanks.
        let bare = |s: &str| s.replace([' ', '\n'], "");
        assert_eq!(bare(&t.concat()), bare(l));
        t
    }

    #[test]
    fn a_line_is_folded_at_words() {
        let l = "Partition 4 will be added to the stick for the backups (55.3 GiB).  Partitions 1 to 3 stay as they are.";
        assert_eq!(
            folded(l, 80, &[]),
            [
                "Partition 4 will be added to the stick for the backups (55.3 GiB).  Partitions 1",
                "to 3 stay as they are."
            ]
        );
        assert_eq!(
            folded(&format!("  {l}"), 76, &[]),
            [
                "  Partition 4 will be added to the stick for the backups (55.3 GiB).",
                "    Partitions 1 to 3 stay as they are."
            ]
        );
        // As it is: one that fits, to the last column, and its blanks.
        for l in ["", "  a  b", &"x".repeat(80), "  1.  two   three"] {
            assert_eq!(folded(l, 80, &[]), [l]);
        }
        // By letters, not bytes.
        assert_eq!(folded("ää öö", 5, &[]), ["ää öö"]);
        assert_eq!(
            folded("one two\nthree four", 7, &[]),
            ["one two", "three", "four"]
        );
    }

    #[test]
    fn a_path_a_name_and_a_command_stay_whole() {
        let long = "backotter/machines/root-1000000000000000001/logs/20270101T203000Z";
        assert_eq!(
            folded(&format!("Logs: {long} on the stick"), 40, &[]),
            ["Logs:", long, "on the stick"]
        );
        assert_eq!(
            folded("  /data/my own films: you left it out", 20, &[]),
            ["  /data/my own films:", "    you left it out"]
        );
        assert_eq!(
            folded(
                "The last backup left out /data/my own films.",
                30,
                &["/data/my own films"]
            ),
            ["The last backup left out", "/data/my own films."]
        );
        assert_eq!(
            folded("It is mounted: run `umount /mnt/bko-stick` first", 30, &[]),
            ["It is mounted: run", "`umount /mnt/bko-stick` first"]
        );
        assert_eq!(
            folded("Give it with --leave-empty ada0p5 to go on", 30, &[]),
            ["Give it with", "--leave-empty ada0p5 to go on"]
        );
        // A command on a line of its own.
        let c = "  bko-stick-backup --exclude '/data/my own films' --leave-empty /dev/ada0p5";
        assert_eq!(folded(c, 40, &[]), [c]);
    }

    #[test]
    fn pages_end_at_a_blank_line() {
        let l: Vec<String> = (0..30)
            .map(|i| {
                if i % 9 == 8 {
                    String::new()
                } else {
                    i.to_string()
                }
            })
            .collect();
        let of = |rows| -> Vec<usize> { pages(&l, rows, &|_| 1).iter().map(|p| p.len()).collect() };
        // 17 is blank, and in the second half of 20 lines.
        assert_eq!(of(20), [17, 13]);
        // 8 is too near the top of a page of 23.
        assert_eq!(pages(&l[..30], 25, &|_| 1)[0].len(), 17);
        assert_eq!(of(40), [30]);
        let solid = vec!["x".to_string(); 50];
        let n: Vec<usize> = pages(&solid, 22, &|_| 1).iter().map(|p| p.len()).collect();
        assert_eq!(n, [20, 20, 10]);
        assert_eq!(pages(&l, 24, &|_| 1).concat(), l);
    }

    #[test]
    fn a_line_longer_than_the_terminal_takes_more_rows() {
        let of = |n: usize| height(&"x".repeat(n), 80);
        assert_eq!(
            [of(0), of(1), of(80), of(81), of(160), of(161)],
            [1, 1, 1, 2, 2, 3]
        );
        let mut l = vec!["x".to_string(); 12];
        l[3] = "x".repeat(300);
        let n: Vec<usize> = pages(&l, 10, &|l| height(l, 80))
            .iter()
            .map(|p| p.len())
            .collect();
        // 3 rows and 4 of the long one: another has room, and then 7.
        assert_eq!(n, [5, 7]);
        // One that is higher than the terminal has a page of its own.
        let l = vec!["x".repeat(2000), "y".into()];
        let n: Vec<usize> = pages(&l, 10, &|l| height(l, 80))
            .iter()
            .map(|p| p.len())
            .collect();
        assert_eq!(n, [1, 1]);
    }
}
