//! The two public keys that a release's list may be signed with, read from
//! `backup/release-keys` when this program is built.  Nothing else gives,
//! changes or skips a key: no option, setting or environment variable.  A
//! build without them takes no release.

use minisign_verify::{PublicKey, Signature};

/// This build's keys, as text: `main KEY` and `spare KEY`.
pub const SHIPPED: &str = include_str!("../../release-keys");

const NAMES: [&str; 2] = ["main", "spare"];

/// The main key, then the spare.
pub struct Keys([PublicKey; 2]);

/// TEXT's keys, a line for each: `main KEY` and `spare KEY`, in either order.
/// Empty lines and those that start with `#` don't count.  None when TEXT
/// holds no key yet.
///
/// # Errors
///
/// It isn't one main key and one spare that differ.
pub fn parse(text: &str) -> Result<Option<Keys>, String> {
    // autorewritten
    let (mut main, mut spare) = (None, None);
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, key) = line.split_once(' ').unwrap_or((line, ""));
        let slot = match name {
            "main" => &mut main,
            "spare" => &mut spare,
            _ => return Err(format!("{line:?} isn't `main KEY` or `spare KEY`")),
        };
        let key = PublicKey::from_base64(key).map_err(|e| format!("the {name} key: {e}"))?;
        if slot.replace(key).is_some() {
            return Err(format!("two {name} keys"));
        }
    }
    match (main, spare) {
        (None, None) => Ok(None),
        (Some(main), Some(spare)) if main == spare => {
            Err("the main key and the spare are the same".into())
        }
        (Some(main), Some(spare)) => Ok(Some(Keys([main, spare]))),
        _ => Err("only one key".into()),
    }
}

