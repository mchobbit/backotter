//! `apply` and `read` on a directory in memory that behaves as FreeBSD's
//! UFS2 or ZFS does, the document, load's plan, and (on FreeBSD) the real
//! calls.

use super::*;
use std::collections::BTreeMap;

const USER: u32 = 0x02;
const GROUP: u32 = 0x08;
const DIR: u32 = 0o040_000;

fn ts(sec: i64, nsec: u32) -> Ts {
    Ts { sec, nsec }
}

/// A directory on UFS2 (`acls`: POSIX.1e) or ZFS (`NFSv4`).
struct Fake {
    st: Stat,
    kind: AclKind,
    zfs: bool,
    acls: Vec<(AclType, Vec<AclEntry>)>,
    xattrs: BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    project: Project,
    /// Calls refused, by name: the errno.
    refuse: Vec<(&'static str, i32)>,
    calls: Vec<String>,
}

impl Fake {
    /// As newfs and the mount, or zfs create, leave it.
    fn new(zfs: bool) -> Self {
        let now = ts(1_800_000_000, 5);
        Self {
            st: Stat {
                mode: DIR | 0o755,
                uid: 0,
                gid: 0,
                atime: now,
                mtime: now,
                ctime: now,
                btime: now,
                flags: 0,
            },
            kind: if zfs { AclKind::Nfs4 } else { AclKind::Posix },
            zfs,
            acls: if zfs {
                vec![(AclType::Nfs4, nfs4_trivial(0o755))]
            } else {
                vec![(AclType::Access, posix_trivial(0o755))]
            },
            xattrs: BTreeMap::new(),
            project: Project::default(),
            refuse: Vec::new(),
            calls: Vec::new(),
        }
    }

    fn may(&self, call: &str) -> io::Result<()> {
        match self.refuse.iter().find(|(c, _)| *c == call) {
            Some((_, e)) => Err(io::Error::from_raw_os_error(*e)),
            None => Ok(()),
        }
    }

    /// A call that changes it: refused with EPERM while a restricting flag is
    /// on, but for the flags' own.
    fn change(&mut self, call: &str) -> io::Result<()> {
        self.may(call)?;
        self.calls.push(call.to_string());
        if call != "set_flags" && self.st.flags & RESTRICTING != 0 {
            return Err(io::Error::from_raw_os_error(1));
        }
        self.st.ctime = ts(self.st.ctime.sec + 1, 0);
        Ok(())
    }

    fn put(&mut self, t: AclType, a: Vec<AclEntry>) {
        self.acls.retain(|(x, _)| *x != t);
        self.acls.push((t, a));
    }

