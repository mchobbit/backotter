//! `load` for an ostree system (Fedora's atomic desktops, Bazzite, Aurora:
//! docs/design/bazzite.md, bazzite45-aurora.md).  The mount stage builds fstab's tree as for any
//! system: the physical root (fstab's `/`, which holds ostree/repo and the
//! deployments, each with its own etc), /boot, the ESP, and the other
//! subvolumes.  Its boot stage regenerates nothing: /boot (the Boot Loader
//! Specification entries, the image's kernels and initramfs, bootupd's
//! static grub.cfg), the ESP and /ostree come back as they were, and a
//! chroot couldn't run (the physical root has no /bin/sh) and mustn't (a
//! deployment's /usr is hardlinks into the repository's objects, whose
//! checksums cover their content, mode, owner and `SELinux` label).  It
//! checks the restored loader entries against the deployments, makes the
//! UEFI entries, writes its log, and ends as every Linux boot stage does.

use super::commands::{Builder, Cmd, log_copy};
use super::layout::{Layout, all_devices, crypttab_options};
use crate::json::Value;

/// What a restored ostree tree has once the restore is done: the
/// repository's config, at the top of the physical root (which has no
/// etc/fstab of its own).
pub const MARKER: &str = "ostree/repo/config";

/// The layout's boot.ostree, when the source is an ostree system.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "ostree"])
        .filter(|v| v.as_object().is_some())
}

