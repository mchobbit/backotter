//! `load` for an `ABRoot` system (Vanilla OS: docs/design/vanillaos.md).
//! The mount stage builds the tree `ABRoot` itself uses: what fstab mounts
//! (the present root at `/`, /boot and the ESP), and what it doesn't: the
//! init LV at /boot/init, the other root at /part-future, and /var, which
//! `ABRoot`'s mount-sys mounts by label and drops from fstab.
//!
//! The boot stage regenerates nothing: the master grub.cfg on /boot, each
//! root's abroot.cfg, kernels and initramfs in the init LV, and shim and
//! GRUB on the ESP come back as they were, and every UUID, label and LV name
//! they name is kept.  The restored system couldn't make them anyway:
//! Vanilla's update-grub is a stub that fails, its initramfs is `ABRoot`'s
//! (made in a chroot of the root during an upgrade), and the restored roots
//! are read-only images.  It checks that the restored GRUB configs lead to
//! kernels and roots that exist (`check_script`), makes the UEFI entries,
//! writes its log, and ends as every Linux boot stage does.

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;

/// What a restored `ABRoot` tree has once the restore is done: the present
/// root's record of its image.
pub const MARKER: &str = "abimage.abr";
/// The marker when the dump's present root had no /abimage.abr: `ABRoot`'s
/// state directory in /var.
pub const MARKER_NO_IMAGE: &str = "var/lib/abroot";

/// The layout's boot.abroot, when the source is an `ABRoot` system.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "abroot"])
        .filter(|a| a.as_object().is_some())
}

/// The text at KEY; an empty one is a value too.
fn s(v: &Value, key: &str) -> Option<String> {
    v.get_str(key).map(str::to_string)
}

/// Whether KEY says true: false, null, missing and any other value don't.
fn yes(v: &Value, key: &str) -> bool {
    v.get_bool(key) == Some(true)
}

/// boot.abroot's root of this label.
fn root<'a>(a: &'a Value, label: &str) -> Option<&'a Value> {
    let mut roots = a.arr_at(&["roots"]).iter();
    roots.find(|r| r.get_str("label") == Some(label))
}

/// boot.abroot's root that the source was running, mounted at `/`.
fn present(a: &Value) -> Option<&Value> {
    let mut roots = a.arr_at(&["roots"]).iter();
    roots.find(|r| yes(r, "present"))
}

/// The restore gate's file (`crate::other::restored_marker`).  Only a null
/// `abimage` says that the present root had none: a dump without the key, or
/// without a present root, gets `MARKER`.
pub fn marker(layout: &Value) -> &'static str {
    let abimage = of(layout).and_then(present).and_then(|r| r.get("abimage"));
    if abimage.is_some_and(Value::is_null) {
        MARKER_NO_IMAGE
    } else {
        MARKER
    }
}

/// One root as the consistency check wants it: its label, whether the dump
/// found it empty, and the names its abroot.cfg's root= may use.
pub struct RootWant {
    pub label: String,
    pub empty: bool,
    /// The filesystem's UUID, for `UUID=`.
    pub uuid: String,
    /// The LV's device-mapper name, for `/dev/mapper/`.
    pub mapper: String,
    /// The LV as `/dev/VG/LV`.
    pub vg_lv: String,
}

/// The consistency check of a restored tree at T, as a shell script: the
/// master grub.cfg (`CHECK_MASTER`), then each root's abroot.cfg
/// (`CHECK_ROOT`), against what the dump says.  `DEFAULT_LABEL` is the root
/// that the dump's grub.cfg booted next, `INIT_LV` the init LV's
/// device-mapper name (GRUB's `(lvm/NAME)`), `INIT_UUID` its filesystem's.
///
/// A mismatch is said and fails the stage (a backup taken across an
/// upgrade's grub.cfg swap shows here); an empty root is a warning, unless
/// the default entry leads to it.  The errors come after the warnings, ended
/// by a count, so the last lines of a failure name what failed.  Two things
/// end the check at once: a T that `readlink -f` can't resolve, without a
/// word, and a missing grub.cfg.
///
/// The `CHECK_*` texts are fixed.  The dump's values go through
/// `shell_quote`, into the variables before them and the `chk` calls, one a
/// root, between them.
pub fn check_script(
    t: &str,
    default_label: &str,
    init_lv: &str,
    init_uuid: &str,
    roots: &[RootWant],
) -> String {
    // autorewritten
    let q = super::shell_quote;
    let vars = format!(
        "t=$(readlink -f {}) || exit 1; want={}; ilv={}; iuuid={}; errs=; nbad=0\n",
        q(t),
        q(default_label),
        q(init_lv),
        q(init_uuid),
    );
    let chk = |r: &RootWant| {
        format!(
            "chk {} {} {} {} {}\n",
            q(&r.label),
            u8::from(r.empty),
            q(&r.uuid),
            q(&r.mapper),
            q(&r.vg_lv)
        )
    };
    let calls: String = roots.iter().map(chk).collect();
    [&vars, CHECK_MASTER, CHECK_ROOT, &calls, CHECK_VERDICT].concat()
}

