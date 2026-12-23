use super::*;

/// The address's password hidden in each T, by its login name `zelda` and
/// its server `hyrule`, port 8000.
fn hidden(password: &str, t: &str) -> String {
    let mut p = Passwords::default();
    let name = |n: &str| vec![n.to_string()];
    p.add(
        name("zelda"),
        name("hyrule"),
        ":8000",
        &name(password),
        false,
    );
    p.hide_all(t)
}

/// A password with a `/` and a space in it, wherever it stands (review of
/// QA 30): up to its server's `@`, in quotes or out of them, or its start,
/// where a URL's server or an argument ends.  Nothing else goes.
#[test]
fn a_repositorys_password_where_it_stands() {
    for (t, want) in [
        (
            "at https://zelda:Tr1f/0r ce@hyrule:8000/x, zelda:Tr1f/0r ce@hyrule",
            "at https://zelda:REDACTED@hyrule:8000/x, zelda:REDACTED@hyrule",
        ),
        (
            "parse \"https://zelda:Tr1f/0r%20ce@hyrule/\": invalid port \":Tr1f\" after",
            "parse \"https://zelda:REDACTED@hyrule/\": invalid port \":REDACTED\" after",
        ),
        (
            "\"--repo=rest:zelda:Tr1f/0r\", Head https://zelda:Tr1f",
            "\"--repo=rest:zelda:REDACTED\", Head https://zelda:REDACTED",
        ),
        (
            "zelda: not found, griselda:x@hyrule, zelda:x@lake, port 8131",
            "zelda: not found, griselda:x@hyrule, zelda:x@lake, port 8131",
        ),
        (
            "rest:https://hyrule:8000/x zelda@hyrule:8000",
            "rest:https://hyrule:8000/x zelda@hyrule:8000",
        ),
    ] {
        assert_eq!(hidden("Tr1f/0r ce", t), want);
        assert_eq!(hidden("Tr1f/0r ce", want), want);
    }
    // All of it where it stands as it is, or quoted, though a part of it
    // looks like its end; one that isn't known, with a `://` in it too.
    let password = "Tr1f@hyrule/x \"0r\nce";
    let t = format!("https://zelda:{password}@hyrule/x");
    for t in [
        t.clone(),
        format!("{t:?}"),
        format!("{:?}", format!("{t:?}")),
    ] {
        let left = hidden(password, &t);
        assert!(left.contains("zelda:REDACTED@hyrule/x"), "{left}");
        assert!(!left.contains("0r") && !left.contains("ce"), "{left}");
    }
    assert_eq!(
        hidden(
            "REDACTED",
            "at zelda:Tr1f ://0rce@hyrule, zelda: https://x@hyrule"
        ),
        "at zelda:REDACTED@hyrule, zelda: https://x@hyrule"
    );
}

/// An archiver that reads `p@ss/w0rd` as the password `p`, the server `ss`
/// and a folder names those: hidden too, but the server's name alone only
/// where the password is known.  Another address with an `@` stays.
#[test]
fn a_part_of_a_password_as_the_server() {
    let hidden = |part: &str, t: &str| {
        let mut p = Passwords::default();
        let name = |n: &str| vec![n.to_string()];
        p.add(name("zelda"), name("hyrule"), "", &name(part), true);
        p.hide_all(t)
    };
    let get = |url: &str, server: &str| {
        format!(
            "Get \"https://{url}@hyrule/castle/config\": dial tcp: lookup {server} no such host"
        )
    };
    let said = get("ss/w0rd", "ss:");
    assert_eq!(hidden("ss/w0rd", &said), get("REDACTED", "REDACTED"));
    assert_eq!(hidden("REDACTED", &said), get("REDACTED", "ss:"));
    for t in [
        "https://zelda@hyrule/castle, https://epona@hyrule/castle: no",
        "https://hyrule/a@b, sftp://zelda@hyrule:22/a@b lookup hyrule: no",
        "https://zelda:REDACTED@hyrule/castle",
    ] {
        assert_eq!(hidden("ss/w0rd", t), t);
        assert_eq!(hidden("REDACTED", t), t);
    }
}

/// Digits, up to where a URL's server ends, were a port to the archiver
/// and ssh, and the login name the server; so may be any port but a common
/// one and the server's own, for a password that was `REDACTED` when the
/// run was recorded.
#[test]
fn a_passwords_digits_as_a_port() {
    let t = "https://zelda:8131/ host zelda port 8131: no; address 8131: invalid port; \
             tcp 192.0.2.7:8131: no; Bad port '8131'";
    let want = "https://zelda:REDACTED host zelda port REDACTED: no; address REDACTED: invalid port; \
                tcp 192.0.2.7:REDACTED: no; Bad port 'REDACTED'";
    let kept = "host hyrule port 22: no; tcp 192.0.2.7:8000: no; [fd00::7]:443, at 12:8131";
    for password in ["8131/0rce", "REDACTED"] {
        assert_eq!(hidden(password, t), want);
        assert_eq!(hidden(password, kept), kept);
    }
    let other = "host zelda port 81311, port 8132";
    assert_eq!(hidden("8131/0rce", other), other);
    // Go before 1.26 has the server up to the last `:`.
    let t = "lookup zelda:Tr1f, tcp 192.0.2.7:8131: no; host zelda:Tr1f port 8131, port 22";
    let want = "lookup zelda:REDACTED tcp 192.0.2.7:REDACTED: no; host zelda:REDACTED port REDACTED, port 22";
    assert_eq!(hidden("Tr1f:8131/0rce", t), want);
    // Of an email address, the server is what is after its `@`.
    let mut p = Passwords::default();
    let name = |n: &str| vec![n.to_string()];
    let password = name("Tr1f:8131/0rce");
    p.add(name("zelda@lake"), name("hyrule"), "", &password, false);
    assert_eq!(
        p.hide_all("lookup lake:Tr1f: no"),
        "lookup lake:REDACTED no"
    );
}