    fn add(&mut self, s: Space, name: &[u8], value: &[u8]) {
        self.xattrs.insert((s as u8, name.to_vec()), value.to_vec());
    }
}

impl Sys for Fake {
    fn stat(&mut self, _p: &Path) -> io::Result<Stat> {
        self.may("stat")?;
        Ok(self.st)
    }
    fn acl_kind(&mut self, _p: &Path) -> io::Result<AclKind> {
        self.may("acl_kind")?;
        Ok(self.kind)
    }
    fn acl(&mut self, _p: &Path, t: AclType) -> io::Result<Vec<AclEntry>> {
        self.may("acl")?;
        assert!(self.kind.has(t));
        Ok(self
            .acls
            .iter()
            .find(|(x, _)| *x == t)
            .map(|(_, a)| a.clone())
            .unwrap_or_default())
    }
    fn set_acl(&mut self, _p: &Path, t: AclType, a: &[AclEntry]) -> io::Result<()> {
        self.change("set_acl")?;
        // As the kernel: the permission bits are the ACL's.
        let bits = |tag| a.iter().find(|e| e.tag == tag).map_or(0, |e| e.perm & 7);
        match t {
            AclType::Access => {
                let group = if a.iter().any(|e| e.tag == MASK) {
                    bits(MASK)
                } else {
                    bits(GROUP_OBJ)
                };
                let mode = bits(USER_OBJ) << 6 | group << 3 | bits(OTHER);
                self.st.mode = self.st.mode & !0o777 | mode;
            }
            AclType::Nfs4 => {
                let mode = |tag| {
                    let p = a
                        .iter()
                        .rfind(|e| e.tag == tag && e.entry_type == 0x100)
                        .map_or(0, |e| e.perm);
                    (p >> 3 & 1) << 2 | (p >> 4 & 1) << 1 | p & 1
                };
                self.st.mode = self.st.mode & !0o777
                    | mode(USER_OBJ) << 6
                    | mode(GROUP_OBJ) << 3
                    | mode(EVERYONE);
            }
            AclType::Default => {}
        }
        self.put(t, a.to_vec());
        Ok(())
    }
    fn remove_default_acl(&mut self, _p: &Path) -> io::Result<()> {
        self.change("remove_default_acl")?;
        self.acls.retain(|(x, _)| *x != AclType::Default);
        Ok(())
    }
    fn xattr_names(&mut self, _p: &Path, s: Space) -> io::Result<Vec<Vec<u8>>> {
        self.may(if s == Space::User {
            "list_user"
        } else {
            "list_system"
        })?;
        let of = self.xattrs.keys().filter(|(x, _)| *x == s as u8);
        Ok(of.map(|(_, n)| n.clone()).collect())
    }
    fn xattr(&mut self, _p: &Path, s: Space, name: &[u8]) -> io::Result<Vec<u8>> {
        self.may("xattr")?;
        self.xattrs
            .get(&(s as u8, name.to_vec()))
            .cloned()
            .ok_or_else(|| io::Error::from_raw_os_error(87))
    }
    fn set_xattr(&mut self, _p: &Path, s: Space, name: &[u8], value: &[u8]) -> io::Result<()> {
        self.change("set_xattr")?;
        self.add(s, name, value);
        Ok(())
    }
    fn remove_xattr(&mut self, _p: &Path, s: Space, name: &[u8]) -> io::Result<()> {
        self.change("remove_xattr")?;
        self.xattrs.remove(&(s as u8, name.to_vec()));
        Ok(())
    }
    fn project(&mut self, _p: &Path) -> io::Result<Project> {
        self.may("project")?;
        if self.zfs {
            Ok(self.project)
        } else {
            Err(io::Error::from_raw_os_error(25))
        }
    }
    fn set_project(&mut self, _p: &Path, j: Project) -> io::Result<()> {
        if !self.zfs {
            return Err(io::Error::from_raw_os_error(25));
        }
        self.change("set_project")?;
        self.project = j;
        Ok(())
    }
    fn chown(&mut self, _p: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.change("chown")?;
        (self.st.uid, self.st.gid) = (uid, gid);
        self.st.mode &= !0o6000;
        Ok(())
    }
    fn chmod(&mut self, _p: &Path, mode: u32) -> io::Result<()> {
        self.change("chmod")?;
        self.st.mode = DIR | mode;
        // aclmode=discard, ZFS's default.
        if self.zfs {
            self.put(AclType::Nfs4, nfs4_trivial(mode));
        } else {
            let extended = self
                .acls
                .iter()
                .any(|(t, a)| *t == AclType::Access && a.len() > 3);
            assert!(!extended, "chmod(2) on a POSIX.1e ACL moves its mask");
            self.put(AclType::Access, posix_trivial(mode));
        }
        Ok(())
    }
    fn set_times(&mut self, _p: &Path, atime: Ts, mtime: Ts) -> io::Result<()> {
        self.change("set_times")?;
        (self.st.atime, self.st.mtime) = (atime, mtime);
        if later(self.st.btime, mtime) {
            self.st.btime = mtime;
        }
        Ok(())
    }
    fn set_flags(&mut self, _p: &Path, flags: u32) -> io::Result<()> {
        // ZFS has no uchg, uappnd, uunlnk, opaque or arch.
        if self.zfs && flags & 0x0001_001e != 0 {
            return Err(io::Error::from_raw_os_error(45));
        }
        self.change("set_flags")?;
        self.st.flags = flags;
        Ok(())
    }
}

fn entry(tag: u32, id: u32, perm: u32, entry_type: u16) -> AclEntry {
    AclEntry {
        tag,
        id,
        perm,
        entry_type,
        flags: 0,
    }
}

/// user:4242:r-x on top of 0711, whose mask is the mode's group bits.
fn posix_acl() -> Vec<AclEntry> {
    vec![
        entry(USER_OBJ, UNDEFINED_ID, 7, 0),
        entry(USER, 4242, 5, 0),
        entry(GROUP_OBJ, UNDEFINED_ID, 0, 0),
        entry(MASK, UNDEFINED_ID, 5, 0),
        entry(OTHER, UNDEFINED_ID, 1, 0),
    ]
}

fn nfs4_acl(mode: u32) -> Vec<AclEntry> {
    let mut a = vec![entry(GROUP, 4243, 0x9, 0x100)];
    a.extend(nfs4_trivial(mode));
    a
}

const MTIME: Ts = Ts {
    sec: 1_000_000_000,
    nsec: 123_456_789,
};
const BIRTH: Ts = Ts {
    sec: 900_000_000,
    nsec: 7,
};

/// A source's root: everything set, ZFS or UFS.
fn source(zfs: bool) -> Fake {
    let mut f = Fake::new(zfs);
    f.st.gid = 20;
    f.st.atime = ts(1_500_000_000, 1);
    f.st.mtime = MTIME;
    f.st.btime = BIRTH;
    f.add(Space::User, b"note", b"a\0b");
    f.add(Space::User, b"\xffodd", b"");
    f.add(Space::System, b"label", b"x");
    if zfs {
        f.st.mode = DIR | 0o1711;
        f.st.flags = 0x0002_0000 | 0x1;
        f.put(AclType::Nfs4, nfs4_acl(0o711));
        f.project = Project {
            id: 77,
            inherit: true,
        };
    } else {
        f.st.mode = DIR | 0o1751;
        f.st.flags = 0x2 | 0x1;
        f.put(AclType::Access, posix_acl());
        f.put(AclType::Default, posix_acl());
        // Where UFS keeps them.
        f.add(Space::System, b"posix1e.acl_access", b"raw");
        f.add(Space::System, b"posix1e.acl_default", b"raw");
    }
    f
}

fn p() -> &'static Path {
    Path::new("/t")
}

