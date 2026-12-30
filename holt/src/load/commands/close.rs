//! The close stage: everything assemble and mount made let go of, in the
//! other order.

use super::Builder;
use super::cmd::{Cmd, unless_gone};
use super::names::{num, s};
use crate::json::Value;
use crate::load::shell_quote;

impl Builder<'_> {
    pub(super) fn close(&mut self) -> Vec<Cmd> {
        if let Some(fam) = self.fam {
            return self.other_close(fam);
        }
        let t = &self.opts.target;
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        // Where the mount stage mounts nothing at the target itself (Ubuntu
        // Core: the four partitions under run/mnt), `umount --recursive`
        // of it fails, "not mounted": umount-tree (umounttree.rs) takes
        // each mount under it off instead, read from mountinfo.  Where it
        // does, nothing may be mounted there all the same: close run again,
        // or after a stop or failure before the mount stage (Start again's
        // first step, audit r2rerun-1).  Then umount-tree too, which takes
        // off whatever is under it, and finds nothing is success.
        let rooted = self.mount_points.iter().any(|p| p == t);
        let mut out = vec![if rooted {
            let (qt, qexe) = (shell_quote(t), shell_quote(&exe));
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "if mountpoint -q {qt}; then umount --recursive {qt}; else {qexe} umount-tree {qt}; fi"
                ),
            ])
            .may_lack(&["mountpoint", "umount"])
            .why(format!(
                "the restored tree (umount-tree when nothing is mounted at {t} itself: close run again, or after a stop before the mount stage)"
            ))
        } else {
            Cmd::new(&[exe.as_str(), "umount-tree", t]).why(format!("nothing is mounted at {t} itself: every mount under it, read from /proc/self/mountinfo, each before the one it's on"))
        }];
        // A service that started while the target was mounted (systemd's
        // udevd, logind, timesyncd: PrivateMounts and the like) has its own
        // copy of those mounts, which umount here doesn't always reach, and
        // which keeps pools, LUKS and LVM volumes busy.  Unmount it there.
        // So too in a namespace no process is in, kept by a bind mount of
        // its nsfs file: snapd keeps each snap's at /run/snapd/ns/SNAP.mnt,
        // and a snap refresh's hooks make one while load works.  The boot
        // stage's rbind of /run puts snapd's private /run/snapd/ns under
        // the target there, which umount's propagation can't take away.
        // A snap's namespace has the target under /var/lib/snapd/hostfs as
        // well: every mount point whose path ends in the target's goes.
        // With nothing mounted at the target itself, so too every mount
        // under such a path, deepest first.  The process a namespace is
        // entered by may be a short-lived one (a udev worker) gone before
        // nsenter opens its namespace ("cannot open /proc/PID/ns/mnt"):
        // the namespace counts as done only if that process is still in it
        // afterwards, else the next process in it (udevd itself) does it
        // again (ImgTest2 ubuntu24+img, 2026-12-15: the pool stayed busy).
        let qt = shell_quote(t);
        let ns_script = if qt == *t && !t.bytes().any(|b| matches!(b, b'.' | b'^')) {
            let at = if rooted {
                format!(
                    "awk -v t={t} '{{ m = $5; if (m == t || length(m) > length(t) && substr(m, length(m) - length(t) + 1) == t) print m }}'"
                )
            } else {
                format!(
                    "awk -v t={t} '{{ m = $5; i = index(m, t); if (i > 0 && (i + length(t) - 1 == length(m) || substr(m, i + length(t), 1) == \"/\")) print m }}' | LC_ALL=C sort -r"
                )
            };
            format!(
                "me=$(readlink /proc/self/ns/mnt); seen=\" $me \"; \
                 at() {{ {at}; }}; \
                 for f in /proc/[0-9]*/mountinfo; do grep -q '{t}[ /]' \"$f\" 2>/dev/null || continue; \
                 p=${{f#/proc/}}; p=${{p%/mountinfo}}; ns=$(readlink /proc/$p/ns/mnt) || continue; \
                 case $seen in *\" $ns \"*) continue;; esac; \
                 echo \"unmounting {t} in $ns (pid $p, $(cat /proc/$p/comm))\"; \
                 for m in $(at <\"$f\"); do nsenter -t \"$p\" -m umount --recursive \"$m\" || true; done; \
                 [ \"$(readlink /proc/$p/ns/mnt 2>/dev/null)\" != \"$ns\" ] || seen=\"$seen$ns \"; done; \
                 awk '{{ for (i = 7; i < NF; i++) if ($i == \"-\") {{ if ($(i + 1) == \"nsfs\" && $4 ~ /^mnt:\\[/) print $4, $5; break }} }}' /proc/self/mountinfo | \
                 while read -r ns b; do case $seen in *\" $ns \"*) continue;; esac; seen=\"$seen$ns \"; \
                 ms=$(nsenter --mount=\"$b\" cat /proc/self/mountinfo | at); [ -n \"$ms\" ] || continue; \
                 echo \"unmounting {t} in $ns (bound at $b)\"; \
                 for m in $ms; do nsenter --mount=\"$b\" umount --recursive \"$m\" || true; done; done"
            )
        } else {
            let at = if rooted {
                "T=\"$t\" awk 'BEGIN { t = ENVIRON[\"T\"] } { m = $5; if (m == t || length(m) > length(t) && substr(m, length(m) - length(t) + 1) == t) print m }'"
            } else {
                "T=\"$t\" awk 'BEGIN { t = ENVIRON[\"T\"] } { m = $5; i = index(m, t); if (i > 0 && (i + length(t) - 1 == length(m) || substr(m, i + length(t), 1) == \"/\")) print m }' | LC_ALL=C sort -r"
            };
            format!(
                "t={qt}; me=$(readlink /proc/self/ns/mnt); seen=\" $me \"; \
                 at() {{ {at}; }}; \
                 for f in /proc/[0-9]*/mountinfo; do grep -Fq -- \"$t\" \"$f\" 2>/dev/null || continue; \
                 p=${{f#/proc/}}; p=${{p%/mountinfo}}; ns=$(readlink /proc/$p/ns/mnt) || continue; \
                 case $seen in *\" $ns \"*) continue;; esac; \
                 echo \"unmounting $t in $ns (pid $p, $(cat /proc/$p/comm))\"; \
                 at <\"$f\" | while IFS= read -r m; do nsenter -t \"$p\" -m umount --recursive \"$m\" || true; done; \
                 [ \"$(readlink /proc/$p/ns/mnt 2>/dev/null)\" != \"$ns\" ] || seen=\"$seen$ns \"; done; \
                 awk '{{ for (i = 7; i < NF; i++) if ($i == \"-\") {{ if ($(i + 1) == \"nsfs\" && $4 ~ /^mnt:\\[/) print $4, $5; break }} }}' /proc/self/mountinfo | \
                 while read -r ns b; do case $seen in *\" $ns \"*) continue;; esac; seen=\"$seen$ns \"; \
                 ms=$(nsenter --mount=\"$b\" cat /proc/self/mountinfo | at); [ -n \"$ms\" ] || continue; \
                 echo \"unmounting $t in $ns (bound at $b)\"; \
                 printf '%s\\n' \"$ms\" | while IFS= read -r m; do nsenter --mount=\"$b\" umount --recursive \"$m\" || true; done; done"
            )
        };
        out.push(
            Cmd::new(&["sh", "-c", &ns_script])
                .why("other mount namespaces' copies of the target's mounts")
                .may_lack(&["nsenter"]),
        );
        out.extend(self.closers.iter().rev().cloned());
        // Stopped, each md member gets back the source's logical block size
        // field: the rescue system's kernel may have written one the
        // source's kernel takes for non-zero padding, and refuses.
        for md in self.layout.arr(&["storage", "md_arrays"]).to_vec() {
            for m in md
                .at(&["md", "members"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(src) = s(m, "device") else { continue };
                // A faulty member left out of the create holds no
                // superblock to fix (audit cmds-1).
                if self.md_left_out.contains(&src) {
                    continue;
                }
                let Some(c) = self.layout.content(&src).cloned() else {
                    continue;
                };
                if !s(&c, "metadata").is_some_and(|v| v.starts_with('1')) {
                    continue;
                }
                let (Some(dev), Some(off)) = (self.names.dev(&src), num(&c, "super_offset_bytes"))
                else {
                    continue;
                };
                let lbs = num(&c, "logical_block_size").unwrap_or(0);
                // A member of an array assemble never made (it stopped or
                // failed at an earlier `mdadm --create`) holds no
                // superblock, as the partition stage zeroed it, and md-lbs
                // refuses it: skipped, said, 0 (audit review I-1).  A
                // superblock md-lbs can't fix still fails close.
                out.push(
                    unless_gone(
                        &["mdadm", "--examine", dev.as_str()],
                        &format!("{dev}: no md superblock (its array wasn't made), nothing to set"),
                        &[
                            exe.as_str(),
                            "md-lbs",
                            dev.as_str(),
                            &off.to_string(),
                            &lbs.to_string(),
                        ],
                    )
                    .why(format!(
                        "{src}: the md superblock as the source's kernel reads it"
                    )),
                );
            }
        }
        out
    }
}
