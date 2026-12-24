use crate::redact::address::shown;

/// What an address load knows is shown as (QA 30): its login name, server
/// and folder stay, but for a folder with an `@` after a port.
#[test]
fn an_address_is_shown() {
    for (repo, want) in [
        (
            "rest:https://zelda:a/b@c#d@nas:80/r",
            "rest:https://zelda:REDACTED@nas:80/r",
        ),
        ("sftp:zelda:pw@nas:/r", "sftp:zelda:REDACTED@nas:/r"),
        ("zelda:pw@nas:r", "zelda:REDACTED@nas:r"),
        ("https:/zelda:pw@nas/r", "https:/zelda:REDACTED@nas/r"),
        (
            "rclone::sftp,host=nas,pass=a b@c:r",
            "rclone::sftp,host=nas,pass=REDACTED",
        ),
        (
            "rest:https://nas/r?password=p@w",
            "rest:https://nas/r?password=REDACTED",
        ),
        ("sftp://zelda:p/w@nas/r", "sftp://zelda:REDACTED@nas/r"),
        ("sftp://zelda:22/w@nas/r", "sftp://zelda:REDACTED@nas/r"),
        // Maybe a password.
        ("https://nas:80/me@home", "https://nas:REDACTED@home"),
    ] {
        assert_eq!(shown(repo), want);
        assert_eq!(shown(want), want);
    }
    for repo in [
        "sftp:nas:/srv/me@home",
        "sftp://zelda@nas:2222/srv/me@home",
        "sftp://zelda@[fd00::7]/srv/me@home",
        "rclone:gdrive:me@home",
        "b2:bucket:me@home",
        "/srv/a:b/me@home",
        "rest:https://zelda@nas:80/r",
    ] {
        assert_eq!(shown(repo), repo);
    }
}