fn meta(f: &mut Fake) -> RootMeta {
    read(p(), f).unwrap()
}

fn layout(m: &RootMeta) -> Value {
    Obj::new().set(KEY, m.to_value()).build()
}

/// M without its ctime, which nothing sets.
fn but_ctime(mut m: RootMeta) -> RootMeta {
    m.ctime = ts(0, 0);
    m
}

#[test]
fn the_document_gives_back_what_was_read() {
    for zfs in [false, true] {
        let m = meta(&mut source(zfs));
        assert_eq!(m.xattrs.len(), 3, "the ACLs' own attributes left out");
        assert!(m.unread.is_empty(), "{:?}", m.unread);
        let text = layout(&m).pretty();
        let back = RootMeta::of_layout(&crate::json::parse(&text).unwrap());
        assert_eq!(back.unwrap().unwrap(), m);
        assert!(text.contains(r#""name_hex": "ff6f6464""#), "{text}");
    }
    let kinds = |m: &RootMeta| m.acls.iter().map(|(t, _)| t.name()).collect::<Vec<_>>();
    assert_eq!(kinds(&meta(&mut source(false))), ["access", "default"]);
    assert_eq!(kinds(&meta(&mut source(true))), ["nfs4"]);
}

/// The members Linux's has, in its order, then `freebsd`; and Linux's reader,
/// which is an older bko-holt's, takes it as schema 1.
#[test]
fn an_older_bko_holt_reads_the_document() {
    let m = meta(&mut source(false));
    let v = m.to_value();
    let keys: Vec<&str> = v
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "schema", "mode", "uid", "gid", "atime_ns", "mtime_ns", "ctime_ns", "xattrs", "flags",
            "projid", "freebsd"
        ]
    );
    let old = crate::load::rootmeta::RootMeta::of_layout(&layout(&m))
        .unwrap()
        .unwrap();
    assert_eq!((old.mode, old.uid, old.gid), (0o1751, 0, 20));
    assert_eq!((old.atime, old.mtime), (m.atime, m.mtime));
    assert_eq!((old.flags, old.projid, old.xattrs.len()), (None, None, 0));
}

#[test]
fn a_linux_document_is_not_ours() {
    let linux = crate::json::parse(r#"{"snapshot_root": {"schema": 1, "mode": 493}}"#).unwrap();
    assert_eq!(RootMeta::of_layout(&linux), Ok(None));
    assert!(!is_freebsds(linux.get(KEY).unwrap()));
    assert_eq!(RootMeta::of_layout(&Obj::new().build()), Ok(None));
}

#[test]
fn a_bad_document_is_refused() {
    let m = meta(&mut source(true));
    let with = |own: bool, k: &str, x: Value| {
        let mut v = m.to_value();
        let at = if own {
            v.get_mut(MEMBER).unwrap()
        } else {
            &mut v
        };
        at.put(k, x);
        RootMeta::of_layout(&Obj::new().set(KEY, v).build()).unwrap_err()
    };
    let json = |s: &str| crate::json::parse(s).unwrap();
    for (own, k, x, want) in [
        (false, "schema", "2", "its schema is 2"),
        (true, "schema", "2", "its freebsd schema is 2"),
        (false, "mode", "36864", "more than permission bits"),
        (false, "uid", "-1", "its uid"),
        (false, "ctime_ns", "\"x\"", "its ctime_ns"),
        (true, "flags", "null", "its flags"),
        (true, "acls", "null", "its acls isn't a list"),
        (
            true,
            "acls",
            r#"[{"type": "acl", "entries": []}]"#,
            "isn't access",
        ),
        (
            true,
            "acls",
            r#"[{"type": "nfs4", "entries": []}]"#,
            "0 entries",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "trusted", "name": "a", "hex": ""}]"#,
            "namespace",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "user", "name": "", "hex": ""}]"#,
            "name isn't one",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "user", "name": "a", "hex": "f"}]"#,
            "isn't hex",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "user", "name": "a", "hex": ""}, {"namespace": "user", "name_hex": "61", "hex": ""}]"#,
            "user.a is there twice",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "system", "name": "posix1e.acl_access", "hex": "00"}]"#,
            "system.posix1e.acl_access is where UFS stores an ACL",
        ),
        (
            true,
            "xattrs",
            r#"[{"namespace": "system", "name_hex": "6e6673342e61636c", "hex": "00"}]"#,
            "system.nfs4.acl is where UFS stores an ACL",
        ),
        (true, "project", r#"{"id": 1}"#, "inherit"),
        (true, "unread", r#"[{"what": "x"}]"#, "unread"),
    ] {
        let got = with(own, k, json(x));
        assert!(got.contains(want), "{k} {x}: {got}");
    }
}

