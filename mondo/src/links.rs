//! Which names each file of the backup has on the target as it stands.  A
//! hard link goes to a file and never to a path, which can be another file by
//! the time the link comes.  docs/design/mondo-unpack.md, "Hard links".

use crate::entry::{AclEntry, RelPath, Xattr};
use crate::report::Code;
use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;
use std::rc::Rc;

/// The ACLs of one object, which wait for the run's end.
#[derive(Debug, Default)]
pub struct Acls {
    /// star's, by name.
    pub access: Vec<AclEntry>,
    pub default: Vec<AclEntry>,
    /// Where star has them as attributes: the kernel's form, or XFS's.
    pub values: Vec<Xattr>,
}

impl Acls {
    fn is_empty(&self) -> bool {
        self.access.is_empty() && self.default.is_empty() && self.values.is_empty()
    }

    fn cost(&self) -> usize {
        let entry = |e: &AclEntry| size_of::<AclEntry>() + e.who.as_ref().map_or(0, Vec::len);
        let value = |(name, value): &Xattr| size_of::<Xattr>() + name.len() + value.len();
        let entries = self.access.iter().chain(&self.default).map(entry);
        let values = self.values.iter().map(value);
        size_of::<Self>() + entries.chain(values).sum::<usize>()
    }
}

/// An inode of the target.
#[derive(Debug, Default)]
struct Object {
    /// `Entry::file` in this set.
    file: Option<u64>,
    /// What is on the report about it, and so about each name it gets.
    faults: Vec<Code>,
    /// The file has another inode too, which this one couldn't be linked to.
    is_copy: bool,
    acls: Option<Box<Acls>>,
    /// `OBJECT` and its ACLs, without its names.
    cost: usize,
}

/// About what an object and a name take, the maps' and the allocator's own
/// room included.
const OBJECT: usize = 256;
const NAME: usize = 176;

/// The two maps share one copy of the path.
fn name_cost(path: &RelPath) -> usize {
    NAME + path.bytes().len()
}

/// The names of this set's files, and of the objects of all sets whose ACLs
/// wait.  The caller says how much more memory it may take: what no longer
/// fits isn't remembered.
#[derive(Debug, Default)]
pub struct Links {
    /// The object a path is a name of, and the name's key in `names`.
    paths: HashMap<Rc<RelPath>, (u64, u64)>,
    /// By object, then in the order they came.
    names: BTreeMap<(u64, u64), Rc<RelPath>>,
    /// In the order they were made.
    objects: BTreeMap<u64, Object>,
    /// By `Entry::file`: the inodes a later name can be linked to, no two of
    /// them on one file system.
    files: HashMap<u64, Vec<u64>>,
    /// The last key given out, to an object or a name.
    next: u64,
    /// Where the keys of this set's objects begin.
    first: u64,
    lacks: bool,
    cost: usize,
}

impl Links {
    pub fn cost(&self) -> usize {
        self.cost
    }

    /// Whether some name of this set isn't remembered, for want of memory.
    pub fn lacks_some(&self) -> bool {
        self.lacks
    }