/// `err`, and the master grub.cfg: it has `set default=0` or `1` and two
/// configfile lines, its default entry leads to `$want` (`$dl` is where it
/// does lead), and each `set root=(lvm/...)` names the init LV.
const CHECK_MASTER: &str = r#"err() { errs="${errs}abroot: $*
"; nbad=$((nbad + 1)); }
g=$t/boot/grub/grub.cfg
[ -f "$g" ] || { echo "abroot: boot/grub/grub.cfg isn't on the restored /boot" >&2; exit 1; }
d=$(sed -n 's/^[[:space:]]*set[[:space:]][[:space:]]*default=\([0-9][0-9]*\)[[:space:]]*$/\1/p' "$g" | head -n 1)
set -- $(awk '$1 == "configfile" { p = $2; gsub(/"/, "", p); sub(/^\([^)]*\)/, "", p); sub(/^\//, "", p); sub(/\/.*$/, "", p); print p }' "$g")
[ $# -eq 2 ] || err "grub.cfg has $# configfile lines, not 2"
case $d in 0) dl=${1:-} ;; 1) dl=${2:-} ;; *) dl=; err "grub.cfg has no set default=0 or 1${d:+ (it has default=$d)}" ;; esac
[ -z "$dl" ] || [ "$dl" = "$want" ] || err "grub.cfg's default entry ($d) leads to $dl, the dump's to $want (a backup taken across an upgrade's grub.cfg swap?)"
for r in $(awk '$1 == "set" && $2 ~ /^root=\(lvm\// { sub(/^root=/, "", $2); print $2 }' "$g"); do
  [ "$r" = "(lvm/$ilv)" ] || err "grub.cfg sets root=$r, not (lvm/$ilv), the init LV"
done
"#;

/// `chk LABEL EMPTY UUID MAPPER VG_LV`, a `RootWant` (EMPTY: 1 or 0): the
/// root's init/LABEL/abroot.cfg is there unless the dump found the root
/// empty.  In it, the first `linux` line with a kernel in /LABEL/ and the
/// first `initrd` after it name files in init/LABEL/, its root= is that
/// root's own filesystem (UUID=, /dev/mapper/ or /dev/VG/LV), and the last
/// `search` before it in its block, if it is by UUID (`--fs-uuid`, `-u`),
/// names the init LV's filesystem: the lines
/// `crate::abroot::parse_abroot_cfg` reads.
const CHECK_ROOT: &str = r#"chk() {
  L=$1; c=$t/boot/init/$L/abroot.cfg
  if [ ! -f "$c" ]; then
    if [ "$2" = 1 ]; then
      echo "abroot: warning: $L was empty on the source (no usr/, no init/$L/abroot.cfg): restored empty, its grub.cfg entry boots nothing, as on the source" >&2
      [ "$L" != "$dl" ] || err "grub.cfg's default entry leads to $L, which is empty"
    else
      err "$L: init/$L/abroot.cfg isn't on the restored init LV"
    fi
    return 0
  fi
  # The first linux line whose kernel is in /$L/, its root=, the first
  # initrd after it, and the last search --fs-uuid before it in its block
  # (an upgrade's abroot.cfg is a whole generated GRUB config: its
  # 00_header can search for the font's filesystem first).
  v=$(awk -v L="$L" '
    $1 == "menuentry" || $1 == "submenu" || $1 == "}" { s = "" }
    $1 == "search" { s = ""; for (j = 2; j < NF; j++) if ($j == "--fs-uuid" || $j == "-u") s = $NF }
    k == "" && $1 == "linux" { p = $2; sub(/^\([^)]*\)/, "", p); if (index(p, "/" L "/") == 1) { k = $2; u = s; for (j = 3; j <= NF; j++) if ($j ~ /^root=/) { r = $j; sub(/^root=/, "", r); break } }; next }
    k != "" && i == "" && $1 == "initrd" { i = $2 }
    END { print k; print i; print r; print u }' "$c")
  k=$(printf '%s\n' "$v" | sed -n 1p); i=$(printf '%s\n' "$v" | sed -n 2p); r=$(printf '%s\n' "$v" | sed -n 3p); u=$(printf '%s\n' "$v" | sed -n 4p)
  [ -n "$k" ] || { err "$L: abroot.cfg has no linux line with a kernel in init/$L/"; return 0; }
  [ -n "$i" ] || err "$L: abroot.cfg has no initrd line after its linux line"
  for p in $k $i; do
    f=${p#\(*\)}
    case $f in "/$L/"*) [ -f "$t/boot/init$f" ] || err "$L: abroot.cfg's $p isn't on the restored init LV" ;; *) err "$L: abroot.cfg's $p isn't in init/$L/" ;; esac
  done
  case $r in
    "") err "$L: abroot.cfg's linux line has no root=" ;;
    "UUID=$3"|"/dev/mapper/$4"|"$5") ;;
    *) err "$L: abroot.cfg's root=$r isn't $L's filesystem (UUID=$3, /dev/mapper/$4 or $5)" ;;
  esac
  [ -z "$u" ] || [ "$u" = "$iuuid" ] || err "$L: abroot.cfg searches for the filesystem $u, not the init LV's ($iuuid)"
}
"#;

/// The errors and their count, or what was found right.
const CHECK_VERDICT: &str = r#"[ -z "$errs" ] || { printf %s "$errs" >&2; echo "abroot: $nbad mismatches between grub.cfg, the init LV and the roots in the restored tree (a backup taken across an upgrade?)" >&2; exit 1; }
echo "abroot: grub.cfg boots $dl by default; each root's abroot.cfg leads to its kernel, initramfs and filesystem"
"#;

