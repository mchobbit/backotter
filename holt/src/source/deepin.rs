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
/// name of the one it is bound on.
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
        (self.in_root(&self.o.altroot, abs)? == want).then_some(want)
    }

    /// The deployment GRUB starts by default, read off the mounted root and
    /// `/persistent`, which is mounted here, from the raw fstab.
    pub(super) fn deepin_view(&mut self) -> R<()> {
        let alt = self.o.altroot.clone();
        // No going on without it, whatever --allow-uncovered says.
        if let Some(text) = self.unreadable_config("etc/fstab", "where its deployments are") {
            return refuse("config_unreadable", text);
        }
        let fstab = self.read_in(&alt, "etc/fstab").unwrap_or_default();
        let Some(e) = crate::mounts::parse_fstab(&fstab)
            .into_iter()
            .find(|e| e.file.trim_end_matches('/') == PERSISTENT)
        else {
            return refuse(
                "no_root",
                format!("deepin: its fstab has no {PERSISTENT}, where its deployments are"),
            );
        };
        let Some(d) = self.resolve_spec(&e.spec) else {
            return refuse_dev(
                "fstab_device_missing",
                &e.spec,
                format!(
                    "fstab: {PERSISTENT} ({}) isn't on the internal disks",
                    e.spec
                ),
            );
        };
        self.check_internal(&d.name)?;
        if !MOUNTABLE.contains(&d.fstype.as_str()) {
            return refuse_dev(
                "fs_unhandled",
                &d.name,
                format!(
                    "{} ({PERSISTENT}) is {}, which isn't mounted read-only here yet",
                    d.name, d.fstype
                ),
            );
        }
        if !self.safe_target(PERSISTENT) {
            return refuse_dev(
                "target_unsafe",
                &d.name,
                format!("fstab: {PERSISTENT} isn't a directory in the installed system"),
            );
        }
        let opts = parse::fs_options(&d.fstype, &e.options);
        self.mount_with_fstab(&d.name, &format!("{alt}{PERSISTENT}"), &d.fstype, &opts)?;
        let no_root = |why: String| Refusal {
            code: "no_root",
            text: format!("deepin: {why}: not a system its own start would find whole"),
            dev: None,
        };
        let (id, view, absent) = {
            let tree = Tree {
                read: &|p| self.h.read(&self.plain(p)?),
                is_dir: &|p| self.plain(p).is_some_and(|x| self.h.is_real_dir(&x)),
            };
            let id = (tree.read)(STATUS_LIST)
                .and_then(|t| status_ids(&t).into_iter().next())
                .ok_or_else(|| no_root(format!("{STATUS_LIST} names no deployment")))?;
            let dep = Deployment::read(&tree, &id)
                .map_err(|e| no_root(format!("deployment {id}: {e}")))?;
            let rel = |p: &str| p.trim_start_matches('/').to_string();
            let mut view: Vec<View> = OVERLAID
                .iter()
                .map(|at| View {
                    at: (*at).to_string(),
                    dirs: dep.stack(&tree, at).iter().map(|p| rel(p)).collect(),
                })
                .filter(|v| !v.dirs.is_empty())
                .collect();
            view.extend(
                BOUND
                    .iter()
                    .map(|at| (*at, format!("{PERSISTENT}/{at}")))
                    .filter(|(_, p)| (tree.is_dir)(p))
                    .map(|(at, p)| View {
                        at: at.to_string(),
                        dirs: vec![rel(&p)],
                    }),
            );
            (id, view, dep.absent_layers(&tree))
        };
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
