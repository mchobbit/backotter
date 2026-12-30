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

/// Where such a file system was mounted by `mount` in the log; else by fstab
/// and the mountlist, or by what the file lists have.  The second value:
/// whether it was open for certain.
fn open_ones(facts: &Facts) -> (BTreeSet<String>, bool) {
    let is = |t: &str| TYPES.contains(&t);
    if let Some(mounts) = facts.mounts.here() {
        let ours = mounts.iter().filter(|m| is(&m.fstype));
        return (ours.map(|m| m.target.clone()).collect(), true);
    }
    let lines = facts.fstab.here().into_iter().flatten();
    let lines = lines.filter(|l| is(&l.fstype)).map(|l| l.file.clone());
    let rows = facts.mountlist.here().into_iter().flatten();
    let rows = rows.filter(|r| is(&r.format)).map(|r| r.mount.clone());
    let names = facts.names.kept.keys().filter_map(|n| mark(n));
    (lines.chain(rows).chain(names).collect(), false)
}

pub(super) fn plan(work: &mut Work<'_>) {
    let facts = work.facts;
    let (open, sure) = open_ones(facts);
    let of_fs: BTreeSet<String> = facts.names.kept.keys().filter_map(|n| fscrypt(n)).collect();
    let mut what = Vec::new();
    if !open.is_empty() {
        let all: Vec<String> = open.iter().map(|m| show(m.as_bytes())).collect();
        let (one, all) = (all.len() == 1, all.join(", "));
        what.push(match (sure, one) {
            (true, true) => {
                format!("{all} was encrypted.  Its files will be readable on the new disk.")
            }
            (true, false) => {
                format!("{all} were encrypted.  Their files will be readable on the new disk.")
            }
            (false, _) => format!(
                "{all} may have been encrypted.  Files that were open during the backup will be \
                 readable on the new disk."
            ),
        });
    }
    if !of_fs.is_empty() {
        let all: Vec<String> = of_fs.iter().map(|m| show(m.as_bytes())).collect();
        what.push(format!(
            "{} had encrypted directories (.fscrypt is there).  Their files will be readable on \
             the new disk.",
            all.join(", ")
        ));
    }
    if what.is_empty() {
        return;
    }
    let words = Words {
        what: what.join("  "),
        why: "Mondo saves what it can read, and what was open during the backup it could read"
            .into(),
        risk: "anyone who has the disk can read them; encrypt them again after the restore".into(),
        ..Words::default()
    };
    let from = if sure && of_fs.is_empty() {
        (Whence::Log, "mount in Mondo's log")
    } else {
        (Whence::File, "the names in the backup")
    };
    work.marks
        .left_out("encrypted_home", Vec::new(), from, words);
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Facts, Found};
    use super::*;
    use crate::json::Value;

    fn said(f: &Facts) -> Option<String> {
        let v = made(f, &[]);
        let all = v.arr_at(&["mondo", "open"]);
        let one = all
            .iter()
            .find(|o| o.get_str("code") == Some("encrypted_home"))?;
        assert_eq!(one.get_str("level"), Some("loss"));
        one.get("what").and_then(Value::as_str).map(Into::into)
    }

    #[test]
    fn homes_that_were_open_are_told() {
        assert_eq!(said(&deb()), None);
        let mut f = deb();
        mount(&mut f, "/home/.ecryptfs/ann/.Private /home/ann ecryptfs rw");
        let want = "/home/ann was encrypted.  Its files will be readable on the new disk.";
        assert_eq!(said(&f).as_deref(), Some(want));
        mount(&mut f, "/home/bob/.vault /home/bob/Vault fuse.gocryptfs rw");
        mount(&mut f, "encfs /home/eve/x fuse.encfs rw");
        let want = "/home/ann, /home/bob/Vault, /home/eve/x were encrypted.  Their files will be \
                    readable on the new disk.";
        assert_eq!(said(&f).as_deref(), Some(want));
        // Closed, by `mount`: what comes back is as unreadable as it was.
        let mut f = deb();
        keep(
            &mut f,
            "home/.ecryptfs home/.ecryptfs/ann home/bob/v/gocryptfs.conf",
        );
        assert_eq!(said(&f), None);
        // Nobody can tell.
        f.mounts = Found::Absent;
        let got = said(&f).unwrap();
        assert!(
            got.starts_with("/home/ann, /home/bob/v may have been"),
            "{got}"
        );
    }

    #[test]
    fn a_file_system_with_a_key_store_is_told() {
        let mut f = deb();
        keep(&mut f, ".fscrypt home/.fscrypt");
        let got = said(&f).unwrap();
        assert!(
            got.starts_with("/, /home had encrypted directories"),
            "{got}"
        );
    }

    #[test]
    fn names_that_tell() {
        for (name, want) in [
            ("home/.ecryptfs/ann", Some("/home/ann")),
            ("home/.ecryptfs/ann/.Private", None),
            ("home/.ecryptfs", None),
            ("home/bob/c/gocryptfs.conf", Some("/home/bob/c")),
            ("root/.x/.encfs6.xml", Some("/root/.x")),
            ("usr/src/gocryptfs.conf", None),
            ("gocryptfs.conf", None),
        ] {
            assert_eq!(mark(name).as_deref(), want, "{name}");
        }
        assert_eq!(fscrypt(".fscrypt").as_deref(), Some("/"));
        assert_eq!(fscrypt("home/.fscrypt").as_deref(), Some("/home"));
        assert_eq!(fscrypt("srv/data/.fscrypt").as_deref(), Some("/srv/data"));
        assert_eq!(fscrypt("home/x.fscrypt"), None);
        assert_eq!(fscrypt(".fscrypt/policies"), None);
    }
}
