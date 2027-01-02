//! The close stage: everything assemble and mount made let go of, in the
//! other order.

use super::Builder;
use super::cmd::{Cmd, unless_gone};
use super::names::num;
use crate::load::shell_quote;

/// awk's test for the mount points M that go, T the target: those whose path ends
/// in it, where it is a mount point itself; else those under such a path too.
const AT_TARGET: &str =
    "if (m == t || length(m) > length(t) && substr(m, length(m) - length(t) + 1) == t) print m";
const UNDER_TARGET: &str = "i = index(m, t); if (i > 0 && (i + length(t) - 1 == length(m) || substr(m, i + length(t), 1) == \"/\")) print m";

/// The script that unmounts the target T in the other mount namespaces; ROOTED:
/// something is mounted at T itself.
///
/// A service that started while the target was mounted (systemd's
/// udevd, logind, timesyncd: `PrivateMounts` and the like) has its own
/// copy of those mounts, which umount here doesn't always reach, and
/// which keeps pools, LUKS and LVM volumes busy.  Unmount it there.
/// So too in a namespace no process is in, kept by a bind mount of
/// its nsfs file: snapd keeps each snap's at /run/snapd/ns/SNAP.mnt,
/// and a snap refresh's hooks make one while load works.  The boot
/// stage's rbind of /run puts snapd's private /run/snapd/ns under
/// the target there, which umount's propagation can't take away.
/// A snap's namespace has the target under /var/lib/snapd/hostfs as
/// well: every mount point whose path ends in the target's goes.
/// With nothing mounted at the target itself, so too every mount
/// under such a path, deepest first.  The process a namespace is
/// entered by may be a short-lived one (a udev worker) gone before
/// nsenter opens its namespace ("cannot open /proc/PID/ns/mnt"):
/// the namespace counts as done only if that process is still in it
/// afterwards, else the next process in it (udevd itself) does it
/// again (`ImgTest2` ubuntu24+img, 2026-12-15: the pool stayed busy).
fn unmount_elsewhere(t: &str, rooted: bool) -> String {
    // autorewritten
    let (test, sort) = if rooted {
        (AT_TARGET, "")
    } else {
        (UNDER_TARGET, " | LC_ALL=C sort -r")
    };
    let quoted = shell_quote(t);
    let by_pid = "nsenter -t \"$p\" -m umount --recursive \"$m\" || true; done";
    let by_file = "nsenter --mount=\"$b\" umount --recursive \"$m\" || true; done";
    // A name that is itself in shell, awk and grep is written as it is; any
    // other goes by $t.
    let is_plain = quoted == t && !t.contains(['.', '^']);
    let (set, at, grep, name, unmount_by_pid, unmount_by_file) = if is_plain {
        (
            String::new(),
            format!("awk -v t={t} '{{ m = $5; {test} }}'{sort}"),
            format!("grep -q '{t}[ /]'"),
            t,
            format!("for m in $(at <\"$f\"); do {by_pid}"),
            format!("for m in $ms; do {by_file}"),
        )
    } else {
        (
            format!("t={quoted}; "),
            format!("T=\"$t\" awk 'BEGIN {{ t = ENVIRON[\"T\"] }} {{ m = $5; {test} }}'{sort}"),
            "grep -Fq -- \"$t\"".to_string(),
            "$t",
            format!("at <\"$f\" | while IFS= read -r m; do {by_pid}"),
            format!("printf '%s\\n' \"$ms\" | while IFS= read -r m; do {by_file}"),
        )
    };
    format!(
        "{set}me=$(readlink /proc/self/ns/mnt); seen=\" $me \"; \
         at() {{ {at}; }}; \
         for f in /proc/[0-9]*/mountinfo; do {grep} \"$f\" 2>/dev/null || continue; \
         p=${{f#/proc/}}; p=${{p%/mountinfo}}; ns=$(readlink /proc/$p/ns/mnt) || continue; \
         case $seen in *\" $ns \"*) continue;; esac; \
         echo \"unmounting {name} in $ns (pid $p, $(cat /proc/$p/comm))\"; \
         {unmount_by_pid}; \
         [ \"$(readlink /proc/$p/ns/mnt 2>/dev/null)\" != \"$ns\" ] || seen=\"$seen$ns \"; done; \
         awk '{{ for (i = 7; i < NF; i++) if ($i == \"-\") {{ if ($(i + 1) == \"nsfs\" && $4 ~ /^mnt:\\[/) print $4, $5; break }} }}' /proc/self/mountinfo | \
         while read -r ns b; do case $seen in *\" $ns \"*) continue;; esac; seen=\"$seen$ns \"; \
         ms=$(nsenter --mount=\"$b\" cat /proc/self/mountinfo | at); [ -n \"$ms\" ] || continue; \
         echo \"unmounting {name} in $ns (bound at $b)\"; \
         {unmount_by_file}; done"
    )
}

