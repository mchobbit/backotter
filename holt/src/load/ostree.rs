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
use super::layout::{Layout, all_devices};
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
    let phys = layout.str_at(&["storage", "physical_root"])?;
    let mounts = layout.arr(&["storage", "mounts"]);
    let target = |t: &str| {
        mounts
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
    };
    let pm = target(phys)?;
    let vm = target("/var")?;
    if vm.get("alias_of").and_then(Value::as_str) != Some(phys)
        || vm.get("devno").is_none()
        || vm.get("devno") != pm.get("devno")
    {
        return None;
    }
    let (pr, vr) = (
        pm.get("root").and_then(Value::as_str)?,
        vm.get("root").and_then(Value::as_str)?,
    );
    let rel = if pr == "/" {
        vr
    } else {
        vr.strip_prefix(pr.trim_end_matches('/'))?
    };
    (rel.starts_with('/')
        && rel.len() > 1
        && rel
            .split('/')
            .skip(1)
            .all(|c| !c.is_empty() && c != "." && c != ".."))
    .then(|| rel.to_string())
}

/// os-release's ID of the one ostree system whose LVM, and own LUKS, load restores
/// (docs/design/openkylin.md, "bko-holt support").
const OPENKYLIN: &str = "openkylin";
/// The other whose LUKS it restores, by a passphrase alone
/// (docs/design/rakuos-support.md, section 5).
const RAKUOS: &str = crate::rakuos::OS_ID;

/// Whether crypttab's device SPEC names something the restore keeps as it
/// was: `UUID=` (the LUKS header's, given to luksFormat), `PARTUUID=` and
/// `PARTLABEL=` (sfdisk's script keeps the partition's UUID and name),
/// `LABEL=` (the LUKS2 label), the same by their /dev/disk/by-uuid,
/// by-partuuid, by-partlabel and by-label links, or one of LVS (the
/// layout's logical volumes' paths, `lv_paths`: vgcfgrestore keeps the
/// VG's and LV's names).  Not a kernel name (`/dev/nvme0n1p3`) nor a link
/// that names hardware (`/dev/disk/by-id/`, `by-path/`).
fn crypttab_spec_kept(spec: &str, lvs: &[String]) -> bool {
    ["UUID=", "PARTUUID=", "PARTLABEL=", "LABEL="]
        .iter()
        .chain(&[
            "/dev/disk/by-uuid/",
            "/dev/disk/by-partuuid/",
            "/dev/disk/by-partlabel/",
            "/dev/disk/by-label/",
        ])
        .any(|p| spec.strip_prefix(p).is_some_and(|r| !r.is_empty()))
        || lvs.iter().any(|l| l == spec)
}

/// The paths of the layout's logical volumes: /dev/VG/LV and
/// /dev/mapper/VG-LV (each `-` in a name doubled, as device-mapper's).
fn lv_paths(layout: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for vg in layout.arr(&["storage", "lvm", "volume_groups"]) {
        let Some(v) = vg.get("name").and_then(Value::as_str).filter(|v| !v.is_empty()) else {
            continue;
        };
        for lv in vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(l) = lv.get("name").and_then(Value::as_str).filter(|l| !l.is_empty()) else {
                continue;
            };
            out.push(format!("/dev/{v}/{l}"));
            out.push(format!(
                "/dev/mapper/{}-{}",
                v.replace('-', "--"),
                l.replace('-', "--")
            ));
        }
    }
    out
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

