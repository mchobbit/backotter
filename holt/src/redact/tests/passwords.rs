use super::*;

/// The address's password hidden in each T, by its login name `zelda` and
/// its server `hyrule`, port 8000.
fn hidden(password: &str, t: &str) -> String {
    let mut p = Passwords::default();
    let name = |n: &str| vec![n.to_string()];
    p.add(name("zelda"), name("hyrule"), ":8000", password);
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
    p.add(name("zelda@lake"), name("hyrule"), "", "Tr1f:8131/0rce");
    assert_eq!(
        p.hide_all("lookup lake:Tr1f: no"),
        "lookup lake:REDACTED no"
    );
}
