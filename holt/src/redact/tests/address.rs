use crate::json::Value;
use crate::redact::address::{Known, is_hidden, is_plain_sftp, item, refused, shown};

/// MARKED without its brackets, and with `REDACTED` for each `[PASSWORD]`.
fn plain_and_hidden(marked: &str) -> (String, String) {
    let hidden = marked.split(']').map(|part| match part.split_once('[') {
        Some((before, _)) => format!("{before}REDACTED"),
        None => part.to_string(),
    });
    (marked.replace(['[', ']'], ""), hidden.collect())
}

/// In brackets: from `pass` or `secret` in an item's name to its value.
#[test]
fn an_item_has_a_name_and_a_value() {
    // (İ, here and below: it has more bytes in lower case, which would move the places.)
    let items = "[pass=]x İ,[PassWord2=]x,y my_[secret_1=]x [pass_secret=]x [secret_pass=]x \
                 [pass_pass=]é [secret=]a,pass=b pass,a=b,[secret=]c a,[pass=],b [pass=]=";
    for marked in items.split(' ') {
        let text = marked.replace(['[', ']'], "");
        let want = marked.find('[').zip(marked.find(']').map(|end| end - 1));
        assert_eq!(item(&text), want, "{text}");
    }
    let none = "pass= a=b,pass a_pass,b=c pass:x pass-word=x passé=x pas=x secre=x";
    assert_eq!(none.split(' ').find(|text| item(text).is_some()), None);
}

/// What an address load knows is shown as (QA 30): its login name, server and
/// folder stay, but for a folder with an `@` after a port.
#[test]
fn a_password_is_hidden_to_the_last_at() {
    let addresses = [
        "zelda:[pw]@nas:r İ:[]@nas:r sftp:zelda:[pw]@nas:/r ssh:zelda:[pw]@nas",
        "rest:s3:HTTP:zelda:[pw]@nas https:/zelda:[pw]@nas/r zelda:[a:b]@nas:r",
        "rest:https://zelda:[a/b@c#d]@nas:80/r https://zelda:[/pw]@nas/r",
        // A URL has a login name after any kind, and after a folder's name.
        "opendal:sftp://zelda:[pw]@nas/r gs:a@b:https://zelda:[pw]@nas/r /srv://zelda:[pw]@nas/r",
        // A URL with no login name.  A login name that starts as the kind `local` does.
        "/İ://:[pw]@nas/r localzelda:[pw]@nas:r",
        // A `://` in the password.
        "zelda:[p://w]@nas:r zelda@x:[//p]@nas s3:http://zelda:[a://b]@nas/r",
        // Maybe a password.
        "https://nas:[80/me]@home sftp://nas:[22/srv/me]@home sftp://zelda:[22/w]@nas/r",
        // An item's is to the end, and so is all from a `:` before the item.
        "rclone::sftp,pass=[a@c:r] rest:https://nas/r?password=[p@w]",
        "zelda:[a,pass=b@nas:r] zelda,pass=[a:b@nas:r] zelda:[pw@nas:r?secret=x]",
    ];
    for address in addresses.into_iter().flat_map(str::split_whitespace) {
        let (repo, hidden) = plain_and_hidden(address);
        assert_eq!(shown(&repo), hidden);
        assert_eq!(shown(&hidden), hidden);
        assert!(is_hidden(&hidden) && !is_hidden(&repo), "{repo}");
    }
}

#[test]
fn an_address_without_a_password_is_shown_whole() {
    for kind in "local rclone b2 opendal swift azure GS rest:gs".split(' ') {
        let folder = format!("{kind}:bucket:me@home");
        assert_eq!(shown(&folder), folder);
    }
    let plain = "sftp://zelda@nas:22/me@home sftp://root@nas/r:a@b sftp://z@[fd00::7]/me@home";
    assert_eq!(plain.split(' ').find(|repo| !is_plain_sftp(repo)), None);
    let repos = "nas:r z@nas:r sftp:nas:/a:b@home /r//a:b@home ./a:b@home rest:https://z@nas:80/r";
    for repo in plain.split(' ').chain(repos.split(' ')) {
        assert_eq!(shown(repo), repo);
    }
    // (The last two have no login name: `parse` gives root then.)
    let others = "sftp:z@nas:/r sftp://z:p@a/r sftp://z@a sftp://root/r sftp://a/sftp://root@a";
    assert_eq!(others.split(' ').find(|repo| is_plain_sftp(repo)), None);
}