/// Everything comes back, the flags last; a second run changes nothing.
#[test]
fn a_new_root_gets_the_sources_metadata() {
    for zfs in [false, true] {
        let m = meta(&mut source(zfs));
        let mut t = Fake::new(zfs);
        let r = apply(p(), &m, &mut t);
        assert_eq!((&r.warnings, &r.failed), (&vec![], &vec![]), "zfs {zfs}");
        assert_eq!(but_ctime(meta(&mut t)), but_ctime(m.clone()));
        assert_eq!(t.calls.last().unwrap(), "set_flags");
        let last = |c: &str| t.calls.iter().rposition(|x| x == c).unwrap();
        assert!(last("chmod") < last("set_acl"), "{:?}", t.calls);
        assert!(last("set_acl") < last("set_times"), "{:?}", t.calls);
        assert!(last("set_xattr") < last("set_times"), "{:?}", t.calls);
        assert!(last("chown") < last("chmod"), "{:?}", t.calls);
        t.calls.clear();
        assert_eq!(apply(p(), &m, &mut t), Report::default());
        assert!(t.calls.is_empty(), "{:?}", t.calls);
    }
}

/// Another attempt's flags, ACLs and attributes go first, whatever they were.
#[test]
fn a_locked_root_of_another_attempt_is_made_the_sources() {
    for zfs in [false, true] {
        // The source is plain, the target has everything.
        let m = meta(&mut Fake::new(zfs));
        let mut t = source(zfs);
        t.st.btime = ts(1_900_000_000, 0);
        t.st.flags |= 0x0010_0000;
        let r = apply(p(), &m, &mut t);
        assert_eq!((&r.warnings, &r.failed), (&vec![], &vec![]), "zfs {zfs}");
        // (UFS's own two stay the kernel's.)
        assert_eq!(but_ctime(meta(&mut t)), but_ctime(m));
        // And the other way: another ACL than the source's.
        let m = meta(&mut source(zfs));
        let mut t = source(zfs);
        let kind = if zfs { AclType::Nfs4 } else { AclType::Access };
        let mut other = m.acl(kind).unwrap().clone();
        let named = other.iter_mut().find(|e| e.id != UNDEFINED_ID).unwrap();
        named.id = 99;
        t.put(kind, other);
        let r = apply(p(), &m, &mut t);
        assert_eq!((&r.warnings, &r.failed), (&vec![], &vec![]), "zfs {zfs}");
        assert_eq!(but_ctime(meta(&mut t)), but_ctime(m));
    }
}

#[test]
fn unlock_takes_only_the_restricting_flags_off() {
    let mut t = source(true);
    let line = unlock(p(), &mut t).unwrap().unwrap();
    assert_eq!(line, "flags schg taken off for now");
    assert_eq!(t.st.flags, 1);
    t.calls.clear();
    assert_eq!(unlock(p(), &mut t), Ok(None));
    assert!(t.calls.is_empty());
    t.st.mode = 0o100_644;
    assert!(unlock(p(), &mut t).unwrap_err().contains("not a directory"));
}

/// Before a second try: what new files in the directory would inherit, or be
/// refused for, goes; the rest stays, and `apply` brings all of it back.
#[test]
fn way_is_made_for_a_second_try() {
    for zfs in [false, true] {
        let mut s = source(zfs);
        if zfs {
            let mut a = nfs4_acl(0o711);
            a[0].flags = 0x1;
            s.put(AclType::Nfs4, a);
        }
        let m = meta(&mut s);
        let mut t = Fake::new(zfs);
        assert_eq!(make_way(p(), &mut t), Report::default(), "a first run");
        assert!(t.calls.is_empty());
        apply(p(), &m, &mut t);
        let r = make_way(p(), &mut t);
        assert_eq!((&r.warnings, &r.failed), (&vec![], &vec![]));
        assert_eq!(r.done.len(), if zfs { 3 } else { 2 }, "{:?}", r.done);
        let now = meta(&mut t);
        assert_eq!(now.flags, 1);
        assert_eq!(now.mode, m.mode);
        assert_eq!(now.xattrs, m.xattrs);
        if zfs {
            assert_eq!(
                (now.project.unwrap().id, now.project.unwrap().inherit),
                (77, false)
            );
            assert!(now.acls.is_empty());
        } else {
            assert_eq!(now.acls, [(AclType::Access, posix_acl())]);
        }
        t.calls.clear();
        assert_eq!(make_way(p(), &mut t), Report::default());
        assert!(t.calls.is_empty());
        let r = apply(p(), &m, &mut t);
        assert_eq!((&r.warnings, &r.failed), (&vec![], &vec![]));
        assert_eq!(but_ctime(meta(&mut t)), but_ctime(m.clone()));
        // An ACL nobody inherits stays; what can't be taken off fails.
        t.refuse = vec![
            ("set_project", 5),
            ("remove_default_acl", 5),
            ("set_acl", 5),
        ];
        let r = make_way(p(), &mut t);
        assert_eq!(r.failed.len(), if zfs { 2 } else { 1 }, "{r:?}");
    }
    let mut t = source(true);
    make_way(p(), &mut t);
    assert_eq!(meta(&mut t).acls.len(), 1);
    let mut t = source(false);
    t.kind = AclKind::None;
    assert_eq!(make_way(p(), &mut t).failed, Vec::<String>::new());
}

