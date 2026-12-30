use super::super::{Edge, Kind, kind_key, redact};

/// Whether EDGE lets the part of TEXT in brackets match.
fn fits(edge: Edge, text: &str) -> bool {
    let (before, rest) = text.split_once('[').unwrap();
    let (found, after) = rest.split_once(']').unwrap();
    let whole = [before, found, after].concat();
    edge.fits(whole.as_bytes(), before.len(), found.len())
}

/// Whether each of TEXTS, with a ` | ` between two, fits EDGE.
fn check(edge: Edge, want: bool, texts: &str) {
    for text in texts.split(" | ") {
        assert_eq!(fits(edge, text), want, "{edge:?}: {text}");
    }
}

#[test]
fn an_edge_fits_by_what_is_around_the_match() {
    check(Edge::Any, true, "[id] | a[id]b | 1[id]2");

    // (A letter that isn't ASCII is none to an edge.)
    check(Edge::Word, true, "[nas] | -[nas]_ | ä[nas]ä | /[nas].org");
    check(Edge::Word, false, "a[nas] | [nas]a | Z[nas] | [nas]0");

    check(Edge::Hex, true, "[0229] | 0x[0229] | [0229]-01 | g[0229]G");
    check(Edge::Hex, false, "11[0229] | f[0229] | [0229]F | [0229]0");

    check(Edge::Right, true, "[/a.key] | /etc[/a.key] | [/a.key].b");
    check(Edge::Right, false, "[/a.key]s | [/a.key]2");

    check(Edge::Left, true, "[S62X] | DISK-[S62X]p2");
    check(Edge::Left, false, "p[S62X] | 2[S62X]");

    check(Edge::List, true, "[nas], | not [nas], not hyrule");
    check(Edge::List, false, "[nas] | [nas]. | [nas] , | a[nas],");

    // The match starts with the text that says it is a name: before that
    // anything may be.
    let names = "a[//nas]/srv | [//nas]. | [//nas]- b | [//nas]_ | [//nas]--a | [//nas].ä";
    check(Edge::Name, true, names);
    let longer = "[//nas].org | [//nas]-2 | [//nas]_b | [//nas]s | [//nas]0";
    check(Edge::Name, false, longer);
    check(Edge::Name, false, "[user=zelda]@nas");
}

#[test]
fn a_login_fits_by_which_side_the_match_is() {
    // A login name.
    check(Edge::Login, true, r"[zelda]@nas | /[zelda]@ | \n[zelda]@");
    check(Edge::Login, false, "[zelda] | [zelda]: | a[zelda]@nas");

    // A server after one, or after a hidden password.  (À ends in the byte
    // 0x80, the lowest that isn't ASCII.)
    let logins = "zelda[@nas] | Z[@nas]:/ | 7[@nas] | À[@nas] | <password>[@nas]";
    check(Edge::Login, true, logins);
    check(Edge::Login, true, "_[@a] | -[@a] | .[@a] | +[@a] | %[@a]");
    // With its `/` it is still a server after a login name.
    check(Edge::Login, true, "a[@nas]. | a[@nas]. b | a[@nas/]");
    let longer = "a[@nas]s | a[@nas].org | a[@nas]-2 | a[@nas]_b";
    check(Edge::Login, false, longer);
    let subvolumes = r"[@home] | a [@home] | =[@home] | ,[@home] | /[@home] | [@home/]";
    check(Edge::Login, false, subvolumes);
    check(Edge::Login, false, r"\n[@home] | \u003c[@home]");

    // A server before a path, at the start of one.
    let servers = r"[nas:/] | a [nas:/]srv | -[nas:/]srv | \n[nas:/]";
    check(Edge::Login, true, servers);
    let folders = "a[nas:/] | 1[nas:/] | /[data:/]data | @[nas:/]";
    check(Edge::Login, false, folders);
}

/// The letter that ends a JSON string's escape is no part of the next word.
#[test]
fn an_escape_is_no_part_of_a_word() {
    for edge in [Edge::Word, Edge::Hex, Edge::Left] {
        let escapes = r"\n[02] | a\r[02] | \t[02] | \u003c[02] | a\u00Ea[02]";
        check(edge, true, escapes);
        // What only looks like one: another letter, no backslash, too few
        // digits or too many.
        let words = r"\a[02] | \03c[02] | a\u03c[02] | \u0003c[02] | \x003c[02] | au003c[02]";
        check(edge, false, words);
        // Not a hex digit, in each of the four places.
        check(edge, false, r"\ug03c[02] | \u0g3c[02] | \u00gc[02]");
    }
    check(Edge::Word, false, r"\u003g[02] | n[02] | /n[02] | \xt[02]");
}

/// The summary prints the originals, on the terminal, of some kinds only.
#[test]
fn a_kind_has_a_name_and_is_shown_or_not() {
    assert!(Kind::ALL.is_sorted_by(|a, b| a < b));
    let all = "Hostname MachineId Uuid Serial Label User KeyFile Mac Address Id Secret";
    assert_eq!(Kind::ALL.map(|kind| format!("{kind:?}")).join(" "), all);
    let names = |shown: bool| {
        let kinds = Kind::ALL.into_iter().filter(|kind| kind.shown() == shown);
        kinds.map(Kind::plural).collect::<Vec<_>>().join("; ")
    };
    assert_eq!(
        names(true),
        "hostnames; serial numbers and WWIDs; labels; user names; key-file paths; \
         e-mail and IP addresses; repositories and password-file paths"
    );
    assert_eq!(
        names(false),
        "machine-ids; UUIDs and GUIDs; MAC addresses; other identifiers (ZFS GUIDs, \
         hostids, disk signatures, FAT/NTFS serials, DUIDs)"
    );
}

#[test]
fn a_kind_has_keys_of_its_own() {
    for (of, keys) in [
        (Kind::Hostname, "hostname creation_host homehost nodename"),
        (Kind::Serial, "serial wwid serial_number wwn"),
        (Kind::Label, "label partlabel volume_label fs_label"),
        (Kind::Label, "boot_sector_label"),
        (Kind::User, "mailaddr mailfrom"),
    ] {
        for key in keys.split(' ') {
            let kinds = Kind::ALL.into_iter().filter(|&kind| kind_key(kind, key));
            assert_eq!(kinds.collect::<Vec<_>>(), [of], "{key}");
        }
    }
    for key in ["", "name", "Label", "uuid", "machine_id", "hostid"] {
        assert!(!Kind::ALL.iter().any(|&kind| kind_key(kind, key)), "{key}");
    }
    // `redact` hides what a dump has under such a key.
    let dump = crate::json::parse(r#"{"hostname": "hyrule"}"#).unwrap();
    assert!(!redact(&dump).0.compact().contains("hyrule"));
}