impl Builder<'_> {
    /// The mounts `ABRoot`'s tree adds to fstab's (HAVE, the mount points
    /// fstab gives): the init LV at /boot/init, the other root at
    /// /part-future, and /var when fstab hasn't it (mount-sys drops it).
    pub(crate) fn abroot_mounts(&mut self, a: &Value, have: &[String]) -> Vec<(String, Cmd)> {
        // autorewritten
        let future = a.get_str("future");
        let other_root = format!(
            "the other root ({}), where ABRoot mounts it",
            future.unwrap_or("?")
        );
        // Where, boot.abroot's entry of the filesystem, and what it is.
        let mut wanted = vec![
            (
                crate::abroot::INIT_AT,
                a.get("init"),
                "the init LV (both roots' kernels, initramfs and abroot.cfg), where ABRoot mounts it",
            ),
            (
                crate::abroot::FUTURE_AT,
                future.and_then(|label| root(a, label)),
                other_root.as_str(),
            ),
        ];
        if !have.iter().any(|at| at == "/var") {
            wanted.push((
                "/var",
                a.get("var"),
                "/var, which ABRoot's mount-sys mounts by label",
            ));
        }

        let t = &self.opts.target;
        let mut mounts = Vec::new();
        for (at, fs, what) in wanted {
            let text = |key| fs.and_then(|fs| fs.get_str(key));
            let (Some(dev), Some(fstype)) = (text("device"), text("fstype")) else {
                self.problems.push(format!(
                    "ABRoot: the dump has no device for {what}, so the tree's {at} can't be mounted"
                ));
                continue;
            };
            let Some(node) = self.names.dev(dev) else {
                self.problems
                    .push(format!("ABRoot: {what} is on {dev}, which isn't restored"));
                continue;
            };
            let dir = format!("{t}{at}");
            let mount = Cmd::new(&["mount", "-t", fstype, "-o", "defaults", &node, &dir]);
            let why = format!("ABRoot: {what} (not in fstab)");
            mounts.push((at.to_string(), mount.why(why)));
        }
        mounts
    }

    /// What version 1 doesn't restore on `ABRoot` (plan problems), and what
    /// the plan should say (notes).
    fn abroot_problems(&mut self, a: &Value) {
        // autorewritten
        self.abroot_layout_problem(a);
        if yes(a, "operation_lock") {
            self.problems.push(format!(
                "ABRoot: {} was there when the dump was made: \
                 an `abroot upgrade` (or `abroot pkg`) was running, \
                 so the other root, the init LV and grub.cfg may have been half-written; \
                 dump and back up again once it has finished",
                crate::abroot::LOCK
            ));
        }
        if !self.layout.uefi() {
            self.problems.push(
                "ABRoot with BIOS boot isn't restored: \
                 Vanilla OS's installer makes UEFI systems only"
                    .into(),
            );
        }
        let default_label = a.str_at(&["grub", "default_label"]);
        if default_label.is_none() {
            self.problems.push(format!(
                "ABRoot: the dump has no default entry of the master {} (its `set default=0|1` and the entry's configfile), \
                 so the restored boot can't be checked",
                crate::abroot::GRUB_CFG
            ));
        }
        self.abroot_key_file_problem();
        if a.get_str("present").is_none() {
            self.problems.push(
                "ABRoot: the dump names no present root (no filesystem labelled partLabelA or partLabelB was mounted at /)"
                    .into(),
            );
        }
        let is_empty = |label: &&str| root(a, label).is_some_and(|r| yes(r, "empty"));
        if let Some(d) = default_label.filter(is_empty) {
            self.problems.push(format!(
                "ABRoot: the source's grub.cfg boots {d} by default, \
                 and {d} was empty (no usr/, nothing in init/{d}): \
                 the restored system would boot nothing"
            ));
        }
        self.abroot_notes(a, default_label);
    }

    /// A layout other than `ABRoot` v2's on thin LVs with its two labelled
    /// roots, or one with `ABRoot` v1's /.system.
    fn abroot_layout_problem(&mut self, a: &Value) {
        // autorewritten
        let v1_system = yes(a, "v1_system");
        if yes(a, "thin_two_roots") && !v1_system {
            return;
        }
        let text = |key| a.str_at(&["config", key]).unwrap_or_default();
        self.problems.push(format!(
            "ABRoot: not the layout version 1 restores (ABRoot v2 with thinProvisioning, \
             the thinInitVolume LV and two roots labelled partLabelA and partLabelB: \
             here thinProvisioning={}, thinInitVolume={:?}, partLabelA={:?}, partLabelB={:?}{}); \
             ABRoot v1's /.system and layouts without thin provisioning aren't restored",
            a.bool_at(&["config", "thinProvisioning"]) == Some(true),
            text("thinInitVolume"),
            text("partLabelA"),
            text("partLabelB"),
            if v1_system {
                ", and / has ABRoot v1's /.system"
            } else {
                ""
            },
        ));
    }

    /// The crypttab entries with a key file (`none`, `-` and an empty field
    /// mean there is none).
    fn abroot_key_file_problem(&mut self) {
        // autorewritten
        let has_key_file = |e: &&Value| {
            e.get_str("key_file")
                .is_some_and(|k| !matches!(k, "none" | "-" | ""))
        };
        let crypttab = self.layout.arr(&["storage", "crypttab"]).iter();
        let names: Vec<&str> = crypttab
            .filter(has_key_file)
            .filter_map(|e| e.get_str("name"))
            .collect();
        if !names.is_empty() {
            self.problems.push(format!(
                "ABRoot: crypttab opens {} with a key file, \
                 which the ABRoot boot stage doesn't put back yet (Vanilla's /var unlocks by passphrase)",
                names.join(", ")
            ));
        }
    }

    /// The plan's notes: the source was to boot its other root next, a root
    /// that was empty or not read, and `ABRoot`'s way of finding its disk.
    fn abroot_notes(&mut self, a: &Value, default_label: Option<&str>) {
        // autorewritten
        if let (Some(d), Some(p)) = (default_label, a.get_str("present")) {
            if d != p {
                self.notes.push(format!(
                    "ABRoot: the source's grub.cfg boots {d} next, not {p}, \
                     the root it was running (an upgrade had finished and not been rebooted into, \
                     or {p}'s entry was picked at GRUB's menu): \
                     the restored system boots {d} first, as the source would have"
                ));
            }
        }
        for r in a.arr_at(&["roots"]) {
            let l = r.get_str("label").unwrap_or_default();
            if yes(r, "empty") {
                self.notes.push(format!(
                    "ABRoot: {l} was empty on the source (a fresh install's other root: \
                     no usr/, nothing in init/{l}): restored empty, \
                     and its grub.cfg entry boots nothing until the next `abroot upgrade`, \
                     as on the source"
                ));
            } else if !yes(r, "read") {
                self.notes.push(format!(
                    "ABRoot: the dump couldn't read {l} (not run as root, \
                     or its read-only mount failed), so it can't say whether it was empty: \
                     the boot stage's check counts it as used"
                ));
            }
        }
        self.notes.push(
            "ABRoot finds its roots, init and /var by label, the first match: \
             boot the restored disk with the source's disk (or any other Vanilla OS disk) detached"
                .into(),
        );
    }

    /// The boot stage on `ABRoot` (docs/design/vanillaos.md, "load").
    pub(crate) fn abroot_boot(&mut self, a: &Value) -> Vec<Cmd> {
        // autorewritten
        self.abroot_problems(a);
        let what = "ABRoot: /boot (the master grub.cfg), the ESP, \
                    the init LV and both roots are restored as they were; \
                    no initramfs, no grub-install, \
                    no update-grub (a failing stub on Vanilla OS), no chroot";
        self.notes.push(what.into());
        let t = &self.opts.target;
        let marker = marker(&self.layout.v);
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{marker} is there: the restored present root"
            )),
            self.atimes_cmd(t, "if-missing"),
            Cmd::note(what),
            Cmd::new(&["sh", "-c", &check_of(t, a)])
                .why(
                    "the master grub.cfg's default entry leads to the dump's root, \
                     and each root's abroot.cfg to its kernel, initramfs and filesystem, \
                     in the restored tree",
                )
                .warns(),
        ];
        if self.layout.uefi() && !self.opts.no_nvram {
            out.extend(self.efi_entries());
        }
        out.push(
            log_copy(t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system (/var is the vos-var filesystem)"),
        );
        out.extend(self.boot_tail(t));
        out
    }
}