/// A UFS root's metadata onto ZFS: what ZFS hasn't is named, the rest is set.
#[test]
fn what_the_target_cannot_hold_is_named() {
    let m = meta(&mut source(false));
    let mut t = Fake::new(true);
    let r = apply(p(), &m, &mut t);
    assert_eq!(r.failed, Vec::<String>::new());
    let w = r.warnings.join("\n");
    assert_eq!(r.warnings.len(), 3, "{w}");
    assert!(w.contains("POSIX.1e access ACL (5 entries)"), "{w}");
    assert!(w.contains("POSIX.1e default ACL (5 entries)"), "{w}");
    assert!(w.contains("flags uchg: the target's file system"), "{w}");
    assert_eq!(t.st.flags, 1, "nodump, which ZFS has, is set");
    // The mask alone never widens the owning group's access.
    assert_eq!(t.st.mode & 0o7777, 0o1701);
    assert_eq!(t.st.mtime, MTIME);

    // And ZFS's onto a UFS mounted without ACLs.
    let m = meta(&mut source(true));
    let mut t = Fake::new(false);
    t.kind = AclKind::None;
    let r = apply(p(), &m, &mut t);
    assert_eq!(r.failed, Vec::<String>::new());
    let w = r.warnings.join("\n");
    assert_eq!(r.warnings.len(), 2, "{w}");
    assert!(w.contains("NFSv4 ACL"), "{w}");
    assert!(w.contains("ZFS project 77, inherited"), "{w}");
    assert_eq!(t.st.mode & 0o7777, 0o1711);
}

#[test]
fn an_acl_that_is_refused_never_widens_the_group() {
    let m = meta(&mut source(false));
    let mut t = Fake::new(false);
    t.refuse.push(("set_acl", 28));
    let r = apply(p(), &m, &mut t);
    assert_eq!(t.st.mode & 0o7777, 0o1701);
    assert_eq!(r.failed.len(), 2, "{:?}", r.failed);
    assert!(r.failed[0].starts_with("POSIX.1e access ACL (5 entries): "));
    assert!(
        r.warnings
            .iter()
            .any(|w| w.starts_with("mode 1701, not 1751"))
    );
    // The rest is done all the same.
    assert_eq!((t.st.mtime, t.st.flags), (MTIME, 3));
}

/// A call that fails is said once, by name, and the rest is still done.
#[test]
fn each_failure_is_named() {
    for (call, want) in [
        ("chown", "owner 0:20"),
        ("chmod", "mode 1711"),
        ("set_xattr", "extended attribute user.note"),
        ("set_project", "ZFS project 77"),
        ("set_times", "atime and mtime"),
        ("set_flags", "flags nodump,schg"),
    ] {
        let m = meta(&mut source(true));
        let mut t = Fake::new(true);
        t.refuse.push((call, 5));
        let r = apply(p(), &m, &mut t);
        assert!(
            r.failed.iter().any(|f| f.starts_with(want)),
            "{call}: {:?}",
            r.failed
        );
        assert!(
            !r.failed.iter().any(|f| f.contains(", not ")),
            "{call} said twice: {:?}",
            r.failed
        );
        assert!(call == "set_times" || t.st.mtime == MTIME, "{call}");
    }
}

/// What a file system takes without an error and doesn't keep.
#[test]
fn what_silently_did_not_stick_fails() {
    let m = meta(&mut source(true));
    let mut now = m.clone();
    now.flags = 0;
    now.mode = 0o755;
    now.xattrs.remove(0);
    now.xattrs[0].value = b"other".to_vec();
    now.acls.clear();
    let names: Vec<String> = differences(&m, &now).into_iter().map(|(w, _)| w).collect();
    assert_eq!(
        names,
        [
            "mode",
            "flags",
            "NFSv4 ACL",
            "extended attribute user.note",
            "extended attribute user.\\xffodd"
        ]
    );
    assert!(differences(&m, &m).is_empty());
}

#[test]
fn a_birth_time_that_cannot_be_had_warns() {
    // Later than the mtime: a file system lowers it to that.
    let mut s = source(false);
    s.st.btime = ts(MTIME.sec + 50, 0);
    let m = meta(&mut s);
    let mut t = Fake::new(false);
    let r = apply(p(), &m, &mut t);
    assert_eq!(r.failed, Vec::<String>::new());
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    assert!(r.warnings[0].starts_with("birth time is 1000000000.123456789, not 1000000050"));
    assert_eq!(t.st.mtime, MTIME);
}

#[test]
fn what_could_not_be_read_is_in_the_document_and_said() {
    let mut s = source(false);
    s.refuse = vec![("list_system", 1), ("acl", 5)];
    let m = meta(&mut s);
    let v = m.to_value();
    let lines = unread(&v);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].starts_with("the POSIX.1e access ACL: "),
        "{lines:?}"
    );
    assert!(lines[2].starts_with("the system extended attributes: "));
    let mut t = Fake::new(false);
    t.add(Space::System, b"kept", b"");
    let r = apply(p(), &m, &mut t);
    assert_eq!(r.failed, Vec::<String>::new());
    assert_eq!(r.warnings.len(), 4, "{:?}", r.warnings);
    assert!(r.warnings[2].contains("the backup couldn't read it"));
    // Not taken off: the source may have had it.
    assert!(t.xattrs.contains_key(&(2, b"kept".to_vec())));

    // An ACL on a UFS that isn't mounted with ACLs.
    let mut s = source(false);
    s.kind = AclKind::None;
    let m = meta(&mut s);
    assert_eq!(m.unread.len(), 2, "{:?}", m.unread);
    assert_eq!(m.unread[0].0, "the ACL in system.posix1e.acl_access");
    assert!(
        m.unread[0].1.contains("mounted without them"),
        "{:?}",
        m.unread
    );
    assert!(
        m.unread[0].1.contains("mount it with -o acls"),
        "{:?}",
        m.unread
    );
    // With no ACLs on, and no way to see whether there is one.
    s.refuse = vec![("list_system", 1)];
    let m = meta(&mut s);
    let of: Vec<&str> = m.unread.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(of, ["the system extended attributes", "the ACLs"]);
    assert!(m.hides_an_access_acl());
    // One mounted with ACLs has said what it has.
    s.kind = AclKind::Posix;
    let m = meta(&mut s);
    assert_eq!(m.unread.len(), 1, "{:?}", m.unread);
    assert!(!m.hides_an_access_acl());

    s.st.mode = 0o100_644;
    assert!(read(p(), &mut s).is_err());
}

