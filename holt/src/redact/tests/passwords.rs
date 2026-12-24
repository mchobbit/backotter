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
        // An archiver's start of it, and all of it in the next line.
        (
            "parse \"https://zelda:Tr1f\": no\nretrying\nat zelda:Tr1f/0r ce@hyrule",
            "parse \"https://zelda:REDACTED\": no\nretrying\nat zelda:REDACTED@hyrule",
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
    // What an older log left of it, where that has a space after an `@`.
    for (t, want) in [
        (
            "at https://zelda:REDACTED@0r ce@hyrule:8000/x: no",
            "at https://zelda:REDACTED@hyrule:8000/x: no",
        ),
        (
            "at https://zelda:REDACTED@lake for zelda@hyrule",
            "at https://zelda:REDACTED@lake for zelda@hyrule",
        ),
    ] {
        assert_eq!(hidden("Tr1f@0r ce", t), want);
    }
}

/// A password is hidden wherever it is in a long text, which is looked
/// through a piece at a time: one we know, and one of a URL.
#[test]
fn a_password_anywhere_in_a_long_text() {
    let mut p = Passwords::default();
    let name = |n: &str| vec![n.to_string()];
    p.add(name("zelda"), name("hyrule"), "", &name("Tr1f 0rce"), false);
    for k in 16_320..16_390 {
        let said = |pw: &str, other: &str| {
            let said = format!("zelda:{pw}@hyrule/x: https://epona:{other}@castle/x: no");
            "y".repeat(k) + " é " + &said + &" é".repeat(6_000)
        };
        let t = said("Tr1f 0rce", "w1sdom");
        assert!(p.hide_all(&t) == said("REDACTED", "REDACTED"), "{k}");
    }
}

/// The time a text takes grows with its length, not with the square of that
/// (minutes for a log of 7 MB): as one, or as one line of a JSON document,
/// it takes no longer than in 16 parts, however fast the machine is.
#[test]
fn a_long_text_takes_no_longer_than_its_parts() {
    let mut p = Passwords::default();
    let name = |n: &str| vec![n.to_string()];
    p.add(name("zelda"), name("hyrule"), "", &name("REDACTED"), false);
    p.add(name("zelda"), name("hyrule"), "", &name("REDACTED"), true);
    for line in [
        "at //hyrule/x: no\n",
        "Get \\\"https://zelda:x@hyrule/x\\\": no\\n",
        "invalid URL escape \\\"%zz\\\"\\n",
    ] {
        let line = "y".repeat(1000) + " " + line;
        let (whole, part) = (line.repeat(1024), line.repeat(64));
        let time = |t: &str, n: usize| {
            let from = std::time::Instant::now();
            assert!((0..n).all(|_| !p.hide_all(t).is_empty()));
            from.elapsed()
        };
        let longer = || time(&whole, 1) > 3 * time(&part, 16);
        assert!(!(0..3).all(|_| longer()), "{}", &line[1000..]);
    }
}

