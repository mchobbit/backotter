//! Directories that were encrypted for themselves, and that Mondo has read
//! while they were open: their files come back readable.

use super::Whence;
use super::facts::Facts;
use super::make::{Words, Work};
use crate::entry::show;
use std::collections::BTreeSet;

/// eCryptfs, gocryptfs, `EncFS` and `CryFS`, as `mount`, fstab and the mountlist
/// can have them.
const TYPES: [&str; 6] = [
    "ecryptfs",
    "fuse.gocryptfs",
    "fuse.encfs",
    "fuse.cryfs",
    "gocryptfs",
    "encfs",
];

/// The encrypted directory that NAME, a name in the file lists, tells of.
pub(super) fn mark(name: &str) -> Option<String> {
    // autorewritten
    // Ubuntu has what is in `/home/NAME` in `/home/.ecryptfs/NAME/.Private`.
    if let Some(user) = name.strip_prefix("home/.ecryptfs/") {
        let is_name = !user.is_empty() && !user.contains('/');
        return is_name.then(|| format!("/home/{user}"));
    }
    // The others have their settings beside the encrypted files.  These are
    // opened somewhere else, and no name tells where.
    let (dir, file) = name.rsplit_once('/')?;
    let settings = matches!(file, "gocryptfs.conf" | ".encfs6.xml" | "cryfs.config");
    let in_home = dir == "root" || dir.starts_with("root/") || dir.starts_with("home/");
    (settings && in_home).then(|| format!("/{dir}"))
}

/// The file system with encrypted directories of its own (fscrypt) that NAME
/// tells of: its keys' records are in `.fscrypt` at its top.
pub(super) fn fscrypt(name: &str) -> Option<String> {
    match name.strip_suffix(".fscrypt")? {
        "" => Some("/".into()),
        dir => Some(format!("/{}", dir.strip_suffix('/')?)),
    }
}

/// The directories that were encrypted as a whole, and whether they were open
/// for certain: only `mount` in the log tells that.  Without it they are those
/// of fstab, the mountlist and the names in the file lists.
fn encrypted(facts: &Facts) -> (BTreeSet<String>, bool) {
    // autorewritten
    let ours = |kind: &str| TYPES.contains(&kind);
    if let Some(mounts) = facts.mounts.here() {
        let open = mounts.iter().filter(|m| ours(&m.fstype));
        return (open.map(|m| m.target.clone()).collect(), true);
    }
    let names = facts.names.kept.keys();
    let mut all: BTreeSet<String> = names.filter_map(|n| mark(n)).collect();
    let lines = facts.fstab.here().into_iter().flatten();
    all.extend(lines.filter(|l| ours(&l.fstype)).map(|l| l.file.clone()));
    let rows = facts.mountlist.here().into_iter().flatten();
    all.extend(rows.filter(|r| ours(&r.format)).map(|r| r.mount.clone()));
    (all, false)
}

fn listed(dirs: &BTreeSet<String>) -> String {
    let dirs: Vec<String> = dirs.iter().map(|d| show(d.as_bytes())).collect();
    dirs.join(", ")
}