/// group::--- with mask::rwx is mode 0770: the ACL unread, the owning group
/// gets nothing, and it's said; a rerun does the same and changes nothing.
#[test]
fn an_unread_access_acl_never_widens_the_group() {
    let mut s = source(false);
    s.st.mode = DIR | 0o1771;
    for unread in ["acl", "list", "kind"] {
        s.refuse = Vec::new();
        s.kind = AclKind::Posix;
        match unread {
            "acl" => s.refuse = vec![("acl", 5)],
            "kind" => s.refuse = vec![("acl_kind", 5)],
            _ => s.kind = AclKind::None,
        }
        let m = meta(&mut s);
        assert_eq!(m.mode, 0o1771, "the document keeps the mode as it is");
        let back = RootMeta::of_layout(&layout(&m)).unwrap().unwrap();
        for mut t in [Fake::new(false), Fake::new(true)] {
            for round in 0..2 {
                let r = apply(p(), &back, &mut t);
                assert_eq!(r.failed, Vec::<String>::new(), "{unread}");
                let w = r.warnings.join("\n");
                assert!(
                    w.contains("mode 1701, not 1771: the group bits are cleared"),
                    "{w}"
                );
                assert!(w.contains("chmod 1771 /"), "{w}");
                assert!(w.contains("chflags(1)"), "{w}");
                assert_eq!(t.st.mode & 0o7777, 0o1701, "{unread} {round}");
            }
        }
    }
    // Without group bits there is nothing to clear, or to say.
    s.st.mode = DIR | 0o1701;
    let r = apply(p(), &meta(&mut s), &mut Fake::new(false));
    assert!(!r.warnings.iter().any(|w| w.contains("cleared")));
    // Nor where only the default ACL is unread.
    let mut m = meta(&mut source(false));
    m.acls.retain(|(t, _)| *t == AclType::Access);
    m.unread = vec![("the POSIX.1e default ACL".into(), "x".into())];
    assert!(!m.hides_an_access_acl());
}

/// A file system that takes ACLs says EINVAL to a bad one: a failure.
#[test]
fn a_bad_acl_fails_where_acls_are_taken() {
    for zfs in [false, true] {
        let m = meta(&mut source(zfs));
        let mut t = Fake::new(zfs);
        t.refuse.push(("set_acl", 22));
        let r = apply(p(), &m, &mut t);
        assert!(r.failed.iter().any(|f| f.contains("ACL (")), "{r:?}");
        assert!(
            !r.warnings.iter().any(|w| w.contains("doesn't take it")),
            "{r:?}"
        );
    }
}

/// The trivial ACL of 0755, by `<sys/acl.h>`'s bits: owner@
/// rwxp--aARWcCos, group@ and everyone@ r-x---a-R-c--s.
#[test]
fn trivial_nfs4_acls() {
    let of = |m| {
        nfs4_trivial(m)
            .iter()
            .map(|e| (e.tag, e.perm, e.entry_type))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of(0o755),
        [
            (USER_OBJ, 0xf6f9, 0x100),
            (GROUP_OBJ, 0x9249, 0x100),
            (EVERYONE, 0x9249, 0x100)
        ]
    );
    // Others have more than the group, and the owner less than the group.
    assert_eq!(of(0o705)[0], (USER_OBJ, 0x9, 0x100));
    assert_eq!(of(0o705)[1], (GROUP_OBJ, 0x9, 0x200));
    assert_eq!(of(0o070)[0], (USER_OBJ, 0x39, 0x200));
    // A file system's own filler for the ids no entry uses.
    let zero: Vec<AclEntry> = nfs4_trivial(0o711)
        .into_iter()
        .map(|e| AclEntry { id: 0, ..e })
        .collect();
    assert!(says_no_more(AclType::Nfs4, &zero, 0o711));
    assert!(!says_no_more(AclType::Nfs4, &zero, 0o755));
}

#[test]
fn names_of_flags_and_lists() {
    assert_eq!(flags_text(0), "none");
    assert_eq!(flags_text(0x0002_0001), "nodump,schg");
    assert_eq!(flags_text(0x4000_0000), "0x40000000");
    assert_eq!(flags_text(RESTRICTING).split(',').count(), 7);
    assert_eq!(
        list_names(b"\x01a\x02\xff\x00"),
        Some(vec![b"a".to_vec(), b"\xff\0".to_vec()])
    );
    assert_eq!(list_names(b""), Some(vec![]));
    assert_eq!(list_names(b"\x03ab"), None);
}