/// Which of KEYS made SIGNATURE (the text of a `.minisig` file) over BYTES:
/// `main` or `spare`; None: neither did, or it's a legacy signature.
pub fn signed_by(keys: &Keys, bytes: &[u8], signature: &str) -> Option<&'static str> {
    // DECISION(release-key-kind): the keys are Ed25519, which every minisign can check; a
    // post-quantum (SLH-DSA) key also works in backup/release-keys. Alternative: SLH-DSA from the
    // start. Default, not asked.
    let signature = Signature::decode(signature).ok()?;
    // `false` refuses a legacy signature, made over the bytes and not their hash: a newer
    // minisign makes one only when told to (`-l`), so no release needs it.
    let made = |key: &PublicKey| key.verify(bytes, &signature, false).is_ok();
    keys.0.iter().position(made).map(|i| NAMES[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! data {
        ($file:literal) => {
            include_str!(concat!("../../tests/data/release/", $file))
        };
    }

    /// The library's own post-quantum example: a key, and its signature of `test`.
    const PQ_KEY: &str = "U0wBI0VniavN7yAhIiMkJSYnKCkqKywtLi+ZDOYph5KxKIRqjko6aJVM";
    const PQ_SIGNED: &str =
        include_str!("../../vendor/minisign-verify/src/testvectors/slh-dsa-sha2-128s.minisig");

    /// TEXT with the test keys for `<main>`, `<spare>` and `<pq>`.
    fn fill(text: &str) -> String {
        let key = |file: &'static str| file.lines().nth(1).unwrap();
        text.replace("<main>", key(data!("TEST-ONLY-main.pub")))
            .replace("<spare>", key(data!("TEST-ONLY-spare.pub")))
            .replace("<pq>", PQ_KEY)
    }

    fn keys(text: &str) -> Keys {
        parse(&fill(text)).unwrap().unwrap()
    }

    /// What a release must not be built with: a file that `parse` refuses, or
    /// a key of the tests.
    #[test]
    fn the_file_this_program_is_built_with() {
        assert_eq!(parse(SHIPPED).err(), None);
        for key in ["<main>", "<spare>", "<pq>"] {
            assert!(!SHIPPED.contains(&fill(key)), "{key}");
        }
    }

    #[test]
    fn a_file_that_is_taken() {
        for (text, has_keys) in [
            ("", false),
            ("# none yet\n\n\r\n#main <main>", false),
            ("# two\r\nspare <spare>\r\n\r\nmain <main>", true),
        ] {
            let taken = parse(&fill(text)).map(|keys| keys.is_some());
            assert_eq!(taken, Ok(has_keys), "{text:?}");
        }
    }

    /// Where a text has several faults, the first bad line is named, and in it
    /// the name comes before the key, and the key before a second of its name.
    #[test]
    fn a_file_that_is_refused() {
        // autorewritten
        const MAIN: &str = "the main key: Invalid encoding in minisign data";
        const SPARE: &str = "the spare key: Invalid encoding in minisign data";
        const UNKNOWN: &str =
            "the main key: This signature algorithm is not supported by this implementation";
        const SAME: &str = "the main key and the spare are the same";
        const X: &str = "\"x\" isn't `main KEY` or `spare KEY`";
        let unknown = format!("main {}", "A".repeat(56));
        for (text, why) in [
            ("main <main>", "only one key"),
            ("spare <spare>", "only one key"),
            ("main <main>\nspare <main>", SAME),
            ("main", MAIN),
            ("main <main> ", MAIN),
            ("main <main>=", MAIN),
            ("main  <main>", MAIN),
            ("main <main>\nspare <spare>\r", SPARE),
            (&unknown, UNKNOWN),
            ("main <main>\nmain <main>\nx", "two main keys"),
            ("main <main>\nspare <main>\nspare <spare>", "two spare keys"),
            ("main <main>\nmain x", MAIN),
            ("main x\nx", MAIN),
            ("x\nmain x", X),
            ("main <main>\nspare <main>\nx", X),
        ] {
            assert_eq!(parse(&fill(text)).err().as_deref(), Some(why), "{text:?}");
        }
        for line in [
            "<main>",
            "Main <main>",
            "mainly <main>",
            " main <main>",
            "main\t<main>",
            " # note",
            " ",
            "\u{feff}main <main>",
        ] {
            let line = fill(line);
            let why = format!("{line:?} isn't `main KEY` or `spare KEY`");
            assert_eq!(parse(&line).err(), Some(why));
        }
    }

    #[test]
    fn who_signed() {
        // autorewritten
        let r8 = data!("r8.json");
        let by_main = data!("r8.json.minisig");
        let by_spare = data!("r8.spare.minisig");
        let stranger = data!("r8.stranger.minisig");
        let legacy = data!("r8.legacy.minisig");
        let crlf = by_main.replace('\n', "\r\n");
        let shifted = format!("\n{by_main}");
        let renamed = by_main.replacen("untrusted", "x", 1);
        let longer = format!("{by_main}x\n");
        let usual = keys("main <main>\nspare <spare>");
        let swapped = keys("spare <main>\nmain <spare>");
        let with_pq = keys("main <main>\nspare <pq>");
        for (case, keys, bytes, signature, who) in [
            ("main", &usual, r8, by_main, Some("main")),
            ("spare", &usual, r8, by_spare, Some("spare")),
            ("swapped", &swapped, r8, by_main, Some("spare")),
            ("CRLF", &usual, r8, &crlf, Some("main")),
            ("another first line", &usual, r8, &renamed, Some("main")),
            ("a line after the last", &usual, r8, &longer, Some("main")),
            ("an empty line first", &usual, r8, &shifted, None),
            ("empty", &usual, r8, "", None),
            ("stranger", &usual, r8, stranger, None),
            ("legacy", &usual, r8, legacy, None),
            ("another list", &usual, data!("r7.json"), by_main, None),
            ("a byte more", &usual, &format!("{r8}\n"), by_main, None),
            ("no bytes", &usual, "", by_main, None),
            ("post-quantum", &with_pq, "test", PQ_SIGNED, Some("spare")),
            ("post-quantum, altered", &with_pq, "Test", PQ_SIGNED, None),
        ] {
            assert_eq!(signed_by(keys, bytes.as_bytes(), signature), who, "{case}");
        }
    }

    /// Nothing after a signature's first line, an untrusted comment, can be
    /// changed or cut off, but for line ends.
    #[test]
    fn a_damaged_signature() {
        // autorewritten
        let keys = keys("main <main>\nspare <spare>");
        let whole = data!("r8.json.minisig").trim_end();
        let who = |signature: &str| signed_by(&keys, data!("r8.json").as_bytes(), signature);
        assert_eq!(who(whole), Some("main"));
        for i in whole.find('\n').unwrap()..whole.len() {
            let (before, after) = (&whole[..i], &whole[i + 1..]);
            let other = if &whole[i..=i] == "A" { "B" } else { "A" };
            assert_eq!(who(before), None, "cut to {i} bytes");
            assert_eq!(who(&format!("{before}{other}{after}")), None, "byte {i}");
        }
    }
}
