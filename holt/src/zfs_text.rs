//! What `zfs list -H` and `zfs get -H` print, taken apart into its records.
//!
//! `-H` prints a value as it is, and some are free text (a user property's,
//! `mountpoint`'s, `keylocation`'s): one that holds a tab or a newline reads
//! as more fields, or as more records, other datasets' among them.  Anyone
//! whom `zfs allow` lets set a user property on a dataset of his own can
//! write such a value (audit r2names-2).
//!
//! A dataset's name, a property's and a source hold neither.  So the names
//! are asked for by themselves, a record is looked for by its name, and it
//! is taken only where one line alone can be it, whole (`records`, which also
//! says what still gets by); the caller asks zfs for each of the others by
//! itself, where the answer is one value.
//!
//! Not `zfs get -j` (`OpenZFS` 2.3 and later) for the odd ones: in the C
//! locale `FreeBSD`'s writes each byte of a character that isn't ASCII as a
//! character of its own, and its JSON is sound all the same.

use std::collections::HashMap;

/// Whether the column COL, of those bko-holt asks `zfs list` for, holds free
/// text: a tab or a newline may be in it.
pub(crate) fn free_text(col: &str) -> bool {
    // (A user property's name has a colon.)
    col.contains(':') || matches!(col, "mountpoint" | "keylocation")
}

/// The records of TEXT, what `zfs list -H` or `zfs get -H` printed, that
/// KEYS name: a key is the first FIELDS fields of a record (the dataset, or
/// the dataset and the property), with the tab between; FIELDS 0 is as 1.
///
/// For each key, the rest of its record's line, after the tab that follows
/// the key; None where TEXT doesn't settle it:
/// - no line begins with the key;
/// - more than one does: another value holds such a line, and nothing tells
///   it from the true one;
/// - the line after it doesn't begin another of the records, or begins one
///   that more lines begin: this value may have more lines, or a record came
///   or went between the two commands.  (The last line needs none after it.)
///
/// What still gets by: where a record that KEYS name isn't in TEXT (it came
/// or went between the two commands) and another value holds a line for it,
/// that lone line can be taken for it, and the value it is in is cut short.
///
/// Of a key that KEYS holds more than once, the last is the one answered.
pub(crate) fn records<'t>(text: &'t str, keys: &[String], fields: usize) -> Vec<Option<&'t str>> {
    // autorewritten
    let index: HashMap<&str, usize> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| (key.as_str(), i))
        .collect();

    // For each line, the index of the key it begins with, and the rest; None
    // where it begins with no key.
    let lines: Vec<Option<(usize, &str)>> = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .map(|line| {
            let (key, rest) = split_key(line, fields)?;
            Some((*index.get(key)?, rest))
        })
        .collect();

    // How many lines begin with each key.
    let mut times = vec![0_usize; keys.len()];
    for (i, _) in lines.iter().flatten() {
        times[*i] += 1;
    }

    // `lines`, but None too where other lines begin with the same key.
    let alone: Vec<Option<(usize, &str)>> = lines
        .into_iter()
        .map(|line| line.filter(|(i, _)| times[*i] == 1))
        .collect();

    // A line is the whole of its record only where the next begins another,
    // or the text ends.
    let mut found = vec![None; keys.len()];
    for (n, line) in alone.iter().enumerate() {
        if let Some((i, rest)) = *line
            && alone.get(n + 1).is_none_or(Option::is_some)
        {
            found[i] = Some(rest);
        }
    }
    found
}

