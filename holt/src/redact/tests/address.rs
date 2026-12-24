use crate::redact::address::{Address, addresses, no_login, passwords, shown, taken_for_server};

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

/// A remote or a bucket has no login name and no server (third review of QA
/// 30), whatever its folder has in it: only the options of an rclone
/// remote's have a password, or a URL in one.
#[test]
fn what_is_in_a_remote() {
    for (repo, want) in [
        ("rclone:gdrive:backups/zelda@hyrule", &[][..]),
        ("RCLONE:zelda@hyrule:castle", &[]),
        ("b2:bucket:zelda@hyrule", &[]),
        ("gs:bucket:/a:b@c", &[]),
        ("rclone::local:/srv/a:b@c", &[]),
        ("rclone::sftp,host=hyrule,user=zelda,pass=:castle", &[]),
        (
            "rclone::sftp,host=hyrule,user=zelda,pass=Tr1f@0rce:/srv/a:b@c",
            &["Tr1f@0rce:/srv/a:b@c"],
        ),
        (
            "rclone::sftp,user=zelda,pass=Tr1f, 0rce@x,key_file_pass=w1sdom:castle",
            &["Tr1f, 0rce@x", "w1sdom"],
        ),
        (
            "rclone:nas,pass=\"Tr1f:\"\"0rce,x=y\",host=hyrule:a@b",
            &["Tr1f:\"\"0rce,x=y"],
        ),
        (
            ":http,url='https://zelda:Tr1f@0rce@hyrule/dav':a@b",
            &["Tr1f@0rce"],
        ),
        // A URL after the kind is one.
        ("b2:https://zelda:Tr1f@hyrule/castle", &["Tr1f"]),
        ("s3:zelda:Tr1f@hyrule/castle", &["Tr1f"]),
    ] {
        let found: Vec<_> = passwords(repo).iter().map(|&(a, e)| &repo[a..e]).collect();
        assert_eq!(found, want, "{repo}");
    }
    for repo in ["rest:hyrule:8000/x", "/srv/b2:x", ":a,b:c", "me:nas", "x"] {
        assert_eq!(no_login(repo), None, "{repo}");
    }
}

/// An address by itself as load's own lines have it: as an archiver reads
/// it, or without all that may be its password.
#[test]
fn an_address_in_loads_own_lines() {
    for (repo, want) in [
        (
            "rest:https://zelda:my p@ss w0rd@nas:8000/me@home",
            "rest:https://zelda:REDACTED@nas:8000/me@home",
        ),
        (
            "rest:https://zelda:p/w@nas/r",
            "rest:https://zelda:REDACTED@nas/r",
        ),
        // What can't be a server, or its port, is a part of the password.
        (
            "rest:https://zelda:p@s s/w@nas/r",
            "rest:https://zelda:REDACTED@nas/r",
        ),
        (
            "rest:https://zelda:p@ss:w/w@nas/r",
            "rest:https://zelda:REDACTED@nas/r",
        ),
        (
            "rest:https://zelda:p@/w@nas/r",
            "rest:https://zelda:REDACTED@nas/r",
        ),
        (
            "rest:https://zelda:p@ss/w@nas/r",
            "rest:https://zelda:REDACTED@ss/w@nas/r",
        ),
        (
            "sftp://zelda:p@[fd00::7]:22/w@r",
            "sftp://zelda:REDACTED@[fd00::7]:22/w@r",
        ),
        // A secret's key in it.
        ("rest:zelda:my pass=p@nas/r", "rest:zelda:REDACTED@nas/r"),
        (
            "rest:zelda:p w@nas:8000/r",
            "rest:zelda:REDACTED@nas:8000/r",
        ),
        // What restic takes for a folder has a server after its `@`.
        ("sftp:zelda:pw@nas:srv/r", "sftp:zelda:REDACTED@nas:srv/r"),
        ("rclone::smb,pass=p@ss:r", "rclone::smb,pass=REDACTED:r"),
        (
            "rest:https://nas:80x/r?password=p@ss",
            "rest:https://nas:REDACTED",
        ),
    ] {
        assert_eq!(shown(repo), want);
        assert_eq!(shown(want), want);
    }
    for repo in [
        "rest:https://nas:80/me@home",
        "sftp:nas:srv/me@home",
        "sftp:nas:/srv/me@home",
        "rclone:gdrive:backups/me@home",
        "/srv/me:x@home",
    ] {
        assert_eq!(shown(repo), repo);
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