#[test]
fn redacted_is_a_password_only_as_a_value() {
    let hidden = "REDACTED|\"'REDACTED'|a:'REDACTED' b|REDACTED1=REDACTED";
    assert_eq!(hidden.split('|').find(|repo| !is_hidden(repo)), None);
    let others = "|REDACTED1|a:REDACTEDé|a: REDACTED|'a'REDACTED|a:redacted";
    assert_eq!(others.split('|').find(|repo| is_hidden(repo)), None);
}

#[test]
fn a_refused_argument_is_a_flags_name_or_a_layout() {
    let kept = ["--", "--no-such", "-p", "l.json", "/srv/a=b.json"];
    assert_eq!(kept.map(refused), kept);
    let values = ["--repo=a=b.json", "-p="].map(refused);
    assert_eq!(values, ["--repo=REDACTED", "-p=REDACTED"]);
    // (`.json` is a name with no extension, -é three bytes.)
    let others = " ab a- - -pw -é --Repo --pw1 a@b.json a:b.json a.JSON .json a=b";
    assert_eq!(others.split(' ').find(|a| refused(a) != "REDACTED"), None);
}

/// Arguments, and what a run of them may say.
#[test]
fn a_runs_passwords_are_hidden_where_they_are_quoted() {
    for (args, said) in [
        ("--repo zelda:-p=w@nas", ":[-p=w]@nas, -p=w"),
        ("--repo=https://zelda:p=w@nas", ":[p=w]@"),
        ("-rrest:https://zelda:pw@nas", "rest:https://zelda:[pw]@"),
        // (No value starts at the third byte, inside the é: all of it is one.)
        ("-é:pw@nas", ":[pw]@"),
        // The flag is no part of the address: these have no password.
        ("--repo=sftp://z@nas/r:a@b -rsftp://z@nas/r:a@b", ":a@b"),
        // The kind is left out.
        ("x:https://z:a:b@nas", "https://z:[a:b]@nas, :[b]@, :a@"),
        // Go's cut at a `#`, in JSON too.
        ("zelda:p#w#@nas", r#"":[p]", \":[p]\", :[p#w#]@, :p"#),
        ("zelda:it's'@nas", r"'a:[it'\''s'\'']@', :[it'\''s'\'']@"),
        ("x,Pass=a#b", "x,Pass=[a#b]: no, pass=a#b"),
        // An item after the `:`: without the `:`, only the item's value.
        ("zelda:a,pass=b@nas", ":[a,pass=b@nas], a,pass=[b@nas]"),
        // In the order given: the short one first would leave a `b`.
        ("x,pass=ab x,pass=a", "pass=[ab] pass=[a]"),
        // Empty passwords, and a key file's name.
        ("zelda:@nas zelda:#w@nas", r#"zelda:@nas "zelda:""#),
        ("--key-file secret=/k zelda:pw@nas", "secret=/k :[pw]@"),
        ("--key-file=/k zelda:pw@nas", ":[pw]@"),
        ("secret=/k --key-file", "secret=[/k]"),
    ] {
        let args: Vec<_> = args.split(' ').map(String::from).collect();
        let (said, hidden) = plain_and_hidden(said);
        assert_eq!(Known::of(&args).hide(&said), hidden, "{args:?}");
    }

    // A string in a string, three deep.
    let forms = [r#"zelda:a"b'\@nas"#, r#"zelda:a"b'\''\@nas"#].map(String::from);
    let known = Known::of(&forms[..1]);
    for mut said in forms {
        for _ in 0..4 {
            assert!(known.hide(&said).contains("zelda:REDACTED@nas"), "{said}");
            said = Value::Str(said).compact();
        }
        assert_eq!(known.hide(&said), said);
    }
}