/// A password among a remote's options, wherever that option is: to the
/// last of its words, or, if it isn't known, to what its address has after
/// it.  Nothing else goes.
#[test]
fn a_remotes_password_after_its_name() {
    let hidden = |password: &str, after: &str, t: &str| {
        let mut p = Passwords::default();
        p.add_given("pass=", &[password.to_string()], after);
        p.hide_all(t)
    };
    let password = "Tr1f 0r, ce@x!";
    for (t, want) in [
        (
            "at rclone::smb,pass=Tr1f 0r, ce@x!:castle: no such host",
            "at rclone::smb,pass=REDACTED:castle: no such host",
        ),
        (
            "at \":smb,pass='Tr1f 0r, ce@x!':castle\": no \":castle\"\nno :castle",
            "at \":smb,pass='REDACTED':castle\": no \":castle\"\nno :castle",
        ),
        // What a rule for any text left of it.
        (
            "at :smb,pass=<password> 0r, ce@x!:castle: no",
            "at :smb,pass=REDACTED:castle: no",
        ),
        (
            "{\"text\":\"at :smb,pass=Tr1f 0r, ce@x!:castle\\nno :castle\",\"at\":\":castle\"}",
            "{\"text\":\"at :smb,pass=REDACTED:castle\\nno :castle\",\"at\":\":castle\"}",
        ),
        (
            "pass: Tr1f 0r, x@ce!:castle, pass=, passes=Tr1f 0r",
            "pass: Tr1f 0r, x@ce!:castle, pass=, passes=Tr1f 0r",
        ),
    ] {
        for password in [password, "REDACTED"] {
            assert_eq!(hidden(password, ":castle", t), want);
            assert_eq!(hidden(password, ":castle", want), want);
        }
    }
    // With nothing after it.
    let t = "at \":smb,pass=Tr1f 0r, ce@x!\": no\nat :smb,pass=Tr1f 0r, ce@x!: no";
    let want = "at \":smb,pass=REDACTED\": no\nat :smb,pass=REDACTED";
    assert_eq!(hidden(password, "", t), format!("{want}: no"));
    assert_eq!(hidden("REDACTED", "", t), want);
    let t = "at \":smb,pass=<password> 0r, ce@x!\": no\nat :smb,pass=<password> 0r, ce@x!: no";
    assert_eq!(hidden(password, "", t), format!("{want}: no"));
    assert_eq!(hidden("REDACTED", "", t), want);
    // Nor where a rule for any text took that with it: not as it was given.
    let mut p = Passwords::default();
    p.add_given("pass=", &["<password>".to_string()], "");
    let t = "at :smb,pass=Tr1f:castle: no such host";
    assert_eq!(p.hide_all(t), t);
    // In quotes, which that rule ended at a space.
    p.add_given("pass=", &["REDACTED".to_string()], "\":castle");
    for (t, want) in [
        (
            "at :smb,pass=\"<password> 0r\":castle: no",
            "at :smb,pass=\"REDACTED\":castle: no",
        ),
        (
            "{\"at\":\":smb,pass=\\\"<password> 0r\\\":castle: no\"}",
            "{\"at\":\":smb,pass=\\\"REDACTED\\\":castle: no\"}",
        ),
    ] {
        assert_eq!(p.hide_all(t), want);
    }
    // One in an address, with a line's end or a quote in it; not the lines
    // from an address to what is after another's.
    let mut p = Passwords::default();
    p.add_given("rest:x://zelda:", &["REDACTED".to_string()], "@hyrule/x");
    let t = "at rest:x://zelda:Tr1f\n0r@hyrule/x, rest:x://zelda:Tr1f\"@hyrule/x";
    let want = "at rest:x://zelda:REDACTED@hyrule/x, rest:x://zelda:REDACTED@hyrule/x";
    assert_eq!(p.hide_all(t), want);
    let t = "--repo rest:x://zelda:80 --commit\nexit status: 1\nat x://zelda@hyrule/x";
    assert_eq!(p.hide_all(t), t);
    // What was hidden stays as it is.
    for t in [&*format!("{want}: no"), "at :smb,pass=<password> no: x:y"] {
        assert_eq!(hidden(password, "", t), t);
        assert_eq!(hidden(password, ":y", t), t);
    }
    assert_eq!(hidden("REDACTED", "", want), want);
}

/// An archiver takes a `#` in a password for the end of its URL, and names
/// no more of it: hidden up to there, if it isn't known only where Go says
/// that it can't parse that.
#[test]
fn a_password_cut_at_its_hash() {
    let parse = |url: &str, port: &str| {
        format!("parse \"https://{url}\": invalid port \"{port}\" after host")
    };
    for (t, want) in [
        (
            parse("zelda:Tr1f @: 0r", ": 0r"),
            parse("zelda:REDACTED", ":REDACTED"),
        ),
        (
            format!("{{\"text\":{:?}}}", parse("zelda:Tr1f @: 0r ", ": 0r ")),
            format!("{{\"text\":{:?}}}", parse("zelda:REDACTED", ":REDACTED")),
        ),
        (
            parse("zelda:Tr1f @: 0r#ce@hyrule:80OO/x", ":80OO"),
            parse("zelda:REDACTED@hyrule:80OO/x", ":80OO"),
        ),
        (
            "zelda: Tr1f, at \"https://zelda:Tr1f@lake/x\"".into(),
            "zelda: Tr1f, at \"https://zelda:REDACTED@lake/x\"".into(),
        ),
    ] {
        for password in ["Tr1f @: 0r#ce", "REDACTED"] {
            assert_eq!(hidden(password, &t), want);
            assert_eq!(hidden(password, &want), want);
        }
    }
    let t = "zelda:Tr1f @: 0r no, zelda: Tr1f: no, \"https://zelda: Tr1f \": no";
    let want = "zelda:REDACTED no, zelda: Tr1f: no, \"https://zelda:REDACTED\": no";
    assert_eq!(hidden("Tr1f @: 0r#ce", t), want);
    // The part of one that a rule left isn't its start.
    let t = "at zelda:x://lake:Tr1f 0r: no";
    assert_eq!(hidden("x://lake:REDACTED", t), t);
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
    // One that isn't known may begin with a sign, and have a quote in it
    // that doesn't close what the address began.
    for (t, want) in [
        (
            "Head \"https://zelda:!0r/x\": no",
            "Head \"https://zelda:REDACTED\": no",
        ),
        (
            "at `ftps://zelda:Tr1f\"0r/x`.\nat 'ftps://zelda:Tr`1f/x'",
            "at `ftps://zelda:REDACTED`.\nat 'ftps://zelda:REDACTED'",
        ),
        (
            "https://zelda:/x, https://zelda: no",
            "https://zelda:/x, https://zelda: no",
        ),
    ] {
        assert_eq!(hidden("REDACTED", t), want);
    }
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