impl Builder<'_> {
    pub(super) fn close(&mut self) -> Vec<Cmd> {
        // autorewritten
        if let Some(fam) = self.fam {
            return self.other_close(fam);
        }
        let t = &self.opts.target;
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let rooted = self.mount_points.contains(t);
        let mut out = self.lists_end();
        out.push(unmount_tree(&exe, t, rooted));
        out.push(
            Cmd::new(&["sh", "-c", &unmount_elsewhere(t, rooted)])
                .why("other mount namespaces' copies of the target's mounts")
                .may_lack(&["nsenter"]),
        );
        out.extend(self.closers.iter().rev().cloned());
        // (After the closers, which stop the arrays.)
        for array in self.layout.arr(&["storage", "md_arrays"]) {
            let members = array.arr_at(&["md", "members"]).iter();
            let devices = members.filter_map(|m| m.get_str("device"));
            out.extend(devices.filter_map(|src| self.md_block_size(&exe, src)));
        }
        out
    }

    /// Gives the stopped md member SRC back the source's logical block size
    /// field: the rescue system's kernel may have written one the
    /// source's kernel takes for non-zero padding, and refuses.  Not a
    /// faulty member left out of the create, which holds no
    /// superblock to fix (audit cmds-1).
    fn md_block_size(&self, exe: &str, src: &str) -> Option<Cmd> {
        // autorewritten
        if self.md_left_out.iter().any(|d| d == src) {
            return None;
        }
        let content = self.layout.content(src)?;
        if !content.get_str("metadata")?.starts_with('1') {
            return None;
        }
        let dev = self.names.dev(src)?;
        let offset = num(content, "super_offset_bytes")?.to_string();
        let size = num(content, "logical_block_size").unwrap_or(0).to_string();
        // A member of an array assemble never made (it stopped or
        // failed at an earlier `mdadm --create`) holds no
        // superblock, as the partition stage zeroed it, and md-lbs
        // refuses it: skipped, said, 0 (audit review I-1).  A
        // superblock md-lbs can't fix still fails close.
        let set = unless_gone(
            &["mdadm", "--examine", &dev],
            &format!("{dev}: no md superblock (its array wasn't made), nothing to set"),
            &[exe, "md-lbs", &dev, &offset, &size],
        );
        Some(set.why(format!(
            "{src}: the md superblock as the source's kernel reads it"
        )))
    }
}

/// Takes off what is mounted at the target T and under it.
///
/// Where the mount stage mounts nothing at the target itself (Ubuntu
/// Core: the four partitions under run/mnt), `umount --recursive`
/// of it fails, "not mounted": umount-tree (umounttree.rs) takes
/// each mount under it off instead, read from mountinfo.  Where it
/// does (ROOTED), nothing may be mounted there all the same: close run again,
/// or after a stop or failure before the mount stage (Start again's
/// first step, audit r2rerun-1).  Then umount-tree too, which takes
/// off whatever is under it, and finds nothing is success.
fn unmount_tree(exe: &str, t: &str, rooted: bool) -> Cmd {
    // autorewritten
    if !rooted {
        return Cmd::new(&[exe, "umount-tree", t]).why(format!("nothing is mounted at {t} itself: every mount under it, read from /proc/self/mountinfo, each before the one it's on"));
    }
    let (quoted, exe) = (shell_quote(t), shell_quote(exe));
    let script = format!(
        "if mountpoint -q {quoted}; then umount --recursive {quoted}; else {exe} umount-tree {quoted}; fi"
    );
    Cmd::new(&["sh", "-c", &script])
        .may_lack(&["mountpoint", "umount"])
        .why(format!(
            "the restored tree (umount-tree when nothing is mounted at {t} itself: close run again, or after a stop before the mount stage)"
        ))
}