/// load's plan for the corpus' G with ROOT as its `snapshot_root`.
fn plan(g: &str, root: Option<Value>, extra: &[&str]) -> crate::load::commands::Built {
    plan_on(g, ("vtbd0", "vtbd1"), root, extra)
}

/// The same, its disk FROM onto TO.
fn plan_on(
    g: &str,
    (from, to): (&str, &str),
    root: Option<Value>,
    extra: &[&str],
) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let text = std::fs::read_to_string(format!(
        "{}/tests/corpus/{g}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut v = crate::json::parse(&text).unwrap();
    if let Some(r) = root {
        v.put(KEY, r);
    }
    let l = Layout::from_json(v).unwrap();
    let a: Vec<String> = ["l.json", "--map", &format!("{from}={to}")]
        .iter()
        .chain(extra)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(from.into(), to.into())],
            ..Mapping::default()
        },
    )
}

fn stage(b: &crate::load::commands::Built, s: crate::load::Stage) -> Vec<Cmd> {
    b.stages
        .iter()
        .find(|(x, _)| *x == s)
        .map(|(_, c)| c.clone())
        .unwrap()
}

/// What a step says or runs, for a comparison of two plans.
fn shape(c: &[Cmd]) -> Vec<String> {
    c.iter()
        .map(|c| format!("{:?} {:?} {:?} {:?}", c.argv, c.write, c.stdin, c.why))
        .collect()
}

#[test]
fn load_puts_it_back_after_the_archiver_and_last_of_all() {
    use crate::load::Stage;
    let repo = ["--repo", "/srv/r", "--snapshot", "1a2b3c4d"];
    for g in ["freebsd14", "freebsd15", "ghostbsd26"] {
        let m = meta(&mut source(true));
        let b = plan(g, Some(m.to_value()), &repo);
        let none = plan(g, None, &repo);
        assert_eq!(b.problems, none.problems, "{g}");
        let option = |c: &Cmd| {
            (c.argv.get(1).map(String::as_str) == Some("root-meta")).then(|| c.argv[3..].join(" "))
        };
        let last = format!("--layout {}", layout_file());
        for s in [Stage::Restore, Stage::Boot] {
            let (c, plain) = (stage(&b, s), stage(&none, s));
            let of: Vec<String> = c.iter().filter_map(option).collect();
            assert_eq!(of, ["--unlock".to_string(), last.clone()], "{g} {s:?}");
            // Nothing else is another: the plan without one, and four steps.
            let mut rest = c.clone();
            if s == Stage::Boot {
                // The log once more, as the copy before it.
                let again = rest.pop().unwrap();
                assert_eq!(again.argv[1], "log-copy", "{g}");
                assert!(plain.iter().any(|c| c.argv == again.argv), "{g}");
            }
            let end = rest.split_off(rest.len() - 3);
            let at = rest.iter().position(|c| option(c).is_some()).unwrap();
            rest.remove(at);
            assert_eq!(shape(&rest), shape(&plain), "{g} {s:?}");
            assert_eq!(option(&end[2]).as_deref(), Some(last.as_str()));
            assert!(end[2].warns);
            let doc = crate::json::parse(end[1].stdin.as_deref().unwrap()).unwrap();
            assert_eq!(RootMeta::of_layout(&doc), Ok(Some(m.clone())));
            if s == Stage::Restore {
                assert!(at < c.iter().position(|c| c.archiver).unwrap(), "{g}");
            }
        }
        // A snapshot of a path has its root's node: today's note, no step.
        let path = ["--repo", "/srv/r", "--snapshot", "1a2b3c4d:/mnt/bko-src"];
        let old = plan(g, Some(m.to_value()), &path);
        let without = plan(g, None, &path);
        assert_eq!(
            shape(&stage(&old, Stage::Boot)),
            shape(&stage(&without, Stage::Boot))
        );
        let r = stage(&old, Stage::Restore);
        assert_eq!(r.len(), stage(&without, Stage::Restore).len() + 1);
        assert!(r.last().unwrap().is_note() && !r.iter().any(|c| option(c).is_some()));
        // No --repo: a note, and the boot stage.
        let hand = plan(g, Some(m.to_value()), &[]);
        assert!(stage(&hand, Stage::Restore).iter().any(|c| {
            c.why
                .as_deref()
                .is_some_and(|w| w.contains("the boot stage puts it back"))
        }));
        assert_eq!(
            stage(&hand, Stage::Boot).iter().filter_map(option).count(),
            2
        );
        // One it can't read: the plan is refused, once.
        let mut v = m.to_value();
        v.get_mut(MEMBER).unwrap().put("schema", 2u32);
        let bad = plan(g, Some(v), &repo).problems;
        let of: Vec<&String> = bad.iter().filter(|p| p.contains(KEY)).collect();
        assert_eq!(of.len(), 1, "{bad:?}");
        assert!(of[0].contains("its freebsd schema is 2"), "{of:?}");
    }
}

