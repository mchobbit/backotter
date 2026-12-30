//! An installed deepin 25 for `source open` (a child of `open`, as `extra`
//! is; docs/design/deepin.md, "The installed system, read on x13").  Its
//! root filesystem, Roota, isn't one a system can be read from alone: an
//! `/etc/fstab` and the ostree deployments, no os-release, an empty `/usr`.
//! It is told by those files; `/persistent` is mounted right after it, and
//! the layers of `/usr`, `/etc` and `/opt` are worked out as deepin's
//! initramfs would (`crate::deepin::Deployment::stack`).  Nothing is mounted
//! over the tree, which stays the one a backup takes.  The layers go into
//! the state file (`State::view`): `read_in` reads the installed system's
//! names through them, and a dump chrooted into the altroot mounts them for
//! itself (`super::super::view`).

use super::super::state::View;
use super::{MOUNTABLE, Opener, R, Refusal, parse, refuse, refuse_dev};
use crate::deepin::{BASES, Deployment, OVERLAID, STATUS_LIST, Tree, status_ids};

/// The second filesystem's mount point.
const PERSISTENT: &str = "/persistent";
/// What deepin binds from `/persistent` at boot: a directory there by the
/// name of the one it is bound on.  It binds `/var/usrlocal` on `/usr/local`
/// too, which isn't here.
const BOUND: [&str; 3] = ["var", "home", "root"];

impl Opener<'_> {
    /// Whether the filesystem mounted at DIR is a deepin's Roota.
    pub(super) fn is_deepin_root(&self, dir: &str) -> bool {
        self.h.lexists(&format!("{dir}/etc/fstab"))
            && self.h.is_real_dir(&format!("{dir}{BASES}"))
            && self.h.is_real_dir(&format!("{dir}{PERSISTENT}"))
    }

    /// ABS (from the installed system's root), when no link is on the way.
    fn plain(&self, abs: &str) -> Option<String> {
        let want = format!("{}{abs}", self.o.altroot);
        self.in_root(&self.o.altroot, abs)
            .filter(|path| *path == want)
    }

    /// The deployment GRUB starts by default, read off the mounted root and
    /// `/persistent`, which is mounted here: its layers go into the state.
    pub(super) fn deepin_view(&mut self) -> R<()> {
        // autorewritten
        self.mount_persistent()?;
        // What is there only through a link isn't taken (`plain`).
        let tree = Tree {
            read: &|file| self.h.read(&self.plain(file)?),
            is_dir: &|dir| self.plain(dir).is_some_and(|dir| self.h.is_real_dir(&dir)),
        };
        let deployment = default_deployment(&tree)?;
        let view = views(&deployment, &tree);
        let absent = deployment.absent_layers(&tree);
        let id = &deployment.id;
        if !absent.is_empty() {
            self.note(format!(
                "deepin: deployment {id} has no {} yet: its first start makes it, empty, so this system hasn't been started since it was deployed",
                absent.join(", ")
            ));
        }
        self.state.view = view;
        self.save()?;
        self.note(format!(
            "deepin: /usr, /etc and /opt are layers on / and {PERSISTENT} (deployment {id}): the tree has them as they are on disk, and a dump in the altroot reads the system through them"
        ));
        Ok(())
    }

    /// Mounts `/persistent` as the raw fstab has it: only what is on it
    /// tells which layers `/etc` has.
    fn mount_persistent(&mut self) -> R<()> {
        // autorewritten
        let alt = &self.o.altroot;
        // No going on without it, whatever --allow-uncovered says.
        if let Some(text) = self.unreadable_config("etc/fstab", "where its deployments are") {
            return refuse("config_unreadable", text);
        }
        let fstab = self.read_in(alt, "etc/fstab").unwrap_or_default();
        let Some(line) = crate::mounts::parse_fstab(&fstab)
            .into_iter()
            .find(|line| line.file == PERSISTENT)
        else {
            return refuse(
                "no_root",
                format!("deepin: its fstab has no {PERSISTENT}, where its deployments are"),
            );
        };
        let spec = &line.spec;
        let Some(dev) = self.resolve_spec(spec) else {
            return refuse_dev(
                "fstab_device_missing",
                spec,
                format!("fstab: {PERSISTENT} ({spec}) isn't on the internal disks"),
            );
        };
        let (name, fstype) = (&dev.name, &dev.fstype);
        self.check_internal(name)?;
        if !MOUNTABLE.contains(&fstype.as_str()) {
            return refuse_dev(
                "fs_unhandled",
                name,
                format!(
                    "{name} ({PERSISTENT}) is {fstype}, which isn't mounted read-only here yet"
                ),
            );
        }
        if !self.safe_target(PERSISTENT) {
            return refuse_dev(
                "target_unsafe",
                name,
                format!("fstab: {PERSISTENT} isn't a directory in the installed system"),
            );
        }
        let options = parse::fs_options(fstype, &line.options);
        self.mount_with_fstab(name, &format!("{alt}{PERSISTENT}"), fstype, &options)?;
        Ok(())
    }
}