/// The consistency check of a restored tree at T, as a shell script.  For
/// every loader entry ostree wrote (boot/loader/entries/ostree-*.conf): its
/// `linux` and `initrd` files are on the restored /boot (named from its top,
/// or, on a system installed at 45, with `/boot` before that: the link
/// `boot -> .` that ostree keeps in /boot leads there), its `ostree=` path
/// leads to a deployment directory (ostree/deploy/STATEROOT/deploy/NAME)
/// of the restored physical root, and its boot.N is /boot/loader's
/// loader.N.  Each mismatch is said, and fails the stage: a live backup can
/// catch /boot and the root on either side of a deploy.  A deployment no
/// entry leads to (an orphan checkout, from a backup taken while one was
/// staged) is only a warning: it boots nothing, and goes at the next
/// `ostree admin cleanup`.  So is a /boot/loader other than the dump's
/// (`WANT_LOADER`, when it had one): the backup was taken after a deploy the
/// dump didn't see, and the restored tree is still whole.  The warnings
/// come first and the errors after them, ended by a count, so the last
/// lines of a failure (all the terminal shows of it) name what failed;
/// the boot stage shows the warnings on the terminal on success too.
pub fn check_script(t: &str, want_loader: Option<&str>) -> String {
    // autoreviewed: original kept
    let t = super::shell_quote(t);
    let want = want_loader.map(super::shell_quote).unwrap_or_default();
    format!(
        r#"t=$(readlink -f {t}) || exit 1; want={want}; errs=; nbad=0; f=; cur=; seen=
err() {{ errs="${{errs}}ostree: $*
"; [ "$cur" = "$f" ] || {{ nbad=$((nbad + 1)); cur=$f; }}; }}
l=$(readlink "$t/boot/loader") || {{ echo "ostree: $t/boot/loader isn't a symlink" >&2; exit 1; }}
case $l in loader.[0-9]*) n=${{l#loader.}} ;; *) echo "ostree: $t/boot/loader leads to $l, not loader.N" >&2; exit 1 ;; esac
[ -z "$want" ] || [ "$l" = "$want" ] || echo "ostree: warning: /boot/loader is $l here, $want in the dump: the backup was taken after a deploy the dump didn't see" >&2
found=0
for e in "$t"/boot/loader/entries/ostree-*.conf; do
  [ -f "$e" ] || continue
  found=$((found + 1)); f=${{e##*/}}
  awk '$1 == "linux" {{ k = 1 }} END {{ exit !k }}' "$e" || err "$f: no linux line"
  for p in $(awk '$1 == "linux" || $1 == "initrd" {{ print $2 }}' "$e"); do
    [ -f "$t/boot$p" ] || err "$f: $p isn't on the restored /boot"
  done
  o=$(awk '$1 == "options" {{ for (i = 2; i <= NF; i++) if ($i ~ /^ostree=/) {{ sub(/^ostree=/, "", $i); print $i; exit }} }}' "$e")
  [ -n "$o" ] || {{ err "$f: no ostree= in its options"; continue; }}
  case $o in /ostree/boot.$n/*) ;; *) err "$f: ostree=$o, but /boot/loader is $l (boot.$n)" ;; esac
  d=$(readlink -e "$t$o") || {{ err "$f: ostree=$o leads nowhere in the restored tree"; continue; }}
  r=${{d#"$t"/ostree/deploy/}}
  case $r in "$d") err "$f: ostree=$o leads to $d, outside $t/ostree/deploy" ;;
    */deploy/*/*) err "$f: ostree=$o leads to ${{d#"$t"}}, inside a deployment, not to one" ;;
    */*/deploy/*) err "$f: ostree=$o leads to ${{d#"$t"}}, not to a deployment" ;;
    ?*/deploy/?*) [ -d "$d" ] || err "$f: ostree=$o leads to ${{d#"$t"}}, not a directory"; seen="$seen $d" ;;
    *) err "$f: ostree=$o leads to ${{d#"$t"}}, not to a deployment (ostree/deploy/STATEROOT/deploy/NAME)" ;;
  esac
done
for d in "$t"/ostree/deploy/*/deploy/*; do
  [ -d "$d" ] && [ ! -L "$d" ] || continue
  case "$seen " in *" $d "*) ;; *) echo "ostree: warning: no loader entry leads to ${{d#"$t"}} (an orphan checkout: it boots nothing, and goes at the next ostree admin cleanup)" >&2 ;; esac
done
[ "$found" -gt 0 ] || {{ echo "ostree: no loader entries (boot/loader/entries/ostree-*.conf) on the restored /boot" >&2; exit 1; }}
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "ostree: $nbad of $found loader entries inconsistent with the restored tree (a backup taken across a deploy?)" >&2; exit 1; }}
echo "ostree: $found loader entries, each with its kernel, initramfs and deployment"
"#
    )
}

/// `python3 -c LABEL_PY NAME SRC TOP ROOT`: the extended attribute NAME
/// (security.selinux) of SRC (the restored /var/log) copied onto TOP (the
/// log directory) and everything below it, no link followed.  SRC without
/// it (`SELinux` unused): nothing to do.  Nor when TOP is a link, or the
/// rescue system's path to it leaves ROOT (the restored system's root, or
/// its stateroot): an absolute link on the way, which `log-copy` followed
/// inside ROOT, would name the rescue system's own files here, so the log
/// keeps the label it was made with (ext-audit 003).  The rescue system
/// has python3, but not attr's setfattr.
pub const LABEL_PY: &str = "import os, sys
name, src, top, root = sys.argv[1:5]
if os.path.islink(top) or not os.path.realpath(top).startswith(os.path.realpath(root) + os.sep):
    sys.exit(0)
try:
    v = os.getxattr(src, name, follow_symlinks=False)
except OSError:
    sys.exit(0)
for d, _, files in os.walk(top):
    for p in [d] + [os.path.join(d, f) for f in files]:
        os.setxattr(p, name, v, follow_symlinks=False)
";

/// The physical root's directory the running system's /var was bound from,
/// from the top of the physical root ("/var" on openKylin, whose installer
/// moves the deployment's /var to the root LV's top and binds it), when the
/// dump's /var mount is an alias of the physical root's mount
/// (`storage.physical_root`) and sits under that mount's own root.  None
/// otherwise (fstab's /var, a btrfs subvolume of its own: Kinoite's), or
/// when the path has a `.` or `..` component.
fn running_var_in_physical_root(layout: &Layout) -> Option<String> {
    // autorewritten
    let physical_root = layout.str_at(&["storage", "physical_root"])?;
    let mounted_at = |target: &str| {
        let mounts = layout.arr(&["storage", "mounts"]);
        mounts.iter().find(|m| m.get_str("target") == Some(target))
    };
    let root = mounted_at(physical_root)?;
    let var = mounted_at("/var")?;
    let same_device = var.get("devno").is_some() && var.get("devno") == root.get("devno");
    if var.get_str("alias_of") != Some(physical_root) || !same_device {
        return None;
    }
    // A mount's own `root`: the directory of its filesystem it shows.
    let root_dir = root.get_str("root")?.trim_end_matches('/');
    let below = var.get_str("root")?.strip_prefix(root_dir)?;
    below
        .strip_prefix('/')?
        .split('/')
        .all(|c| !matches!(c, "" | "." | ".."))
        .then(|| below.to_string())
}

/// os-release's ID of the one ostree system whose LUKS and LVM load restores
/// (docs/design/openkylin.md, "bko-holt support").
const OPENKYLIN: &str = "openkylin";

/// Whether crypttab's device SPEC names something the restore keeps as it
/// was: `UUID=` (the LUKS header's, given to luksFormat), `PARTUUID=` and
/// `PARTLABEL=` (sfdisk's script keeps the partition's UUID and name),
/// `LABEL=` (the LUKS2 label), the same by their /dev/disk/by-uuid,
/// by-partuuid, by-partlabel and by-label links, or one of LVS (the
/// layout's logical volumes' paths, `lv_paths`: vgcfgrestore keeps the
/// VG's and LV's names).  Not a kernel name (`/dev/nvme0n1p3`) nor a link
/// that names hardware (`/dev/disk/by-id/`, `by-path/`).
fn crypttab_spec_kept(spec: &str, lvs: &[String]) -> bool {
    // autorewritten
    [
        "UUID=",
        "PARTUUID=",
        "PARTLABEL=",
        "LABEL=",
        "/dev/disk/by-uuid/",
        "/dev/disk/by-partuuid/",
        "/dev/disk/by-partlabel/",
        "/dev/disk/by-label/",
    ]
    .iter()
    .any(|by| spec.strip_prefix(by).is_some_and(|name| !name.is_empty()))
        || lvs.iter().any(|lv| lv == spec)
}

/// The paths of the layout's logical volumes: /dev/VG/LV and
/// /dev/mapper/VG-LV (each `-` in a name doubled, as device-mapper's).
fn lv_paths(layout: &Layout) -> Vec<String> {
    // autorewritten
    fn name(v: &Value) -> Option<&str> {
        v.get_str("name").filter(|n| !n.is_empty())
    }
    let mapped = |name: &str| name.replace('-', "--");
    let mut paths = Vec::new();
    for group in layout.arr(&["storage", "lvm", "volume_groups"]) {
        let Some(vg) = name(group) else { continue };
        for lv in group.arr_at(&["logical_volumes"]).iter().filter_map(name) {
            paths.push(format!("/dev/{vg}/{lv}"));
            paths.push(format!("/dev/mapper/{}-{}", mapped(vg), mapped(lv)));
        }
    }
    paths
}

/// Whether any device of the layout holds a signature of type TY
/// (`crypto_LUKS`).
fn any_content(layout: &Layout, ty: &str) -> bool {
    all_devices(&layout.v).any(|d| d.str_at(&["content", "type"]) == Some(ty))
}

/// openKylin's mount points its physical root lacks
/// (boot.ostree.mount_points_absent, report.rs `mount_points_absent`:
/// /data, which kylin-os-installer makes in the deployment only).  The
/// mount stage makes each, its parent's times kept, to mount fstab's file
/// system on (`ostree_absent_mount_cmds`), so the archiver fills that file
/// system; the boot stage's last steps unmount it and remove the directory
/// again (`ostree_absent_unmount_cmds`), so the restored physical root
/// holds what the source's did.  Deepest first;
/// only paths that are safe under the target, only on openKylin (the one
/// system whose dump has the field).
pub(crate) fn absent_mount_points(layout: &Layout) -> Vec<String> {
    // autoreviewed: original kept
    let Some(o) = of(&layout.v) else {
        return Vec::new();
    };
    if layout.str_at(&["os", "id"]) != Some(OPENKYLIN) {
        return Vec::new();
    }
    let mut v: Vec<String> = o
        .get("mount_points_absent")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|p| p.starts_with('/') && *p != "/" && super::commands::safe_target_subpath(p))
        .map(|p| p.trim_end_matches('/').to_string())
        .collect();
    v.sort_by(|a, b| {
        b.matches('/')
            .count()
            .cmp(&a.matches('/').count())
            .then(a.cmp(b))
    });
    v.dedup();
    v
}

impl Builder<'_> {
    /// The mount stage's steps on openKylin for DIR, the target's P, one
    /// of `absent_mount_points`, which C mounts: the directory made, its
    /// parent's times put back (the restore sets them, but a mount stage
    /// run again after a boot stage that failed past its rmdir has no
    /// restore after it), then C.  Both pass once the boot stage has run
    /// on the restored tree (`status::boot_marker`, and the target holds
    /// `MARKER`): it took the directory away, and a mount stage run again
    /// then (Go on's open, mount, close) would leave it in the restored
    /// physical root.  A boot.done left from an earlier load in the same
    /// rescue session, on a target with no restored tree yet (only the
    /// restore stage removes it), passes nothing.  The mount stays
    /// `mount`'s words, run by `sh -c '...; exec "$@"'` (`Cmd::mount_argv`).
    pub(crate) fn ostree_absent_mount_cmds(&self, p: &str, dir: &str, c: Cmd) -> Vec<Cmd> {
        // autoreviewed: original kept
        let marker = super::status::boot_marker();
        let t = self.opts.target.trim_end_matches('/');
        let pass = format!(
            "[ ! -e {} ] || [ ! -e {} ] || exit 0",
            super::shell_quote(&marker),
            super::shell_quote(&format!("{t}/{MARKER}"))
        );
        let d = super::shell_quote(dir);
        let up = super::shell_quote(dir.rsplit_once('/').map_or("/", |(a, _)| a));
        let msg = super::shell_quote(&format!("{dir}: its parent isn't there to make it in"));
        let mkdir = Cmd::new(&[
            "sh",
            "-c",
            &format!(
                "{pass}; [ ! -d {d} ] || exit 0; [ -d {up} ] || {{ echo {msg} >&2; exit 1; }}; r=$(mktemp) || exit 1; touch -r {up} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; mkdir {d}; s=$?; touch -c -r \"$r\" {up} || s=1; rm -f \"$r\"; exit $s"
            ),
        ])
        .why(format!(
            "openKylin: the source's physical root has no {p}: made to mount on, its parent's times kept; not once the boot stage has run, which took it away"
        ));
        let mut m = c;
        let mut argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("{pass}; exec \"$@\""),
            "sh".to_string(),
        ];
        argv.append(&mut m.argv);
        m.argv = argv;
        vec![mkdir, m]
    }

    /// The boot stage's last steps on openKylin (`absent_mount_points`),
    /// after its atimes are put back (`boot_tail`'s first step: that
    /// listing has the mounts' files, so theirs go back too): each such
    /// mount unmounted, then its directory removed, its parent's times put
    /// back as the restore set them.  Guarded, so a second run of the stage
    /// passes them; an rmdir that fails (something was restored into the
    /// directory itself), or times that can't be put back, fail the stage.
    pub(crate) fn ostree_absent_unmount_cmds(&self) -> Vec<Cmd> {
        // autoreviewed: original kept
        if self.fam.is_some() {
            return Vec::new();
        }
        let paths = absent_mount_points(self.layout);
        let t = self.opts.target.trim_end_matches('/').to_string();
        let mut out = Vec::new();
        for p in &paths {
            let d = super::shell_quote(&format!("{t}{p}"));
            out.push(Cmd::new(&[
                "sh",
                "-c",
                &format!("! mountpoint -q {d} || umount {d}"),
            ]));
        }
        for p in &paths {
            let d = super::shell_quote(&format!("{t}{p}"));
            let up =
                super::shell_quote(&format!("{t}{}", p.rsplit_once('/').map_or("", |(a, _)| a)));
            out.push(Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "[ -d {d} ] && [ ! -L {d} ] || exit 0; r=$(mktemp) || exit 1; touch -r {up} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; rmdir {d}; s=$?; touch -c -r \"$r\" {up} || s=1; rm -f \"$r\"; exit $s"
                ),
            ]));
        }
        if let Some(c) = out.first_mut() {
            c.why = Some(format!(
                "openKylin: the source's physical root has no {}: unmounted, and the mount points the mount stage made removed, their parent's times kept",
                paths.join(", ")
            ));
        }
        out
    }

    /// The restore stage's first steps on openKylin: each of
    /// `absent_mount_points` must be mounted, since the boot stage takes
    /// them away and a restore run again after it would put their file
    /// systems' files into the physical root.
    pub(crate) fn ostree_absent_guards(&self) -> Vec<Cmd> {
        // autoreviewed: original kept
        if self.fam.is_some() {
            return Vec::new();
        }
        let t = self.opts.target.trim_end_matches('/').to_string();
        let mut out = Vec::new();
        for p in absent_mount_points(self.layout) {
            let dir = format!("{t}{p}");
            let d = super::shell_quote(&dir);
            let msg = super::shell_quote(&format!(
                "{dir} isn't mounted: the boot stage has taken it away (the source's physical root has no {p}); run the mount stage again before the restore"
            ));
            out.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!("mountpoint -q {d} || {{ echo {msg} >&2; exit 1; }}"),
                ])
                .why(format!(
                    "openKylin: {p} is mounted, so its files go back on its file system, not into the physical root"
                )),
            );
        }
        out
    }

    /// What version 1 doesn't restore on ostree (plan problems), and what
    /// it restores untested (notes).
    fn ostree_problems(&mut self, o: &Value) {
        // autorewritten
        self.ostree_fsverity_problems(o);
        if !self.layout.uefi() {
            self.problems.push("ostree with BIOS boot isn't restored yet: bootupd's core.img is in the BIOS boot partition, which isn't copied".into());
        }
        self.ostree_storage_problems(o);
        let absent = absent_mount_points(self.layout);
        if !absent.is_empty() {
            self.notes.push(format!(
                "openKylin: the source's physical root has no {} (fstab mounts it on the deployment's root): the mount stage makes it to mount on, the boot stage unmounts it and removes it again, its parent's times kept",
                absent.join(", ")
            ));
        }
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let mounts = |file: &str| fstab.iter().any(|e| e.get_str("file") == Some(file));
        if !mounts("/") {
            self.problems.push("ostree without `/` in fstab (bootc install to-disk, Fedora CoreOS) isn't restored: the physical root can't be told".into());
        }
        if !mounts("/boot") {
            self.problems.push("ostree without a separate /boot in fstab isn't restored yet: the loader entries' paths are then inside the physical root".into());
        }
        if o.get_bool("bootupd_state") != Some(true) {
            self.notes.push("ostree: no /boot/bootupd-state.json, so this /boot and ESP weren't written by bootupd; they're restored as they were, but only bootupd's layout is tested".into());
        }
    }

    /// fs-verity, which the archiver doesn't keep: asked for by
    /// prepare-root.conf's composefs or by the repository's config, or
    /// perhaps by a file the dump couldn't read.
    fn ostree_fsverity_problems(&mut self, o: &Value) {
        // autorewritten
        let unread: Vec<&str> = o
            .arr_at(&["unread"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if !unread.is_empty() {
            self.notes.push(format!("ostree: the dump couldn't read {}, so whether fs-verity is asked for can't be told; the archiver doesn't keep it: if it is, the restored system won't boot, or ostree won't take its restored objects", unread.join(" and ")));
        }
        match o.str_at(&["prepare_root", "composefs"]) {
            Some(mode @ ("verity" | "signed")) => self.problems.push(format!(
                "ostree: prepare-root.conf has composefs enabled = {mode}, which needs fs-verity on the repository's objects; the archiver doesn't keep fs-verity, so the restored system wouldn't boot"
            )),
            // Which it is can't be told: the note above says so.
            None if unread.iter().any(|f| f.ends_with("/prepare-root.conf")) => {}
            Some("maybe") | None => self.notes.push(
                "ostree: composefs is enabled = maybe (or left to ostree's default): the restored objects have no fs-verity, so composefs mounts without it".into(),
            ),
            Some(_) => {}
        }
        match o.at(&["repo", "ex_fsverity"]) {
            Some(section) if section.get_str("required") == Some("true") => self.problems.push(
                "ostree: the repository's config has [ex-fsverity] required=true; the archiver doesn't keep fs-verity, so ostree would refuse the restored objects".into(),
            ),
            Some(Value::Obj(_)) => self.notes.push("ostree: the repository's config has an [ex-fsverity] section; the restored objects have no fs-verity".into()),
            _ => {}
        }
    }

    /// LUKS and LVM: restored only on openKylin, which makes its own
    /// initramfs into ostree's bootcsum directory (its ostree-aware
    /// update-initramfs, `boot.ostree.update_initramfs_ostree`): its
    /// crypttab, cryptroot and LVM's config are inside that image, which
    /// comes back byte for byte with /boot and opens what the restore
    /// made with the source's UUIDs.  Elsewhere (Fedora's atomic
    /// desktops, Bazzite: the image's own dracut initramfs, rd.luks.uuid=
    /// and rd.lvm.lv= in the BLS options; another ostree system with an
    /// update-initramfs like kylin's) it's untested, and refused.
    fn ostree_storage_problems(&mut self, o: &Value) {
        // autorewritten
        let layout = self.layout;
        let own_initramfs = o.get_bool("update_initramfs_ostree") == Some(true);
        // That image, made by initramfs-tools with MODULES=dep, has the
        // drivers of the disk it was made on only, and nothing remakes it.
        if own_initramfs && layout.str_at(&["boot", "initramfs", "modules"]) == Some("dep") {
            self.ostree_modules_dep_problems();
        }
        let restored = own_initramfs && layout.str_at(&["os", "id"]) == Some(OPENKYLIN);

        let crypttab = layout.arr(&["storage", "crypttab"]);
        let luks = any_content(layout, "crypto_LUKS")
            || crypttab.iter().any(|entry| entry.get("name").is_some());
        if luks && restored {
            self.ostree_luks_problems();
        } else if luks {
            self.problems.push("ostree with LUKS isn't restored unless the system is openKylin, which makes its own initramfs under /boot/ostree (its update-initramfs): here its crypttab and keys are in a deployment's etc, and the unlocking (rd.luks.uuid=, TPM2 or FIDO2 tokens) is untested".into());
        }

        let groups = layout.arr(&["storage", "lvm", "volume_groups"]);
        let lvm = any_content(layout, "LVM2_member") || !groups.is_empty();
        if lvm && restored {
            self.notes.push("ostree with LVM: the volume groups are made again with their names and UUIDs; LVM's config (and a devices file, if any) comes back as restored, in the deployments' etc and inside the initramfs, which nothing remakes".into());
        } else if lvm {
            self.problems.push("ostree with LVM isn't restored unless the system is openKylin, which makes its own initramfs under /boot/ostree (its update-initramfs): here its devices file is in a deployment's etc".into());
        }
    }

    /// LUKS on an ostree system that makes its own initramfs (openKylin):
    /// what the restore can't give back there, since the boot stage runs
    /// nothing in the restored system and remakes no initramfs.  The
    /// restored image unlocks the container load made again (its UUID,
    /// cipher, key size and keyslot cost the source's) with initramfs-tools'
    /// cryptroot and the crypttab inside it, by a passphrase (crypttab's
    /// key field `none`; a keyscript such as `BackShot1`'s family D one comes
    /// back in the image).  Refused: crypttab key files (the boot stage
    /// adds no keyslot for them, and they're in a deployment's etc or
    /// kylin's overlay layers, not at their path in the restored tree), a
    /// token's keyslot (TPM2, FIDO2, PKCS#11: untested here), an image
    /// without cryptroot, mkinitcpio's encrypt-hook key file (its temporary
    /// key, `Builder::encrypt_hook_key`, would be the only keyslot nothing
    /// replaces), and a crypttab device that isn't named by `UUID=`,
    /// `PARTUUID=`, `PARTLABEL=`, `LABEL=` or a logical volume's path
    /// (`crypttab_spec_kept`): the image's crypttab
    /// names it as the source's hardware had it.
    fn ostree_luks_problems(&mut self) {
        // autorewritten
        let layout = self.layout;
        if let Some((file, ..)) = layout.encrypt_hook_key() {
            self.problems.push(format!("ostree: mkinitcpio's encrypt hook opens the root container with {file} (FILES=); on ostree only a passphrase is restored: the boot stage adds no keyslot for it"));
        }
        let lvs = lv_paths(layout);
        for entry in layout.arr(&["storage", "crypttab"]) {
            self.ostree_crypttab_problems(entry, &lvs);
        }
        for luks in all_devices(&layout.v)
            .filter_map(|device| device.get("content"))
            .filter(|content| content.get_str("type") == Some("crypto_LUKS"))
        {
            let tokens: Vec<&str> = luks
                .arr_at(&["tokens"])
                .iter()
                .filter_map(|token| token.get_str("type"))
                .collect();
            if !tokens.is_empty() {
                self.problems.push(format!(
                    "ostree: the LUKS2 container {} has tokens ({}); a token's unlocking on ostree is untested",
                    luks.get_str("uuid").unwrap_or("?"),
                    tokens.join(", ")
                ));
            }
        }
        if layout
            .v
            .at(&["boot", "packages", "cryptsetup-initramfs"])
            .is_none_or(Value::is_null)
        {
            self.problems.push("ostree with LUKS: no cryptsetup-initramfs among the packages, so the restored initramfs has no cryptroot bko-holt knows to unlock the container with".into());
        }
        self.notes.push("ostree with LUKS: the container is made again with the source's UUID, cipher, key size and keyslot cost (luksFormat; its header written back instead when the dump kept it), and opened at boot by the initramfs restored as it was (initramfs-tools' cryptroot, with its crypttab and any keyscript inside it); nothing is remade".into());
    }

    /// What of a crypttab ENTRY the restored initramfs couldn't use: its
    /// device, its key file, its token (`ostree_luks_problems`).  LVS as
    /// `crypttab_spec_kept`'s.
    fn ostree_crypttab_problems(&mut self, entry: &Value, lvs: &[String]) {
        // autorewritten
        let name = entry.get_str("name").unwrap_or("?");
        let spec = entry.get_str("device").unwrap_or("");
        if !crypttab_spec_kept(spec, lvs) {
            self.problems.push(format!(
                "ostree: crypttab's {name} names its device as {spec:?}; on ostree the initramfs's crypttab comes back as it was, so only a name the restore keeps (UUID=, PARTUUID=, PARTLABEL=, LABEL= or a logical volume's path) is restored: a device path names the source's hardware"
            ));
        }
        let key = entry.get_str("key_file").unwrap_or("none");
        if !matches!(key, "none" | "-" | "") {
            self.problems.push(format!(
                "ostree: crypttab's {name} opens with the key file {key:?}; on ostree only a passphrase (key field none) is restored: the boot stage adds no keyslot for a key file, which is in a deployment's etc, not at its path in the restored tree"
            ));
        }
        let is_token = |option: &&str| {
            let word = option.split('=').next();
            matches!(word, Some("tpm2-device" | "fido2-device" | "pkcs11-uri"))
        };
        if let Some(option) = crypttab_options(entry).into_iter().find(is_token) {
            self.problems.push(format!(
                "ostree: crypttab's {name} has {option}; a token's unlocking on ostree is untested"
            ));
        }
    }

    /// initramfs-tools' MODULES=dep on an ostree system that makes its own
    /// initramfs (openKylin): the image has the storage drivers of the disk
    /// it was made on only (the source's `NVMe` or virtio-blk), and on ostree
    /// the boot stage remakes nothing, so the restored image would find
    /// its root on a disk of the same transport only.  Each target's
    /// transport must be its source disk's; one that can't be told on
    /// either side is refused too.  `NVMe`, virtio-blk, virtio-scsi and Xen
    /// name their driver; SATA, SCSI, USB and MMC name a bus whose host
    /// controller's driver (ahci or `ata_piix`, uas or usb-storage, an HBA's)
    /// the dump doesn't record: a note says so.
    fn ostree_modules_dep_problems(&mut self) {
        // autorewritten
        let why = "initramfs.conf has MODULES=dep, so the restored initramfs (remade by nothing on ostree) has the storage drivers of the source's disk only";
        let fix = "restore to a disk on the source's transport, or set MODULES=most on the source, run update-initramfs -u and back up again";
        let layout = self.layout;
        let mapping = self.names.mapping;
        for (src, tgt) in &mapping.pairs {
            if !layout.disk(src).is_some_and(|disk| disk.used) {
                continue;
            }
            let from = layout
                .arr(&["storage", "disks"])
                .iter()
                .find(|disk| disk.get_str("name") == Some(src.as_str()))
                .and_then(|disk| disk.get_str("transport"))
                .filter(|transport| !transport.is_empty());
            match (from, mapping.transport_of(tgt)) {
                (None, _) => self.problems.push(format!(
                    "ostree: {why}, and the dump doesn't say which transport {src} hangs off: {fix}"
                )),
                (Some(from), None) => self.problems.push(format!(
                    "ostree: {why} ({src}: {from}), and the transport (driver) of /dev/{tgt} can't be told here: {fix}"
                )),
                (Some(from), Some(to)) if from != to => self.problems.push(format!(
                    "ostree: {why} ({src}: {from}), and /dev/{tgt} is {to}: it wouldn't find its root there; {fix}"
                )),
                // The same transport, which names the driver.
                (Some("nvme" | "virtio" | "virtio-scsi" | "xen"), Some(_)) => {}
                (Some(bus), Some(_)) => self.notes.push(format!(
                    "ostree: initramfs.conf has MODULES=dep: {src} and /dev/{tgt} are both {bus}, but the host controller's driver isn't in the dump; if it differs, the restored initramfs (remade by nothing on ostree) won't find its root"
                )),
            }
        }
    }

    /// Where the restored system's /var is: fstab's /var; else the
    /// physical root's directory the running /var was bound from
    /// (`running_var_in_physical_root`: openKylin's top-level /var); else
    /// the stateroot's own var, which ostree binds there at boot.  None,
    /// with a plan problem, when the stateroot isn't there or isn't a
    /// directory's name.
    fn ostree_var(&mut self, o: &Value) -> Option<String> {
        // autorewritten
        let target = &self.opts.target;
        let fstab = self.layout.arr(&["storage", "fstab"]);
        if fstab.iter().any(|e| e.get_str("file") == Some("/var")) {
            return Some(format!("{target}/var"));
        }
        if let Some(path) = running_var_in_physical_root(self.layout) {
            return Some(format!("{target}{path}"));
        }
        let Some(stateroot) = ostree_stateroot(o) else {
            self.problems.push("ostree: neither fstab's /var nor a stateroot in boot.ostree: nowhere to write the restore's log".into());
            return None;
        };
        if matches!(stateroot, "" | "." | "..") || stateroot.contains(['/', '\0']) {
            self.problems.push(format!(
                "ostree: invalid stateroot {stateroot:?} in boot.ostree"
            ));
            return None;
        }
        Some(format!("{target}/ostree/deploy/{stateroot}/var"))
    }

    /// The boot stage on ostree (docs/design/bazzite.md, "load").
    pub(crate) fn ostree_boot(&mut self, o: &Value) -> Vec<Cmd> {
        // autorewritten
        self.ostree_problems(o);
        let t = &self.opts.target;
        let verbatim = "ostree: /boot, the ESP and /ostree are restored verbatim; no initramfs, no grub2-mkconfig, no grub2-install, no chroot";
        self.notes.push(verbatim.into());
        let check = check_script(t, o.get_str("boot_loader"));
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored physical root, with the repository and the deployments"
            )),
            self.atimes_cmd(t, "if-missing"),
            Cmd::note(verbatim),
            Cmd::new(&["sh", "-c", &check])
                .why("each loader entry's kernel, initramfs and deployment are in the restored tree, by its boot.N")
                .warns(),
        ];
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        if let Some(var) = self.ostree_var(o) {
            // /var's links followed from its parent: the stateroot (or the
            // target, with fstab's /var).
            let root = var.strip_suffix("/var").unwrap_or(t);
            let var_log = format!("{var}/log");
            let log = format!("{var_log}/bko-holt");
            out.push(log_copy(root, &log).why("this restore's log, on the restored system"));
            out.push(
                Cmd::new(&["python3", "-c", LABEL_PY, "security.selinux", &var_log, &log, root])
                    .why("the log's SELinux label: /var/log's (every other file kept its own from the backup; no relabel)"),
            );
        }
        // openKylin's mount points the physical root lacks: unmounted and
        // removed after the atimes step (`boot_tail`'s first), whose
        // listing still has their files.
        let mut tail = self.boot_tail(t).into_iter();
        out.extend(tail.next());
        out.extend(self.ostree_absent_unmount_cmds());
        out.extend(tail);
        out
    }
}

/// The stateroot boot.ostree names, else its booted deployment's, or its
/// first one's where none is booted.
fn ostree_stateroot(o: &Value) -> Option<&str> {
    o.get_str("stateroot").or_else(|| {
        let deployments = o.arr_at(&["deployments"]);
        deployments
            .iter()
            .find(|d| d.get_bool("booted") == Some(true))
            .or(deployments.first())?
            .get_str("stateroot")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::commands::{Built, assert_atimes_by_bash, build};
    use crate::load::target::Mapping;
    use crate::load::{Options, Parsed, Stage, parse_args};
    use crate::testutil::Tree;
    #[cfg(target_os = "linux")]
    use std::process::{Command, Output};
    use std::sync::LazyLock;

    /// The deployments' checksum, the boot checksum and the kernel of the
    /// kinoite44 guest.
    #[cfg(target_os = "linux")]
    const CSUM: &str = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
    #[cfg(target_os = "linux")]
    const BOOTCSUM: &str = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
    #[cfg(target_os = "linux")]
    const KERNEL: &str = "7.3.3-200.fc44.x86_64";

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    /// V with X at PATH, a key that isn't there added.
    fn with(v: &Value, path: &[&str], x: impl Into<Value>) -> Value {
        // autorewritten
        fn set(v: &mut Value, path: &[&str], x: Value) {
            // autorewritten
            let Some((step, rest)) = path.split_first() else {
                *v = x;
                return;
            };
            if v.is_null() {
                *v = Value::Obj(vec![]);
            }
            if matches!(v, Value::Obj(_)) && v.get(step).is_none() {
                v.put(step, Value::Null);
            }
            let child = v.at_mut(&[step]);
            set(child.unwrap_or_else(|| panic!("no {step}")), rest, x);
        }
        let mut v = v.clone();
        set(&mut v, path, x.into());
        v
    }

    fn with_ostree(v: &Value, key: &str, x: impl Into<Value>) -> Value {
        with(v, &["boot", "ostree", key], x)
    }

    /// V without FILE's line in fstab.
    fn without_fstab(v: &Value, file: &str) -> Value {
        let mut lines = v.arr_at(&["storage", "fstab"]).to_vec();
        lines.retain(|e| e.get_str("file") != Some(file));
        with(v, &["storage", "fstab"], lines)
    }

    /// V with C as the content of its third partition (Kinoite's btrfs).
    fn with_content(v: &Value, c: &str) -> Value {
        let content = ["storage", "disks", "0", "partitions", "2", "content"];
        with(v, &content, json(c))
    }

    fn layout(v: &Value) -> Layout {
        Layout::from_json(v.clone()).unwrap()
    }

    /// The kinoite44 guest's dump, made once: it takes most of a second.
    fn kinoite() -> Value {
        static DUMP: LazyLock<Value> = LazyLock::new(|| crate::scenarios::dump("kinoite_ostree"));
        DUMP.clone()
    }

    /// V with openKylin's os-release.
    fn named_openkylin(v: &Value) -> Value {
        let os = json(r#"{"id": "openkylin", "version_id": "3.0"}"#);
        with(v, &["os"], os)
    }

    /// Kinoite's dump with what lets openKylin's have LUKS and LVM: its ID,
    /// its own initramfs, and cryptroot in that.
    fn openkylin() -> Value {
        let v = with_ostree(
            &named_openkylin(&kinoite()),
            "update_initramfs_ostree",
            true,
        );
        with(&v, &["boot", "packages", "cryptsetup-initramfs"], "2:2.7.5")
    }

    fn options(args: &[&str]) -> Options {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let Parsed::Run(o) = parse_args(&args).unwrap() else {
            panic!("{args:?}")
        };
        o
    }

    /// load's plan of V onto vdb, whose transport is TRANSPORT (None: not
    /// told).
    fn plan_onto(v: &Value, args: &[&str], transport: Option<&str>) -> Built {
        // autorewritten
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            transports: transport
                .map(|t| ("vdb".into(), t.into()))
                .into_iter()
                .collect(),
            ..Mapping::default()
        };
        build(
            &layout(v),
            &options(&[&["l.json"], args].concat()),
            &mapping,
        )
    }

    fn plan(v: &Value, args: &[&str]) -> Built {
        plan_onto(v, args, None)
    }

    fn text(cmds: &[Cmd]) -> String {
        cmds.iter().map(Cmd::shell).collect()
    }

    /// The lines of TEXT that are run, not comments.
    fn run_lines(text: &str) -> String {
        let run = text.lines().filter(|l| !l.starts_with('#'));
        run.flat_map(|l| [l, "\n"]).collect()
    }

    /// SAID (a plan's problems or notes) has exactly these messages about
    /// ostree, in this order: each of WANT is part of its message.
    #[track_caller]
    fn assert_said(said: &[String], want: &[&str]) {
        let ours: Vec<&String> = said
            .iter()
            .filter(|s| s.starts_with("ostree") || s.starts_with("openKylin"))
            .collect();
        assert!(
            ours.len() == want.len() && ours.iter().zip(want).all(|(s, w)| s.contains(w)),
            "wanted {want:#?}\ngot {ours:#?}"
        );
    }

    #[test]
    fn kinoite_plan() {
        // autorewritten
        // The scenario's Boot0001 names Chopin's ESP: here, the guest's.
        let esp = ["boot", "efi", "entries", "0", "partition"];
        let v = with(&kinoite(), &esp, json(r#"{"device": "vda1"}"#));
        assert!(of(&v).is_some());
        assert_eq!(crate::other::restored_marker(&v), MARKER);
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_said(&b.notes, &["restored verbatim"]);
        assert!(
            !b.notes.iter().any(|n| n.contains("bootupd")),
            "{:?}",
            b.notes
        );
        // fstab's tree, / writable though fstab's has ro.
        let m = text(b.stage(Stage::Mount));
        let mut from = 0;
        for l in [
            "mount -t btrfs -o subvol=root,compress=zstd:1 /dev/vdb3 /mnt/bko-target\n",
            "mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/boot\n",
            "mount -t btrfs -o subvol=home,compress=zstd:1 /dev/vdb3 /mnt/bko-target/home\n",
            "mount -t btrfs -o subvol=var,compress=zstd:1 /dev/vdb3 /mnt/bko-target/var\n",
        ] {
            from += m[from..].find(l).unwrap_or_else(|| panic!("{l}: {m}"));
        }
        assert!(m.contains("/dev/vdb1 /mnt/bko-target/boot/efi\n"), "{m}");
        assert!(!m.contains(",ro"), "{m}");
        // Boot: nothing regenerated, nothing chrooted.
        let bt = text(b.stage(Stage::Boot));
        for no in [
            "chroot",
            "dracut",
            "grub2-mkconfig",
            "grub2-install",
            "update-grub",
            "setfiles",
            "--rbind",
            "lvm-devices",
            "os-prober",
        ] {
            assert!(!run_lines(&bt).contains(no), "{no}: {bt}");
        }
        assert_atimes_by_bash(&bt);
        let mut from = 0;
        for l in [
            "# refuses to start unless /mnt/bko-target/ostree/repo/config is there",
            "atimes.before",
            "# ostree: /boot, the ESP and /ostree are restored verbatim",
            "t=$(readlink -f /mnt/bko-target) || exit 1; want=loader.1;",
            "/boot/loader/entries/ostree-*.conf",
            "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label",
            "--label Fedora --loader '\\EFI\\fedora\\SHIMX64.EFI'\n",
            " log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n",
            "security.selinux /mnt/bko-target/var/log /mnt/bko-target/var/log/bko-holt /mnt/bko-target\n",
            "atimes-back",
        ] {
            from += bt[from..].find(l).unwrap_or_else(|| panic!("{l}: {bt}"));
        }
        // The check's warnings reach the terminal.
        let warning: Vec<&Cmd> = b.stage(Stage::Boot).iter().filter(|c| c.warns).collect();
        assert!(
            warning.iter().any(|c| c.argv[2].contains("want=loader.1;")),
            "{warning:?}"
        );
        // --no-nvram, or a BIOS: no UEFI entries.
        assert!(!text(plan(&v, &["--no-nvram"]).stage(Stage::Boot)).contains("efibootmgr"));
        assert!(!text(plan(&bios(&v), &[]).stage(Stage::Boot)).contains("efibootmgr"));
    }

    fn bios(v: &Value) -> Value {
        let v = with(v, &["firmware", "mode"], "bios");
        with(&v, &["boot", "loader", "firmware"], "bios")
    }

    /// The three 45 systems, on the same disk as `kinoite`, plan as it does:
    /// no problem, the same mounts (/boot writable, though fstab has it `ro`
    /// since 45), nothing regenerated, and the entries' check with the
    /// loader.N the dump saw.
    #[test]
    fn atomic_45_plans() {
        // autorewritten
        let run = |b: &Built, st: Stage| run_lines(&text(b.stage(st)));
        let mounts44 = run(&plan(&kinoite(), &["--repo", "/srv/repo"]), Stage::Mount);
        assert!(
            mounts44.contains("mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/boot\n"),
            "{mounts44}"
        );
        for (name, loader) in [
            ("kinoite45_ostree", "loader.1"),
            ("bazzite45_ostree", "loader.1"),
            ("aurora45_ostree", "loader.0"),
        ] {
            let v = with(
                &crate::scenarios::dump(name),
                &["boot", "efi", "entries", "0", "partition"],
                json(r#"{"device": "vda1"}"#),
            );
            let b = plan(&v, &["--repo", "/srv/repo"]);
            assert!(b.problems.is_empty(), "{name}: {:?}", b.problems);
            assert_eq!(run(&b, Stage::Mount), mounts44, "{name}");
            let boot = run(&b, Stage::Boot);
            assert!(boot.contains(&format!(" want={loader};")), "{name}: {boot}");
            for no in ["chroot", "dracut", "grub2-mkconfig", "grub2-install"] {
                assert!(!boot.contains(no), "{name}: {no}: {boot}");
            }
        }
    }

    /// The running /var bound from a directory of the physical root (as
    /// openKylin's is, from the root LV's top-level var): that directory,
    /// from the physical root's top; never one outside the physical root's
    /// mount, through a `..`, or of a /var that isn't the physical root's
    /// alias.
    #[test]
    fn running_var_bound_from_the_physical_root() {
        // autorewritten
        let v = kinoite();
        let mounts = v.arr_at(&["storage", "mounts"]);
        let index = |target: &str| {
            let at = mounts
                .iter()
                .position(|m| m.get_str("target") == Some(target));
            at.unwrap()
        };
        let devno = |target: &str| mounts[index(target)].get("devno").unwrap().clone();
        let set = |v: &Value, target: &str, key: &str, x: Value| {
            let i = index(target).to_string();
            with(v, &["storage", "mounts", &i, key], x)
        };
        let bound = |root: &str| {
            let w = set(&v, "/var", "alias_of", "/sysroot".into());
            let w = set(&w, "/var", "devno", devno("/sysroot"));
            set(&w, "/var", "root", root.into())
        };
        let from = |v: &Value| running_var_in_physical_root(&layout(v));
        // Kinoite's own /var is a subvolume of its own: no.
        assert_eq!(from(&v), None);
        // (/sysroot shows its btrfs's /root.)
        for (root, var) in [
            ("/root/var", "/var"),
            (
                "/root/ostree/deploy/default/var",
                "/ostree/deploy/default/var",
            ),
            ("/root/..var/.d", "/..var/.d"),
        ] {
            assert_eq!(from(&bound(root)).as_deref(), Some(var));
        }
        for bad in [
            "/root/../var",
            "/root/./var",
            "/root/var/..",
            "/var",
            "/rootx/var",
            "/root",
            "/root/",
            "/root//var",
            "/root/var/",
            "",
        ] {
            assert_eq!(from(&bound(bad)), None, "{bad}");
        }
        // The physical root's own `root` at its filesystem's top, or
        // written with a slash at its end.
        let top = set(&bound("/var"), "/sysroot", "root", "/".into());
        assert_eq!(from(&top).as_deref(), Some("/var"));
        let slash = set(&bound("/root/var"), "/sysroot", "root", "/root/".into());
        assert_eq!(from(&slash).as_deref(), Some("/var"));
        // A /var that names the physical root as what it's an alias of, but
        // is on another device: no.  Nor when the dump has neither's.
        let var = bound("/root/var");
        assert_eq!(from(&set(&var, "/var", "devno", "0:999".into())), None);
        let mut no_devno = var.clone();
        for target in ["/var", "/sysroot"] {
            let i = index(target).to_string();
            let m = no_devno.at_mut(&["storage", "mounts", &i]).unwrap();
            let Value::Obj(kv) = m else { panic!("{m:?}") };
            kv.retain(|(k, _)| k != "devno");
        }
        assert_eq!(from(&no_devno), None);
        // A /var bound from a mount other than the physical root (from
        // /boot's file system, devno and all): no.
        let w = set(&var, "/var", "alias_of", "/boot".into());
        assert_eq!(from(&w), None);
        assert_eq!(from(&set(&w, "/var", "devno", devno("/boot"))), None);
        // Without fstab's /var, the boot stage's log follows it.
        let deep = bound("/root/ostree/x/var");
        let bt = text(plan(&without_fstab(&deep, "/var"), &[]).stage(Stage::Boot));
        assert!(
            bt.contains(
                " log-copy /mnt/bko-target/ostree/x /mnt/bko-target/ostree/x/var/log/bko-holt\n"
            ),
            "{bt}"
        );
        let bt = text(plan(&without_fstab(&var, "/var"), &[]).stage(Stage::Boot));
        assert!(
            bt.contains(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n"),
            "{bt}"
        );
    }

    /// Without fstab's /var, the log goes into the stateroot's var: the
    /// dump's stateroot, or the booted deployment's, or, with none booted,
    /// the first's.
    #[test]
    fn log_in_the_stateroots_var() {
        // autorewritten
        let v = without_fstab(&kinoite(), "/var");
        let logs_in = |v: &Value, stateroot: &str| {
            let b = plan(v, &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let bt = text(b.stage(Stage::Boot));
            let root = format!("/mnt/bko-target/ostree/deploy/{stateroot}");
            for l in [
                format!(" log-copy {root} {root}/var/log/bko-holt\n"),
                format!("security.selinux {root}/var/log {root}/var/log/bko-holt {root}\n"),
            ] {
                assert!(bt.contains(&l), "{l}: {bt}");
            }
        };
        logs_in(&v, "default");
        let deployments = |list: &str| {
            let v = with_ostree(&v, "stateroot", Value::Null);
            with_ostree(&v, "deployments", json(list))
        };
        logs_in(
            &deployments(r#"[{"stateroot": "a"}, {"stateroot": "b", "booted": true}]"#),
            "b",
        );
        logs_in(
            &deployments(r#"[{"stateroot": "a", "booted": false}, {"stateroot": "b"}]"#),
            "a",
        );
        // Nowhere to write it: no log steps, and the rest of the plan.
        let refused = |v: &Value, why: &str| {
            let b = plan(v, &[]);
            assert_said(&b.problems, &[why]);
            let bt = text(b.stage(Stage::Boot));
            assert!(
                !bt.contains("log-copy") && !bt.contains("security.selinux"),
                "{bt}"
            );
            assert!(bt.contains("atimes-back"), "{bt}");
        };
        // (The booted deployment is the one that counts, stateroot or not.)
        for none in ["[]", r#"[{"stateroot": "a"}, {"booted": true}]"#] {
            refused(&deployments(none), "nowhere to write the restore's log");
        }
        for bad in ["../etc", "a/b", "..", ".", "", "a\0"] {
            refused(
                &with_ostree(&v, "stateroot", bad),
                &format!("invalid stateroot {bad:?} in boot.ostree"),
            );
        }
    }

    /// fs-verity, which the archiver doesn't keep: refused where it's
    /// needed, noted where it may be asked for.
    #[test]
    fn fs_verity() {
        // autorewritten
        let v = kinoite();
        let verbatim = "restored verbatim";
        let composefs =
            |v: &Value, x: Value| with(v, &["boot", "ostree", "prepare_root", "composefs"], x);
        let says = |v: &Value, problems: &[&str], notes: &[&str]| {
            let b = plan(v, &[]);
            assert_said(&b.problems, problems);
            assert_said(&b.notes, &[notes, &[verbatim]].concat());
        };
        for mode in ["verity", "signed"] {
            let refusal = format!("composefs enabled = {mode}, which needs fs-verity");
            says(&composefs(&v, mode.into()), &[&refusal], &[]);
        }
        for maybe in ["maybe".into(), Value::Null] {
            says(&composefs(&v, maybe), &[], &["enabled = maybe"]);
        }
        for off in ["no", "yes", ""] {
            says(&composefs(&v, off.into()), &[], &[]);
        }
        // A config the dump couldn't read isn't one that asks for nothing;
        // one that isn't prepare-root.conf's says nothing of composefs.
        let null = composefs(&v, Value::Null);
        let conf = "/etc/ostree/prepare-root.conf";
        let unread = with_ostree(&null, "unread", vec![conf]);
        says(
            &unread,
            &[],
            &["couldn't read /etc/ostree/prepare-root.conf, so"],
        );
        let both = with_ostree(&null, "unread", vec!["/repo/config", "/x"]);
        says(
            &both,
            &[],
            &["couldn't read /repo/config and /x, so", "enabled = maybe"],
        );
        // /usr/lib's asks for fs-verity and /etc's couldn't be read.
        says(
            &composefs(&unread, "signed".into()),
            &["composefs enabled = signed"],
            &["couldn't read"],
        );
        // The repository's [ex-fsverity], whose values are strings.
        let section = |x: &str| with(&v, &["boot", "ostree", "repo", "ex_fsverity"], json(x));
        says(
            &section(r#"{"required": "true"}"#),
            &["[ex-fsverity] required=true"],
            &[],
        );
        for x in [r#"{"required": "false"}"#, r#"{"required": true}"#, "{}"] {
            says(&section(x), &[], &["[ex-fsverity] section"]);
        }
        says(&section("null"), &[], &[]);
    }

    /// What version 1 refuses or only notes, each alone and all at once, in
    /// their order.
    #[test]
    fn version_1_problems() {
        // autorewritten
        let v = kinoite();
        let refused = |v: &Value, why: &str| assert_said(&plan(v, &[]).problems, &[why]);
        refused(&bios(&v), "ostree with BIOS boot");
        for crypttab in [
            r#"[{"name": "luks-x", "device": "UUID=x"}]"#,
            r#"[{"name": null}]"#,
        ] {
            refused(
                &with(&v, &["storage", "crypttab"], json(crypttab)),
                "ostree with LUKS isn't restored unless",
            );
        }
        let luks = with_content(&v, r#"{"type": "crypto_LUKS"}"#);
        refused(&luks, "ostree with LUKS isn't restored unless");
        let pv = with_content(&v, r#"{"type": "LVM2_member"}"#);
        refused(&pv, "ostree with LVM isn't restored unless");
        refused(&without_fstab(&v, "/boot"), "without a separate /boot");
        refused(&without_fstab(&v, "/"), "without `/` in fstab");
        for x in [Value::Bool(false), Value::Null, "true".into()] {
            let b = plan(&with_ostree(&v, "bootupd_state", x), &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert_said(&b.notes, &["bootupd-state.json", "restored verbatim"]);
        }
        // openKylin's initramfs, or openKylin, isn't enough by itself.
        let own = with_ostree(&luks, "update_initramfs_ostree", true);
        refused(&own, "ostree with LUKS isn't restored unless");
        let id = named_openkylin(&luks);
        for x in [Value::Bool(false), "true".into()] {
            refused(
                &with_ostree(&id, "update_initramfs_ostree", x),
                "ostree with LUKS isn't restored unless",
            );
        }
        // --new-uuids stays the global problem it is.
        let new = plan(&v, &["--new-uuids"]).problems;
        assert!(new.iter().any(|p| p.contains("--new-uuids")), "{new:?}");

        let mut all = bios(&pv);
        for file in ["/", "/boot", "/var"] {
            all = without_fstab(&all, file);
        }
        all = with(&all, &["storage", "crypttab"], json(r#"[{"name": "x"}]"#));
        for (key, x) in [
            ("unread", r#"["/a"]"#),
            ("prepare_root", r#"{"composefs": "verity"}"#),
            ("repo", r#"{"ex_fsverity": {"required": "true"}}"#),
            ("bootupd_state", "false"),
            ("stateroot", r#""..""#),
        ] {
            all = with_ostree(&all, key, json(x));
        }
        let b = plan(&all, &[]);
        assert_said(
            &b.problems,
            &[
                "composefs enabled = verity",
                "[ex-fsverity] required=true",
                "ostree with BIOS boot",
                "ostree with LUKS isn't",
                "ostree with LVM isn't",
                "without `/` in fstab",
                "without a separate /boot",
                "invalid stateroot",
            ],
        );
        assert_said(
            &b.notes,
            &[
                "couldn't read /a",
                "bootupd-state.json",
                "restored verbatim",
            ],
        );
    }

    /// crypttab's device: a name the restore keeps, or a logical volume of
    /// the layout by one of its two whole paths.
    #[test]
    fn crypttab_devices_the_restore_keeps() {
        // autorewritten
        let groups = json(
            r#"[{"name": "vg-a", "logical_volumes": [{"name": "lv-b"}, {"name": ""}, {}, {"name": "c"}]},
                {"name": "", "logical_volumes": [{"name": "d"}]},
                {"logical_volumes": [{"name": "e"}]},
                {"name": "bare"}]"#,
        );
        let v = with(&kinoite(), &["storage", "lvm", "volume_groups"], groups);
        let lvs = lv_paths(&layout(&v));
        assert_eq!(
            lvs,
            [
                "/dev/vg-a/lv-b",
                "/dev/mapper/vg--a-lv--b",
                "/dev/vg-a/c",
                "/dev/mapper/vg--a-c",
            ]
        );
        for by in [
            "UUID=",
            "PARTUUID=",
            "PARTLABEL=",
            "LABEL=",
            "/dev/disk/by-uuid/",
            "/dev/disk/by-partuuid/",
            "/dev/disk/by-partlabel/",
            "/dev/disk/by-label/",
        ] {
            assert!(crypttab_spec_kept(&format!("{by}x"), &[]), "{by}");
            assert!(!crypttab_spec_kept(by, &lvs), "{by} and no name");
        }
        assert!(lvs.iter().all(|lv| crypttab_spec_kept(lv, &lvs)));
        for not in [
            "",
            "uuid=x",
            " UUID=x",
            "\"UUID=x\"",
            "/dev/nvme0n1p3",
            "/dev/disk/by-id/x",
            "/dev/disk/by-path/x",
            "/dev/mapper/vg-a-lv-b",
            "/dev/vg-a/lv",
            "/dev/vg-a/lv-b2",
        ] {
            assert!(!crypttab_spec_kept(not, &lvs), "{not}");
        }
    }

    /// A signature counts on disks, md arrays, dm devices and partitions.
    #[test]
    fn content_on_any_device() {
        // autorewritten
        for section in ["disks", "md_arrays", "dm_devices"] {
            for device in [
                r#"[{"name": "x"}, {"content": {"type": "LVM2_member"}, "partitions": []}]"#,
                r#"[{"partitions": [{"content": {"type": "LVM2_member"}}]}]"#,
            ] {
                let mut l = layout(&kinoite());
                assert!(!any_content(&l, "LVM2_member"));
                l.v = with(&l.v, &["storage", section], json(device));
                assert!(any_content(&l, "LVM2_member"), "{section}: {device}");
                assert!(!any_content(&l, "LVM2"), "{section}: {device}");
            }
        }
    }

    /// LUKS and LVM on openKylin: what its restored initramfs opens, and
    /// what it can't, in the order it's said.
    #[test]
    fn openkylin_luks_and_lvm() {
        // autorewritten
        let v = openkylin();
        let luks = with_content(&v, r#"{"type": "crypto_LUKS", "uuid": "u-1"}"#);
        let crypttab = |entries: &str| with(&luks, &["storage", "crypttab"], json(entries));
        let made_again = "ostree with LUKS: the container is made again";
        // By a passphrase, whichever way crypttab says that there's no key.
        for key in [r#""none""#, r#""-""#, r#""""#, "null"] {
            let b = plan(
                &crypttab(&format!(
                    r#"[{{"name": "r", "device": "UUID=u-1", "key_file": {key}, "options": ["luks", "x-tpm2-device=auto"]}}]"#
                )),
                &[],
            );
            assert_said(&b.problems, &[]);
            assert_said(&b.notes, &[made_again, "restored verbatim"]);
        }
        // A token, in options that aren't a list but as the line has them.
        let as_line =
            r#"[{"name": "r", "device": "UUID=u-1", "options": "luks,tpm2-device=auto"}]"#;
        assert_said(
            &plan(&crypttab(as_line), &[]).problems,
            &["crypttab's r has tpm2-device=auto;"],
        );
        let pv = plan(&with_content(&v, r#"{"type": "LVM2_member"}"#), &[]);
        assert_said(&pv.problems, &[]);
        assert_said(
            &pv.notes,
            &["ostree with LVM: the volume groups", "restored verbatim"],
        );

        let all = crypttab(
            r#"[{"name": "a", "device": "/dev/vda3", "key_file": "/k", "options": ["luks", "fido2-device", "tpm2-device=auto"]},
                {"options": ["pkcs11-uri=x=y"]},
                {"name": "c", "device": "UUID=u-1", "options": ["tpm2-device=auto"]}]"#,
        );
        let content = ["storage", "disks", "0", "partitions", "2", "content"];
        let tokens = json(r#"[{"type": "systemd-tpm2"}, {"keyslots": []}, {"type": "clevis"}]"#);
        let all = with(&all, &[&content[..], &["tokens"]].concat(), tokens);
        let all = with(
            &all,
            &["boot", "packages", "cryptsetup-initramfs"],
            Value::Null,
        );
        let all = with(&all, &["boot", "initramfs", "generator"], "mkinitcpio");
        let all = with(
            &all,
            &["boot", "initramfs", "encrypt_key"],
            json(r#"{"file": "/hook.key"}"#),
        );
        let all = with_ostree(&all, "mount_points_absent", vec!["/home"]);
        let all = with_ostree(&all, "bootupd_state", false);
        let b = plan(&without_fstab(&all, "/boot"), &[]);
        assert_said(
            &b.problems,
            &[
                "mkinitcpio's encrypt hook opens the root container with /hook.key (FILES=)",
                r#"crypttab's a names its device as "/dev/vda3";"#,
                r#"crypttab's a opens with the key file "/k";"#,
                "crypttab's a has fido2-device;",
                r#"crypttab's ? names its device as "";"#,
                "crypttab's ? has pkcs11-uri=x=y;",
                "crypttab's c has tpm2-device=auto;",
                "the LUKS2 container u-1 has tokens (systemd-tpm2, clevis);",
                "no cryptsetup-initramfs among the packages",
                "without a separate /boot",
            ],
        );
        assert_said(
            &b.notes,
            &[
                made_again,
                "openKylin: the source's physical root has no /home (fstab mounts it",
                "bootupd-state.json",
                "restored verbatim",
            ],
        );
        // Tokens with no type to name are none.
        let untyped = with(&luks, &[&content[..], &["tokens"]].concat(), json("[{}]"));
        assert_said(&plan(&untyped, &[]).problems, &[]);
    }

    /// MODULES=dep on a system that makes its own initramfs: the target's
    /// transport must be the source disk's, and known on both sides; a bus
    /// whose controller's driver isn't in the dump gets a note.
    #[test]
    fn modules_dep_and_the_target_transport() {
        // autorewritten
        // Not openKylin alone.
        let v = with_ostree(&kinoite(), "update_initramfs_ostree", true);
        let v = with(&v, &["boot", "initramfs", "modules"], "dep");
        let from = |t: &str| with(&v, &["storage", "disks", "0", "transport"], t);
        for driver in ["nvme", "virtio", "virtio-scsi", "xen"] {
            let b = plan_onto(&from(driver), &[], Some(driver));
            assert_said(&b.problems, &[]);
            assert_said(&b.notes, &["restored verbatim"]);
        }
        let b = plan_onto(&from("sata"), &[], Some("sata"));
        assert_said(&b.problems, &[]);
        assert_said(
            &b.notes,
            &["vda and /dev/vdb are both sata, but", "restored verbatim"],
        );
        for (source, target, why) in [
            ("nvme", Some("sata"), "(vda: nvme), and /dev/vdb is sata: "),
            ("sata", Some("usb"), "(vda: sata), and /dev/vdb is usb: "),
            (
                "nvme",
                None,
                "(vda: nvme), and the transport (driver) of /dev/vdb can't be told",
            ),
            (
                "",
                Some("nvme"),
                "the dump doesn't say which transport vda hangs off",
            ),
            (
                "",
                None,
                "the dump doesn't say which transport vda hangs off",
            ),
        ] {
            let b = plan_onto(&from(source), &[], target);
            assert_said(&b.problems, &[why]);
            assert_said(&b.notes, &["restored verbatim"]);
        }
        // Another MODULES=, or the image's own initramfs: any disk will do.
        let most = with(&from("nvme"), &["boot", "initramfs", "modules"], "most");
        assert_said(&plan_onto(&most, &[], Some("sata")).problems, &[]);
        let image = with_ostree(&from("nvme"), "update_initramfs_ostree", false);
        assert_said(&plan_onto(&image, &[], Some("sata")).problems, &[]);
        // A disk that holds nothing doesn't matter.
        let mut empty = layout(&from("nvme"));
        empty.disks[0].used = false;
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        assert_said(
            &build(&empty, &options(&["l.json"]), &mapping).problems,
            &[],
        );
    }

    #[test]
    fn absent_mount_points_are_safe_and_deepest_first() {
        // autorewritten
        let absent = |v: &Value, points: &str| {
            absent_mount_points(&layout(&with_ostree(
                v,
                "mount_points_absent",
                json(points),
            )))
        };
        let v = openkylin();
        assert_eq!(
            absent(
                &v,
                r#"["/data/", "/b", "/", "/z/y", "/data", "rel", "", null, "/x/../y", "/nul\u0000", "/a/b/c", "/a/b"]"#
            ),
            ["/a/b/c", "/a/b", "/z/y", "/b", "/data"]
        );
        // Of a path's components only `..` is unsafe, not `.` or `..a`; and
        // only a plain `/` is left out as the target itself, not `//`.
        assert_eq!(
            absent(&v, r#"["//", "/a/./b", "/..a"]"#),
            ["/a/./b", "/..a", ""]
        );
        assert!(absent(&v, "null").is_empty());
        assert!(absent(&kinoite(), r#"["/data"]"#).is_empty());
    }

    /// The steps for openKylin's absent mount points, here one in / and one
    /// deeper: made and mounted, sure to be mounted before the restore, and
    /// unmounted and removed again, deepest first, between the atimes'
    /// put-back and the read-only subvolumes.
    #[test]
    fn absent_mount_point_steps() {
        // autorewritten
        let v = with_ostree(
            &openkylin(),
            "mount_points_absent",
            vec!["/home", "/boot/efi"],
        );
        let v = with(
            &v,
            &["storage", "btrfs", "0", "top_level", "readonly"],
            true,
        );
        let b = plan(&v, &["--repo", "/srv/repo", "--target", "/t t"]);
        let script = |c: &Cmd| c.argv.get(2).cloned().unwrap_or_default();
        let keeping_times = |up: &str, change: &str| {
            format!(
                "r=$(mktemp) || exit 1; touch -r {up} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; {change}; s=$?; touch -c -r \"$r\" {up} || s=1; rm -f \"$r\"; exit $s"
            )
        };

        let mount = b.stage(Stage::Mount);
        let pass =
            "[ ! -e /run/bko-holt/boot.done ] || [ ! -e '/t t/ostree/repo/config' ] || exit 0";
        for (p, up) in [("/boot/efi", "'/t t/boot'"), ("/home", "'/t t'")] {
            let d = format!("'/t t{p}'");
            let i = mount
                .iter()
                .position(|c| script(c).contains("mkdir") && script(c).contains(&d));
            let i = i.unwrap_or_else(|| panic!("{p}: {mount:?}"));
            assert_eq!(
                mount[i].argv,
                [
                    "sh",
                    "-c",
                    &format!(
                        "{pass}; [ ! -d {d} ] || exit 0; [ -d {up} ] || {{ echo '/t t{p}: its parent isn'\\''t there to make it in' >&2; exit 1; }}; {}",
                        keeping_times(up, &format!("mkdir {d}"))
                    )
                ]
            );
            let why = mount[i].why.as_deref().unwrap();
            assert!(
                why.contains(&format!("physical root has no {p}: made to mount on")),
                "{why}"
            );
            assert_eq!(script(&mount[i + 1]), format!("{pass}; exec \"$@\""));
            let words = mount[i + 1].mount_argv().unwrap();
            assert_eq!(words.last().unwrap(), &format!("/t t{p}"));
        }

        let restore = b.stage(Stage::Restore);
        for (c, p) in restore.iter().zip(["/boot/efi", "/home"]) {
            let guard = format!(
                "mountpoint -q '/t t{p}' || {{ echo '/t t{p} isn'\\''t mounted: the boot stage has taken it away (the source'\\''s physical root has no {p}); run the mount stage again before the restore' >&2; exit 1; }}"
            );
            assert_eq!(c.argv, ["sh", "-c", &guard]);
            let why = c.why.as_deref().unwrap();
            assert!(
                why.starts_with(&format!("openKylin: {p} is mounted, so")),
                "{why}"
            );
        }

        let boot = b.stage(Stage::Boot);
        let back = boot
            .iter()
            .position(|c| script(c).contains("atimes-back"))
            .unwrap();
        let [efi_off, home_off, efi_gone, home_gone, top, ..] = &boot[back + 1..] else {
            panic!("{boot:?}")
        };
        assert_eq!(
            script(efi_off),
            "! mountpoint -q '/t t/boot/efi' || umount '/t t/boot/efi'"
        );
        assert_eq!(
            script(home_off),
            "! mountpoint -q '/t t/home' || umount '/t t/home'"
        );
        for (c, d, up) in [
            (efi_gone, "'/t t/boot/efi'", "'/t t/boot'"),
            (home_gone, "'/t t/home'", "'/t t'"),
        ] {
            let rmdir = keeping_times(up, &format!("rmdir {d}"));
            assert_eq!(
                script(c),
                format!("[ -d {d} ] && [ ! -L {d} ] || exit 0; {rmdir}")
            );
        }
        assert_eq!(top.argv[..2], ["mkdir", "-p"], "{top:?}");
        // One text for the four.
        let why = efi_off.why.as_deref().unwrap();
        assert!(
            why.contains("physical root has no /boot/efi, /home: unmounted"),
            "{why}"
        );
        assert!(
            [home_off, efi_gone, home_gone]
                .iter()
                .all(|c| c.why.is_none())
        );
    }

    /// status: a restored ostree tree shows by its repository's config, as
    /// the physical root has no etc/fstab; the boot stage's gate is the same.
    #[test]
    fn restored_shows_by_the_repository() {
        // autorewritten
        use crate::load::status::{State, rows};
        use crate::sys::{FakeRunner, Sys};
        let l = layout(&kinoite());
        let t = Tree::new("ostree-status");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "201326592\n")
            .file(
                "/proc/self/mountinfo",
                "36 35 253:19 /root /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw,subvol=/root\n\
                 37 36 253:18 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb2 rw\n\
                 38 37 253:17 / /mnt/bko-target/boot/efi rw,relatime - vfat /dev/vdb1 rw\n\
                 39 36 253:19 /home /mnt/bko-target/home rw,relatime - btrfs /dev/vdb3 rw,subvol=/home\n\
                 40 36 253:19 /var /mnt/bko-target/var rw,relatime - btrfs /dev/vdb3 rw,subvol=/var\n",
            )
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = options(&["l.json", "--map", "vda=vdb"]);
        let restore = || {
            let rows = rows(&l, &o, &s).0;
            rows.into_iter().find(|r| r.0 == Stage::Restore).unwrap().1
        };
        assert_eq!(restore(), State::NotDone);
        // An etc/fstab alone (the physical root has none) says nothing.
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=fedora\n");
        assert_eq!(restore(), State::NotDone);
        t.file(&format!("/mnt/bko-target/{MARKER}"), "[core]\nmode=bare\n");
        assert_eq!(restore(), State::Done);
    }

    /// The check's values: the target, and the loader.N the dump saw,
    /// quoted for sh; empty when it saw none.
    #[test]
    fn consistency_check_values() {
        // autorewritten
        for (t, want, start) in [
            ("/t", None, "t=$(readlink -f /t) || exit 1; want=; errs=;"),
            (
                "/t",
                Some(""),
                "t=$(readlink -f /t) || exit 1; want=''; errs=;",
            ),
            (
                "/a b",
                Some("it's"),
                "t=$(readlink -f '/a b') || exit 1; want='it'\\''s'; errs=;",
            ),
        ] {
            let script = check_script(t, want);
            assert!(script.starts_with(start), "{script}");
        }
    }

    /// A restored kinoite44 tree, as the restore leaves it: /boot/loader ->
    /// loader.1 with ostree-1.conf (.0) and ostree-2.conf (.1, the default),
    /// the kernel and initramfs, the boot.1 chain.  The entries' `linux` and
    /// `initrd` have PREFIX before ostree's path: "" on a system installed
    /// at 44 (and, as nothing is known to change it, on that one upgraded to
    /// 45); "/boot" on one installed at 45.
    #[cfg(target_os = "linux")]
    fn restored(prefix: &str) -> Tree {
        // autorewritten
        let t = Tree::new("ostree-check");
        let files = format!("ostree/default-{BOOTCSUM}");
        t.file(MARKER, "[core]\nmode=bare\n")
            .symlink("ostree/boot.1", "boot.1.1")
            .symlink("boot/loader", "loader.1")
            .file(&format!("boot/{files}/vmlinuz-{KERNEL}"), "k")
            .file(&format!("boot/{files}/initramfs-{KERNEL}.img"), "i");
        // The entry of version N leads by ostree='s last number, SERIAL, to
        // the deployment .DEPLOYED.
        for (n, serial, deployed) in [(1, 1, 0), (2, 0, 1)] {
            let deployment = format!("deploy/default/deploy/{CSUM}.{deployed}");
            t.dir(&format!("ostree/{deployment}/etc"))
                .file(&format!("ostree/{deployment}.origin"), "[origin]\n")
                .symlink(
                    &format!("ostree/boot.1.1/default/{BOOTCSUM}/{serial}"),
                    &format!("../../../{deployment}"),
                )
                .file(
                    &format!("boot/loader.1/entries/ostree-{n}.conf"),
                    format!(
                        "title Fedora\nversion {n}\noptions ostree=/ostree/boot.1/default/{BOOTCSUM}/{serial} root=UUID=x rw\nlinux {prefix}/{files}/vmlinuz-{KERNEL}\ninitrd {prefix}/{files}/initramfs-{KERNEL}.img\n"
                    ),
                );
        }
        t
    }

    /// The consistency check run by sh on T: its warnings when T passes, all
    /// it says when not.
    #[cfg(target_os = "linux")]
    fn check(t: &Tree, want_loader: Option<&str>) -> Result<String, String> {
        // autorewritten
        let out = Command::new("sh")
            .args(["-c", &check_script(t.root().to_str().unwrap(), want_loader)])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        let said = String::from_utf8(out.stderr).unwrap();
        let passed = "ostree: 2 loader entries, each with its kernel, initramfs and deployment\n";
        let ok = out.status.success();
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout, if ok { passed } else { "" }, "{said}");
        if ok { Ok(said) } else { Err(said) }
    }

    /// The deployment .N, from the physical root's top.
    #[cfg(target_os = "linux")]
    fn deployment(n: u32) -> String {
        format!("ostree/deploy/default/deploy/{CSUM}.{n}")
    }

    /// The check's warning of the orphan checkout .N.
    #[cfg(target_os = "linux")]
    fn orphan(n: u32) -> String {
        let d = deployment(n);
        format!(
            "ostree: warning: no loader entry leads to /{d} (an orphan checkout: it boots nothing, and goes at the next ostree admin cleanup)"
        )
    }

    /// The check's warning when the dump saw loader.0.
    #[cfg(target_os = "linux")]
    const OTHER_LOADER: &str = "ostree: warning: /boot/loader is loader.1 here, loader.0 in the dump: the backup was taken after a deploy the dump didn't see";

    /// The check fails on a restored tree that `BREAK_IT` has changed, and
    /// says these lines (the tree's path as ROOT), then the count of the
    /// entries with an error, BAD (none: it never came to that).  So the
    /// warnings are first and the count last, for the terminal's tail of a
    /// failure to name it.
    #[cfg(target_os = "linux")]
    #[track_caller]
    fn assert_fails(
        want_loader: Option<&str>,
        break_it: impl Fn(&Tree),
        lines: &[&str],
        bad: Option<u32>,
    ) {
        // autorewritten
        let t = restored("");
        break_it(&t);
        let said = check(&t, want_loader).unwrap_err();
        let root = t.root().canonicalize().unwrap();
        let mut want = lines.join("\n") + "\n";
        if let Some(n) = bad {
            want += &format!(
                "ostree: {n} of 2 loader entries inconsistent with the restored tree (a backup taken across a deploy?)\n"
            );
        }
        assert_eq!(said.replace(root.to_str().unwrap(), "ROOT"), want);
    }

    /// The consistency check, run by sh on a whole restored tree: it passes,
    /// with a warning where the dump saw another loader.N and for an orphan
    /// checkout (not for a link or a file beside the deployments).
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_runs() {
        let t = restored("");
        assert_eq!(check(&t, Some("loader.1")), Ok(String::new()));
        t.dir(&deployment(2)).symlink(&deployment(3), ".");
        assert_eq!(
            check(&t, Some("loader.0")),
            Ok(format!("{OTHER_LOADER}\n{}\n", orphan(2)))
        );
    }

    /// The check on trees with a file, a deployment or a link gone, and on
    /// one whose /boot and root are from either side of a deploy.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_finds_what_is_missing() {
        // autorewritten
        let remove = |t: &Tree, p: &str| std::fs::remove_file(t.p(p)).unwrap();
        let karg = format!("ostree=/ostree/boot.1/default/{BOOTCSUM}");
        let nowhere = [
            format!("ostree: ostree-1.conf: {karg}/1 leads nowhere in the restored tree"),
            format!("ostree: ostree-2.conf: {karg}/0 leads nowhere in the restored tree"),
        ];
        // An initramfs that both entries name.
        let initramfs = format!("/ostree/default-{BOOTCSUM}/initramfs-{KERNEL}.img");
        assert_fails(
            None,
            |t| remove(t, &format!("boot{initramfs}")),
            &[
                &format!("ostree: ostree-1.conf: {initramfs} isn't on the restored /boot"),
                &format!("ostree: ostree-2.conf: {initramfs} isn't on the restored /boot"),
            ],
            Some(2),
        );
        assert_fails(
            None,
            |t| std::fs::remove_dir_all(t.p(&deployment(0))).unwrap(),
            &[&nowhere[0]],
            Some(1),
        );
        // /boot from after a deploy, the root from before it: every entry
        // leads nowhere, so every deployment is an orphan.
        assert_fails(
            Some("loader.0"),
            |t| remove(t, "ostree/boot.1"),
            &[
                OTHER_LOADER,
                &orphan(0),
                &orphan(1),
                &nowhere[0],
                &nowhere[1],
            ],
            Some(2),
        );
        // boot.N against loader.N.
        assert_fails(
            None,
            |t| {
                std::fs::rename(t.p("boot/loader.1"), t.p("boot/loader.0")).unwrap();
                t.symlink("boot/loader", "loader.0");
            },
            &[
                &format!("ostree: ostree-1.conf: {karg}/1, but /boot/loader is loader.0 (boot.0)"),
                &format!("ostree: ostree-2.conf: {karg}/0, but /boot/loader is loader.0 (boot.0)"),
            ],
            Some(2),
        );
        // No entries at all; a /boot/loader that isn't ostree's link.
        assert_fails(
            None,
            |t| std::fs::remove_dir_all(t.p("boot/loader.1/entries")).unwrap(),
            &[
                &orphan(0),
                &orphan(1),
                "ostree: no loader entries (boot/loader/entries/ostree-*.conf) on the restored /boot",
            ],
            None,
        );
        assert_fails(
            None,
            |t| remove(t, "boot/loader"),
            &["ostree: ROOT/boot/loader isn't a symlink"],
            None,
        );
        assert_fails(
            None,
            |t| {
                t.symlink("boot/loader", "loader.x");
            },
            &["ostree: ROOT/boot/loader leads to loader.x, not loader.N"],
            None,
        );
    }

    /// The check on trees whose second entry, or what its ostree= leads to,
    /// is wrong.  Its deployment is an orphan where ostree= no longer leads
    /// to it, not where only the kernel's path is wrong.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_finds_a_wrong_entry() {
        // autorewritten
        let edit = |t: &Tree, from: &str, to: &str| {
            const ENTRY: &str = "boot/loader.1/entries/ostree-2.conf";
            let old = std::fs::read_to_string(t.p(ENTRY)).unwrap();
            assert!(old.contains(from), "{from}: {old}");
            t.file(ENTRY, old.replace(from, to));
        };
        assert_fails(
            None,
            |t| edit(t, "\nlinux /ostree/", "\nlinux /gone/"),
            &[&format!(
                "ostree: ostree-2.conf: /gone/default-{BOOTCSUM}/vmlinuz-{KERNEL} isn't on the restored /boot"
            )],
            Some(1),
        );
        // Two errors of one entry count as one.
        assert_fails(
            None,
            |t| {
                edit(t, "\nlinux ", "\n#linux ");
                edit(t, "options ostree=", "options x=");
            },
            &[
                &orphan(1),
                "ostree: ostree-2.conf: no linux line",
                "ostree: ostree-2.conf: no ostree= in its options",
            ],
            Some(1),
        );
        // An ostree= into a deployment, not to one.
        let leads = format!("ostree: ostree-2.conf: ostree=/ostree/boot.1/default/{BOOTCSUM}/0");
        let inside = format!("/{}/etc, inside a deployment, not to one", deployment(1));
        assert_fails(
            None,
            |t| edit(t, "/0 root=", "/0/etc root="),
            &[&orphan(1), &format!("{leads}/etc leads to {inside}")],
            Some(1),
        );
        // One to a file, elsewhere below ostree/deploy, or out of that.
        let origin = format!("{}.origin", deployment(1));
        for (to, says) in [
            (&*origin, &*format!("/{origin}, not a directory")),
            (
                "ostree/deploy/a/b/deploy/c",
                "/ostree/deploy/a/b/deploy/c, not to a deployment",
            ),
            (
                "ostree/deploy/a",
                "/ostree/deploy/a, not to a deployment (ostree/deploy/STATEROOT/deploy/NAME)",
            ),
            (
                "boot/loader.1",
                "ROOT/boot/loader.1, outside ROOT/ostree/deploy",
            ),
        ] {
            assert_fails(
                None,
                |t| {
                    if to != origin {
                        t.dir(to);
                    }
                    let link = format!("ostree/boot.1.1/default/{BOOTCSUM}/0");
                    t.symlink(&link, &format!("../../../../{to}"));
                },
                &[&orphan(1), &format!("{leads} leads to {says}")],
                Some(1),
            );
        }
    }

    /// Both forms of the loader entries pass the check, on /boot as ostree
    /// leaves it (with its link `boot -> .`), and in both a missing kernel
    /// fails it.  The new form needs that link, as GRUB does.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_takes_both_entry_forms() {
        // autorewritten
        for prefix in ["", "/boot"] {
            let t = restored(prefix);
            t.symlink("boot/boot", ".");
            let files = format!("ostree/default-{BOOTCSUM}");
            let entry = std::fs::read_to_string(t.p("boot/loader/entries/ostree-2.conf")).unwrap();
            let linux = format!("\nlinux {prefix}/{files}/vmlinuz-{KERNEL}\n");
            assert!(entry.contains(&linux), "{entry}");
            assert_eq!(check(&t, Some("loader.1")), Ok(String::new()), "{prefix:?}");

            let missing = |file: &str| {
                format!("ostree-2.conf: {prefix}/{files}/{file} isn't on the restored /boot")
            };
            let kernel = format!("boot/{files}/vmlinuz-{KERNEL}");
            std::fs::remove_file(t.p(&kernel)).unwrap();
            let said = check(&t, None).unwrap_err();
            assert!(
                said.contains(&missing(&format!("vmlinuz-{KERNEL}"))),
                "{said}"
            );
            t.file(&kernel, "k");

            std::fs::remove_file(t.p("boot/boot")).unwrap();
            let without_link = check(&t, None);
            if prefix.is_empty() {
                assert_eq!(without_link, Ok(String::new()));
            } else {
                let said = without_link.unwrap_err();
                assert!(
                    said.contains(&missing(&format!("initramfs-{KERNEL}.img"))),
                    "{said}"
                );
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn python(args: &[&str]) -> Output {
        Command::new("python3")
            .arg("-c")
            .args(args)
            .output()
            .unwrap()
    }

    /// The labeller, with a user attribute in place of security.selinux
    /// (which needs root).
    #[cfg(target_os = "linux")]
    #[track_caller]
    fn label(src: &str, top: &str, root: &str) {
        let out = python(&[LABEL_PY, "user.bko_test", src, top, root]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
    }

    /// Gives P the attribute with VALUE; false (and the test skipped) where
    /// the filesystem has no user attributes.
    #[cfg(target_os = "linux")]
    fn set_label(p: &str, value: &str) -> bool {
        const SET: &str =
            "import os, sys; os.setxattr(sys.argv[1], 'user.bko_test', sys.argv[2].encode())";
        let out = python(&[SET, p, value]);
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            crate::skip::skip(&format!("no user xattrs here: {err}"));
        }
        out.status.success()
    }

    /// The attribute of each of PATHS, a line each, `-` for none.
    #[cfg(target_os = "linux")]
    fn labels(paths: &[&str]) -> String {
        const GET: &str = "import os, sys
for p in sys.argv[1:]:
    print(os.getxattr(p, 'user.bko_test').decode() if 'user.bko_test' in os.listxattr(p) else '-')";
        let out = python(&[&[GET], paths].concat());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// The labeller copies the attribute onto the directory and all below
    /// it, and nothing else.
    #[test]
    #[cfg(target_os = "linux")]
    fn label_copies_the_attribute() {
        // autorewritten
        let t = Tree::new("ostree-label");
        t.file("var/log/bko-holt/load.log", "x")
            .file("var/log/bko-holt/sub/f", "x")
            .file("var/log/other", "x");
        let root = t.root().to_str().unwrap();
        let log = format!("{root}/var/log");
        let top = format!("{log}/bko-holt");
        // No attribute on the source: nothing done, and no failure.
        label(&log, &top, root);
        let value = "system_u:object_r:var_log_t:s0";
        if !set_label(&log, value) {
            return;
        }
        let (file, sub, below) = (
            format!("{top}/load.log"),
            format!("{top}/sub"),
            format!("{top}/sub/f"),
        );
        let other = format!("{log}/other");
        let paths = [&*top, &file, &sub, &below, &other];
        assert_eq!(labels(&paths), "-\n".repeat(5));
        label(&log, &top, root);
        assert_eq!(
            labels(&paths),
            format!("{}-\n", format!("{value}\n").repeat(4))
        );
    }

    /// The labeller leaves alone a TOP that is a link, or one whose path
    /// on the rescue system leaves ROOT (an absolute /var/log link), and
    /// follows a relative /var/log link that stays inside (ext-audit 003).
    #[test]
    #[cfg(target_os = "linux")]
    fn label_stays_inside_root() {
        // autorewritten
        let t = Tree::new("ostree-label-root");
        // A sibling whose name starts with ROOT's is outside too.
        t.dir("root/src").file("root-out/bko-holt/f", "x");
        t.file("root/persist/log/bko-holt/f", "x");
        let path = |p: &str| t.p(p).to_str().unwrap().to_string();
        let (src, root) = (path("root/src"), path("root"));
        if !set_label(&src, "var_log_t") {
            return;
        }
        let (inside, inside_f) = (
            path("root/persist/log/bko-holt"),
            path("root/persist/log/bko-holt/f"),
        );
        let (outside, outside_f) = (path("root-out/bko-holt"), path("root-out/bko-holt/f"));
        let paths = [&*inside, &inside_f, &outside, &outside_f];
        // TOP a link: out of ROOT, or inside it.
        for to in [&outside, &inside] {
            t.symlink("root/var/log-top", to);
            label(&src, &path("root/var/log-top"), &root);
        }
        // An absolute /var/log link: the host's path leaves ROOT.
        t.symlink("root/var/log", &path("root-out"));
        label(&src, &path("root/var/log/bko-holt"), &root);
        assert_eq!(labels(&paths), "-\n-\n-\n-\n");
        // A relative one stays inside: labelled.
        t.symlink("root/var/log", "../persist/log");
        label(&src, &path("root/var/log/bko-holt"), &root);
        assert_eq!(labels(&paths), "var_log_t\nvar_log_t\n-\n-\n");
    }
}
