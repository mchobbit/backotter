//! ACLs from names to the kernel's form (`system.posix_acl_*`, version 2).

use crate::entry::{AclEntry, AclTag, show};
use crate::ids::Ids;

pub const ACCESS: &[u8] = b"system.posix_acl_access";
pub const DEFAULT: &[u8] = b"system.posix_acl_default";

/// XFS shows a file's ACLs under these names too, in a form of its own, and
/// takes them there: on XFS the second is a directory's default ACL as much as
/// `DEFAULT` is.  Elsewhere they are attributes like any other.
pub const XFS: [&[u8]; 2] = [b"trusted.SGI_ACL_FILE", b"trusted.SGI_ACL_DEFAULT"];

/// `linux/posix_acl_xattr.h` and `linux/posix_acl.h`.
const VERSION: u32 = 2;
const NO_ID: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AclError {
    /// These names aren't in the restored system.
    Unknown(Vec<Vec<u8>>),
    /// Not a whole ACL (no owner entry, a name twice, no mask).
    Invalid(String),
}

/// True where the mode bits say the same, so there's nothing to set.  For
/// an access ACL only: a default one says something with any entry.
pub fn is_minimal(entries: &[AclEntry]) -> bool {
    entries.iter().all(|e| e.who.is_none()) && entries.len() <= 3
}

/// The number of a `User` or `Group` entry.  `by_hint`: it's star's.
struct Id {
    id: u32,
    by_hint: bool,
}

/// The restored system's number for E's name, or else star's.
fn id_of(e: &AclEntry, ids: &Ids) -> Option<Id> {
    // autorewritten
    let who = e.who.as_deref()?;
    let known = match e.tag {
        AclTag::User => ids.user(who),
        AclTag::Group => ids.group(who),
        _ => None,
    };
    Some(Id {
        id: known.or(e.hint)?,
        by_hint: known.is_none(),
    })
}

/// The names for which only star's own number was there.
pub fn hinted<'a>(entries: &'a [AclEntry], ids: &Ids) -> Vec<(&'a [u8], u32)> {
    entries
        .iter()
        .filter_map(|e| {
            let Id { id, by_hint } = id_of(e, ids)?;
            by_hint.then_some((e.who.as_deref()?, id))
        })
        .collect()
}

