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

impl Opener<'_> {
    /// REL (from the installed system's root) through `State::view`: None
    /// where no view covers it, Some(None) where a view does and has no such
    /// file, else the file's path on the stick, links followed as the
    /// running system would.  An opaque directory isn't known for one (its
    /// xattr isn't read here): what is asked for are os-release, crypttab
    /// and the like, whose directories no layer replaces.
    pub(super) fn view_path(&self, rel: &str) -> Option<Option<String>> {
        let mut rel = rel.to_string();
        'link: for _ in 0..16 {
            let parts: Vec<&str> = rel
                .split('/')
                .filter(|c| !c.is_empty() && *c != ".")
                .collect();
            let (first, rest) = parts.split_first()?;
            let v = self.state.view.iter().find(|v| v.at == *first)?;
            'layer: for dir in &v.dirs {
                let mut p = format!("{}/{dir}", self.o.altroot);
                for (i, c) in rest.iter().enumerate() {
                    p.push('/');
                    p.push_str(c);
                    if let Some(t) = self.h.readlink(&p) {
                        let mut to = join_link(&parts[..=i], &t);
                        for c in &rest[i + 1..] {
                            to.push('/');
                            to.push_str(c);
                        }
                        // A link out of the views (none of deepin's):
                        // followed in the tree itself.
                        let top = to.split('/').next().unwrap_or_default();
                        if !self.state.view.iter().any(|v| v.at == top) {
                            return Some(self.in_root(&self.o.altroot, &to));
                        }
                        rel = to;
                        continue 'link;
                    }
                    if !self.h.lexists(&p) {
                        continue 'layer;
                    }
                    if i + 1 < rest.len() && !self.h.is_real_dir(&p) {
                        return Some(None);
                    }
                }
                return Some(Some(p));
            }
            return Some(None);
        }
        Some(None)
    }
}

/// A link's target T, from the directory DIR it is in, as a path from the
/// root without `.` or `..`.
fn join_link(dir: &[&str], t: &str) -> String {
    let mut out: Vec<&str> = if t.starts_with('/') {
        Vec::new()
    } else {
        dir.to_vec()
    };
    for c in t.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out.join("/")
}

#[cfg(test)]
mod tests {
    use super::join_link;

    #[test]
    fn links() {
        assert_eq!(
            join_link(&["etc"], "../usr/lib/os-release"),
            "usr/lib/os-release"
        );
        assert_eq!(join_link(&["etc", "a"], "./b//c"), "etc/a/b/c");
        assert_eq!(join_link(&["etc"], "/usr/lib/x"), "usr/lib/x");
        assert_eq!(join_link(&["etc"], "../../../x"), "x");
    }
}
