use crate::redact::address::{Address, addresses, taken_for_server};

/// REPO's address each way it is read, as LOGIN|PASSWORD|SERVER|PORT|FOLDER,
/// with `-` for no password.
fn read(repo: &str) -> Vec<String> {
    let parts = |a: &Address<'_>| {
        [
            a.user,
            a.password.unwrap_or("-"),
            a.server,
            a.port,
            a.folder,
        ]
        .join("|")
    };
    addresses(repo).iter().map(parts).collect()
}

/// What is what in an address (`redact::address`, second review of QA 30),
/// typed right or wrong.
#[test]
fn what_is_what_in_an_address() {
    for (repo, want) in [
        (
            "rest:https://zelda:Tr1f@hyrule:8000/castle/",
            &["zelda|Tr1f|hyrule|:8000|/castle"][..],
        ),
        ("sftp://zelda@hyrule/srv", &["zelda|-|hyrule||/srv"]),
        ("sftp:zelda@hyrule:srv", &["zelda|-|hyrule|:|srv"]),
        ("rest:http://hyrule:8000/", &["|-|hyrule|:8000|"]),
        (
            "sftp://[fe80::1%eth0]:2222/a",
            &["|-|fe80::1%eth0|:2222|/a"],
        ),
        // A port, however wrong: no `@` after it.
        ("rest:https://nas:80OO/castle", &["|-|nas|:80OO|/castle"]),
        // The folder begins right after the `:`, or it can't be told.
        ("sftp:nas:/srv/me@home", &["|-|nas|:|/srv/me@home"]),
        (
            "sftp:nas:srv/me@home",
            &["nas|srv/me|home||", "|-|nas|:|srv/me@home"],
        ),
        ("rest:http://[fd00::7]:80/a@b", &["|-|fd00::7|:80|/a@b"]),
        (
            "rest:https://nas:80/a@b",
            &["nas|80/a|b||", "|-|nas|:80|/a@b"],
        ),
        (
            "rest:https://zelda:Tr1f@nas/a@b",
            &["zelda|Tr1f@nas/a|b||", "zelda|Tr1f|nas||/a@b"],
        ),
        // Not a port: a password.
        ("rest:https://zelda:80x/a@b", &["zelda|80x/a|b||"]),
        (
            "zelda:Tr1f://0rce@hyrule:/castle",
            &[
                "0rce|-|hyrule|:|/castle",
                "zelda|Tr1f://0rce|hyrule|:|/castle",
            ],
        ),
    ] {
        assert_eq!(read(repo), want, "{repo}");
    }
    // Whatever is before the `://`, and with that mistyped or forgotten.
    for start in [
        "rest:https://",
        "REST:HTTPS://",
        "s3:https://",
        "ftp://",
        "res:https://",
        "restic:https://",
        "rest::https://",
        "rest: https://",
        "webdav:https://",
        "rest:https:/",
        "rest:https:",
        "https//",
        "https:///",
        "rest:",
        "sftp:/",
        "",
    ] {
        let repo = format!("{start}zelda:Tr1f/0rce@hyrule/castle");
        assert_eq!(read(&repo), ["zelda|Tr1f/0rce|hyrule||/castle"], "{repo}");
    }
    for repo in [
        "/srv/a:b@c",
        "~/a:b@c",
        "./a:b@c",
        "local:/srv/a:b@c",
        "castle",
        "srv/castle",
        "vda=x:y@z",
        "me:nas",
        "my disk:80@x",
        "",
    ] {
        assert!(read(repo).is_empty(), "{repo}: {:?}", read(repo));
    }
}

/// An archiver ends a password at the last `@` before the first `/`, `?` or
/// `#`, wherever that is.
#[test]
fn a_part_of_a_password_taken_for_the_server() {
    for (password, part) in [
        ("p@ss/w0rd", Some("ss/w0rd")),
        ("p@s@s?w0/rd", Some("s?w0/rd")),
        ("p@/w0rd", Some("/w0rd")),
        ("p@ssw0rd", None),
        ("pa/ss@w0rd", None),
        ("passw0rd", None),
    ] {
        assert_eq!(taken_for_server(password), part, "{password}");
    }
}