/// The attribute's value.  A name is looked up in IDS; star's own number is
/// used only where IDS hasn't the name.
///
/// # Errors
///
/// See `AclError`.  An ACL with an unknown name isn't set in part: without
/// that entry it could allow what the source denied.
pub fn to_kernel(entries: &[AclEntry], ids: &Ids) -> Result<Vec<u8>, AclError> {
    let invalid = |s: &str| Err(AclError::Invalid(s.into()));
    let mut unknown = Vec::new();
    let mut out: Vec<(AclTag, u32, u8)> = Vec::with_capacity(entries.len());
    for e in entries {
        if e.perm > 7 {
            return invalid("a permission that isn't one");
        }
        let id = match (e.tag, &e.who) {
            (AclTag::User | AclTag::Group, Some(who)) => match id_of(e, ids) {
                // The kernel's "no number": it would refuse the whole ACL.
                Some(i) if i.id == NO_ID => {
                    return invalid(&format!("{} has a number that isn't one", show(who)));
                }
                Some(i) => i.id,
                None => {
                    unknown.push(who.clone());
                    continue;
                }
            },
            (AclTag::User | AclTag::Group, None) => return invalid("an entry without its name"),
            (_, Some(_)) => return invalid("a name where none belongs"),
            (_, None) => NO_ID,
        };
        out.push((e.tag, id, e.perm));
    }
    let count = |tag| entries.iter().filter(|e| e.tag == tag).count();
    for (tag, what) in [
        (AclTag::UserObj, "the owner"),
        (AclTag::GroupObj, "the group"),
        (AclTag::Other, "the others"),
    ] {
        if count(tag) != 1 {
            return invalid(&format!("not just one entry for {what}"));
        }
    }
    let named = count(AclTag::User) + count(AclTag::Group) > 0;
    if count(AclTag::Mask) > 1 || (named && count(AclTag::Mask) == 0) {
        return invalid("not just one mask");
    }
    if !unknown.is_empty() {
        return Err(AclError::Unknown(unknown));
    }
    // The kernel wants the tags in this order, and libacl the numbers too.
    out.sort_unstable();
    if out
        .windows(2)
        .any(|w| matches!(w, [a, b] if (a.0, a.1) == (b.0, b.1)))
    {
        return invalid("two entries for one user or group");
    }
    let mut value = VERSION.to_le_bytes().to_vec();
    for (tag, id, perm) in out {
        let tag: u16 = match tag {
            AclTag::UserObj => 0x01,
            AclTag::User => 0x02,
            AclTag::GroupObj => 0x04,
            AclTag::Group => 0x08,
            AclTag::Mask => 0x10,
            AclTag::Other => 0x20,
        };
        value.extend_from_slice(&tag.to_le_bytes());
        value.extend_from_slice(&u16::from(perm).to_le_bytes());
        value.extend_from_slice(&id.to_le_bytes());
    }
    Ok(value)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `u::7`, `u:web:5`, `m::7`: the tag, the name, the permissions.
    pub(crate) fn acl(text: &str) -> Vec<AclEntry> {
        text.split(',')
            .map(|e| {
                let f: Vec<&str> = e.split(':').collect();
                let who = (!f[1].is_empty()).then(|| f[1].as_bytes().to_vec());
                let tag = match (f[0], who.is_some()) {
                    ("u", false) => AclTag::UserObj,
                    ("u", true) => AclTag::User,
                    ("g", false) => AclTag::GroupObj,
                    ("g", true) => AclTag::Group,
                    ("m", _) => AclTag::Mask,
                    _ => AclTag::Other,
                };
                AclEntry {
                    tag,
                    who,
                    hint: f.get(3).map(|n| n.parse().unwrap()),
                    perm: f[2].parse().unwrap(),
                }
            })
            .collect()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().fold(String::new(), |s, b| format!("{s}{b:02x}"))
    }

    #[test]
    fn the_kernels_form_is_the_one_getfattr_showed() {
        // From the real backup's xattr list: user 1 rw-, mask rw-.
        let real = "0200000001000600ffffffff020006000100000004000400ffffffff\
                    10000600ffffffff20000400ffffffff";
        let ids = Ids::default();
        let v = to_kernel(&acl("o::4,m::6,g::4,u:1:6,u::6"), &ids).unwrap();
        assert_eq!(hex(&v), real);
    }

    #[test]
    fn an_acl_that_would_not_mean_the_same_is_not_made() {
        let ids = Ids::default();
        let bad = |t: &str| to_kernel(&acl(t), &ids).unwrap_err();
        let AclError::Unknown(names) = bad("u::7,u:web:5,g::5,g:adm:4,m::7,o::0") else {
            panic!("a name nobody has");
        };
        assert_eq!(names, [b"web".to_vec(), b"adm".to_vec()]);
        for t in [
            "u::7,g::5",
            "u::7,u::7,g::5,o::0",
            "u::7,u:5:5,g::5,o::0",
            "u::7,u:5:5,u:5:4,g::5,m::7,o::0",
            "u::7,u:05:5,u:5:4,g::5,m::7,o::0",
            "u::7,u:4294967295:5,g::5,m::7,o::0",
            "u::8,g::5,o::0",
        ] {
            assert!(matches!(bad(t), AclError::Invalid(_)), "{t}");
        }
    }

    #[test]
    fn stars_number_counts_only_where_the_name_is_unknown() {
        let ids = Ids::default(); // knows only that "5" is 5
        let a = acl("u::7,u:5:5:77,u:web:5:33,g::5,m::7,o::0");
        assert_eq!(hinted(&a, &ids), [(&b"web"[..], 33)]);
        let v = to_kernel(&a, &ids).unwrap();
        assert_eq!((v[16], v[24]), (5, 33));
    }

    #[test]
    fn only_the_mode_bits_own_entries_are_minimal() {
        assert!(is_minimal(&acl("u::7,g::5,o::5")));
        assert!(!is_minimal(&acl("u::7,g::5,m::5,o::5")));
        assert!(!is_minimal(&acl("u::7,g:adm:5,o::5")));
    }
}