/// The open point about all that was encrypted and comes back readable.
pub(super) fn plan(work: &mut Work<'_>) {
    // autorewritten
    let facts = work.facts;
    let (whole, sure) = encrypted(facts);
    let names = facts.names.kept.keys();
    let in_part: BTreeSet<String> = names.filter_map(|n| fscrypt(n)).collect();
    let mut what = Vec::new();
    if !whole.is_empty() {
        let says = match (sure, whole.len()) {
            (true, 1) => "was encrypted.  Its files will be readable on the new disk.",
            (true, _) => "were encrypted.  Their files will be readable on the new disk.",
            (false, _) => {
                "may have been encrypted.  Files that were open during the backup will be \
                 readable on the new disk."
            }
        };
        what.push(format!("{} {says}", listed(&whole)));
    }
    if !in_part.is_empty() {
        what.push(format!(
            "{} had encrypted directories (.fscrypt is there).  Their files will be readable on \
             the new disk.",
            listed(&in_part)
        ));
    }
    if what.is_empty() {
        return;
    }
    let from = if sure && in_part.is_empty() {
        (Whence::Log, "mount in Mondo's log")
    } else {
        (Whence::File, "the names in the backup")
    };
    let words = Words {
        what: what.join("  "),
        why: "Mondo saves what it can read, and what was open during the backup it could read"
            .into(),
        risk: "anyone who has the disk can read them; encrypt them again after the restore".into(),
        ..Words::default()
    };
    work.marks
        .left_out("encrypted_home", Vec::new(), from, words);
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Facts, Found};
    use super::*;
    use crate::json::parse;

    /// The open point of F, a `deb` with more: what it says, and its source.
    fn said(f: &Facts) -> Option<[String; 3]> {
        let v = made(f, &[]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let point = all.find(|o| o.get_str("code") == Some("encrypted_home"))?;
        assert!(all.all(|o| o.get_str("code") != Some("encrypted_home")));
        Some(["what", "from", "source"].map(|k| point.get_str(k).unwrap().into()))
    }

    const LOG: [&str; 2] = ["log", "mount in Mondo's log"];
    const NAMES: [&str; 2] = ["file", "the names in the backup"];

    #[track_caller]
    fn is(f: &Facts, what: &str, [from, source]: [&str; 2]) {
        assert_eq!(said(f), Some([what, from, source].map(Into::into)));
    }

    #[test]
    fn what_mount_has_was_open_for_certain() {
        // autorewritten
        assert_eq!(said(&deb()), None);
        for (kind, ours) in [
            ("ecryptfs", true),
            ("fuse.gocryptfs", true),
            ("fuse.encfs", true),
            ("fuse.cryfs", true),
            ("gocryptfs", true),
            ("encfs", true),
            ("fuse.sshfs", false),
            ("cryfs", false),
        ] {
            let mut f = deb();
            mount(&mut f, &format!("x /home/ann {kind} rw"));
            assert_eq!(said(&f).is_some(), ours, "{kind}");
        }
        let mut f = deb();
        // What `mount` doesn't have was closed: it comes back as unreadable as it was.
        keep(&mut f, "home/.ecryptfs/eve root/x/cryfs.config");
        assert_eq!(said(&f), None);
        mount(&mut f, "/home/bob/.v /home/bob/v\x1b fuse.gocryptfs rw");
        let one = r"/home/bob/v\033 was encrypted.  Its files will be readable on the new disk.";
        is(&f, one, LOG);
        mount(&mut f, "/home/.ecryptfs/ann/.Private /home/ann ecryptfs rw");
        let two = r"/home/ann, /home/bob/v\033 were encrypted.  Their files will be readable on the new disk.";
        is(&f, two, LOG);
    }

    #[test]
    fn without_mount_it_may_have_been_open() {
        // autorewritten
        let mut f = deb();
        f.mounts = Found::Absent;
        assert_eq!(said(&f), None);
        keep(&mut f, "home/.ecryptfs/ann home/b\u{7}/v/gocryptfs.conf");
        line(&mut f, "/x /home/eve encfs noauto");
        row(&mut f, "/dev/vda3 /home/fay ecryptfs 13775872");
        let all = "/home/ann, /home/b\\007/v, /home/eve, /home/fay may have been encrypted.  Files \
                   that were open during the backup will be readable on the new disk.";
        is(&f, all, NAMES);
        f.mounts = bad("it is cut off");
        is(&f, all, NAMES);
        // An empty one is sure of it: nothing was open.
        f.mounts = Found::Here(Vec::new());
        assert_eq!(said(&f), None);
    }

    #[test]
    fn a_file_system_can_have_encrypted_directories_of_its_own() {
        // autorewritten
        let mut f = deb();
        keep(&mut f, ".fscrypt home/\u{7}/.fscrypt");
        let own = "/, /home/\\007 had encrypted directories (.fscrypt is there).  Their files will \
                   be readable on the new disk.";
        is(&f, own, NAMES);
        f.mounts = Found::Absent;
        is(&f, own, NAMES);
        f.mounts = deb().mounts;
        mount(&mut f, "x /home/ann ecryptfs rw");
        let ann = "/home/ann was encrypted.  Its files will be readable on the new disk.";
        is(&f, &format!("{ann}  {own}"), NAMES);

        let v = made(&f, &[]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let point = all.find(|o| o.get_str("code") == Some("encrypted_home"));
        let mut rest = point.unwrap().clone();
        set(&mut rest, "/what", "");
        let want = r#"{"code": "encrypted_home", "level": "loss", "kind": "left_out", "paths": [],
            "from": "file", "source": "the names in the backup", "what": "",
            "why": "Mondo saves what it can read, and what was open during the backup it could read",
            "risk": "anyone who has the disk can read them; encrypt them again after the restore",
            "change": []}"#;
        assert_eq!(rest.compact(), parse(want).unwrap().compact());
    }

    #[test]
    fn names_that_tell() {
        // autorewritten
        for (name, want) in [
            ("home/.ecryptfs/ann", Some("/home/ann")),
            ("home/.ecryptfs/ann/.Private", None),
            ("home/.ecryptfs/ann/gocryptfs.conf", None),
            ("home/.ecryptfs/", None),
            ("home/.ecryptfs", None),
            ("srv/home/.ecryptfs/ann", None),
            ("home/bob/c/gocryptfs.conf", Some("/home/bob/c")),
            ("home/bob/.encfs6.xml", Some("/home/bob")),
            ("home/bob/cryfs.config", Some("/home/bob")),
            ("root/cryfs.config", Some("/root")),
            ("root/.x/.encfs6.xml", Some("/root/.x")),
            ("home/gocryptfs.conf", None),
            ("rooted/gocryptfs.conf", None),
            ("srv/root/gocryptfs.conf", None),
            ("usr/src/gocryptfs.conf", None),
            ("gocryptfs.conf", None),
            ("home/bob/my.gocryptfs.conf", None),
            ("home/bob/gocryptfs.conf/x", None),
        ] {
            assert_eq!(mark(name).as_deref(), want, "{name}");
        }
        for (name, want) in [
            (".fscrypt", Some("/")),
            ("home/.fscrypt", Some("/home")),
            ("srv/data/.fscrypt", Some("/srv/data")),
            ("home/x.fscrypt", None),
            (".fscrypt/policies", None),
            ("home/fscrypt", None),
        ] {
            assert_eq!(fscrypt(name).as_deref(), want, "{name}");
        }
    }
}