/// `check_script` for the tree at T, with what boot.abroot says of the
/// source.  A value the dump lacks is empty, and fails the check where it is
/// compared.  Without a default entry the present root is wanted
/// (`abroot_problems` refuses such a dump).
fn check_of(t: &str, a: &Value) -> String {
    let default_label = a
        .str_at(&["grub", "default_label"])
        .or_else(|| a.get_str("present"))
        .unwrap_or_default();
    let init = |key| a.str_at(&["init", key]).unwrap_or_default();
    let roots: Vec<RootWant> = a.arr_at(&["roots"]).iter().map(root_want).collect();
    check_script(t, default_label, init("dm_name"), init("uuid"), &roots)
}

/// The check's expectations of R, one of boot.abroot's roots.
fn root_want(r: &Value) -> RootWant {
    // autorewritten
    let mapper = s(r, "dm_name").unwrap_or_default();
    let vg_lv = crate::blockdev::split_lvm_dm_name(&mapper)
        .map(|(vg, lv)| format!("/dev/{vg}/{lv}"))
        .unwrap_or_default();
    RootWant {
        label: s(r, "label").unwrap_or_default(),
        empty: yes(r, "empty"),
        uuid: s(r, "uuid").unwrap_or_default(),
        mapper,
        vg_lv,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Stage;
    use crate::load::commands::Built;
    use crate::testutil::Tree;
    use std::path::Path;

    /// JSON written with ' for ".
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    /// A real dump, both roots used: it ran vos-b, its grub.cfg's default,
    /// and there is nothing to complain of.  EDITS ("PATH JSON; PATH JSON")
    /// change it: a path is from boot.abroot, or with a slash first from the
    /// top; one without JSON is taken away.
    fn dump(edits: &str) -> Value {
        // autorewritten
        let real = include_str!("../../tests/corpus/vanilla3/src.json");
        let mut v = crate::json::parse(real).unwrap();
        for edit in edits.split("; ").filter(|e| !e.is_empty()) {
            let (path, new) = edit.split_once(' ').unwrap_or((edit, ""));
            let abroot = format!("/boot/abroot/{path}");
            let path = if path.starts_with('/') { path } else { &abroot };
            let steps: Vec<&str> = path[1..].split('/').collect();
            let (key, parent) = steps.split_last().unwrap();
            match v.at_mut(parent) {
                Some(Value::Obj(keys)) if new.is_empty() => keys.retain(|(k, _)| k != key),
                Some(object @ Value::Obj(_)) => object.put(key, json(new)),
                _ => panic!("{edit}: nothing to put it in"),
            }
        }
        v
    }

    /// The plan of the edited dump onto /x, its disk going to vdb.
    fn plan(edits: &str, options: &[&str]) -> Built {
        // autorewritten
        use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
        let args = ["l.json", "--target", "/x"].iter().chain(options);
        let args: Vec<String> = args.map(ToString::to_string).collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            panic!("{options:?}")
        };
        let mut to_vdb = Mapping::default();
        to_vdb.pairs.push(("vda".into(), "vdb".into()));
        commands::build(&Layout::from_json(dump(edits)).unwrap(), &o, &to_vdb)
    }

    /// The `ABRoot` lines of a plan's problems or notes.
    fn own(list: &[String]) -> Vec<&str> {
        let lines = list.iter().map(String::as_str);
        lines.filter(|x| x.starts_with("ABRoot")).collect()
    }

    /// `ABRoot`'s steps in the mount stage, each command after its why.
    fn mounts(b: &Built) -> Vec<String> {
        let steps = b.stage(Stage::Mount).iter();
        let steps = steps.filter_map(|c| Some((c.why.as_ref()?, c.argv.join(" "))));
        let own = steps.filter(|(why, _)| why.starts_with("ABRoot"));
        own.map(|(why, argv)| format!("{why}: {argv}")).collect()
    }

    #[test]
    fn reads_boot_abroot() {
        // autorewritten
        for (roots, want) in [
            ("[{'present':true,'abimage':{}}]", MARKER),
            ("[{'present':true}]", MARKER),
            ("[{'present':true,'abimage':null}]", MARKER_NO_IMAGE),
            // Only the present root's counts, the first one's.
            ("[{'present':true},{'abimage':null}]", MARKER),
            ("[{'present':true},{'present':true,'abimage':null}]", MARKER),
            ("[{},{'present':true,'abimage':null}]", MARKER_NO_IMAGE),
            ("[{'present':'true','abimage':null}]", MARKER),
            ("{'present':true,'abimage':null}", MARKER),
            ("null", MARKER),
        ] {
            let v = json(&format!("{{'boot':{{'abroot':{{'roots':{roots}}}}}}}"));
            assert_eq!(of(&v), v.at(&["boot", "abroot"]), "{roots}");
            assert_eq!(marker(&v), want, "{roots}");
            assert_eq!(crate::other::restored_marker(&v), want, "{roots}");
        }
        for (abroot, is) in [("{}", true), ("[]", false), ("null", false)] {
            let v = json(&format!("{{'boot':{{'abroot':{abroot}}}}}"));
            assert_eq!((of(&v).is_some(), marker(&v)), (is, MARKER), "{abroot}");
        }
        assert_eq!(of(&json("{}")), None);
    }

    #[test]
    fn mounts_what_fstab_does_not() {
        // autorewritten
        let future = "ABRoot: the other root (vos-a), where ABRoot mounts it (not in fstab): mount -t btrfs -o defaults /dev/mapper/vos--root-root--a /x/part-future";
        let var = "ABRoot: /var, which ABRoot's mount-sys mounts by label (not in fstab): mount -t btrfs -o defaults /dev/mapper/vos--var-var /x/var";
        let init = "ABRoot: the init LV (both roots' kernels, initramfs and abroot.cfg), where ABRoot mounts it (not in fstab): mount -t ext4 -o defaults /dev/mapper/vos--root-init /x/boot/init";
        let no_init = "ABRoot: the dump has no device for the init LV (both roots' kernels, initramfs and abroot.cfg), where ABRoot mounts it, so the tree's /boot/init can't be mounted";
        let no_future = "ABRoot: the dump has no device for the other root (vos-a), where ABRoot mounts it, so the tree's /part-future can't be mounted";
        let unnamed = &no_future.replace("vos-a", "?");
        let no_var = "ABRoot: the dump has no device for /var, which ABRoot's mount-sys mounts by label, so the tree's /var can't be mounted";
        let lost_init = "ABRoot: the init LV (both roots' kernels, initramfs and abroot.cfg), where ABRoot mounts it is on sdz1, which isn't restored";
        let lost_var = "ABRoot: /var, which ABRoot's mount-sys mounts by label is on sdz1, which isn't restored";
        for (edits, problems, want) in [
            ("", &[][..], &[future, var, init][..]),
            // fstab's own /var, and one that is only below it.
            ("/storage/fstab/2/file '/var'", &[], &[future, init]),
            ("/storage/fstab/2/file '/var/x'", &[], &[future, var, init]),
            ("init/device 7", &[no_init], &[future, var]),
            ("init/device 'sdz1'", &[lost_init], &[future, var]),
            ("init/fstype", &[no_init], &[future, var]),
            ("future null", &[unnamed], &[var, init]),
            // The first root of just that label.
            ("roots/1/label 'vos-a'", &[], &[future, var, init]),
            ("roots/0/label 'vos-a2'", &[no_future], &[var, init]),
            ("roots/0/label 'VOS-A'", &[no_future], &[var, init]),
            ("var/device 'sdz1'", &[lost_var], &[future, init]),
            ("init; future; var", &[no_init, unnamed, no_var], &[]),
        ] {
            let b = plan(edits, &[]);
            assert_eq!(own(&b.problems), problems, "{edits}");
            assert_eq!(mounts(&b), want, "{edits}");
        }
    }

    #[test]
    fn problems_in_order() {
        // autorewritten
        let not_two = r#"ABRoot: not the layout version 1 restores (ABRoot v2 with thinProvisioning, the thinInitVolume LV and two roots labelled partLabelA and partLabelB: here thinProvisioning=true, thinInitVolume="vos-init", partLabelA="vos-a", partLabelB="vos-b"); ABRoot v1's /.system and layouts without thin provisioning aren't restored"#;
        let not_thin = &not_two.replace("=true", "=false");
        let v1 = r#"ABRoot: not the layout version 1 restores (ABRoot v2 with thinProvisioning, the thinInitVolume LV and two roots labelled partLabelA and partLabelB: here thinProvisioning=false, thinInitVolume="a\\b", partLabelA="", partLabelB="", and / has ABRoot v1's /.system); ABRoot v1's /.system and layouts without thin provisioning aren't restored"#;
        let locked = "ABRoot: /run/abroot/operation.lock was there when the dump was made: an `abroot upgrade` (or `abroot pkg`) was running, so the other root, the init LV and grub.cfg may have been half-written; dump and back up again once it has finished";
        let bios =
            "ABRoot with BIOS boot isn't restored: Vanilla OS's installer makes UEFI systems only";
        let no_default = "ABRoot: the dump has no default entry of the master /boot/grub/grub.cfg (its `set default=0|1` and the entry's configfile), so the restored boot can't be checked";
        let key_files = "ABRoot: crypttab opens a, c with a key file, which the ABRoot boot stage doesn't put back yet (Vanilla's /var unlocks by passphrase)";
        let key_file = &key_files.replace("a, c", "a");
        let no_present = "ABRoot: the dump names no present root (no filesystem labelled partLabelA or partLabelB was mounted at /)";
        let empty = "ABRoot: the source's grub.cfg boots vos-b by default, and vos-b was empty (no usr/, nothing in init/vos-b): the restored system would boot nothing";

        let wrong = r"v1_system true; config {'thinInitVolume':'a\\b','partLabelB':7}; operation_lock true; present null; /firmware/mode 'bios'; /boot/loader/firmware 'bios'; /storage/crypttab [{'name':'a','key_file':'/a'},{'name':'b','key_file':'none'},{'key_file':'/x'},{'name':'c','key_file':'c'}]";
        let one_key_file = "/storage/crypttab [{'name':'a','key_file':'/a'}]";
        let no_key_file = "/storage/crypttab [{'name':'a','key_file':'none'},{'name':'b','key_file':'-'},{'name':'c','key_file':''},{'name':'d'}]";
        for (edits, want) in [
            // All at once; `no_default` and `empty` exclude each other: hence two.
            (
                &format!("{wrong}; grub null")[..],
                &[v1, locked, bios, no_default, key_files, no_present][..],
            ),
            (
                &format!("{wrong}; roots/1/empty true"),
                &[v1, locked, bios, key_files, no_present, empty],
            ),
            // Alone, and what is none.
            ("thin_two_roots false", &[not_two]),
            ("thin_two_roots", &[not_two]),
            ("thin_two_roots 1; config/thinProvisioning 1", &[not_thin]),
            ("v1_system 'true'; operation_lock 1", &[]),
            ("grub/default_label 1", &[no_default]),
            ("grub/default_label ''; present ''", &[]),
            (one_key_file, &[key_file]),
            (no_key_file, &[]),
            ("roots/1/empty true", &[empty]),
            ("roots/0/empty true; roots/1/empty 'true'", &[]),
            ("grub/default_label 'x'", &[]),
        ] {
            assert_eq!(own(&plan(edits, &[]).problems), want, "{edits}");
        }
    }

    #[test]
    fn notes_in_order() {
        // autorewritten
        let next_a = "ABRoot: the source's grub.cfg boots vos-a next, not vos-b, the root it was running (an upgrade had finished and not been rebooted into, or vos-b's entry was picked at GRUB's menu): the restored system boots vos-a first, as the source would have";
        let a_empty = "ABRoot: vos-a was empty on the source (a fresh install's other root: no usr/, nothing in init/vos-a): restored empty, and its grub.cfg entry boots nothing until the next `abroot upgrade`, as on the source";
        let a_unread = "ABRoot: the dump couldn't read vos-a (not run as root, or its read-only mount failed), so it can't say whether it was empty: the boot stage's check counts it as used";
        let b_unread = &a_unread.replace("vos-a", "vos-b");
        let unnamed = &a_unread.replace("vos-a", "");
        let always = [
            "ABRoot finds its roots, init and /var by label, the first match: boot the restored disk with the source's disk (or any other Vanilla OS disk) detached",
            "ABRoot: /boot (the master grub.cfg), the ESP, the init LV and both roots are restored as they were; no initramfs, no grub-install, no update-grub (a failing stub on Vanilla OS), no chroot",
        ];
        for (edits, want) in [
            ("", &[][..]),
            (
                "grub/default_label 'vos-a'; roots/0/read false; roots/1/read",
                &[next_a, a_unread, b_unread],
            ),
            ("roots/0/empty true; roots/0/read false", &[a_empty]),
            ("roots/0/empty 1; roots/1/read 1", &[b_unread]),
            ("roots [{'read':null}]", &[unnamed]),
            ("roots null; grub null", &[]),
            ("grub/default_label 'vos-a'; present null", &[]),
        ] {
            let b = plan(edits, &[]);
            assert_eq!(own(&b.notes), [want, &always].concat(), "{edits}");
        }
    }

    #[test]
    fn boot_stage() {
        // autorewritten
        let entry = r"/boot/efi/entries/1/file '\\EFI\\vanilla\\shimx64.efi'; /boot/efi/entries/1/partition {'number':2,'table':'gpt','uuid':'bc000000-0000-4000-8000-000000000005','device':'vda2'}";
        let b = plan(entry, &[]);
        let boot = b.stage(Stage::Boot);
        let is = |c: &Cmd, why: &str| c.why.as_deref().is_some_and(|w| w.starts_with(why));
        let check = "the master grub.cfg's default entry leads to the dump's root, and each root's abroot.cfg to its kernel, initramfs and filesystem, in the restored tree";
        let nvram = "NVRAM's entries for this partition and loader";
        let log = "this restore's log, on the restored system (/var is the vos-var filesystem)";
        let mut steps = boot.iter();
        for why in [
            "refuses to start unless /x/abimage.abr is there: the restored present root",
            "the restored atimes (the restore stage lists them), to put back",
            own(&b.notes).last().unwrap(),
            check,
            nvram,
            log,
            "the atimes this stage's reads changed, put back",
        ] {
            assert!(steps.any(|c| is(c, why)), "{why}");
        }
        let step = |why| boot.iter().find(|c| is(c, why)).unwrap();
        assert!(step(check).warns && step(check).argv[..2] == ["sh", "-c"]);
        let log_copy = ["log-copy", "/x", "/x/var/log/bko-holt"];
        assert_eq!(step(log).argv[1..], log_copy);

        let bios = format!("{entry}; /firmware/mode null; /boot/loader/firmware null");
        for b in [plan(entry, &["--no-nvram"]), plan(&bios, &[])] {
            assert!(!b.stage(Stage::Boot).iter().any(|c| is(c, nvram)));
        }
        let no_image = plan("roots/1/abimage null", &[]);
        let gate = no_image.stage(Stage::Boot)[0].why.as_deref().unwrap();
        assert!(gate.contains(" /x/var/lib/abroot is there"), "{gate}");
    }

    /// The check's first line and its `chk` calls, from the dump.
    #[test]
    fn check_is_told_the_dump() {
        // autorewritten
        for (edits, want) in [
            (
                "grub/default_label 'vos-a'; roots/0/empty true",
                "want=vos-a; ilv=vos--root-init; iuuid=bc000000-0000-4000-8000-000000000008; errs=; nbad=0
chk vos-a 1 bc000000-0000-4000-8000-00000000000c vos--root-root--a /dev/vos-root/root-a
chk vos-b 0 bc000000-0000-4000-8000-00000000000e vos--root-root--b /dev/vos-root/root-b",
            ),
            // No default entry: the root it ran.
            (
                "grub; init null; roots null",
                "want=vos-b; ilv=''; iuuid=''; errs=; nbad=0",
            ),
            // An empty one is a default entry too.
            (
                "grub/default_label ''; init/uuid 7; init/dm_name 'a b'; roots [{'label':'$(x)','empty':1,'uuid':5,'dm_name':'c'},{}]",
                "want=''; ilv='a b'; iuuid=''; errs=; nbad=0
chk '$(x)' 0 '' c ''
chk '' 0 '' '' ''",
            ),
        ] {
            let b = plan(edits, &[]);
            let mut words = b.stage(Stage::Boot).iter().flat_map(|c| &c.argv);
            let script = words.find(|w| w.contains("\nchk() {")).unwrap();
            let told = |l: &&str| l.starts_with("t=") || l.starts_with("chk ");
            let told: Vec<&str> = script.lines().filter(told).collect();
            let want = format!("t=$(readlink -f /x) || exit 1; {want}");
            assert_eq!(told.join("\n"), want, "{edits}");
        }
    }

    // The check, run by sh on a made-up restored tree.

    const SWAPPED: &str = "grub.cfg's default entry (0) leads to vos-a, the dump's to vos-b (a backup taken across an upgrade's grub.cfg swap?)";

    /// The installer's master grub.cfg, vos-a's abroot.cfg as the installer
    /// writes it, and vos-b's as an upgrade does: grub-mkconfig's
    /// `00_header`, with its font search of another filesystem, first.  The
    /// tree is under /it's, a target that the script must quote.
    fn tree() -> Tree {
        // autorewritten
        let t = Tree::new("abroot-check");
        let header = crate::abroot::tests_upgrade_header();
        let init = "(lvm/vos--root-init)";
        t.file("/it's/boot/grub/grub.cfg", crate::abroot::tests_master())
            .file("/it's/boot/init/vos-a/abroot.cfg", format!("insmod gzio\nlinux   {init}/vos-a/k root=UUID=u-a quiet\ninitrd  {init}/vos-a/i\n"))
            .file("/it's/boot/init/vos-b/abroot.cfg", format!("{header}  search --no-floppy --fs-uuid --set=root u-i\n  linux   /vos-b/k root=/dev/mapper/r-b quiet\n  initrd  /vos-b/i\n"));
        for file in ["vos-a/k", "vos-a/i", "vos-b/k", "vos-b/i", "vos-b2/i"] {
            t.file(&format!("/it's/boot/init/{file}"), "");
        }
        t
    }

    /// The check of TARGET, whose dump's grub.cfg booted DEFAULT and whose
    /// root EMPTY was empty: whether it passes, its output, and its errors.
    fn run(target: &Path, default: &str, empty: &str) -> (bool, String, String) {
        // autorewritten
        let roots = ["a", "b"].map(|x| RootWant {
            label: format!("vos-{x}"),
            empty: empty == format!("vos-{x}"),
            uuid: format!("u-{x}"),
            mapper: format!("r-{x}"),
            vg_lv: format!("/dev/r/{x}"),
        });
        let target = target.to_str().unwrap();
        let script = check_script(target, default, "vos--root-init", "u-i", &roots);
        let mut sh = std::process::Command::new("sh");
        let o = sh.args(["-c", &script]).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (o.status.success(), text(o.stdout), text(o.stderr))
    }

    /// The check of T's tree says exactly SAID: it passes when that is only
    /// warnings, and otherwise ends with the errors' count.
    fn checked(t: &Tree, default: &str, empty: &str, said: &[&str], case: &str) {
        // autorewritten
        let (ok, out, err) = run(&t.p("/it's"), default, empty);
        let lines = err.lines().map(|l| l.strip_prefix("abroot: ").unwrap());
        let errors = said.iter().filter(|l| !l.starts_with("warning: ")).count();
        let right = format!(
            "abroot: grub.cfg boots {default} by default; each root's abroot.cfg leads to its kernel, initramfs and filesystem\n"
        );
        let count = format!(
            "{errors} mismatches between grub.cfg, the init LV and the roots in the restored tree (a backup taken across an upgrade?)"
        );
        let want = match errors {
            0 => (true, right, said.to_vec()),
            _ => (false, String::new(), [said, &[&count]].concat()),
        };
        assert_eq!((ok, out, lines.collect()), want, "{case}");
    }

    #[test]
    fn check_the_master_grub_cfg() {
        // autorewritten
        let t = tree();
        checked(&t, "vos-a", "", &[], "the installer's");
        checked(&t, "vos-b", "", &[SWAPPED], "another default");
        let one = "grub.cfg has 1 configfile lines, not 2";
        let three = "grub.cfg has 3 configfile lines, not 2";
        let no_default = "grub.cfg has no set default=0 or 1";
        let default_12 = "grub.cfg has no set default=0 or 1 (it has default=12)";
        let b2 = "grub.cfg's default entry (1) leads to vos-b2, the dump's to vos-b (a backup taken across an upgrade's grub.cfg swap?)";
        let lv2 = "grub.cfg sets root=(lvm/vos--root-init2), not (lvm/vos--root-init), the init LV";
        // The dump's default is vos-b; `@` is both entries' configfile lines.
        for (cfg, said) in [
            // The first `set default=` counts.
            (" set\t default=1 \nset default=0\n@", &[][..]),
            ("@", &[no_default]),
            ("set default=saved\n@", &[no_default]),
            ("set default=1 x\n@", &[no_default]),
            ("set default=1\nset root=(hd0)\n# root=(lvm/x)\n@", &[]),
            ("set default=1\n# configfile /x/c\n@", &[]),
            ("set default=1\n@configfile /x/c", &[three]),
            ("set default=1\nconfigfile x\nconfigfile vos-b2/c", &[b2]),
            // The default entry isn't there: it leads nowhere.
            ("set default=1\nconfigfile /vos-a/c", &[one]),
            (
                "set default=12\nset root=(lvm/vos--root-init)\nset root=(lvm/vos--root-init2)\nconfigfile /vos-a/c",
                &[one, default_12, lv2],
            ),
        ] {
            let cfg = cfg.replace('@', "configfile /vos-a/c\nconfigfile \"(x)vos-b/c\"\n");
            t.file("/it's/boot/grub/grub.cfg", &cfg);
            checked(&t, "vos-b", "", said, &cfg);
        }
        // No grub.cfg, a directory in its place, and no target: that ends the
        // check, which would else read the rescue system's own /boot.
        let grub_cfg = t.p("/it's/boot/grub/grub.cfg");
        std::fs::remove_file(&grub_cfg).unwrap();
        let none = "abroot: boot/grub/grub.cfg isn't on the restored /boot\n";
        let none = (false, String::new(), none.to_string());
        assert_eq!(run(&t.p("/it's"), "vos-a", ""), none);
        std::fs::create_dir(&grub_cfg).unwrap();
        assert_eq!(run(&t.p("/it's"), "vos-a", ""), none, "a directory");
        let silent = (false, String::new(), String::new());
        assert_eq!(run(Path::new("/none/such"), "vos-a", ""), silent);
    }

    #[test]
    fn check_an_empty_root() {
        // autorewritten
        let t = tree();
        checked(&t, "vos-a", "vos-b", &[], "not empty after all");
        std::fs::remove_file(t.p("/it's/boot/init/vos-b/abroot.cfg")).unwrap();
        let empty = "warning: vos-b was empty on the source (no usr/, no init/vos-b/abroot.cfg): restored empty, its grub.cfg entry boots nothing, as on the source";
        checked(&t, "vos-a", "vos-b", &[empty], "empty");
        let lost = "vos-b: init/vos-b/abroot.cfg isn't on the restored init LV";
        checked(&t, "vos-a", "vos-a", &[lost], "lost");
        // It is grub.cfg's own default entry that mustn't lead to it.
        let said = [empty, SWAPPED];
        checked(&t, "vos-b", "vos-b", &said, "the dump's default");
        // The errors come last, though the first was found before the warning.
        let master = crate::abroot::tests_master().replace("default=0", "default=1");
        let master = master.replacen("(lvm/vos--root-init)", "(lvm/x)", 1);
        t.file("/it's/boot/grub/grub.cfg", master);
        let other_lv = "grub.cfg sets root=(lvm/x), not (lvm/vos--root-init), the init LV";
        let default = "grub.cfg's default entry leads to vos-b, which is empty";
        let said = [empty, other_lv, default];
        checked(&t, "vos-b", "vos-b", &said, "the default");
    }

    #[test]
    fn check_an_abroot_cfg() {
        // autorewritten
        let t = tree();
        t.dir("/it's/boot/init/vos-b/d");
        let astray = "vos-b: abroot.cfg searches for the filesystem u-b, not the init LV's (u-i)";
        let no_kernel = "vos-b: abroot.cfg has no linux line with a kernel in init/vos-b/";
        let no_initrd = "vos-b: abroot.cfg has no initrd line after its linux line";
        let no_root = "vos-b: abroot.cfg's linux line has no root=";
        let a_root = "vos-b: abroot.cfg's root=UUID=u-a isn't vos-b's filesystem (UUID=u-b, /dev/mapper/r-b or /dev/r/b)";
        let a_mapper = &a_root.replace("root=UUID=u-a", "root=/dev/mapper/r-a");
        let gone = "vos-b: abroot.cfg's (lvm/i)/vos-b/gone isn't on the restored init LV";
        let no_d = "vos-b: abroot.cfg's /vos-b/d isn't on the restored init LV";
        let elsewhere = "vos-b: abroot.cfg's /vos-b2/i isn't in init/vos-b/";
        let boot_b = "linux /vos-b/k root=UUID=u-b quiet\ninitrd /vos-b/i\n";
        let boot_a = "linux /vos-a/k root=UUID=u-a\ninitrd /vos-a/i\n";
        // `@` is what boots vos-b.
        for (cfg, said) in [
            // The last search of the block, by UUID.
            ("@", &[][..]),
            ("search --fs-uuid u-b\n@", &[astray]),
            ("search --fs-uuid u-i\nsearch -u u-b\n@", &[astray]),
            ("search -u u-a\nsearch --label x\n@", &[]),
            ("search -u u-a\n}\n@", &[]),
            ("search -u u-a\nmenuentry x {\n@", &[]),
            ("search -u u-a\nsubmenu x {\n@", &[]),
            ("@search -u u-a\n", &[]),
            // The first linux line of its own, and the first initrd after it.
            ("linux /vos-a/k root=x\ninitrd /vos-a/i\n@", &[]),
            ("linux /vos-b2/k\nlinux /x/vos-b/k\n@", &[]),
            ("@linux /vos-b/x root=x\ninitrd /vos-b/x\n", &[]),
            (boot_a, &[no_kernel]),
            ("", &[no_kernel]),
            ("initrd x\nlinux /vos-b/k root=/dev/r/b", &[no_initrd]),
            // Its files, and the first root=.
            ("linux /vos-b/d root=/dev/r/b\ninitrd /vos-b/d", &[no_d; 2]),
            ("linux /vos-b/k nfsroot=x root=/dev/r/b root=x\n@", &[]),
            ("linux /vos-b/k ro\ninitrd /vos-b/i", &[no_root]),
            ("linux /vos-b/k root=/dev/mapper/r-a\n@", &[a_mapper]),
            (
                "linux (lvm/i)/vos-b/gone root=UUID=u-a\ninitrd /vos-b2/i",
                &[gone, elsewhere, a_root],
            ),
        ] {
            let cfg = cfg.replace('@', boot_b);
            t.file("/it's/boot/init/vos-b/abroot.cfg", &cfg);
            checked(&t, "vos-a", "", said, &cfg);
        }
    }
}