/// Whether any device of the layout holds a `CONTENT_TYPE` signature.
fn any_content(layout: &Layout, ty: &str) -> bool {
    all_devices(&layout.v).any(|x| x.at(&["content", "type"]).and_then(Value::as_str) == Some(ty))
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
        let marker = super::status::boot_marker();
        let t = self.opts.target.trim_end_matches('/');
        let pass = format!(
            "[ ! -e {} ] || [ ! -e {} ] || exit 0",
            super::shell_quote(&marker),
            super::shell_quote(&format!("{t}/{MARKER}"))
        );
        let d = super::shell_quote(dir);
        let up = super::shell_quote(dir.rsplit_once('/').map_or("/", |(a, _)| a));
        let msg = super::shell_quote(&format!(
            "{dir}: its parent isn't there to make it in"
        ));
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
            let up = super::shell_quote(&format!(
                "{t}{}",
                p.rsplit_once('/').map_or("", |(a, _)| a)
            ));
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
        let get = |p: &[&str]| o.at(p).and_then(Value::as_str).map(str::to_string);
        let unread: Vec<&str> = o
            .get("unread")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !unread.is_empty() {
            self.notes.push(format!("ostree: the dump couldn't read {}, so whether fs-verity is asked for can't be told; the archiver doesn't keep it: if it is, the restored system won't boot, or ostree won't take its restored objects", unread.join(" and ")));
        }
        match get(&["prepare_root", "composefs"]).as_deref() {
            Some(m @ ("verity" | "signed")) => self.problems.push(format!(
                "ostree: prepare-root.conf has composefs enabled = {m}, which needs fs-verity on the repository's objects; the archiver doesn't keep fs-verity, so the restored system wouldn't boot"
            )),
            None if unread.iter().any(|f| f.ends_with("/prepare-root.conf")) => {}
            Some("maybe") | None => self.notes.push(
                "ostree: composefs is enabled = maybe (or left to ostree's default): the restored objects have no fs-verity, so composefs mounts without it".into(),
            ),
            _ => {}
        }
        match o.at(&["repo", "ex_fsverity"]) {
            Some(v) if v.get("required").and_then(Value::as_str) == Some("true") => self.problems.push(
                "ostree: the repository's config has [ex-fsverity] required=true; the archiver doesn't keep fs-verity, so ostree would refuse the restored objects".into(),
            ),
            Some(v) if v.as_object().is_some() => self.notes.push("ostree: the repository's config has an [ex-fsverity] section; the restored objects have no fs-verity".into()),
            _ => {}
        }
        if !self.layout.uefi() {
            self.problems.push("ostree with BIOS boot isn't restored yet: bootupd's core.img is in the BIOS boot partition, which isn't copied".into());
        }
        // LUKS and LVM: restored only on openKylin, which makes its own
        // initramfs into ostree's bootcsum directory (its ostree-aware
        // update-initramfs, boot.ostree.update_initramfs_ostree): its
        // crypttab, cryptroot and LVM's config are inside that image, which
        // comes back byte for byte with /boot and opens what the restore
        // made with the source's UUIDs.  Elsewhere (Fedora's atomic
        // desktops, Bazzite: the image's own dracut initramfs, rd.luks.uuid=
        // and rd.lvm.lv= in the BLS options; another ostree system with an
        // update-initramfs like kylin's) it's untested, and refused.
        let own_initramfs = o.get("update_initramfs_ostree") == Some(&Value::Bool(true));
        let ith = own_initramfs && self.layout.str_at(&["os", "id"]) == Some(OPENKYLIN);
        // That image, made by initramfs-tools with MODULES=dep, has the
        // drivers of the disk it was made on only, and nothing remakes it.
        if own_initramfs && self.layout.str_at(&["boot", "initramfs", "modules"]) == Some("dep") {
            self.ostree_modules_dep_problems();
        }
        let crypttab = self
            .layout
            .arr(&["storage", "crypttab"])
            .iter()
            .any(|e| e.get("name").is_some());
        if any_content(self.layout, "crypto_LUKS") || crypttab {
            if ith {
                self.ostree_luks_problems();
            } else if self.layout.str_at(&["os", "id"]) == Some(RAKUOS) {
                self.ostree_crypttab_problems();
                self.notes.push("RakuOS with LUKS: the container is made again with the source's UUID, cipher, key size and keyslot cost (luksFormat; its header written back instead when the dump kept it), and opened at boot with a passphrase by the image's own initramfs, which finds it by the boot entries' rd.luks.name=; nothing is remade".into());
            } else {
                self.problems.push("ostree with LUKS isn't restored unless the system is openKylin, which makes its own initramfs under /boot/ostree (its update-initramfs), or RakuOS, whose passphrase installs are restored: here its crypttab and keys are in a deployment's etc, and the unlocking (rd.luks.uuid=, TPM2 or FIDO2 tokens) is untested".into());
            }
        }
        if any_content(self.layout, "LVM2_member")
            || !self
                .layout
                .arr(&["storage", "lvm", "volume_groups"])
                .is_empty()
        {
            if ith {
                self.notes.push("ostree with LVM: the volume groups are made again with their names and UUIDs; LVM's config (and a devices file, if any) comes back as restored, in the deployments' etc and inside the initramfs, which nothing remakes".into());
            } else {
                self.problems.push(
                    "ostree with LVM isn't restored unless the system is openKylin, which makes its own initramfs under /boot/ostree (its update-initramfs): here its devices file is in a deployment's etc"
                        .into(),
                );
            }
        }
        let absent = absent_mount_points(self.layout);
        if !absent.is_empty() {
            self.notes.push(format!(
                "openKylin: the source's physical root has no {} (fstab mounts it on the deployment's root): the mount stage makes it to mount on, the boot stage unmounts it and removes it again, its parent's times kept",
                absent.join(", ")
            ));
        }
        let fstab = |f: &str| {
            self.layout
                .arr(&["storage", "fstab"])
                .iter()
                .any(|e| e.get("file").and_then(Value::as_str) == Some(f))
        };
        if !fstab("/") {
            self.problems.push("ostree without `/` in fstab (bootc install to-disk, Fedora CoreOS) isn't restored: the physical root can't be told".into());
        }
        if !fstab("/boot") {
            self.problems.push("ostree without a separate /boot in fstab isn't restored yet: the loader entries' paths are then inside the physical root".into());
        }
        if self.layout.str_at(&["os", "id"]) == Some(RAKUOS)
            && self.layout.v.at(&["firmware", "secure_boot"]) == Some(&Value::Bool(true))
        {
            self.notes.push("RakuOS: on another computer with Secure Boot on, RakuOS's key must be enrolled again before it starts".into());
        }
        if o.get("bootupd_state") != Some(&Value::Bool(true)) {
            self.notes.push("ostree: no /boot/bootupd-state.json, so this /boot and ESP weren't written by bootupd; they're restored as they were, but only bootupd's layout is tested".into());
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
        self.ostree_crypttab_problems();
        for c in all_devices(&self.layout.v)
            .filter_map(|x| x.get("content"))
            .filter(|c| c.get("type").and_then(Value::as_str) == Some("crypto_LUKS"))
        {
            let types: Vec<&str> = c
                .get("tokens")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|t| t.get("type").and_then(Value::as_str))
                .collect();
            if !types.is_empty() {
                self.problems.push(format!(
                    "ostree: the LUKS2 container {} has tokens ({}); a token's unlocking on ostree is untested",
                    c.get("uuid").and_then(Value::as_str).unwrap_or("?"),
                    types.join(", ")
                ));
            }
        }
        if self
            .layout
            .v
            .at(&["boot", "packages", "cryptsetup-initramfs"])
            .is_none_or(Value::is_null)
        {
            self.problems.push("ostree with LUKS: no cryptsetup-initramfs among the packages, so the restored initramfs has no cryptroot bko-holt knows to unlock the container with".into());
        }
        self.notes.push("ostree with LUKS: the container is made again with the source's UUID, cipher, key size and keyslot cost (luksFormat; its header written back instead when the dump kept it), and opened at boot by the initramfs restored as it was (initramfs-tools' cryptroot, with its crypttab and any keyscript inside it); nothing is remade".into());
    }

    /// What of `ostree_luks_problems` crypttab and mkinitcpio's hook ask for,
    /// on `RakuOS` too.
    fn ostree_crypttab_problems(&mut self) {
        if let Some((file, ..)) = self.layout.encrypt_hook_key() {
            self.problems.push(format!("ostree: mkinitcpio's encrypt hook opens the root container with {file} (FILES=); on ostree only a passphrase is restored: the boot stage adds no keyslot for it"));
        }
        let lvs = lv_paths(self.layout);
        for e in self.layout.arr(&["storage", "crypttab"]).to_vec() {
            let name = e
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string();
            let spec = e.get("device").and_then(Value::as_str).unwrap_or("");
            if !crypttab_spec_kept(spec, &lvs) {
                self.problems.push(format!(
                    "ostree: crypttab's {name} names its device as {spec:?}; on ostree the initramfs's crypttab comes back as it was, so only a name the restore keeps (UUID=, PARTUUID=, PARTLABEL=, LABEL= or a logical volume's path) is restored: a device path names the source's hardware"
                ));
            }
            if let Some(k) = e
                .get("key_file")
                .and_then(Value::as_str)
                .filter(|k| !matches!(*k, "none" | "-" | ""))
            {
                self.problems.push(format!(
                    "ostree: crypttab's {name} opens with the key file {k:?}; on ostree only a passphrase (key field none) is restored: the boot stage adds no keyslot for a key file, which is in a deployment's etc, not at its path in the restored tree"
                ));
            }
            let opts: Vec<String> = e
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if let Some(o) = opts.iter().find(|o| {
                ["tpm2-device", "fido2-device", "pkcs11-uri"]
                    .iter()
                    .any(|k| o.split('=').next() == Some(*k))
            }) {
                self.problems.push(format!(
                    "ostree: crypttab's {name} has {o}; a token's unlocking on ostree is untested"
                ));
            }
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
        let disks = self.layout.arr(&["storage", "disks"]).to_vec();
        let mapping = self.names.mapping;
        for (src, tgt) in &mapping.pairs {
            if !self.layout.disk(src).is_some_and(|d| d.used) {
                continue;
            }
            let from = disks
                .iter()
                .find(|d| d.get("name").and_then(Value::as_str) == Some(src.as_str()))
                .and_then(|d| d.get("transport"))
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty());
            let why = "initramfs.conf has MODULES=dep, so the restored initramfs (remade by nothing on ostree) has the storage drivers of the source's disk only";
            let fix = "restore to a disk on the source's transport, or set MODULES=most on the source, run update-initramfs -u and back up again";
            match (from, mapping.transport_of(tgt)) {
                (None, _) => self.problems.push(format!(
                    "ostree: {why}, and the dump doesn't say which transport {src} hangs off: {fix}"
                )),
                (Some(f), None) => self.problems.push(format!(
                    "ostree: {why} ({src}: {f}), and the transport (driver) of /dev/{tgt} can't be told here: {fix}"
                )),
                (Some(f), Some(t)) if f != t => self.problems.push(format!(
                    "ostree: {why} ({src}: {f}), and /dev/{tgt} is {t}: it wouldn't find its root there; {fix}"
                )),
                (Some(f), Some(_)) if !matches!(f, "nvme" | "virtio" | "virtio-scsi" | "xen") => {
                    self.notes.push(format!(
                        "ostree: initramfs.conf has MODULES=dep: {src} and /dev/{tgt} are both {f}, but the host controller's driver isn't in the dump; if it differs, the restored initramfs (remade by nothing on ostree) won't find its root"
                    ));
                }
                _ => {}
            }
        }
    }

    /// Where the restored system's /var is: fstab's /var; else the
    /// physical root's directory the running /var was bound from
    /// (`running_var_in_physical_root`: openKylin's top-level /var); else
    /// the stateroot's own var, which ostree binds there at boot.
    fn ostree_var(&mut self, o: &Value) -> Option<String> {
        let t = &self.opts.target;
        if self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .any(|e| e.get("file").and_then(Value::as_str) == Some("/var"))
        {
            return Some(format!("{t}/var"));
        }
        if let Some(rel) = running_var_in_physical_root(self.layout) {
            return Some(format!("{t}{rel}"));
        }
        let Some(stateroot) = o
            .get("stateroot")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                let deps = o
                    .get("deployments")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                deps.iter()
                    .find(|d| d.get("booted") == Some(&Value::Bool(true)))
                    .or(deps.first())
                    .and_then(|d| d.get("stateroot"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        else {
            self.problems.push("ostree: neither fstab's /var nor a stateroot in boot.ostree: nowhere to write the restore's log".into());
            return None;
        };
        if stateroot.is_empty()
            || matches!(stateroot.as_str(), "." | "..")
            || stateroot.contains(['/', '\0'])
        {
            self.problems.push(format!(
                "ostree: invalid stateroot {stateroot:?} in boot.ostree"
            ));
            return None;
        }
        Some(format!("{t}/ostree/deploy/{stateroot}/var"))
    }

    /// The boot stage on ostree (docs/design/bazzite.md, "load").
    pub(crate) fn ostree_boot(&mut self, o: &Value) -> Vec<Cmd> {
        self.ostree_problems(o);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/{MARKER} is there: the restored physical root, with the repository and the deployments"
        ))];
        out.push(self.atimes_cmd(&t, "if-missing"));
        let what = "ostree: /boot, the ESP and /ostree are restored verbatim; no initramfs, no grub2-mkconfig, no grub2-install, no chroot";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        let mut check = check_script(&t, o.get("boot_loader").and_then(Value::as_str));
        check += &crate::rakuos::shim_script(&self.layout.v, |d| self.names.dev(d));
        out.push(
            Cmd::new(&["sh", "-c", &check])
                .why("each loader entry's kernel, initramfs and deployment are in the restored tree, by its boot.N")
                .warns(),
        );
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        if let Some(var) = self.ostree_var(o) {
            // /var's links followed from its parent: the stateroot (or the
            // target, with fstab's /var).
            let root = var.strip_suffix("/var").unwrap_or(&t);
            let log = format!("{var}/log/bko-holt");
            out.push(log_copy(root, &log).why("this restore's log, on the restored system"));
            out.push(Cmd::new(&["python3", "-c", LABEL_PY, "security.selinux", &format!("{var}/log"), &log, root]).why("the log's SELinux label: /var/log's (every other file kept its own from the backup; no relabel)"));
        }
        // openKylin's mount points the physical root lacks: unmounted and
        // removed after the atimes step (`boot_tail`'s first), whose
        // listing still has their files.
        let mut tail = self.boot_tail(&t);
        let rest = tail.split_off(1.min(tail.len()));
        out.extend(tail);
        out.extend(self.ostree_absent_unmount_cmds());
        out.extend(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Stage;
    use crate::load::commands::build;
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;

    pub(crate) fn kinoite() -> Value {
        crate::scenarios::dump("kinoite_ostree")
    }

    fn plan(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
        let l = Layout::from_json(v.clone()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(extra.iter().map(ToString::to_string));
        let o = match crate::load::parse_args(&a).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        build(&l, &o, &m)
    }

    fn text(cmds: &[Cmd]) -> String {
        cmds.iter().map(Cmd::shell).collect()
    }

    fn set_at(v: &mut Value, path: &[&str], x: Value) {
        let (k, rest) = path.split_first().unwrap();
        let child = match v {
            Value::Obj(kv) => match kv.iter().position(|(key, _)| key == k) {
                Some(i) => &mut kv[i].1,
                None => {
                    kv.push((k.to_string(), Value::Null));
                    &mut kv.last_mut().unwrap().1
                }
            },
            Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => panic!("{k}: not an object or array"),
        };
        if rest.is_empty() {
            *child = x;
        } else {
            set_at(child, rest, x);
        }
    }

    fn with(v: &Value, path: &[&str], x: Value) -> Value {
        let mut v = v.clone();
        set_at(&mut v, path, x);
        v
    }

    #[test]
    fn kinoite_plan() {
        // The scenario's Boot0001 names Chopin's ESP: here, the guest's.
        let v = with(
            &kinoite(),
            &["boot", "efi", "entries", "0", "partition"],
            crate::json::parse(r#"{"device": "vda1"}"#).unwrap(),
        );
        assert!(of(&v).is_some());
        assert_eq!(crate::other::restored_marker(&v), MARKER);
        let b = plan(&v, &["--repo", "/srv/repo"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            b.notes.iter().any(|n| n.contains("restored verbatim")),
            "{:?}",
            b.notes
        );
        assert!(
            !b.notes.iter().any(|n| n.contains("bootupd")),
            "{:?}",
            b.notes
        );
        // fstab's tree, / writable though fstab's has ro.
        let m = text(b.stage(Stage::Mount));
        let root = m
            .find("mount -t btrfs -o subvol=root,compress=zstd:1 /dev/vdb3 /mnt/bko-target\n")
            .expect(&m);
        let boot = m
            .find("mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/boot\n")
            .expect(&m);
        let home = m
            .find("mount -t btrfs -o subvol=home,compress=zstd:1 /dev/vdb3 /mnt/bko-target/home\n")
            .expect(&m);
        let var = m
            .find("mount -t btrfs -o subvol=var,compress=zstd:1 /dev/vdb3 /mnt/bko-target/var\n")
            .expect(&m);
        assert!(m.contains("/dev/vdb1 /mnt/bko-target/boot/efi\n"), "{m}");
        assert!(root < boot && boot < home && home < var, "{m}");
        assert!(!m.contains(",ro"), "{m}");
        // Boot: nothing regenerated, nothing chrooted.
        let bt = text(b.stage(Stage::Boot));
        let run: String = bt
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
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
            assert!(!run.contains(no), "{no}: {bt}");
        }
        crate::load::commands::assert_atimes_by_bash(&bt);
        let pos = |s: &str| bt.find(s).unwrap_or_else(|| panic!("{s}: {bt}"));
        let listed = pos("atimes.before");
        let check = pos("/boot/loader/entries/ostree-*.conf");
        assert!(
            bt.contains("t=$(readlink -f /mnt/bko-target) || exit 1; want=loader.1;"),
            "{bt}"
        );
        let nvram = pos("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label");
        assert!(
            bt.contains("--label Fedora --loader '\\EFI\\fedora\\SHIMX64.EFI'\n"),
            "{bt}"
        );
        let log = pos(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n");
        let label = pos(
            "security.selinux /mnt/bko-target/var/log /mnt/bko-target/var/log/bko-holt /mnt/bko-target\n",
        );
        let back = pos("atimes-back");
        assert!(
            listed < check && check < nvram && nvram < log && log < label && label < back,
            "{bt}"
        );
        assert!(
            bt.contains("# ostree: /boot, the ESP and /ostree are restored verbatim"),
            "{bt}"
        );
        // --no-nvram: no UEFI entries.
        assert!(!text(plan(&v, &["--no-nvram"]).stage(Stage::Boot)).contains("efibootmgr"));
    }

    /// The three 45 systems, on the same disk as `kinoite`, plan as it does:
    /// no problem, the same mounts (/boot writable, though fstab has it `ro`
    /// since 45), nothing regenerated, and the entries' check with the
    /// loader.N the dump saw.
    #[test]
    fn atomic_45_plans() {
        let commands = |b: &crate::load::commands::Built, st: Stage| {
            text(b.stage(st))
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(|l| format!("{l}\n"))
                .collect::<String>()
        };
        let mounts44 = commands(&plan(&kinoite(), &["--repo", "/srv/repo"]), Stage::Mount);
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
                crate::json::parse(r#"{"device": "vda1"}"#).unwrap(),
            );
            let b = plan(&v, &["--repo", "/srv/repo"]);
            assert!(b.problems.is_empty(), "{name}: {:?}", b.problems);
            assert_eq!(commands(&b, Stage::Mount), mounts44, "{name}");
            let boot = commands(&b, Stage::Boot);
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
        let v = kinoite();
        let ms = v
            .at(&["storage", "mounts"])
            .and_then(Value::as_array)
            .unwrap();
        let at = |t: &str| {
            ms.iter()
                .position(|m| m.get("target").and_then(Value::as_str) == Some(t))
                .unwrap()
                .to_string()
        };
        let (var, sysroot) = (at("/var"), at("/sysroot"));
        let devno = ms[sysroot.parse::<usize>().unwrap()]
            .get("devno")
            .cloned()
            .unwrap();
        let bound = |root: &str| {
            let w = with(
                &v,
                &["storage", "mounts", &var, "alias_of"],
                Value::Str("/sysroot".into()),
            );
            let w = with(&w, &["storage", "mounts", &var, "devno"], devno.clone());
            with(
                &w,
                &["storage", "mounts", &var, "root"],
                Value::Str(root.into()),
            )
        };
        let rel = |v: &Value| running_var_in_physical_root(&Layout::from_json(v.clone()).unwrap());
        // Kinoite's own /var is a subvolume of its own: no.
        assert_eq!(rel(&v), None);
        assert_eq!(rel(&bound("/root/var")).as_deref(), Some("/var"));
        assert_eq!(
            rel(&bound("/root/ostree/deploy/default/var")).as_deref(),
            Some("/ostree/deploy/default/var")
        );
        for bad in ["/root/../var", "/var", "/root", "/root/", "/root//var"] {
            assert_eq!(rel(&bound(bad)), None, "{bad}");
        }
        // A /var that names the physical root as what it's an alias of, but
        // is on another device: no.
        let other_dev = with(
            &bound("/root/var"),
            &["storage", "mounts", &var, "devno"],
            Value::Str("0:999".into()),
        );
        assert_eq!(rel(&other_dev), None);
        // A /var bound from a mount other than the physical root (from
        // /boot's file system, devno and all): no.
        let boot = at("/boot");
        let boot_devno = ms[boot.parse::<usize>().unwrap()]
            .get("devno")
            .cloned()
            .unwrap();
        let w = with(
            &bound("/root/var"),
            &["storage", "mounts", &var, "alias_of"],
            Value::Str("/boot".into()),
        );
        let w = with(&w, &["storage", "mounts", &var, "devno"], boot_devno);
        assert_eq!(rel(&w), None);
        // Without fstab's /var, the boot stage's log follows it.
        let f: Vec<Value> = v
            .at(&["storage", "fstab"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter(|e| e.get("file").and_then(Value::as_str) != Some("/var"))
            .cloned()
            .collect();
        let w = with(&bound("/root/var"), &["storage", "fstab"], Value::Arr(f));
        let bt = text(plan(&w, &[]).stage(Stage::Boot));
        assert!(
            bt.contains(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n"),
            "{bt}"
        );
    }

    /// Without fstab's /var, the log goes into the stateroot's var.
    #[test]
    fn log_in_the_stateroots_var() {
        let v = kinoite();
        let fstab: Vec<Value> = v
            .at(&["storage", "fstab"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter(|e| e.get("file").and_then(Value::as_str) != Some("/var"))
            .cloned()
            .collect();
        let v = with(&v, &["storage", "fstab"], Value::Arr(fstab));
        let b = plan(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = text(b.stage(Stage::Boot));
        assert!(
            bt.contains(" log-copy /mnt/bko-target/ostree/deploy/default /mnt/bko-target/ostree/deploy/default/var/log/bko-holt\n"),
            "{bt}"
        );
        assert!(bt.contains("security.selinux /mnt/bko-target/ostree/deploy/default/var/log /mnt/bko-target/ostree/deploy/default/var/log/bko-holt /mnt/bko-target/ostree/deploy/default\n"), "{bt}");
        let v = with(&v, &["boot", "ostree", "stateroot"], Value::Null);
        let v = with(&v, &["boot", "ostree", "deployments"], Value::Arr(vec![]));
        let b = plan(&v, &[]);
        assert!(
            b.problems
                .iter()
                .any(|p| p.contains("nowhere to write the restore's log")),
            "{:?}",
            b.problems
        );
        for bad in ["../etc", "a/b", "..", ".", ""] {
            let b = plan(
                &with(&v, &["boot", "ostree", "stateroot"], Value::Str(bad.into())),
                &[],
            );
            assert!(
                b.problems.iter().any(|p| p.contains("invalid stateroot")),
                "{bad}: {:?}",
                b.problems
            );
        }
    }

    #[test]
    fn version_1_problems() {
        let v = kinoite();
        let problems = |v: &Value| plan(v, &[]).problems;
        let has = |v: &Value, s: &str| {
            let p = problems(v);
            assert!(p.iter().any(|x| x.contains(s)), "{s}: {p:?}");
        };
        let s = |x: &str| Value::Str(x.into());
        for m in ["verity", "signed"] {
            has(
                &with(&v, &["boot", "ostree", "prepare_root", "composefs"], s(m)),
                &format!("composefs enabled = {m}"),
            );
        }
        for m in [Value::Str("maybe".into()), Value::Null] {
            let b = plan(
                &with(&v, &["boot", "ostree", "prepare_root", "composefs"], m),
                &[],
            );
            assert!(
                b.problems.is_empty() && b.notes.iter().any(|n| n.contains("enabled = maybe")),
                "{:?} {:?}",
                b.problems,
                b.notes
            );
        }
        // A config the dump couldn't read isn't one that asks for nothing.
        let mut unread = with(
            &v,
            &["boot", "ostree", "prepare_root", "composefs"],
            Value::Null,
        );
        unread.at_mut(&["boot", "ostree"]).unwrap().put(
            "unread",
            Value::Arr(vec![s("/etc/ostree/prepare-root.conf")]),
        );
        let b = plan(&unread, &[]);
        assert!(
            b.problems.is_empty()
                && b.notes
                    .iter()
                    .any(|n| n.contains("couldn't read /etc/ostree/prepare-root.conf"))
                && !b.notes.iter().any(|n| n.contains("enabled = maybe")),
            "{:?} {:?}",
            b.problems,
            b.notes
        );
        // /usr/lib's asks for fs-verity and /etc's couldn't be read.
        has(
            &with(
                &unread,
                &["boot", "ostree", "prepare_root", "composefs"],
                s("signed"),
            ),
            "composefs enabled = signed",
        );
        let fsv = crate::json::parse(r#"{"required": "true"}"#).unwrap();
        has(
            &with(&v, &["boot", "ostree", "repo", "ex_fsverity"], fsv),
            "[ex-fsverity] required=true",
        );
        let fsv = crate::json::parse(r#"{"required": "false"}"#).unwrap();
        let b = plan(
            &with(&v, &["boot", "ostree", "repo", "ex_fsverity"], fsv),
            &[],
        );
        assert!(
            b.problems.is_empty() && b.notes.iter().any(|n| n.contains("[ex-fsverity] section")),
            "{:?}",
            b.notes
        );
        let bios = with(
            &with(&v, &["firmware", "mode"], s("bios")),
            &["boot", "loader", "firmware"],
            s("bios"),
        );
        has(&bios, "BIOS boot");
        has(
            &with(
                &v,
                &["storage", "crypttab"],
                crate::json::parse(r#"[{"name": "luks-x", "device": "UUID=x"}]"#).unwrap(),
            ),
            "LUKS",
        );
        has(
            &with(
                &v,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "2",
                    "content",
                    "type",
                ],
                s("crypto_LUKS"),
            ),
            "LUKS",
        );
        has(
            &with(
                &v,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "2",
                    "content",
                    "type",
                ],
                s("LVM2_member"),
            ),
            "LVM",
        );
        let only = |keep: &dyn Fn(&str) -> bool| {
            let f: Vec<Value> = v
                .at(&["storage", "fstab"])
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter(|e| keep(e.get("file").and_then(Value::as_str).unwrap()))
                .cloned()
                .collect();
            with(&v, &["storage", "fstab"], Value::Arr(f))
        };
        has(&only(&|f| f != "/boot"), "without a separate /boot");
        has(&only(&|f| f != "/"), "without `/` in fstab");
        let b = plan(
            &with(&v, &["boot", "ostree", "bootupd_state"], Value::Bool(false)),
            &[],
        );
        assert!(
            b.problems.is_empty() && b.notes.iter().any(|n| n.contains("bootupd-state.json")),
            "{:?}",
            b.notes
        );
        // --new-uuids stays the global problem it is.
        assert!(
            plan(&v, &["--new-uuids"])
                .problems
                .iter()
                .any(|p| p.contains("--new-uuids"))
        );
    }

    /// status: a restored ostree tree shows by its repository's config, as
    /// the physical root has no etc/fstab; the boot stage's gate is the same.
    #[test]
    fn restored_shows_by_the_repository() {
        use crate::load::status::{State, rows};
        use crate::sys::{FakeRunner, Sys};
        let v = kinoite();
        let l = Layout::from_json(v.clone()).unwrap();
        let t = crate::testutil::Tree::new("ostree-status");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "201326592\n");
        t.file(
            "/proc/self/mountinfo",
            "36 35 253:19 /root /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw,subvol=/root\n37 36 253:18 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb2 rw\n38 37 253:17 / /mnt/bko-target/boot/efi rw,relatime - vfat /dev/vdb1 rw\n39 36 253:19 /home /mnt/bko-target/home rw,relatime - btrfs /dev/vdb3 rw,subvol=/home\n40 36 253:19 /var /mnt/bko-target/var rw,relatime - btrfs /dev/vdb3 rw,subvol=/var\n",
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = match crate::load::parse_args(&["l.json".into(), "--map".into(), "vda=vdb".into()])
            .unwrap()
        {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let restore = || {
            rows(&l, &o, &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Restore)
                .unwrap()
        };
        let r = restore();
        assert_eq!(r.1, State::NotDone, "{r:?}");
        // An etc/fstab alone (the physical root has none) says nothing.
        t.file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=fedora\n");
        assert_eq!(restore().1, State::NotDone);
        t.file(&format!("/mnt/bko-target/{MARKER}"), "[core]\nmode=bare\n");
        assert_eq!(restore().1, State::Done);
    }

    /// A restored kinoite44 tree under T, as the restore leaves it:
    /// /boot/loader -> loader.1 with ostree-1.conf (.0) and ostree-2.conf
    /// (.1, the default), the kernel and initramfs, the boot.1 chain.
    #[cfg(target_os = "linux")]
    fn restored(t: &crate::testutil::TempDir) -> String {
        restored_as(t, "")
    }

    /// `restored`, the entries' `linux` and `initrd` with PREFIX before
    /// ostree's path: "" on a system installed at 44 (and, as nothing is
    /// known to change it, on that one upgraded to 45); "/boot" on one
    /// installed at 45.
    #[cfg(target_os = "linux")]
    fn restored_as(t: &crate::testutil::TempDir, prefix: &str) -> String {
        let root = t.path().to_str().unwrap().to_string();
        let c = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
        let b = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
        let mk = |p: &str| std::fs::create_dir_all(format!("{root}/{p}")).unwrap();
        let file = |p: &str, x: &str| {
            let p = format!("{root}/{p}");
            std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
            std::fs::write(p, x).unwrap();
        };
        let link = |p: &str, to: &str| {
            let p = format!("{root}/{p}");
            std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(to, p).unwrap();
        };
        for n in [0, 1] {
            mk(&format!("ostree/deploy/default/deploy/{c}.{n}/etc"));
            file(
                &format!("ostree/deploy/default/deploy/{c}.{n}.origin"),
                "[origin]\n",
            );
        }
        file(MARKER, "[core]\nmode=bare\n");
        link("ostree/boot.1", "boot.1.1");
        link(
            &format!("ostree/boot.1.1/default/{b}/0"),
            &format!("../../../deploy/default/deploy/{c}.1"),
        );
        link(
            &format!("ostree/boot.1.1/default/{b}/1"),
            &format!("../../../deploy/default/deploy/{c}.0"),
        );
        link("boot/loader", "loader.1");
        let v = "7.3.3-200.fc44.x86_64";
        let bls = |ser: u32| {
            format!(
                "title Fedora\nversion {}\noptions ostree=/ostree/boot.1/default/{b}/{ser} root=UUID=x rw\nlinux {prefix}/ostree/default-{b}/vmlinuz-{v}\ninitrd {prefix}/ostree/default-{b}/initramfs-{v}.img\n",
                2 - ser
            )
        };
        file("boot/loader.1/entries/ostree-1.conf", &bls(1));
        file("boot/loader.1/entries/ostree-2.conf", &bls(0));
        file(&format!("boot/ostree/default-{b}/vmlinuz-{v}"), "k");
        file(&format!("boot/ostree/default-{b}/initramfs-{v}.img"), "i");
        root
    }

    #[cfg(target_os = "linux")]
    fn sh(script: &str) -> (bool, String, String) {
        let out = std::process::Command::new("sh")
            .args(["-c", script])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// The consistency check, run by sh on restored trees: whole, and with
    /// each thing it looks for broken.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_runs() {
        let c = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";
        let b = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
        let fresh = |name: &str| {
            let d = crate::testutil::TempDir::new(name);
            let r = restored(&d);
            (d, r)
        };
        let (_d, r) = fresh("ostree-check-ok");
        let (ok, out, err) = sh(&check_script(&r, Some("loader.1")));
        assert!(ok, "{out}{err}");
        assert_eq!(
            out,
            "ostree: 2 loader entries, each with its kernel, initramfs and deployment\n"
        );
        assert!(err.is_empty(), "{err}");
        // The dump saw loader.0: a warning, not a failure.
        let (ok, _, err) = sh(&check_script(&r, Some("loader.0")));
        assert!(
            ok && err.contains("warning: /boot/loader is loader.1 here, loader.0 in the dump"),
            "{err}"
        );
        // An orphan checkout: a warning.
        std::fs::create_dir_all(format!("{r}/ostree/deploy/default/deploy/{c}.2/etc")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(ok && err.contains(&format!("warning: no loader entry leads to /ostree/deploy/default/deploy/{c}.2 (an orphan checkout")), "{err}");

        // A missing initramfs; a dangling ostree=; boot.N against loader.N.
        let (_d, r) = fresh("ostree-check-initrd");
        std::fs::remove_file(format!(
            "{r}/boot/ostree/default-{b}/initramfs-7.3.3-200.fc44.x86_64.img"
        ))
        .unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(!ok && err.contains(&format!("ostree-1.conf: /ostree/default-{b}/initramfs-7.3.3-200.fc44.x86_64.img isn't on the restored /boot")), "{err}");
        assert!(err.contains("ostree-2.conf: /ostree/default-"), "{err}");
        let (_d, r) = fresh("ostree-check-dangling");
        std::fs::remove_dir_all(format!("{r}/ostree/deploy/default/deploy/{c}.0")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(!ok && err.contains(&format!("ostree-1.conf: ostree=/ostree/boot.1/default/{b}/1 leads nowhere in the restored tree")), "{err}");
        assert!(!err.contains("ostree-2.conf"), "{err}");
        assert!(err.ends_with("ostree: 1 of 2 loader entries inconsistent with the restored tree (a backup taken across a deploy?)\n"), "{err}");
        // /boot from after a deploy, the root from before it: every entry
        // leads nowhere, so every deployment is an orphan.  The warnings
        // come first, the errors after them, and the count last, so the
        // terminal's tail of a failure names it.
        let (_d, r) = fresh("ostree-check-across");
        std::fs::remove_file(format!("{r}/ostree/boot.1")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, Some("loader.0")));
        let lines: Vec<&str> = err.lines().collect();
        assert!(!ok && lines.len() == 6, "{err}");
        assert!(
            lines[0].contains("warning: /boot/loader is loader.1 here")
                && lines[1..3]
                    .iter()
                    .all(|l| l.contains("warning: no loader entry leads to")),
            "{err}"
        );
        assert!(
            lines[3..5]
                .iter()
                .all(|l| l.contains("leads nowhere in the restored tree")),
            "{err}"
        );
        assert_eq!(
            lines[5],
            "ostree: 2 of 2 loader entries inconsistent with the restored tree (a backup taken across a deploy?)"
        );
        let (_d, r) = fresh("ostree-check-version");
        std::fs::remove_file(format!("{r}/boot/loader")).unwrap();
        std::os::unix::fs::symlink("loader.0", format!("{r}/boot/loader")).unwrap();
        std::fs::rename(format!("{r}/boot/loader.1"), format!("{r}/boot/loader.0")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(!ok && err.contains(&format!("ostree-2.conf: ostree=/ostree/boot.1/default/{b}/0, but /boot/loader is loader.0 (boot.0)")), "{err}");
        // An ostree= into a deployment, not to one; none at all; no entries.
        let (_d, r) = fresh("ostree-check-inside");
        let e = format!("{r}/boot/loader.1/entries/ostree-2.conf");
        let text = std::fs::read_to_string(&e).unwrap();
        std::fs::write(
            &e,
            text.replace(&format!("/{b}/0 "), &format!("/{b}/0/etc ")),
        )
        .unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(
            !ok && err.contains(&format!(
                "leads to /ostree/deploy/default/deploy/{c}.1/etc, inside a deployment"
            )),
            "{err}"
        );
        std::fs::write(&e, text.replace("options ostree=", "options x=")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(
            !ok && err.contains("ostree-2.conf: no ostree= in its options"),
            "{err}"
        );
        let (_d, r) = fresh("ostree-check-none");
        std::fs::remove_dir_all(format!("{r}/boot/loader.1/entries")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(
            !ok && err.lines().last().unwrap().contains("no loader entries"),
            "{err}"
        );
        assert!(err.contains("warning: no loader entry leads to"), "{err}");
        std::fs::remove_file(format!("{r}/boot/loader")).unwrap();
        let (ok, _, err) = sh(&check_script(&r, None));
        assert!(!ok && err.contains("/boot/loader isn't a symlink"), "{err}");
    }

    /// `RakuOS`'s check looks for the shim too, on a restored tree with it
    /// and without, by either case; another system's doesn't.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_wants_rakuos_shim() {
        let v = crate::scenarios::rakuos::rakuos_dump(false);
        let node = |d: &str| (d == "vda1").then(|| "/dev/vdb1".to_string());
        let d = crate::testutil::TempDir::new("ostree-check-shim");
        let r = restored(&d);
        let script = check_script(&r, None) + &crate::rakuos::shim_script(&v, node);
        let want = format!(
            "RakuOS: no boot loader (shim*.efi) in {r}/boot/efi/EFI/fedora, so the restored system wouldn't start: the EFI partition wasn't mounted while the backup was made. Copy the EFI directory from another backup to {r}/boot/efi (/dev/vdb1), then run the boot stage again (--only boot)\n"
        );
        // No directory at all, an empty one, and one with GRUB alone.
        let fails = || {
            let (ok, _, err) = sh(&script);
            assert!(!ok);
            assert_eq!(err, want);
        };
        fails();
        let efi = format!("{r}/boot/efi/EFI/fedora");
        std::fs::create_dir_all(&efi).unwrap();
        fails();
        std::fs::write(format!("{efi}/grubx64.efi"), "g").unwrap();
        std::fs::write(format!("{efi}/shimx64.efi.old"), "s").unwrap();
        fails();
        for shim in ["shimx64.efi", "SHIM.EFI"] {
            let shim = format!("{efi}/{shim}");
            std::fs::write(&shim, "s").unwrap();
            let (ok, out, err) = sh(&script);
            assert!(ok && err.is_empty(), "{out}{err}");
            assert!(out.starts_with("ostree: 2 loader entries, "), "{out}");
            std::fs::remove_file(&shim).unwrap();
        }
        assert_eq!(crate::rakuos::shim_script(&kinoite(), node), "");
    }

    /// Both forms of the loader entries pass the check, on /boot as ostree
    /// leaves it (with its link `boot -> .`), and in both a missing kernel
    /// fails it.  The new form needs that link, as GRUB does.
    #[test]
    #[cfg(target_os = "linux")]
    fn consistency_check_takes_both_entry_forms() {
        let b = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";
        let v = "7.3.3-200.fc44.x86_64";
        for prefix in ["", "/boot"] {
            let d = crate::testutil::TempDir::new("ostree-check-forms");
            let r = restored_as(&d, prefix);
            let link = format!("{r}/boot/boot");
            std::os::unix::fs::symlink(".", &link).unwrap();
            let entry =
                std::fs::read_to_string(format!("{r}/boot/loader/entries/ostree-2.conf")).unwrap();
            assert!(
                entry.contains(&format!(
                    "\nlinux {prefix}/ostree/default-{b}/vmlinuz-{v}\n"
                )),
                "{entry}"
            );
            let (ok, out, err) = sh(&check_script(&r, Some("loader.1")));
            assert!(ok && err.is_empty(), "{prefix:?}: {out}{err}");
            assert_eq!(
                out,
                "ostree: 2 loader entries, each with its kernel, initramfs and deployment\n"
            );

            let says = |err: &str, file: &str| {
                err.contains(&format!(
                    "ostree-2.conf: {prefix}/ostree/default-{b}/{file} isn't on the restored /boot"
                ))
            };
            let kernel = format!("{r}/boot/ostree/default-{b}/vmlinuz-{v}");
            std::fs::remove_file(&kernel).unwrap();
            let (ok, _, err) = sh(&check_script(&r, None));
            assert!(!ok && says(&err, &format!("vmlinuz-{v}")), "{err}");
            std::fs::write(&kernel, "k").unwrap();

            std::fs::remove_file(&link).unwrap();
            let (ok, _, err) = sh(&check_script(&r, None));
            assert_eq!(ok, prefix.is_empty(), "{prefix:?}: {err}");
            let missed = says(&err, &format!("initramfs-{v}.img"));
            assert_eq!(missed, !prefix.is_empty(), "{prefix:?}: {err}");
        }
    }

    /// The labeller, with a user attribute in place of security.selinux
    /// (which needs root): copied onto the directory and all below it.
    #[test]
    #[cfg(target_os = "linux")]
    fn label_copies_the_attribute() {
        let d = crate::testutil::TempDir::new("ostree-label");
        let r = d.path().to_str().unwrap();
        std::fs::create_dir_all(format!("{r}/var/log/bko-holt/sub")).unwrap();
        std::fs::write(format!("{r}/var/log/bko-holt/load.log"), "x").unwrap();
        std::fs::write(format!("{r}/var/log/bko-holt/sub/f"), "x").unwrap();
        let top = format!("{r}/var/log/bko-holt");
        let log = format!("{r}/var/log");
        let py = |src: &str| {
            std::process::Command::new("python3")
                .args(["-c", LABEL_PY, "user.bko_test", src, top.as_str(), r])
                .output()
                .unwrap()
        };
        // No attribute on the source: nothing done, and no failure.
        let out = py(&log);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let set = std::process::Command::new("python3").args(["-c", "import os, sys; os.setxattr(sys.argv[1], 'user.bko_test', b'system_u:object_r:var_log_t:s0')", log.as_str()]).output().unwrap();
        if !set.status.success() {
            crate::skip::skip(&format!(
                "no user xattrs here: {}",
                String::from_utf8_lossy(&set.stderr)
            ));
            return;
        }
        let out = py(&log);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let paths: Vec<String> = ["", "/load.log", "/sub", "/sub/f"]
            .iter()
            .map(|x| format!("{top}{x}"))
            .collect();
        let get = std::process::Command::new("python3")
            .arg("-c")
            .arg("import os, sys\nfor p in sys.argv[1:]: print(os.getxattr(p, 'user.bko_test').decode())")
            .args(&paths)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&get.stdout),
            "system_u:object_r:var_log_t:s0\n".repeat(4),
            "{}",
            String::from_utf8_lossy(&get.stderr)
        );
    }

    /// The labeller leaves alone a TOP that is a link, or one whose path
    /// on the rescue system leaves ROOT (an absolute /var/log link), and
    /// follows a relative /var/log link that stays inside (ext-audit 003).
    #[test]
    #[cfg(target_os = "linux")]
    fn label_stays_inside_root() {
        use std::os::unix::fs::symlink;
        let d = crate::testutil::TempDir::new("ostree-label-root");
        let base = d.path().to_str().unwrap();
        let r = format!("{base}/root");
        let out = format!("{base}/out");
        let src = format!("{r}/src");
        for x in [
            &src,
            &format!("{r}/var"),
            &format!("{r}/persist/log/bko-holt"),
            &format!("{out}/bko-holt"),
        ] {
            std::fs::create_dir_all(x).unwrap();
        }
        std::fs::write(format!("{out}/bko-holt/f"), "x").unwrap();
        std::fs::write(format!("{r}/persist/log/bko-holt/f"), "x").unwrap();
        let py = |args: &[&str]| {
            std::process::Command::new("python3")
                .args(["-c"])
                .args(args)
                .output()
                .unwrap()
        };
        let set = py(&[
            "import os, sys; os.setxattr(sys.argv[1], 'user.bko_test', b'var_log_t')",
            &src,
        ]);
        if !set.status.success() {
            crate::skip::skip(&format!(
                "no user xattrs here: {}",
                String::from_utf8_lossy(&set.stderr)
            ));
            return;
        }
        let label = |top: &str| {
            let o = py(&[LABEL_PY, "user.bko_test", &src, top, &r]);
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        let has = |p: &str| {
            py(&[
                "import os, sys; os.getxattr(sys.argv[1], 'user.bko_test')",
                p,
            ])
            .status
            .success()
        };
        // TOP a link out of ROOT.
        let top = format!("{r}/var/log-top");
        symlink(format!("{out}/bko-holt"), &top).unwrap();
        label(&top);
        // An absolute /var/log link: the host's path leaves ROOT.
        symlink(&out, format!("{r}/var/log")).unwrap();
        label(&format!("{r}/var/log/bko-holt"));
        assert!(!has(&format!("{out}/bko-holt")) && !has(&format!("{out}/bko-holt/f")));
        // A relative one stays inside: labelled.
        std::fs::remove_file(format!("{r}/var/log")).unwrap();
        symlink("../persist/log", format!("{r}/var/log")).unwrap();
        label(&format!("{r}/var/log/bko-holt"));
        assert!(
            has(&format!("{r}/persist/log/bko-holt"))
                && has(&format!("{r}/persist/log/bko-holt/f"))
        );
    }
}