/// LINE's first FIELDS fields (at least one) and what follows the tab after
/// them; None where there is no such tab.
fn split_key(line: &str, fields: usize) -> Option<(&str, &str)> {
    let (tab, _) = line.match_indices('\t').nth(fields.saturating_sub(1))?;
    Some((&line[..tab], &line[tab + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Holds what `records` tells of TEXT to WANT.  So that the cases can be
    /// read, a `|` stands for a tab in TEXT, KEYS and WANT.
    #[track_caller]
    fn check(text: &str, keys: &[&str], fields: usize, want: &[Option<&str>]) {
        let tabs = |s: &str| s.replace('|', "\t");
        let text = tabs(text);
        let keys: Vec<String> = keys.iter().map(|key| tabs(key)).collect();
        let want: Vec<Option<String>> = want.iter().map(|rest| rest.map(tabs)).collect();
        let want: Vec<Option<&str>> = want.iter().map(Option::as_deref).collect();
        let got = records(&text, &keys, fields);
        assert_eq!(got, want, "{text:?}, {keys:?}, {fields} fields");
    }

    /// What zfs prints for records with these KEYS and VALUES (`|`: a tab).
    fn text_of(keys: &[&str], values: &[&str]) -> String {
        let lines = keys.iter().zip(values).map(|(k, v)| format!("{k}|{v}\n"));
        lines.collect()
    }

    #[test]
    fn free_text_columns() {
        // autorewritten
        for col in [
            "mountpoint",
            "keylocation",
            "org.zfsbootmenu:active",
            "com.sun:auto-snapshot:daily",
            ":",
        ] {
            assert!(free_text(col), "{col}");
        }
        let plain = "name type used available referenced canmount mounted encryption \
            encryptionroot keyformat keystatus origin compression recordsize volsize \
            volblocksize acltype xattr dnodesize normalization utf8only casesensitivity \
            atime relatime copies";
        for col in plain.split(' ') {
            assert!(!free_text(col), "{col}");
        }
        for col in ["", "Mountpoint", "mountpoint ", "mountpoints", "keylocatio"] {
            assert!(!free_text(col), "{col:?}");
        }
    }

    /// The usual text, every record one line: each is taken.
    #[test]
    fn plain_records_are_taken() {
        // autorewritten
        let (one, two, three) = (Some("1"), Some("2"), Some("3"));
        check(
            "a|p|1|local\na|q|2|local\na/b|p|3|received\n",
            &["a|p", "a|q", "a/b|p"],
            2,
            &[Some("1|local"), Some("2|local"), Some("3|received")],
        );
        // A name that begins another's, or that a value repeats, is its own.
        let keys = ["a", "a/b", "b c"];
        check("a|1\na/b|a\nb c|3\n", &keys, 1, &[one, Some("a"), three]);
        // Capitals make another name.
        check("A|1\na|2\n", &["a", "A"], 1, &[two, one]);
        check("A|1\n", &["a"], 1, &[None]);
        // In another order than the names: each is still its own.
        check("c|3\na|1\nb|2\n", &["a", "b", "c"], 1, &[one, two, three]);
    }

    /// What follows the key's tab is given as it is, a tab in it included
    /// (the caller knows what ends a record).
    #[test]
    fn the_rest_of_a_line_is_given_as_it_is() {
        for rest in ["", "|local", "x|y|local", " x ", "\r", "ü €"] {
            let keys = ["a", "ü", "b"];
            check(&text_of(&keys, &[rest; 3]), &keys, 1, &[Some(rest); 3]);
        }
    }

    /// One newline ends the text, or none does.  Another is an empty line,
    /// which may be the last value's: this record is open.
    #[test]
    fn the_end_of_the_text() {
        // autorewritten
        let one = Some("1");
        for (end, last) in [
            ("", Some("2")),
            ("\n", Some("2")),
            ("\n\n", None),
            ("\n\n\n", None),
        ] {
            check(&format!("a|1\nb|2{end}"), &["a", "b"], 1, &[one, last]);
            check(&format!("b|2{end}"), &["b"], 1, &[last]);
        }
        // An empty line before the first record is nobody's.
        check("\na|1\n", &["a"], 1, &[one]);
    }

    #[test]
    fn no_text_or_no_keys() {
        for text in ["", "\n", "\n\n", "a", "a\n", "|", "a|1\n"] {
            check(text, &[], 1, &[]);
            check(text, &["b", "c"], 1, &[None, None]);
        }
    }

    /// A value of several lines leaves its own record open, and no other,
    /// be it the first, one between or the last.
    #[test]
    fn a_value_of_more_lines_leaves_only_its_own_record_open() {
        // autorewritten
        let keys = ["a|p", "a|q", "b|p", "c|p"];
        for value in [
            "\n",
            "\n\n",
            "x\n",
            "x\ny",
            "x|local\ny",
            "x|y\n||\n",
            // Lines that nearly begin with a key.
            "x\nb\n",
            "x\nb|p",
            "x\nb|pp|1",
            "x\n b|p|1",
            "x\nd|z|1|local",
        ] {
            for open in 0..keys.len() {
                let mut values = ["1"; 4];
                values[open] = value;
                let mut want = [Some("1"); 4];
                want[open] = None;
                check(&text_of(&keys, &values), &keys, 2, &want);
            }
        }
    }

    /// A value with another record's line in it (audit r2names-2): that
    /// record isn't taken from it, nor is the true one, as nothing tells
    /// them apart; nor the record before either, whose end it would show.
    #[test]
    fn of_lines_with_the_same_key_none_is_taken() {
        // autorewritten
        let keys = ["a|p", "b|p", "c|p", "d|p"];
        let (two, four) = (Some("2|local"), Some("4|local"));
        // a's value makes up two lines of c's: with the true one, three.
        let text = "a|p|x\nc|p|EVIL\nc|p|EVIL|local\nb|p|2|local\nc|p|3|local\nd|p|4|local\n";
        check(text, &keys, 2, &[None, None, None, four]);
        // The true line's twin, to the letter: still two.
        let text = "a|p|x|local\nb|p|2|local\nb|p|2|local\nc|p|3|local\nd|p|4|local\n";
        check(text, &keys, 2, &[None, None, Some("3|local"), four]);
        // d's true line counts, though its value has more lines.
        let text = "a|p|x|local\nd|p|EVIL|local\nb|p|2|local\nc|p|3|local\nd|p|4\nmore|local\n";
        check(text, &keys, 2, &[None, two, None, None]);
        // Two values with the same line, of a record that went.
        let text = "a|p|x\nd|p|EVIL\nb|p|x\nd|p|EVIL\nc|p|1\n";
        check(text, &keys, 2, &[None, None, Some("1"), None]);
    }

    /// The same wherever the value's own record is, before the one it makes
    /// up or after it: also where the line is the next record's, so that the
    /// value seems to end where it begins, or its own again, as if its value
    /// were another.
    #[test]
    fn a_made_up_record_is_not_taken_wherever_it_is() {
        // autorewritten
        let keys = ["a|p", "b|p", "c|p", "d|p"];
        for liar in 0..keys.len() {
            for victim in 0..keys.len() {
                for more in ["", "\ny|local", "\n"] {
                    let value = format!("x|local\n{}|EVIL|local{more}", keys[victim]);
                    let mut values = ["1|local"; 4];
                    values[liar] = &value;
                    let mut want = [Some("1|local"); 4];
                    want[liar] = None;
                    want[victim] = None;
                    if victim > 0 {
                        want[victim - 1] = None;
                    }
                    check(&text_of(&keys, &values), &keys, 2, &want);
                }
            }
        }
    }

    /// A known limit, not a wish: b's record isn't in the text, so the line
    /// that a's value holds for it is the only one, and is taken for it.
    #[test]
    fn a_made_up_record_is_taken_where_the_true_one_is_missing() {
        let want = [Some("x"), Some("EVIL"), Some("3")];
        check("a|x\nb|EVIL\nc|3\n", &["a", "b", "c"], 1, &want);
    }

    /// A record that came between the two commands leaves the one before it
    /// open, one that went only itself.
    #[test]
    fn records_that_came_or_went_leave_only_their_place_open() {
        // autorewritten
        let (a, b, c) = (Some("1"), Some("2"), Some("3"));
        for (text, want) in [
            ("new|9\na|1\nb|2\nc|3\n", [a, b, c]),
            ("a|1\nnew|9\nb|2\nc|3\n", [None, b, c]),
            ("a|1\nb|2\nbb|9\nc|3\n", [a, None, c]),
            ("a|1\nb|2\nc|3\nnew|9\n", [a, b, None]),
            ("b|2\nc|3\n", [None, b, c]),
            ("a|1\nc|3\n", [a, None, c]),
            ("a|1\nb|2\n", [a, b, None]),
            ("c|3\n", [None, None, c]),
            ("new|9\n", [None; 3]),
        ] {
            check(text, &["a", "b", "c"], 1, &want);
        }
    }

    /// A key is FIELDS fields and the tab after them; 0 is as 1.
    #[test]
    fn a_key_has_as_many_fields_as_asked_for() {
        // autorewritten
        let keys = ["a", "a|b", "a|b|c", "a|b|c|d"];
        for (fields, want) in [
            (0, [Some("b|c|d"), None, None, None]),
            (1, [Some("b|c|d"), None, None, None]),
            (2, [None, Some("c|d"), None, None]),
            (3, [None, None, Some("d"), None]),
            // No tab is after the fourth field, and there is no fifth.
            (4, [None; 4]),
            (5, [None; 4]),
            (usize::MAX, [None; 4]),
        ] {
            check("a|b|c|d\n", &keys, fields, &want);
        }
        // A line with too few fields is no record, and ends none.
        check("a|p|1\na|q\n", &["a|p", "a|q"], 2, &[None, None]);
    }

    /// Keys that no name makes: empty fields are fields as any other, and a
    /// key with a newline is on no line.
    #[test]
    fn odd_keys() {
        check("|1\na|2\n", &["", "a"], 1, &[Some("1"), Some("2")]);
        check("||1\na||2\n", &["|", "a|"], 2, &[Some("1"), Some("2")]);
        check("a\nb|1\n", &["a\nb", "b"], 1, &[None, Some("1")]);
        check("a\r|1\n", &["a", "a\r"], 1, &[None, Some("1")]);
    }

    /// A key given more than once has its record at its last place, and is
    /// still one key: its line counts once.
    #[test]
    fn a_repeated_key_is_told_at_its_last_place() {
        let keys = ["a", "b", "a", "a", "c"];
        let (a, b, c) = (Some("1"), Some("2"), Some("3"));
        check("a|1\nb|2\nc|3\n", &keys, 1, &[None, b, None, a, c]);
        check("a|1\na|1\nb|2\nc|3\n", &keys, 1, &[None, b, None, None, c]);
    }

    /// No time is measured here; but if each line were looked for in all the
    /// others, this would run for over a minute, and that is noticed.
    #[test]
    fn a_long_text_is_no_trouble() {
        let keys: Vec<String> = (0..100_000).map(|i| format!("pool/{i}")).collect();
        let text: String = keys.iter().map(|k| [k, "\t", k, "\n"].concat()).collect();
        let want: Vec<_> = keys.iter().map(|k| Some(k.as_str())).collect();
        assert!(records(&text, &keys, 1) == want);
        // (So many that a count of 8 or 16 bits would come round to 1.)
        let same = "pool/7\tx\n".repeat(65_537);
        assert!(records(&same, &keys, 1).iter().all(Option::is_none));
    }
}