/// The deployment that status.list names first, which GRUB's default entry
/// boots.
fn default_deployment(tree: &Tree<'_>) -> R<Deployment> {
    // autorewritten
    let no_root = |why: String| Refusal {
        code: "no_root",
        text: format!("deepin: {why}: not a system its own start would find whole"),
        dev: None,
    };
    let id = (tree.read)(STATUS_LIST)
        .and_then(|list| status_ids(&list).into_iter().next())
        .ok_or_else(|| no_root(format!("{STATUS_LIST} names no deployment")))?;
    Deployment::read(tree, &id).map_err(|e| no_root(format!("deployment {id}: {e}")))
}

/// What DEPLOYMENT's start mounts over `/`: the overlays, then the binds,
/// each where TREE has a directory for it.
fn views(deployment: &Deployment, tree: &Tree<'_>) -> Vec<View> {
    // autorewritten
    let overlays = OVERLAID.map(|at| (at, deployment.stack(tree, at)));
    let binds = BOUND.map(|at| {
        let dir = Some(format!("{PERSISTENT}/{at}")).filter(|dir| (tree.is_dir)(dir));
        (at, dir.into_iter().collect())
    });
    overlays
        .into_iter()
        .chain(binds)
        .filter(|(_, dirs)| !dirs.is_empty())
        .map(|(at, dirs)| View {
            at: at.to_string(),
            dirs: dirs
                .iter()
                .map(|dir| dir.trim_start_matches('/').to_string())
                .collect(),
        })
        .collect()
}

/// What a path under a view comes to.
enum Found {
    /// The file, by its path on the stick.
    File(String),
    /// A link on the way: the path from the installed system's root that it
    /// leads to, the names after it included.
    Link(String),
    Nothing,
}

impl Opener<'_> {
    /// REL (from the installed system's root) through `State::view`: None
    /// where no view covers it, Some(None) where a view does and has no such
    /// file, else the file's path on the stick, links followed as the
    /// running system would.  An opaque directory isn't known for one (its
    /// xattr isn't read here): what is asked for are os-release, crypttab
    /// and the like, whose directories no layer replaces.
    pub(super) fn view_path(&self, rel: &str) -> Option<Option<String>> {
        // autorewritten
        let view_at = |at: &str| self.state.view.iter().find(|view| view.at == at);
        let mut rel = rel.to_string();
        // Links may go in circles.
        for _ in 0..16 {
            let parts: Vec<&str> = rel
                .split('/')
                .filter(|c| !c.is_empty() && *c != ".")
                .collect();
            let mut layers = view_at(parts.first()?)?.dirs.iter();
            let found = layers.find_map(|dir| self.in_layer(dir, &parts));
            match found.unwrap_or(Found::Nothing) {
                Found::File(path) => return Some(Some(path)),
                Found::Nothing => return Some(None),
                Found::Link(to) => {
                    // A link out of the views (none of deepin's): followed in
                    // the tree itself.
                    if view_at(to.split('/').next().unwrap_or_default()).is_none() {
                        return Some(self.in_root(&self.o.altroot, &to));
                    }
                    rel = to;
                }
            }
        }
        Some(None)
    }

    /// The path PARTS, whose first is the view's, in DIR, one of its layers;
    /// None where this layer doesn't have it, and one below it may.
    fn in_layer(&self, dir: &str, parts: &[&str]) -> Option<Found> {
        // autorewritten
        let mut file = format!("{}/{dir}", self.o.altroot);
        for (i, name) in parts.iter().enumerate().skip(1) {
            file.push('/');
            file.push_str(name);
            let rest = &parts[i + 1..];
            if let Some(target) = self.h.readlink(&file) {
                let mut to = join_link(&parts[..i], &target);
                for name in rest {
                    to.push('/');
                    to.push_str(name);
                }
                return Some(Found::Link(to));
            }
            if !self.h.lexists(&file) {
                return None;
            }
            // What is no directory hides the lower layers' directory.
            if !rest.is_empty() && !self.h.is_real_dir(&file) {
                return Some(Found::Nothing);
            }
        }
        Some(Found::File(file))
    }
}

