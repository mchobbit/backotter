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

    const MAIN: &str = include_str!("../../tests/data/release/TEST-ONLY-main.pub");
    const SPARE: &str = include_str!("../../tests/data/release/TEST-ONLY-spare.pub");

    fn key(file: &str) -> &str {
        file.lines().nth(1).unwrap()
    }

    /// What a release must not be built with: one key, one that can't be
    /// read, or a key of the tests.
    #[test]
    fn the_file_this_program_is_built_with() {
        parse(SHIPPED).map(|_| ()).unwrap();
        for test_key in [MAIN, SPARE] {
            assert!(!SHIPPED.contains(key(test_key)));
        }
    }

    #[test]
    fn the_file_s_form() {
        let (main, spare) = (key(MAIN), key(SPARE));
        assert!(parse("# none yet\n\n").unwrap().is_none());
        let good = format!("# two\nmain {main}\nspare {spare}\n");
        assert!(parse(&good).unwrap().is_some());
        for (text, why) in [
            (format!("main {main}\n"), "only one key"),
            (format!("spare {spare}\n"), "only one key"),
            (format!("main {main}\nspare {main}\n"), "the same"),
            (format!("{good}main {spare}\n"), "two main keys"),
            (format!("{good}third {spare}\n"), "isn't `main KEY`"),
            (format!("{main}\n"), "isn't `main KEY`"),
            (
                format!("main {}\nspare {spare}\n", &main[1..]),
                "the main key",
            ),
            (format!("main {main} \nspare {spare}\n"), "the main key"),
            (format!("main\nspare {spare}\n"), "the main key"),
        ] {
            let e = parse(&text).err().unwrap_or_default();
            assert!(e.contains(why), "{text:?}: {e:?}");
        }
    }

    /// A post-quantum key needs no change here: the library's own example.
    #[test]
    fn a_post_quantum_key() {
        const SIGNED: &str =
            include_str!("../../vendor/minisign-verify/src/testvectors/slh-dsa-sha2-128s.minisig");
        let text = format!(
            "main {}\nspare U0wBI0VniavN7yAhIiMkJSYnKCkqKywtLi+ZDOYph5KxKIRqjko6aJVM\n",
            key(MAIN)
        );
        let keys = parse(&text).unwrap().unwrap();
        assert_eq!(signed_by(&keys, b"test", SIGNED), Some("spare"));
        assert_eq!(signed_by(&keys, b"Test", SIGNED), None);
    }
}