/// Other systems' layouts with a FreeBSD document: a note, and no step.
#[test]
fn another_system_only_notes_it() {
    use crate::load::Stage;
    let v = meta(&mut source(true)).to_value();
    let repo = ["--repo", "/srv/r", "--snapshot", "1a2b3c4d"];
    for (g, disks, want) in [
        ("debian13", ("vda", "vdb"), "is a FreeBSD system's"),
        ("netbsd11", ("ld0", "ld1"), "puts it back on Linux only"),
    ] {
        let b = plan_on(g, disks, Some(v.clone()), &repo);
        let none = plan_on(g, disks, None, &repo);
        let hand = stage(&plan_on(g, disks, Some(v.clone()), &[]), Stage::Restore);
        let said = |w: &str| {
            hand.iter()
                .filter_map(|c| c.why.as_ref())
                .any(|x| x.contains(w))
        };
        assert!(said("is a FreeBSD system's") && !said("root-meta"), "{g}");
        assert_eq!(b.problems, none.problems, "{g}");
        let (mut r, plain) = (stage(&b, Stage::Restore), stage(&none, Stage::Restore));
        let at = r
            .iter()
            .position(|c| c.why.as_deref().is_some_and(|w| w.contains(want)))
            .unwrap();
        assert!(r.remove(at).is_note(), "{g}");
        assert_eq!(shape(&r), shape(&plain), "{g}");
        assert_eq!(
            shape(&stage(&b, Stage::Boot)),
            shape(&stage(&none, Stage::Boot)),
            "{g}"
        );
    }
}

/// A document without the `freebsd` member keeps today's note.
#[test]
fn a_document_without_the_member_is_a_note_as_before() {
    use crate::load::Stage;
    let mut v = meta(&mut source(false)).to_value();
    if let Value::Obj(o) = &mut v {
        o.retain(|(k, _)| k != MEMBER);
    }
    let repo = ["--repo", "/srv/r", "--snapshot", "1a2b3c4d"];
    let b = plan("freebsd14", Some(v), &repo);
    let r = stage(&b, Stage::Restore);
    let w = r.last().unwrap().why.clone().unwrap();
    assert!(w.contains("puts it back on Linux only"), "{w}");
    let none = plan("freebsd14", None, &repo);
    assert_eq!(
        shape(&stage(&b, Stage::Boot)),
        shape(&stage(&none, Stage::Boot))
    );
}

/// The kernel's own calls on a directory of `TMPDIR`'s file system, as root:
/// each thing that file system keeps is set and read back.
#[cfg(target_os = "freebsd")]
#[test]
fn the_real_calls_set_and_read_everything() {
    use std::os::unix::fs::MetadataExt;
    let base = std::env::temp_dir().join(format!("bko-rootmeta-{}", std::process::id()));
    let (from, to) = (base.join("from"), base.join("to"));
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    if std::fs::metadata(&base).unwrap().uid() != 0 {
        eprintln!("the_real_calls_set_and_read_everything: not root: nothing tested");
        std::fs::remove_dir_all(&base).unwrap();
        return;
    }
    let kind = Real.acl_kind(&from).unwrap();
    let mut m = read(&from, &mut Real).unwrap();
    assert!(m.unread.is_empty(), "{:?}", m.unread);
    assert!(m.acls.is_empty() && m.xattrs.is_empty(), "{m:?}");
    m.mode = 0o1751;
    m.gid = 20;
    (m.atime, m.mtime, m.btime) = (ts(1_500_000_000, 1), MTIME, Some(BIRTH));
    m.flags |= 0x0010_0001;
    m.acls = match kind {
        AclKind::None => vec![],
        AclKind::Posix => vec![
            (AclType::Access, posix_acl()),
            (AclType::Default, posix_acl()),
        ],
        AclKind::Nfs4 => vec![(AclType::Nfs4, nfs4_acl(0o751))],
    };
    for (space, name, value) in [
        (Space::User, &b"note"[..], &b"a\0b"[..]),
        (Space::User, b"\xffodd", b""),
        (Space::System, b"bko-test", &[7; 3000]),
    ] {
        m.xattrs.push(Xattr {
            space,
            name: name.to_vec(),
            value: value.to_vec(),
        });
    }
    let r = apply(&from, &m, &mut Real);
    assert_eq!((&r.failed, &r.warnings), (&vec![], &vec![]), "{kind:?}");
    // What a backup would record, onto another directory.
    let v = snapshot_root(&from).unwrap();
    let kept = RootMeta::of_layout(&Obj::new().set(KEY, v).build())
        .unwrap()
        .unwrap();
    assert_eq!(differences(&m, &kept), vec![]);
    for round in 0..2 {
        let r = apply(&to, &kept, &mut Real);
        assert_eq!((&r.failed, &r.warnings), (&vec![], &vec![]), "{round}");
        assert_eq!(r.done.is_empty(), round == 1, "{:?}", r.done);
        assert_eq!(differences(&kept, &read(&to, &mut Real).unwrap()), vec![]);
    }
    for d in [&from, &to] {
        unlock(d, &mut Real).unwrap().unwrap();
    }
    std::fs::remove_dir_all(&base).unwrap();
}