/// A link's target T, from the directory DIR it is in, as a path from the
/// root without `.` or `..`.
fn join_link(dir: &[&str], t: &str) -> String {
    // autorewritten
    let from_root = t.starts_with('/');
    let mut path = if from_root { Vec::new() } else { dir.to_vec() };
    for name in t.split('/') {
        match name {
            "" | "." => {}
            // The root's own .. is the root.
            ".." => drop(path.pop()),
            _ => path.push(name),
        }
    }
    path.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::host::{Host, Out};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// An installed system, its root at /alt, and all that is asked of it.
    #[derive(Default)]
    struct Machine {
        /// By path: `/` a directory, `=TEXT` a file, `>TARGET` a link.
        nodes: BTreeMap<String, String>,
        /// The call that fails, by its first words.
        fails: Option<String>,
        calls: RefCell<Vec<String>>,
    }

    impl Machine {
        /// TEXT is lines, or parts between ` & `: a path and what is there, as
        /// `nodes` has it, a `|` for the end of a file's line; `-PATH`, which
        /// takes away what starts so; `!CALL`, which fails.
        fn new(text: &str) -> Self {
            // autorewritten
            let mut m = Self::default();
            for line in text.split(['\n', '&']).map(str::trim) {
                if let Some(call) = line.strip_prefix('!') {
                    m.fails = Some(call.into());
                } else if let Some(gone) = line.strip_prefix('-') {
                    m.nodes.retain(|path, _| !path.starts_with(gone));
                } else if !line.is_empty() {
                    let end = line.find(['=', '>']).unwrap_or(line.len() - 1);
                    for (i, _) in line[..end].match_indices('/') {
                        m.nodes.entry(line[..i].into()).or_insert("/".into());
                    }
                    let node = line[end..].replace('|', "\n");
                    m.nodes.insert(line[..end].into(), node);
                }
            }
            m
        }

        /// CALL, noted: whether it works.
        fn call(&self, call: &str) -> bool {
            let call = call.replace("/alt/", "");
            let fails = self.fails.as_ref().is_some_and(|f| call.starts_with(f));
            self.calls.borrow_mut().push(call);
            !fails
        }

        /// What is at PATH after KIND, where it is of that kind.
        fn is(&self, call: &str, path: &str, kind: &str) -> Option<String> {
            self.call(&format!("{call} {path}"));
            let node = self.nodes.get(path.strip_prefix("/alt/")?)?;
            node.strip_prefix(kind).map(str::to_string)
        }
    }

    /// The host's functions that nothing here may come to.
    macro_rules! unasked {
        ($($name:ident($($arg:ty),*) $(-> $gives:ty)?;)*) => {
            $(fn $name(&self, $(_: $arg),*) $(-> $gives)? { unreachable!() })*
        };
    }

    impl Host for Machine {
        fn run(&self, argv: &[&str]) -> Out {
            if !self.call(&argv.join(" ")) {
                return Out::fail(32, "no luck");
            }
            let disk = argv[argv.len() - 1].trim_end_matches(|c: char| c.is_ascii_digit());
            let answer = r#"{"blockdevices":[{"kname":"DISK","type":"disk"}]}"#;
            Out::text(&answer.replace("DISK", disk))
        }
        fn read(&self, path: &str) -> Option<String> {
            self.is("read", path, "=")
        }
        fn unreadable(&self, path: &str) -> Option<String> {
            (!self.call(&format!("unreadable {path}"))).then(|| "bad sector".into())
        }
        fn lexists(&self, path: &str) -> bool {
            self.is("exists", path, "").is_some()
        }
        fn is_real_dir(&self, path: &str) -> bool {
            self.is("dir", path, "/").is_some()
        }
        fn readlink(&self, path: &str) -> Option<String> {
            self.is("link", path, ">")
        }
        fn write_private(&self, _: &str, text: &str, _: bool) -> Result<(), String> {
            let what = ["save", "save the view"][usize::from(text.contains("\"view\""))];
            self.call(what).then_some(()).ok_or("full".into())
        }
        fn log(&self, line: &str) {
            self.call(line.split(", ").next().unwrap());
        }
        unasked! {
            read_dev(&str, usize) -> Option<Vec<u8>>;
            direct(&str) -> Option<Box<dyn crate::bytes::ByteSource>>;
            realpath(&str) -> Option<String>;
            list(&str) -> Vec<String>;
            mkdir(&str) -> Result<(), String>;
            remove(&str);
            lock(&str) -> Result<Option<Box<dyn std::any::Any>>, String>;
            key_problem(&str) -> Option<String>;
            sleep(u64);
        }
    }

    /// An opener that knows two disks, of which vdb is the installed system's.
    fn opener(m: &Machine) -> Opener<'_> {
        // autorewritten
        let mut o = Box::<crate::source::open::Opts>::default();
        o.altroot = "/alt".into();
        // It lets no refusal here pass.
        o.allow_uncovered = true;
        let mut opener = Opener::new(m, Box::leak(o));
        opener.disks = vec!["vdb".into()];
        let devices = r#"{"blockdevices":[
            {"name":"/dev/vdb4","fstype":"ext4","uuid":"RA"},{"name":"/dev/vdb5","fstype":"ext4","uuid":"DD"},
            {"name":"/dev/vdb6","fstype":"bcachefs","uuid":"BC"},{"name":"/dev/vda1","fstype":"ext4","uuid":"OTHER"}]}"#;
        opener.devs = parse::lsblk(devices).unwrap();
        opener
    }

    /// The lines of TABLE, each its N parts between `; `.
    fn rows<const N: usize>(table: &str) -> impl Iterator<Item = [&str; N]> {
        let lines = table.lines().map(str::trim).filter(|l| !l.is_empty());
        lines.map(|line| {
            let mut parts = line.splitn(N, ';').map(str::trim);
            std::array::from_fn(|_| parts.next().expect(line))
        })
    }

    /// The deployment D.0 on its base B.1, with the layer of its first merge.
    const DEEPIN: &str = "
        etc/fstab=UUID=RA / ext4 rw 0 1|UUID=DD /persistent auto rw,nosuid 0 2|UUID=RA /persistent ext4 rw 0 2
        ostree/deploy/deepin/deploy/B.1/usr/ & ostree/deploy/deepin/deploy/B.1/etc/ & persistent/var/ & persistent/root/
        persistent/ostree/data/status.list=expired:X.0|D.0|D.1 & persistent/ostree/data/D.0/config=upper=aa|lower=default
        persistent/ostree/data/D.0/checkout/usr/share/deepin-immutable-ctl/state/ostree-parent=B.1
        persistent/ostree/data/D.0/checkout/etc/ & persistent/overlay/data/D.0/usr-upper/
        persistent/overlay/data/layer-aa/usr/ & persistent/overlay/data/layer-aa/etc/ & persistent/overlay/data/layer-aa/opt/
        ";

    /// `deepin_view` of DEEPIN with EDITS: how it ends, the state's view, the
    /// notes, and the calls but for `readlink`'s, the long directories short.
    fn viewed(edits: &str) -> (R<()>, String, String, String) {
        // autorewritten
        let m = Machine::new(&format!("{DEEPIN}{edits}"));
        let mut s = opener(&m);
        let end = s.deepin_view();
        let view = |v: &View| format!("{} = {}", v.at, v.dirs.join(" "));
        let view: Vec<String> = s.state.view.iter().map(view).collect();
        let calls = m.calls.take().into_iter();
        let calls = calls.filter(|call| !call.starts_with("link ")).collect();
        let [view, calls] = [view, calls].map(|list| {
            let list = list.join(", ").replace("persistent/overlay/data/", "O:");
            list.replace("persistent/ostree/data/", "P:")
                .replace("ostree/deploy/deepin/deploy/", "B:")
        });
        (end, view, s.notes.join("\n"), calls)
    }

    #[test]
    fn deepins_root_is_told_by_its_files() {
        // autorewritten
        for [edits, is, calls] in rows("
            ; true; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy, dir x/persistent
            x/etc/fstab>/none; true; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy, dir x/persistent
            -x/etc/fstab; false; exists x/etc/fstab
            -x/ostree/deploy; false; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy
            x/ostree/deploy/deepin/deploy>/x/etc; false; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy
            x/persistent>/x/etc; false; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy, dir x/persistent
            x/persistent=; false; exists x/etc/fstab, dir x/ostree/deploy/deepin/deploy, dir x/persistent") {
            let whole = "x/etc/fstab=& x/ostree/deploy/deepin/deploy/& x/persistent/& ";
            let m = Machine::new(&[whole, edits].concat());
            assert_eq!(opener(&m).is_deepin_root("/alt/x"), is == "true", "{edits}");
            assert_eq!(m.calls.take().join(", "), calls, "{edits}");
        }
    }

    /// EDITS, the view, and the layers said to be absent: whole, then where
    /// there is less, or a link or a file, which is no layer.
    #[test]
    fn mounts_persistent_and_records_the_layers() {
        // autorewritten
        for [edits, view, absent] in rows("
            ; usr = O:layer-aa/usr O:D.0/usr-upper P:D.0/checkout/usr B:B.1/usr, etc = O:layer-aa/etc P:D.0/checkout/etc B:B.1/etc, opt = O:layer-aa/opt, var = persistent/var, root = persistent/root;
            -persistent/overlay/data/layer-aa; usr = O:D.0/usr-upper P:D.0/checkout/usr B:B.1/usr, etc = P:D.0/checkout/etc B:B.1/etc, var = persistent/var, root = persistent/root; /persistent/overlay/data/layer-aa
            -persistent/overlay/data & persistent/ostree/data/D.0/config=upper=aa|opt_lower=bb & persistent/ostree/data/D.0/checkout/opt/; usr = P:D.0/checkout/usr B:B.1/usr, etc = P:D.0/checkout/etc B:B.1/etc, opt = P:D.0/checkout/opt, var = persistent/var, root = persistent/root; /persistent/overlay/data/layer-aa, /persistent/overlay/data/layer-bb
            -persistent/overlay/data/layer-aa/etc & persistent/overlay/data/layer-aa/opt>usr & persistent/var>/etc & persistent/root= & persistent/home/; usr = O:layer-aa/usr O:D.0/usr-upper P:D.0/checkout/usr B:B.1/usr, etc = P:D.0/checkout/etc B:B.1/etc, home = persistent/home;
            etc/fstab=UUID=DD /persistent// ext4 & -persistent/overlay/data & -persistent/ostree/data/D.0/checkout/etc; usr = P:D.0/checkout/usr B:B.1/usr, etc = B:B.1/etc, var = persistent/var, root = persistent/root; /persistent/overlay/data/layer-aa") {
            let (end, has, notes, _) = viewed(edits);
            assert_eq!((end, has.as_str()), (Ok(()), view), "{edits}");
            let mut want = "deepin: /usr, /etc and /opt are layers on / and /persistent (deployment D.0): the tree has them as they are on disk, and a dump in the altroot reads the system through them".to_string();
            if !absent.is_empty() {
                want = format!("deepin: deployment D.0 has no {absent} yet: its first start makes it, empty, so this system hasn't been started since it was deployed\n{want}");
            }
            assert_eq!(notes, want, "{edits}");
        }
        // Each thing is asked once, and in this order.
        let want = "unreadable etc/fstab, read etc/fstab, lsblk -J -s -p -o NAME,KNAME,TYPE /dev/vdb5, dir persistent
            save, mount -t ext4 -o ro,noload,nosuid /dev/vdb5 persistent, read P:status.list, read P:D.0/config
            read P:D.0/checkout/usr/share/deepin-immutable-ctl/state/ostree-parent, dir B:B.1/usr
            dir O:layer-aa/usr, dir O:D.0/usr-upper, dir P:D.0/checkout/usr, dir B:B.1/usr, dir O:layer-aa/etc, dir O:D.0/etc-upper, dir P:D.0/checkout/etc, dir B:B.1/etc
            dir O:layer-aa/opt, dir O:D.0/opt-upper, dir P:D.0/checkout/opt, dir B:B.1/opt, dir persistent/var, dir persistent/home, dir persistent/root, dir O:layer-aa, dir O:layer-aa, save the view, note: deepin: /usr";
        assert_eq!(viewed("").3, want.replace("\n            ", ", "));
        let (.., calls) = viewed("-persistent/overlay/data/layer-aa");
        assert!(calls.ends_with("dir O:layer-aa, dir O:layer-aa, note: deepin: deployment D.0 has no /O:layer-aa yet: its first start makes it, save the view, note: deepin: /usr"));
    }

    /// EDITS, the code, the device, the text, and the last thing asked:
    /// nothing comes after it.
    #[test]
    fn refusals() {
        // autorewritten
        for [edits, code, dev, text, last] in rows("
            !unreadable; config_unreadable; ; /etc/fstab of the installed system can't be read (bad sector), so where its deployments are can't be told; unreadable etc/fstab
            -etc/fstab; no_root; ; deepin: its fstab has no /persistent, where its deployments are; read etc/fstab
            etc/fstab=UUID=DD /persistent/x ext4|UUID=DD persistent ext4; no_root; ; deepin: its fstab has no /persistent, where its deployments are; read etc/fstab
            etc/fstab=UUID=NO /persistent ext4|UUID=DD /persistent ext4; fstab_device_missing; UUID=NO; fstab: /persistent (UUID=NO) isn't on the internal disks; read etc/fstab
            etc/fstab>../ostree/tab & ostree/tab=UUID=NO /persistent ext4; fstab_device_missing; UUID=NO; fstab: /persistent (UUID=NO) isn't on the internal disks; read ostree/tab
            etc/fstab=UUID=OTHER /persistent ext4; not_internal; /dev/vda1; /dev/vda1 stands on vda, not only on the internal disks given; TYPE /dev/vda1
            etc/fstab=UUID=BC /persistent ext4 & persistent>/etc; fs_unhandled; /dev/vdb6; /dev/vdb6 (/persistent) is bcachefs, which isn't mounted read-only here yet; TYPE /dev/vdb6
            persistent>/etc; target_unsafe; /dev/vdb5; fstab: /persistent isn't a directory in the installed system; dir persistent
            -persistent/ostree/data/status.list; no_root; ; deepin: /persistent/ostree/data/status.list names no deployment: not a system its own start would find whole; read P:status.list
            persistent/ostree/data/status.list=| |expired:D.0; no_root; ; deepin: /persistent/ostree/data/status.list names no deployment: not a system its own start would find whole; read P:status.list
            persistent/ostree>/ostree; no_root; ; deepin: /persistent/ostree/data/status.list names no deployment: not a system its own start would find whole; nosuid /dev/vdb5 persistent
            -persistent/ostree/data/D.0/config; no_root; ; deepin: deployment D.0: /persistent/ostree/data/D.0/config can't be read: not a system its own start would find whole; read P:D.0/config
            !save the view; state_unwritable; ; the state file can't be written: full; save the view") {
            let (end, view, notes, calls) = viewed(edits);
            let e = end.expect_err(edits);
            assert_eq!([e.code, &e.dev.unwrap_or_default(), &e.text], [code, dev, text]);
            assert!(calls.ends_with(last), "{edits}: {calls}");
            // Nothing half worked out is recorded or said.
            assert_eq!(view.is_empty() && notes.is_empty(), code != "state_unwritable");
        }
        assert_eq!(viewed("!mount").0.unwrap_err().code, "mount_failed");
    }

    /// `view_path` of REL, where a over b is at usr, c alone at etc, and a d
    /// that isn't there at opt: what it gives, and the calls.
    fn path_of(rel: &str) -> [String; 2] {
        // autorewritten
        let links = (1..=16).map(|i| format!("c/l{i}>l{}", i - 1));
        let m = Machine::new(&format!(
            "a/lib/os-release>../share/os & a/hidden= & b/lib/low= & b/share/os= & b/hidden/x= & b/loop>/usr/loop & b/root>/
            c/out>../var/./x/../tab & c/dir>../usr//share & c/up>../../../etc/./deep & c/deep/x= & c/raw>/raw & raw>/var/tab & c/l0= & {}",
            links.collect::<Vec<_>>().join("&")
        ));
        let view = r#"{"view":[{"at":"usr","dirs":["a","b"]},{"at":"etc","dirs":["c"]},{"at":"opt","dirs":["d"]}]}"#;
        let mut s = opener(&m);
        s.state.view = crate::source::state::view_of(&crate::json::parse(view).unwrap());
        let found = match s.view_path(rel) {
            None => "uncovered".to_string(),
            Some(file) => file.map_or("nothing".into(), |file| file.replace("/alt/", "")),
        };
        [found, m.calls.take().join(", ")]
    }

    #[test]
    fn a_path_through_the_view() {
        // autorewritten
        for [rel, want, calls] in rows("
            /./; uncovered;
            ../usr/lib/low; uncovered;
            usrx/lib; uncovered;
            usr; a;
            opt/x; nothing; link d/x, exists d/x
            usr/lib/low; b/lib/low; link a/lib, exists a/lib, dir a/lib, link a/lib/low, exists a/lib/low, link b/lib, exists b/lib, dir b/lib, link b/lib/low, exists b/lib/low
            //usr/.//hidden/; a/hidden; link a/hidden, exists a/hidden
            usr/hidden/x; nothing; link a/hidden, exists a/hidden, dir a/hidden
            usr/lib/os-release; b/share/os; link a/lib, exists a/lib, dir a/lib, link a/lib/os-release, link a/share, exists a/share, link b/share, exists b/share, dir b/share, link b/share/os, exists b/share/os
            etc/dir/os; b/share/os; link c/dir, link a/share, exists a/share, link b/share, exists b/share, dir b/share, link b/share/os, exists b/share/os
            etc/up/x; c/deep/x; link c/up, link c/deep, exists c/deep, dir c/deep, link c/deep/x, exists c/deep/x
            etc/out; var/tab; link c/out, link var, link var/tab
            etc/raw/x; var/tab/x; link c/raw, link raw, link var, link var/tab, link var/tab/x
            usr/root/etc/l0; etc/l0; link a/root, exists a/root, link b/root, link etc, link etc/l0") {
            assert_eq!(path_of(rel), [want, calls.trim()], "{rel}");
        }
        // Links have an end.
        assert_eq!(path_of("etc/l15")[0], "c/l0");
        assert_eq!(path_of("etc/l16")[0], "nothing");
        assert_eq!(path_of("usr/loop")[1].matches("link b/loop").count(), 16);
    }

    #[test]
    fn links() {
        // autorewritten
        for [dir, target, want] in rows(
            "
            etc; ../usr/lib/os-release; usr/lib/os-release
            etc/a; ./b//c; etc/a/b/c
            etc/a; b/../../c/.; etc/c
            etc; /usr/lib/x; usr/lib/x
            etc; /../x/; x
            etc; ../../../...; ...
            etc; ..;",
        ) {
            let dir: Vec<&str> = dir.split('/').collect();
            assert_eq!(join_link(&dir, target), want, "{dir:?} {target}");
        }
    }
}