    fn key(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn add_name(&mut self, path: &RelPath, object: u64) {
        let key = (object, self.key());
        let path = Rc::new(path.clone());
        self.cost += NAME + path.bytes().len();
        self.names.insert(key, path.clone());
        self.paths.insert(path, key);
    }

    fn add_object(&mut self, path: &RelPath, file: Option<u64>) -> u64 {
        // autoreviewed: original kept
        let id = self.key();
        let object = Object {
            file,
            cost: OBJECT,
            ..Object::default()
        };
        self.objects.insert(id, object);
        self.cost += OBJECT;
        self.add_name(path, id);
        id
    }

    fn names_of(&self, object: u64) -> impl Iterator<Item = &RelPath> {
        let all = (object, 0)..=(object, u64::MAX);
        self.names.range(all).map(|(_, path)| &**path)
    }

    /// PATH is no longer what it was.  An object without a name is no more.
    pub fn forget(&mut self, path: &RelPath) {
        let Some(key) = self.paths.remove(path) else {
            return;
        };
        self.names.remove(&key);
        self.cost -= NAME + path.bytes().len();
        if self.names_of(key.0).next().is_none() {
            self.drop_object(key.0);
        }
    }

    fn drop_object(&mut self, id: u64) {
        // autoreviewed: original kept
        while let Some((&key, path)) = self.names.range((id, 0)..=(id, u64::MAX)).next() {
            self.cost -= NAME + path.bytes().len();
            self.paths.remove(path);
            self.names.remove(&key);
        }
        self.unlist(id);
        if let Some(o) = self.objects.remove(&id) {
            self.cost -= o.cost;
        }
    }

    /// No later name is to be linked to this object.
    fn unlist(&mut self, id: u64) {
        // autoreviewed: original kept
        let Some(file) = self.objects.get(&id).and_then(|o| o.file) else {
            return;
        };
        if let Some(all) = self.files.get_mut(&file) {
            all.retain(|&o| o != id);
            if all.is_empty() {
                self.files.remove(&file);
            }
        }
    }

    /// Another set begins, or the big files: `Entry::file` counts anew.  Only
    /// the objects whose ACLs wait stay.
    pub fn next_set(&mut self) {
        // autoreviewed: original kept
        self.files.clear();
        self.lacks = false;
        let ids: Vec<u64> = self.objects.range(self.first..).map(|(&i, _)| i).collect();
        for id in ids {
            match self.objects.get_mut(&id) {
                Some(o) if o.acls.is_some() => {
                    o.file = None;
                    o.faults = Vec::new();
                    o.is_copy = false;
                }
                _ => self.drop_object(id),
            }
        }
        self.first = self.next + 1;
    }

    /// PATH is now an object of its own: FILE, or with `None` one that has
    /// no other names.  ROOM is how much memory there is.
    pub fn made(&mut self, path: &RelPath, file: Option<u64>, room: usize) {
        self.forget(path);
        let Some(n) = file else { return };
        if OBJECT + NAME + path.bytes().len() > room {
            self.lacks = true;
            return;
        }
        let id = self.add_object(path, file);
        self.files.entry(n).or_default().push(id);
    }

    /// PATH is now one more name of the object that TO names.  False if it
    /// isn't remembered and an ACL waits for the object.
    #[must_use]
    pub fn linked(&mut self, path: &RelPath, to: &RelPath, room: usize) -> bool {
        // autoreviewed: original kept
        self.forget(path);
        let Some(&(id, _)) = self.paths.get(to) else {
            self.lacks = true;
            return true;
        };
        if NAME + path.bytes().len() > room {
            self.lacks = true;
            return self.objects.get(&id).is_none_or(|o| o.acls.is_none());
        }
        self.add_name(path, id);
        true
    }

    /// Whether PATH is a name of FILE as it is.
    pub fn is_name(&self, path: &RelPath, file: Option<u64>) -> bool {
        file.is_some() && self.object(path).is_some_and(|o| o.file == file)
    }

    /// A name of FILE's Nth inode on the target.
    pub fn name(&self, file: Option<u64>, n: usize) -> Option<&RelPath> {
        self.names_of(*self.files.get(&file?)?.get(n)?).next()
    }

    fn object(&self, path: &RelPath) -> Option<&Object> {
        self.objects.get(&self.paths.get(path)?.0)
    }

    fn object_mut(&mut self, path: &RelPath) -> Option<&mut Object> {
        self.objects.get_mut(&self.paths.get(path)?.0)
    }

    /// No later name is to be linked to PATH's inode.  It's remembered only
    /// if an ACL waits for it.
    pub fn not_linkable(&mut self, path: &RelPath) {
        let Some(&(id, _)) = self.paths.get(path) else {
            return;
        };
        if self.object(path).is_some_and(|o| o.acls.is_some()) {
            self.unlist(id);
        } else {
            self.drop_object(id);
        }
    }

    /// PATH can't be opened: no later name is to be linked to it.  The last
    /// name an ACL waits under stays, so that the loss is reported.
    pub fn not_there(&mut self, path: &RelPath) {
        let object = self.paths.get(path).map(|p| p.0);
        if object.is_some_and(|id| self.names_of(id).nth(1).is_some()) {
            self.forget(path);
        } else {
            self.not_linkable(path);
        }
    }

    /// PATH's object is a copy, as it couldn't be linked to the file's other
    /// names.
    pub fn copied(&mut self, path: &RelPath) {
        if let Some(object) = self.object_mut(path) {
            object.is_copy = true;
        }
    }

    pub fn is_copy(&self, path: &RelPath) -> bool {
        self.object(path).is_some_and(|o| o.is_copy)
    }

    /// CODES are on the report about PATH's object.  One that isn't
    /// remembered gets no more names, so there is nothing to keep.
    pub fn faulty(&mut self, path: &RelPath, codes: Vec<Code>) {
        if let Some(object) = self.object_mut(path) {
            object.faults = codes;
        }
    }

    pub fn faults(&self, path: &RelPath) -> &[Code] {
        self.object(path).map_or(&[], |o| &o.faults)
    }

    /// ACLS wait for PATH's object, in place of those before; none is fine
    /// and changes nothing.  False if they don't fit into ROOM, all of them:
    /// what those before took isn't counted off.
    #[must_use]
    pub fn acls(&mut self, path: &RelPath, acls: Acls, room: usize) -> bool {
        // autorewritten
        if acls.is_empty() {
            return true;
        }
        let known = self.paths.get(path).map(|&(object, _)| object);
        let cost = acls.cost();
        let mut needed = cost;
        if known.is_none() {
            needed += OBJECT + name_cost(path);
        }
        if needed > room {
            return false;
        }
        let id = known.unwrap_or_else(|| self.add_object(path, None));
        if let Some(object) = self.objects.get_mut(&id) {
            self.cost -= object.cost;
            object.cost = OBJECT + cost;
            self.cost += object.cost;
            object.acls = Some(Box::new(acls));
        }
        true
    }

    pub fn has_acls(&self, path: &RelPath) -> bool {
        self.object(path).is_some_and(|o| o.acls.is_some())
    }

    /// Each object whose ACLs wait, in the order they were made, with its
    /// names, the oldest first.
    pub fn waiting(&self) -> impl Iterator<Item = (&Acls, impl Iterator<Item = &RelPath>)> {
        self.objects.iter().filter_map(|(&id, object)| {
            let acls = object.acls.as_deref()?;
            Some((acls, self.names_of(id)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::testing::rel;

    const ROOM: usize = 1 << 20;

    fn acl() -> Acls {
        Acls {
            values: vec![(b"a".to_vec(), b"v".to_vec())],
            ..Acls::default()
        }
    }

    fn waiting(l: &Links) -> Vec<Vec<String>> {
        let show = |n: &RelPath| n.show();
        l.waiting().map(|(_, n)| n.map(show).collect()).collect()
    }

    #[test]
    fn a_file_is_found_by_any_name_it_still_has() {
        // autoreviewed: original kept
        let mut l = Links::default();
        let f = Some(7);
        l.made(&rel("a"), f, ROOM);
        assert!(l.linked(&rel("b"), &rel("a"), ROOM) && l.linked(&rel("c"), &rel("b"), ROOM));
        l.faulty(&rel("b"), vec![Code::Owner]);
        assert_eq!((l.name(f, 0), l.name(f, 1)), (Some(&rel("a")), None));
        // Another file takes a name, then a second inode a second one.
        l.made(&rel("a"), Some(8), ROOM);
        assert!(!l.is_name(&rel("a"), f) && l.is_name(&rel("c"), f));
        l.made(&rel("b"), f, ROOM);
        l.copied(&rel("b"));
        assert_eq!(
            (l.name(f, 0), l.name(f, 1)),
            (Some(&rel("c")), Some(&rel("b")))
        );
        assert!(l.is_copy(&rel("b")) && !l.is_copy(&rel("c")));
        assert_eq!(l.faults(&rel("c")), [Code::Owner]);
        assert_eq!(
            (l.faults(&rel("a")), l.faults(&rel("b"))),
            (&[][..], &[][..])
        );
        l.not_linkable(&rel("c"));
        assert_eq!((l.name(f, 0), l.name(f, 1)), (Some(&rel("b")), None));
        // One that can't have other names takes the last one.
        l.made(&rel("b"), None, ROOM);
        assert_eq!(l.name(f, 0), None);
        assert!(!l.lacks_some());
        l.next_set();
        assert_eq!((l.cost(), l.name(Some(8), 0)), (0, None));
        assert!(l.paths.is_empty() && l.names.is_empty() && l.objects.is_empty());
    }

    #[test]
    fn an_acl_waits_for_the_file_under_the_names_it_has_left() {
        // autoreviewed: original kept
        let mut l = Links::default();
        l.made(&rel("a"), Some(1), ROOM);
        assert!(l.acls(&rel("a"), acl(), ROOM) && l.acls(&rel("a"), Acls::default(), 0));
        assert!(l.linked(&rel("b"), &rel("a"), ROOM) && l.linked(&rel("c"), &rel("a"), ROOM));
        assert!(l.acls(&rel("dir"), acl(), ROOM));
        l.made(&rel("a"), Some(2), ROOM);
        assert!(l.has_acls(&rel("b")) && !l.has_acls(&rel("a")));
        let cost = l.cost();
        l.next_set();
        assert!(l.cost() < cost); // the new a has nothing waiting
        l.made(&rel("b"), None, ROOM);
        assert_eq!(waiting(&l), [["/c"], ["/dir"]]);
        // Not linked to any more, and still waited for.
        l.not_linkable(&rel("c"));
        l.forget(&rel("dir"));
        assert_eq!(waiting(&l), [["/c"]]);
        l.not_there(&rel("c"));
        assert_eq!(waiting(&l), [["/c"]]);
        l.forget(&rel("c"));
        assert_eq!((l.cost(), waiting(&l).len()), (0, 0));
    }

    /// The time this thread has had of a processor, in nanoseconds: how busy
    /// the machine is doesn't count.
    fn busy() -> u64 {
        let all = std::fs::read_to_string("/proc/thread-self/schedstat");
        let all = all.expect("a kernel that counts it");
        all.split(' ').next().unwrap().parse().unwrap()
    }

    /// The work for one file with N names.
    fn work(n: usize) -> u64 {
        // autoreviewed: original kept
        let names: Vec<_> = (0..n).map(|i| rel(&i.to_string())).collect();
        let mut l = Links::default();
        let start = busy();
        l.made(&names[0], Some(1), usize::MAX);
        l.made(&rel("far"), Some(1), usize::MAX);
        for n in &names[1..] {
            assert!(l.linked(n, &names[0], usize::MAX));
        }
        for n in names.iter().rev() {
            l.made(n, Some(2), usize::MAX);
        }
        assert_eq!(l.name(Some(1), 0), Some(&rel("far")));
        busy() - start
    }

    /// Each used to be looked for in a list of all: eight times the names were
    /// 64 times the work.
    #[test]
    fn a_file_with_very_many_names_is_no_work_to_speak_of() {
        let best = |n| (0..3).map(|_| work(n)).min().unwrap();
        let (few, many) = (best(12_500), best(100_000));
        assert!(many < 24 * few, "{few} and {many} ns");
    }

    #[test]
    fn what_does_not_fit_is_not_remembered_and_that_is_known() {
        // autoreviewed: original kept
        let mut l = Links::default();
        l.made(&rel("a"), Some(1), ROOM);
        assert!(l.linked(&rel("b"), &rel("a"), 0) && l.lacks_some());
        assert!(l.acls(&rel("a"), acl(), ROOM) && !l.linked(&rel("b"), &rel("a"), 0));
        assert!(!l.acls(&rel("d"), acl(), OBJECT));
        l.next_set();
        assert!(!l.lacks_some());
        l.made(&rel("c"), Some(1), 0);
        assert!(l.lacks_some() && l.name(Some(1), 0).is_none());
        l.made(&rel("d"), None, 0);
        assert!(!l.linked(&rel("d"), &rel("a"), 0)); // its ACL waits still
    }
}
