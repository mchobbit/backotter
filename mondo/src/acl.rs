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
    // autoreviewed: original kept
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

    /// `u::7`, `u:web:5`, `u:web:5:33`, `m::7`: the tag, the name, the
    /// permissions and star's number.
    pub(crate) fn acl(text: &str) -> Vec<AclEntry> {
        // autorewritten
        let entry = |text: &str| {
            let fields: Vec<&str> = text.split(':').collect();
            let tag = match (fields[0], fields[1]) {
                ("u", "") => AclTag::UserObj,
                ("u", _) => AclTag::User,
                ("g", "") => AclTag::GroupObj,
                ("g", _) => AclTag::Group,
                ("m", _) => AclTag::Mask,
                _ => AclTag::Other,
            };
            AclEntry {
                tag,
                who: (!fields[1].is_empty()).then(|| fields[1].into()),
                hint: fields.get(3).map(|n| n.parse().unwrap()),
                perm: fields[2].parse().unwrap(),
            }
        };
        text.split(',').map(entry).collect()
    }

    /// A whole ACL with NAMED between its owner and its group.
    fn whole(named: &str) -> Vec<AclEntry> {
        acl(&format!("u::7,{named},g::5,m::7,o::0"))
    }

    /// `to_kernel` where only names of digits are known: "5" is 5.
    fn kernel(entries: &[AclEntry]) -> Result<Vec<u8>, AclError> {
        to_kernel(entries, &Ids::default())
    }

    /// The tag, the permissions and the number of each entry in the value.
    fn rows(text: &str) -> Vec<(u16, u16, u32)> {
        let value = kernel(&acl(text)).unwrap();
        let row = |r: &[u8]| {
            let half = |i| u16::from_le_bytes([r[i], r[i + 1]]);
            let id = u32::from_le_bytes([r[4], r[5], r[6], r[7]]);
            (half(0), half(2), id)
        };
        value[4..].chunks(8).map(row).collect()
    }

    fn unknown(names: &[&str]) -> Result<Vec<u8>, AclError> {
        let names = names.iter().map(|&n| n.into()).collect();
        Err(AclError::Unknown(names))
    }

    fn invalid(why: &str) -> Result<Vec<u8>, AclError> {
        Err(AclError::Invalid(why.into()))
    }

    #[test]
    fn the_attributes_have_the_kernels_names() {
        assert_eq!(ACCESS, b"system.posix_acl_access");
        assert_eq!(DEFAULT, b"system.posix_acl_default");
        let [file, dir] = XFS;
        assert_eq!(file, b"trusted.SGI_ACL_FILE");
        assert_eq!(dir, b"trusted.SGI_ACL_DEFAULT");
    }

    #[test]
    fn the_kernels_form_is_the_one_getfattr_showed() {
        // From the real backup's xattr list: user 1 rw-, mask rw-.
        let real = "0200000001000600ffffffff020006000100000004000400ffffffff\
                    10000600ffffffff20000400ffffffff";
        let value = kernel(&acl("o::4,m::6,g::4,u:1:6,u::6")).unwrap();
        let hex = value
            .iter()
            .fold(String::new(), |s, b| format!("{s}{b:02x}"));
        assert_eq!(hex, real);
    }

    #[test]
    fn entries_are_sorted_by_tag_and_then_by_number() {
        // autorewritten
        let none = u32::MAX;
        assert_eq!(
            rows("o::1,g:5:3,m::7,u:256:1,u:10:2,g::5,u:9:4,u:5:6,u::7"),
            [
                (0x01, 7, none),
                (0x02, 6, 5), // group 5 is somebody else
                (0x02, 4, 9),
                (0x02, 2, 10),
                (0x02, 1, 256),
                (0x04, 5, none),
                (0x08, 3, 5),
                (0x10, 7, none),
                (0x20, 1, none),
            ]
        );
    }

    #[test]
    fn a_mask_may_stand_without_names() {
        let tags = |text| rows(text).iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(tags("u::7,g::5,o::0"), [0x01, 0x04, 0x20]);
        assert_eq!(tags("u::7,g::5,m::5,o::0"), [0x01, 0x04, 0x10, 0x20]);
    }

    #[test]
    fn an_acl_that_is_not_whole_is_refused() {
        // autorewritten
        assert_eq!(kernel(&[]), invalid("not just one entry for the owner"));
        for (text, why) in [
            ("g::5,o::0", "not just one entry for the owner"),
            ("u::7,u::7,g::5,o::0", "not just one entry for the owner"),
            ("u::7,o::0", "not just one entry for the group"),
            ("u::7,g::5,g::5,o::0", "not just one entry for the group"),
            ("u::7,g::5", "not just one entry for the others"),
            ("u::7,g::5,o::0,o::0", "not just one entry for the others"),
            ("u::7,u:5:5,g::5,o::0", "not just one mask"),
            ("u::7,g::5,g:5:5,o::0", "not just one mask"),
            ("u::7,g::5,m::7,m::7,o::0", "not just one mask"),
            ("u::8,g::5,o::0", "a permission that isn't one"),
        ] {
            assert_eq!(kernel(&acl(text)), invalid(why), "{text}");
        }
    }

    #[test]
    fn two_entries_are_for_one_if_their_numbers_are_the_same() {
        // autorewritten
        for two in [
            "u:5:5,u:5:4",
            "u:05:5,u:5:4",
            "g:5:5,g:5:5",
            "u:web:5:5,u:5:5",
            "g:a:5:33,g:b:4:33",
        ] {
            let why = "two entries for one user or group";
            assert_eq!(kernel(&whole(two)), invalid(why), "{two}");
        }
    }

    #[test]
    fn the_kernels_no_number_is_nobodys() {
        // autorewritten
        for (entry, who) in [
            ("u:4294967295:5", "4294967295"),
            ("g:4294967295:5", "4294967295"),
            ("u:web:5:4294967295", "web"),
            ("g:a\x1b\\:5:4294967295", "a\\033\\\\"), // safe on a terminal
        ] {
            let why = format!("{who} has a number that isn't one");
            assert_eq!(kernel(&whole(entry)), invalid(&why), "{entry}");
        }
    }

    #[test]
    fn only_users_and_groups_have_a_name() {
        // autorewritten
        let good = whole("u:5:5,g:5:5");
        for i in 0..good.len() {
            let mut bad = good.clone();
            let why = if bad[i].who.take().is_some() {
                "an entry without its name"
            } else {
                bad[i].who = Some(b"6".to_vec());
                "a name where none belongs"
            };
            bad[i].hint = Some(6); // star's number is no help
            assert_eq!(kernel(&bad), invalid(why), "{:?}", bad[i]);
        }
    }

    #[test]
    fn unknown_names_are_all_told_as_they_came() {
        // autorewritten
        for (named, names) in [
            ("u:web:5,g:adm:4", &["web", "adm"][..]),
            ("g:web:5,u:adm:5,u:web:4", &["web", "adm", "web"]),
            // Two entries for one user are told only without them.
            ("u:5:5,u:5:5,u:web:5", &["web"]),
        ] {
            assert_eq!(kernel(&whole(named)), unknown(names), "{named}");
        }
        // An empty name is a name too, one that nobody has.
        let mut entries = whole("u:web:5");
        entries[1].who = Some(Vec::new());
        assert_eq!(kernel(&entries), unknown(&[""]));
    }

    #[test]
    fn the_first_thing_wrong_is_the_one_told() {
        // autorewritten
        for (text, why) in [
            // In an entry the permission, then the name.
            ("u:4294967295:8", "a permission that isn't one"),
            // The entries as they came, before what is missing.
            ("u::8,u:4294967295:5", "a permission that isn't one"),
            ("u:x:5:4294967295,u::8", "x has a number that isn't one"),
            // Then the counts, in this order.
            ("u:5:5", "not just one entry for the owner"),
            ("u::7,u:5:5", "not just one entry for the group"),
            ("u::7,u:5:5,g::5", "not just one entry for the others"),
            ("u::7,u:5:5,u:5:5,g::5,o::0", "not just one mask"),
            // All of it before a name that is only unknown.
            ("u:web:5,u::8", "a permission that isn't one"),
            ("u:web:5", "not just one entry for the owner"),
            ("u::7,u:web:5,g::5,o::0", "not just one mask"),
        ] {
            assert_eq!(kernel(&acl(text)), invalid(why), "{text}");
        }
    }

    #[test]
    fn stars_number_counts_only_where_the_name_is_unknown() {
        // autorewritten
        let ids = Ids::default(); // knows only that "5" is 5
        let web = |id| (&b"web"[..], id);
        let text = "u::7,u:5:5:77,u:web:5:33,g::5,m::7,o::0";
        assert_eq!(hinted(&acl(text), &ids), [web(33)]);
        assert_eq!(rows(text)[1..3], [(0x02, 5, 5), (0x02, 5, 33)]);

        // It isn't even looked at there, nor where no name belongs.
        let text = "u::7:1,u:5:5:4294967295,g::5:2,m::7:3,o::0:4";
        assert_eq!(hinted(&acl(text), &ids), []);
        assert_eq!(rows(text), rows("u::7,u:5:5,g::5,m::7,o::0"));

        // One for each entry, as they came, but none for a name without any.
        let several = acl("u:web:5:34,u:no:5,g:web:5:33,g:web:5:33");
        assert_eq!(hinted(&several, &ids), [web(34), web(33), web(33)]);
    }

    #[test]
    fn only_the_mode_bits_own_entries_are_minimal() {
        assert!(is_minimal(&acl("u::7,g::5,o::5")));
        assert!(is_minimal(&[]));
        assert!(!is_minimal(&acl("u::7,g::5,m::5,o::5")));
        assert!(!is_minimal(&acl("u::7,g:adm:5,o::5")));
    }
}
