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

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(ToString::to_string).collect()
    }

    /// The usual text, every record one line: each is taken, an empty value
    /// and a tab in a value included (the caller knows what ends a record).
    #[test]
    fn plain_records_are_taken() {
        let k = keys(&["a\tp", "a\tq", "a/b\tp"]);
        assert_eq!(
            records("a\tp\tx y\tlocal\na\tq\t\tlocal\na/b\tp\tx\ty\treceived\n", &k, 2),
            [Some("x y\tlocal"), Some("\tlocal"), Some("x\ty\treceived")]
        );
        assert_eq!(records("a\t1\nb c\t2\t\n", &keys(&["a", "b c"]), 1), [Some("1"), Some("2\t")]);
        assert!(records("", &[], 2).is_empty());
        assert_eq!(records("", &keys(&["a\tp"]), 2), [None]);
        // A name that begins another's is its own.
        assert_eq!(records("a\t1\na/b\t2\n", &keys(&["a", "a/b"]), 1), [Some("1"), Some("2")]);
    }

    /// A value of several lines leaves its own record open, and no other.
    #[test]
    fn a_value_of_more_lines_leaves_only_its_own_record_open() {
        let k = keys(&["a\tp", "a\tq", "b\tp", "c\tp"]);
        for v in ["x\ny", "x\tlocal\ny", "\n", "x\n", "\n\n", "x\ty\n\t\t\n", "x\nd\tz\t1\tlocal", "x\nb\n", "x\nb\tpp\t1"] {
            let t = format!("a\tp\t1\tlocal\na\tq\t{v}\tlocal\nb\tp\t2\tlocal\nc\tp\t3\tlocal\n");
            assert_eq!(records(&t, &k, 2), [Some("1\tlocal"), None, Some("2\tlocal"), Some("3\tlocal")], "{v:?}");
        }
        // The last record's.
        assert_eq!(records("a\tp\t1\tlocal\na\tq\tx\ny\tlocal\n", &k[..2], 2), [Some("1\tlocal"), None]);
        assert_eq!(records("a\tp\t1\tlocal\na\tq\tx\n\tlocal\n", &k[..2], 2), [Some("1\tlocal"), None]);
    }

    /// A value with another record's line in it: that record isn't taken
    /// from it, wherever the value's own is (before it, after it), nor is
    /// the true one, as nothing tells them apart; nor the record before
    /// either, whose end it is.
    #[test]
    fn a_made_up_record_is_never_taken() {
        let k = keys(&["a\tp", "b\tp", "c\tp", "d\tp"]);
        let evil = "x\tlocal\nc\tp\tEVIL";
        let t = format!("a\tp\t{evil}\tlocal\nb\tp\t2\tlocal\nc\tp\t3\tlocal\nd\tp\t4\tlocal\n");
        assert_eq!(records(&t, &k, 2), [None, None, None, Some("4\tlocal")]);
        let t = format!("a\tp\t1\tlocal\nb\tp\t2\tlocal\nc\tp\t3\tlocal\nd\tp\t{evil}\tlocal\n");
        assert_eq!(records(&t, &k, 2), [Some("1\tlocal"), None, None, None]);
        // The next record's, so that the value seems to end where it begins.
        let t = "a\tp\tx\tlocal\nb\tp\tEVIL\tlocal\nb\tp\t2\tlocal\nc\tp\t3\tlocal\nd\tp\t4\tlocal\n";
        assert_eq!(records(t, &k, 2), [None, None, Some("3\tlocal"), Some("4\tlocal")]);
        // Its own again, as if its value were another.
        let t = "a\tp\t1\tlocal\nb\tp\tx\tlocal\nb\tp\tEVIL\tlocal\nc\tp\t3\tlocal\nd\tp\t4\tlocal\n";
        assert_eq!(records(t, &k, 2), [None, None, Some("3\tlocal"), Some("4\tlocal")]);
    }

    /// A record that came between the two commands leaves the one before it
    /// open, one that went only itself.
    #[test]
    fn records_that_came_or_went_leave_only_their_place_open() {
        let k = keys(&["a", "b", "c", "d"]);
        assert_eq!(records("a\t1\nc\t3\nd\t4\n", &k, 1), [Some("1"), None, Some("3"), Some("4")]);
        assert_eq!(records("a\t1\nb\t2\nc\t3\n", &k, 1), [Some("1"), Some("2"), Some("3"), None]);
        assert_eq!(records("a\t1\nb\t2\nbb\t9\nc\t3\nd\t4\n", &k, 1), [Some("1"), None, Some("3"), Some("4")]);
        assert_eq!(records("a\t1\nb\t2\nc\t3\nd\t4\ne\t5\n", &k, 1), [Some("1"), Some("2"), Some("3"), None]);
        // In another order than the names: each is still its own.
        assert_eq!(records("b\t2\na\t1\n", &k[..2], 1), [Some("1"), Some("2")]);
    }

    #[test]
    fn free_text_columns() {
        assert!(free_text("mountpoint") && free_text("keylocation") && free_text("org.zfsbootmenu:active"));
        assert!(!free_text("name") && !free_text("keystatus") && !free_text("origin"));
    }
}
