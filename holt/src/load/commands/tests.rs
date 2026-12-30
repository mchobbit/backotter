//! Tests of the commands, by the module they test, and what several of
//! those files use.

use crate::json::Value;
use crate::load::codes::NoteCode;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::{Names, s};
use crate::load::commands::{Builder, Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{Options, Stage};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

mod assemble;
mod atimes;
mod boot;
mod btrfs;
mod btrfsfacts;
mod btrfsplan;
mod build;
mod close;
mod cmd;
mod datasets;
mod efidirs;
mod efientries;
mod efistart;
mod ext;
mod fat;
mod format;
mod grub;
mod initramfs;
mod keys;
mod keyslots;
mod lilo;
mod loaders;
mod luks;
mod lvmtext;
mod md;
mod mkfs;
mod mount;
mod partition;
mod pool;
mod restore;
mod scripts;
mod sharing;
mod slackware;
mod vdevs;
mod vg;
mod xfs;
mod zero;

/// Fake programs for the boot stage's scripts run by sh: a directory of
/// sh scripts under DIR, for PATH.  Each file is written by a child
/// process, so that no fd of this one has it open for writing when
/// another test's thread forks (its exec would fail with ETXTBSY).
pub(crate) fn fakes(dir: &std::path::Path, fakes: &[(&str, String)]) -> String {
    use std::io::Write;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let bin = dir.join(format!(
        "bin{}",
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&bin).unwrap();
    for (name, body) in fakes {
        let mut c = std::process::Command::new("/bin/sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(bin.join(name))
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
            .unwrap();
        assert!(c.wait().unwrap().success());
    }
    bin.display().to_string()
}

/// SCRIPT run by sh with BIN first on PATH (or PATH alone, when
/// given), $R for the chroot's / and TMPDIR for mktemp.
pub(crate) fn run_script(
    script: &str,
    bin: &str,
    root: &std::path::Path,
    tmp: &std::path::Path,
    path: Option<&str>,
) -> std::process::Output {
    run_script_in(&["/bin/sh"], script, bin, root, tmp, path)
}

/// The shells a script is tried in where the shell matters (traps): /bin/sh
/// (dash on Debian), and bash and busybox sh where they are installed.
fn shells() -> Vec<Vec<&'static str>> {
    let mut v = vec![vec!["/bin/sh"]];
    for sh in [vec!["bash"], vec!["busybox", "sh"]] {
        let ok = std::process::Command::new(sh[0])
            .args(&sh[1..])
            .args(["-c", "true"])
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            v.push(sh);
        }
    }
    v
}

/// `run_script` by the shell SH (its program and arguments before -c).
fn run_script_in(
    sh: &[&str],
    script: &str,
    bin: &str,
    root: &std::path::Path,
    tmp: &std::path::Path,
    path: Option<&str>,
) -> std::process::Output {
    std::fs::create_dir_all(tmp).unwrap();
    std::process::Command::new(sh[0])
        .args(&sh[1..])
        .args(["-c", script])
        .env("R", root)
        .env("TMPDIR", tmp)
        .env(
            "PATH",
            path.map_or_else(|| format!("{bin}:/usr/bin:/bin"), str::to_string),
        )
        .output()
        .unwrap()
}

fn touch(root: &std::path::Path, files: &[String]) {
    for f in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
    }
}

/// Sets DIR's mtime to a fixed old one (as a restored tree's
/// directories have the source's), and returns it.
fn age(dir: &std::path::Path) -> std::time::SystemTime {
    let st = std::process::Command::new("touch")
        .args(["-t", "202001020304.05"])
        .arg(dir)
        .status()
        .unwrap();
    assert!(st.success());
    mtime(dir)
}

fn mtime(p: &std::path::Path) -> std::time::SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

fn built(extra: &[&str]) -> Built {
    built_from(&sample::bios_mbr(), extra)
}

pub(crate) fn built_from(json: &str, extra: &[&str]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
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

/// `luks_keyfile` with the swap in a LUKS1 container of its own, in
/// crypttab as Calamares names it (Linux Lite 8.2's layout), and
/// initramfs-tools's generator (EXTRA after it).
fn luks_swap(generator: &str, extra: &str) -> String {
    let swap = r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;
    let name = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let j = sample::luks_keyfile()
        .replacen(
            swap,
            r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "c5c5c5c5-0000-4000-8000-000000000005", "label": null, "version": "1"}"#,
            1,
        )
        .replacen(
            r#""dm_devices": ["#,
            &format!(
                r#""dm_devices": [{{"name": "dm-2", "kind": "dm", "size_bytes": 1997586432, "slaves": ["vda2"], "holders": [], "content": {swap},
                   "dm": {{"dm_name": "{name}", "mapper_path": "/dev/mapper/{name}", "target": "crypt", "crypt_type": "LUKS1"}}}},"#
            ),
            1,
        )
        .replacen(
            r#""crypttab": ["#,
            &format!(
                r#""crypttab": [{{"name": "{name}", "device": "UUID=c5c5c5c5-0000-4000-8000-000000000005", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}}, "#
            ),
            1,
        )
        .replacen(
            r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
            &format!(
                r#"{{"spec": "/dev/mapper/{name}", "file": "none", "type": "swap", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "dm-2"}}"#
            ),
            1,
        )
        .replacen(
            r#""efi": null,"#,
            &format!(r#""efi": null, "initramfs": {{"generator": "{generator}"{extra}}},"#),
            1,
        );
    assert_eq!(j.matches(name).count(), 4, "{j}");
    j
}

/// The plan of `bios_mbr` with SUBS (`subvolumes`) in its btrfs, / on ROOT,
/// and @/.snapshots, if it is one of them, at /.snapshots.
fn subvolume_plan(subs: &[(u64, String, u64)], root: &str, args: &[&str]) -> Built {
    let list: Vec<String> = subs
        .iter()
        .map(|(id, p, of)| {
            let of = if *of == 0 { "null".to_string() } else { format!(r#""u{of}""#) };
            format!(r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {of}, "readonly": false, "properties": null}}"#)
        })
        .collect();
    let one = r#"{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}"#;
    let j = sample::bios_mbr();
    assert!(j.contains(one) && j.contains("subvol=@rootfs"));
    let line = j.lines().find(|l| l.contains("subvol=@rootfs")).unwrap();
    let mut lines = line.replace("@rootfs", root);
    if subs.iter().any(|s| s.1 == "@/.snapshots") {
        let at = |s: &str| s.replace(r#""file": "/""#, r#""file": "/.snapshots""#);
        lines = format!("{lines}\n{}", at(line).replace("@rootfs", "@/.snapshots"));
    }
    let j = j.replace(line, &lines).replace(one, &list.join(", "));
    let b = built_from(&j, args);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

/// The corpus's ubuntu26-zfsmirror (BIOS, MBR, GRUB on both disks, debconf
/// "/dev/vda, /dev/vdb"), built with its disks mapped by `pairs`.
fn zfsmirror_built(json: &str, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: pairs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

fn zfsmirror_json() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-zfsmirror/src.json"
    ))
    .unwrap()
}

/// The value at PATH (keys and indexes) in V.
fn at_mut<'v>(v: &'v mut Value, path: &[&str]) -> &'v mut Value {
    path.iter().fold(v, |v, k| match v {
        Value::Obj(kv) => &mut kv.iter_mut().find(|(x, _)| x == k).unwrap().1,
        Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
        _ => panic!("{k}: not an object or array"),
    })
}

/// V (a dump) with no hostid in its pool labels: its `zpool create`s are
/// plain commands, not F6's `under_hostid` scripts, for the tests that
/// read a create's own words (the vdev layout's tests, audit cmds-2 and
/// lead-2).
fn without_label_hostid(v: &mut Value) {
    if let Value::Arr(ls) = at_mut(v, &["storage", "zfs", "pools_from_labels"]) {
        for l in ls {
            if let Value::Obj(o) = l {
                o.retain(|(k, _)| k != "hostid");
            }
        }
    }
}

/// The corpus's dump NAME with its first ESP's file list FILES (JSON), and
/// its boot entries kept or not (ENTRIES).
fn with_esp_files(name: &str, files: &str, entries: bool) -> String {
    let j = std::fs::read_to_string(format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
        crate::json::parse(files).unwrap();
    if !entries {
        *at_mut(&mut v, &["boot", "efi", "entries"]) = Value::Arr(vec![]);
    }
    v.compact()
}

/// NAME's dump with the ESP's FILES, its own entry 0006, and one for DIR's
/// shim, 0007, last in `BootOrder`, that started it.
fn started_from(name: &str, files: &str, dir: &str) -> Value {
    let mut v = crate::json::parse(&with_esp_files(name, files, true)).unwrap();
    let mut e = at_mut(&mut v, &["boot", "efi", "entries", "6"]).clone();
    assert_eq!(e.get("number").and_then(Value::as_str), Some("0006"));
    *at_mut(&mut e, &["number"]) = Value::Str("0007".into());
    *at_mut(&mut e, &["description"]) = Value::Str(dir.into());
    *at_mut(&mut e, &["file"]) = Value::Str(format!("\\EFI\\{dir}\\shimx64.efi"));
    for (k, x) in [("entries", e), ("boot_order", Value::Str("0007".into()))] {
        match at_mut(&mut v, &["boot", "efi", k]) {
            Value::Arr(a) => a.push(x),
            _ => panic!("{k}"),
        }
    }
    *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str("0007".into());
    v
}

/// An ESP's file list: a shim and a GRUB in each of DIRS, all different,
/// and the fallback, with FB (its `same_as`, or nothing) after its path.
fn esp_of(dirs: &[&str], fb: &str) -> String {
    let mut f = vec![format!(r#"{{"path": "EFI/BOOT/BOOTX64.EFI"{fb}}}"#)];
    for d in dirs {
        f.push(format!(r#"{{"path": "EFI/{d}/grubx64.efi"}}"#));
        f.push(format!(r#"{{"path": "EFI/{d}/shimx64.efi"}}"#));
    }
    format!("[{}]", f.join(", "))
}

/// The one --bootloader-id of B's grub-install (--removable's step tries
/// several commands).
fn id_written(b: &Built) -> String {
    let bt = text(b.stage(Stage::Boot));
    let id = |x: &str| x.split_whitespace().next().unwrap().to_string();
    let ids: Vec<String> = bt.split("--bootloader-id=").skip(1).map(id).collect();
    assert!(!ids.is_empty() && ids.iter().all(|x| *x == ids[0]), "{bt}");
    ids[0].clone()
}

/// The notes that begin with START.
fn notes_of(b: &Built, start: &str) -> Vec<String> {
    let of = b.notes.iter().filter(|n| n.starts_with(start));
    of.cloned().collect()
}

/// V's plan with the disks PAIRS mapped.
fn built_on(v: &Value, pairs: &[(&str, &str)], extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: pairs
            .iter()
            .map(|(s, t)| ((*s).into(), (*t).into()))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// debian13-4kn's corpus dump with REPL applied, each of whose patterns
/// must be in it.
fn debian13_4kn_with(repl: &[(&str, &str)]) -> String {
    let mut j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-4kn/src.json"
    ))
    .unwrap();
    for (from, to) in repl {
        assert!(j.contains(from), "{from}");
        j = j.replacen(from, to, 1);
    }
    j
}

/// Assemble's steps for volume group VG on a BIOS sample's plan: close's
/// steps (argv joined) and assemble's own.
fn vg_plan(vg: &Value) -> (Vec<String>, Vec<Cmd>) {
    vg_plan_fitted(vg, &[])
}

/// `vg_plan` where the fit changed the groups FITTED.
fn vg_plan_fitted(vg: &Value, fitted: &[&str]) -> (Vec<String>, Vec<Cmd>) {
    let j = sample::bios_mbr();
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        fitted_vgs: fitted.iter().map(ToString::to_string).collect(),
        ..Mapping::default()
    };
    let mut b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        undo: vec![],
        opened: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        mounted_later: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        rules_later: vec![],
        zfs_mounted: std::cell::OnceCell::new(),
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        luks_anew: vec![],
        key_files_added: BTreeMap::new(),
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        left_empty_paths: vec![],
        restore_options: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    let mut out = vec![];
    b.vg(vg, &mut out);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    (
        b.closers
            .iter()
            .map(|c| c.argv.join(" "))
            .collect::<Vec<_>>(),
        out,
    )
}

/// The corpus's NAME layout as a value.
fn corpus_value(name: &str) -> Value {
    let p = format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    );
    crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Adds to V's disks a copy of the disk FROM, named TO.
fn add_disk_like(v: &mut Value, from: &str, to: &str) {
    let disks = at_mut(v, &["storage", "disks"]).as_array_mut().unwrap();
    let d = disks
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(from))
        .unwrap();
    let copy = crate::json::parse(&d.compact().replace(from, to)).unwrap();
    disks.push(copy);
}

// Audit cmds2 (2026-12-14): defects in the second half of commands.rs,
// each test failing until its defect is fixed.

fn corpus_json(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// STEPS run by bash in order, up to step I killed before its Nth command
/// (STOP; None: all of them), those in a `$(...)` counted with the others,
/// with `cp`, `rm`, `cat` and `sed` half done on the way: a file made empty
/// first, a directory filled or emptied entry by entry, half of the output
/// written.  Whether it was killed.
fn run_steps(steps: &[String], bin: &str, stop: Option<(usize, usize)>) -> bool {
    let count = format!("{bin}/.count");
    let _ = std::fs::remove_file(&count);
    let mut script = r#"set -T
half() { printf %s "${1:0:${#1}/2}"; printf %s "${1:${#1}/2}"; }
cat() { local o; o=$(command cat "$@" && echo .) || return; half "${o%.}"; }
sed() { local o; o=$(command sed "$@" && echo .) || return; half "${o%.}"; }
cp() { local r=; [ "$1" != -a ] || { r=-a; shift; }; if [ -d "$1" ]; then mkdir -p "$2"; for i in "$1"/*; do [ ! -e "$i" ] || command cp $r "$i" "$2"; done; touch -r "$1" "$2"; else : > "$2"; command cp $r "$1" "$2"; fi; }
rm() { shift; for i; do if [ -d "$i" ]; then for j in "$i"/*; do command rm -rf "$j"; done; fi; command rm -rf "$i"; done; }
"#
    .to_string();
    for (i, step) in steps.iter().enumerate() {
        let trap = match stop {
            Some((at, _)) if i > at => break,
            Some((at, n)) if i == at => {
                format!(
                    "step=$BASHPID; trap 'echo >> {count}; mapfile -t n < {count}; [ ${{#n[@]}} -le {n} ] || kill -9 $step $BASHPID' DEBUG\n"
                )
            }
            _ => String::new(),
        };
        script += &format!("(\n{trap}{step}\n) || exit\n");
    }
    let o = std::process::Command::new("bash")
        .args(["-c", &script])
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .output()
        .unwrap();
    let killed = o.status.code() == Some(128 + 9);
    assert!(killed || o.status.success(), "{script}: {o:?}");
    killed
}

/// STEPS, stopped at every point there is, each time from the tree that
/// FRESH makes (in the last step also from what a stop before it left), and
/// run again from the first: what STATE says at the end is what it says
/// after a run without a stop, and nothing is left in RUN.  Run once more,
/// after they ended, they change nothing.
fn stopped_anywhere_and_run_again(
    name: &str,
    steps: &[String],
    bin: &str,
    run: &std::path::Path,
    fresh: &dyn Fn(),
    state: &dyn Fn() -> String,
) {
    let anew = || {
        let _ = std::fs::remove_dir_all(run);
        std::fs::create_dir_all(run).unwrap();
        fresh();
    };
    let whole = || {
        assert!(!run_steps(steps, bin, None));
        state()
    };
    anew();
    let right = whole();
    assert_eq!(whole(), right, "{name}: run again after its end");
    let last = steps.len() - 1;
    for again in [false, true] {
        for i in if again { last } else { 0 }..=last {
            for n in 0.. {
                anew();
                if again {
                    assert!(run_steps(steps, bin, Some((last, 0))));
                }
                if !run_steps(steps, bin, Some((i, n))) {
                    assert!(n > 0, "{name}: {}", steps[i]);
                    break;
                }
                assert_eq!(
                    whole(),
                    right,
                    "{name}: step {i} stopped after {n} commands ({again})"
                );
            }
        }
    }
    assert_eq!(std::fs::read_dir(run).unwrap().count(), 0, "{name}: left");
}

// cmds2-1 and cmds2-7's fixes (load/unlisted.rs), beyond the audit's tests.

/// A mount of the source's: (target, device, fstype, root, options,
/// `super_options`, subvol).
type SrcMount<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
);

/// `bios_mbr` without vda1's fstab line, with the source's mounts at / and
/// at each of ON as the dump records them, each one a backup source too.
fn bios_mbr_unlisted(on: &[SrcMount<'_>]) -> String {
    let boot = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let mut mounts = vec![r#"{"target": "/", "source": "/dev/vda3", "device": "vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "rw,relatime", "super_options": "rw,subvol=/@rootfs"}"#.to_string()];
    let mut sources = vec![r#"{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "@rootfs"}"#.to_string()];
    for (at, dev, ty, root, o, so, sv) in on {
        mounts.push(format!(
            r#"{{"target": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "{ty}", "root": "{root}", "options": "{o}", "super_options": "{so}"}}"#
        ));
        let sv = sv.map_or_else(|| "null".to_string(), |v| format!("\"{v}\""));
        sources.push(format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "{dev}", "fstype": "{ty}", "source": "/dev/{dev}", "subvol": {sv}}}"#
        ));
    }
    let j = sample::bios_mbr();
    assert!(j.contains(boot) && j.contains(r#""mounts": [],"#));
    j.replace(boot, "").replace(
        r#""mounts": [],"#,
        &format!(
            r#""mounts": [{}], "backup_sources": [{}],"#,
            mounts.join(", "),
            sources.join(", ")
        ),
    )
}

/// holt/tests/corpus/GUEST/src.json.
fn zfs_corpus_json(guest: &str) -> Value {
    crate::json::parse(
        &std::fs::read_to_string(format!(
            "{}/tests/corpus/{guest}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
    .unwrap()
}

/// vda2's content as `bios_mbr` has it (its swap), and its fstab line.
const BIOS_SWAP: &str = r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;

const BIOS_SWAP_FSTAB: &str = r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#;

const DATA_UUID: &str = "da7ada7a-0000-4000-8000-000000000002";

/// `from` replaced in `t`, which must have it.
fn swapped(t: &str, from: &str, to: &str) -> String {
    assert!(t.contains(from), "the sample changed, no {from}");
    t.replacen(from, to, 1)
}

/// A crypttab of one line, for the LUKS2 container on `under`.
fn data_crypttab(under: &str, key: Option<&str>, options: &[&str]) -> String {
    let key = key.map_or("null".into(), |k| format!("\"{k}\""));
    let options: Vec<String> = options.iter().map(|o| format!("\"{o}\"")).collect();
    format!(
        r#""crypttab": [{{"name": "data", "device": "UUID={DATA_UUID}", "key_file": {key}, "options": [{}], "resolves_to": "{under}"}}]"#,
        options.join(", ")
    )
}

/// A LUKS2 container's content, `header` its further fields, each after a
/// comma.
fn data_content(header: &str) -> String {
    format!(
        r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{DATA_UUID}", "label": null, "version": "2"{header}}}"#
    )
}

/// `bios_mbr` with vda2, its swap, a LUKS2 data container instead: open as
/// `data`, its ext4 on dm-0 at /srv, its crypttab line's key field `key`.
fn data_luks(header: &str, key: Option<&str>, options: &[&str]) -> String {
    let t = swapped(
        &sample::bios_mbr(),
        BIOS_SWAP,
        &format!(r#""size_bytes": 1999634432, {}"#, data_content(header)),
    );
    let t = swapped(
        &t,
        r#""dm_devices": []"#,
        r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": [],
            "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 484096, "size_bytes": 1982857216, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 400000, "features": ["has_journal", "extent", "64bit"]},
            "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}]"#,
    );
    let t = swapped(
        &t,
        BIOS_SWAP_FSTAB,
        r#",
      {"spec": "/dev/mapper/data", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "dm-0"}"#,
    );
    swapped(
        &t,
        r#""crypttab": null"#,
        &data_crypttab("vda2", key, options),
    )
}

fn built_pairs(json: &str, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: pairs
            .iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// Every step of every stage, as the text plan has them (the whys too).
fn every_step(b: &Built) -> String {
    b.stages.iter().map(|(_, c)| text(c)).collect()
}

/// The commands alone: `every_step` without its comment lines.
fn every_command(b: &Built) -> String {
    every_step(b)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The commands that set a passphrase typed at the terminal on `dev`: a
/// luksFormat with no --key-file, or a luksAddKey naming the device alone
/// after its options.
fn typed_keyslots<'a>(b: &'a Built, dev: &str) -> Vec<&'a Cmd> {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .filter(|c| {
            let a = &c.argv;
            if a.len() < 3 || a[0] != "cryptsetup" || a.last().is_none_or(|l| l != dev) {
                return false;
            }
            let keyed = a.iter().any(|x| x.starts_with("--key-file="));
            (a[1] == "luksFormat" && !keyed)
                || (a[1] == "luksAddKey" && a[2..a.len() - 1].iter().all(|x| x.starts_with("--")))
        })
        .collect()
}

const ARGON2_SLOT0: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": 4, "kdf_memory": 1048576, "kdf_cpus": 4}"#;

/// A LUKS2 root (holding /boot) with keyslots SLOTS, crypttab's key file
/// KEY (or none: a typed passphrase).  GRUB: the version of the source's
/// grub2-common ("" for none recorded), with GRUB_ENABLE_CRYPTODISK=y; None
/// when GRUB doesn't read /boot through it.
fn grub_luks_layout(slots: &str, key: Option<&str>, grub: Option<&str>) -> String {
    let t = swapped(
        &sample::luks_keyfile(),
        r#""label": null, "version": "2"}, "x""#,
        &format!(r#""label": null, "version": "2", "keyslots": [{slots}], "tokens": []}}, "x""#),
    );
    // / holds /boot: no file system of its own for it.
    let t = swapped(
        &t,
        r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
        "",
    );
    let t = swapped(
        &t,
        r#""mounts": []"#,
        r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
    );
    let t = match key {
        Some(_) => t,
        None => swapped(
            &t,
            r#""key_file": "/etc/keys/root.key""#,
            r#""key_file": null"#,
        ),
    };
    let packages = match grub {
        None => return t,
        Some("") => String::new(),
        Some(v) => format!(r#""packages": {{"grub2-common": "{v}"}}, "#),
    };
    swapped(
        &t,
        r#""grub": {"debconf""#,
        &format!(
            r#"{packages}"grub": {{"default_grub": {{"GRUB_ENABLE_CRYPTODISK": "y"}}, "debconf""#
        ),
    )
}

/// GRUB's versions: Debian 13's, which opens PBKDF2 keyslots only, and
/// Ubuntu 26.04's, which opens argon2 ones too.
const GRUB_212: Option<&str> = Some("2.12-9+deb13u4");

const PBKDF2_SLOT1: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 2000000}"#;

/// The one command that sets a typed passphrase on the test root's
/// container (`typed_keyslots`).
fn root_passphrase(b: &Built) -> String {
    let c = typed_keyslots(b, "/dev/vdb3");
    assert_eq!(c.len(), 1, "{}", every_command(b));
    c[0].shell()
}

/// The LuksPbkdf notes of B.
fn pbkdf_notes(b: &Built) -> Vec<String> {
    b.coded_notes()
        .iter()
        .filter(|n| n.code == NoteCode::LuksPbkdf)
        .map(|n| n.text.clone())
        .collect()
}

/// The luksFormat of the LUKS container on /dev/vdb2, as argv words.
fn luks_format_of(b: &Built) -> Vec<String> {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .find(|c| c.argv.get(1).is_some_and(|a| a == "luksFormat"))
        .map(|c| c.argv.clone())
        .unwrap_or_default()
}

/// The boot stage's scripts that add a keyslot.
fn boot_key_adds(b: &Built) -> Vec<String> {
    b.stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.first().is_some_and(|a| a == "sh"))
        .filter_map(|c| c.argv.last())
        .filter(|s| s.contains("luksAddKey"))
        .cloned()
        .collect()
}

/// The corpus dump of GUEST.
fn corpus_dump(guest: &str) -> Value {
    let path = format!(
        "{}/tests/corpus/{guest}/src.json",
        env!("CARGO_MANIFEST_DIR")
    );
    crate::json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The content of the partition NAME in the dump V, to change.
fn partition_content<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v.at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter_map(|d| d.get_mut("partitions").and_then(Value::as_array_mut))
        .flatten()
        .find(|p| p.get_str("name") == Some(name))
        .and_then(|p| p.get_mut("content"))
        .unwrap_or_else(|| panic!("the corpus changed, no {name}"))
}

/// Whether a problem or a note of B holds `said`.
fn told(b: &Built, said: impl Fn(&str) -> bool) -> bool {
    b.problems.iter().chain(&b.notes).any(|m| said(m))
}

/// What `data_luks` takes for a LUKS2 header whose JSON area the dump
/// couldn't read: the binary header's fields and why (probe/luks.rs).
const LUKS2_UNREAD: &str = r#", "header_size": 16384, "sequence_id": 7, "subsystem": "tagged", "checksum_algorithm": "sha256", "json_error": "unexpected character at 0", "secondary_header": true"#;

fn unread_opts(extra: &[&str]) -> Options {
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    match crate::load::parse_args(&a).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    }
}

/// `zpool status -j`'s leaf for partition 3 of disk D.
fn leaf3(d: &str) -> String {
    format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
}

/// The dump of corpus freebsd15 (ZFS root) with MORE: what is mounted where,
/// and datasets like its zroot/home but for some fields.
fn freebsd_zfs_with(
    mounts: &[(&str, &str)],
    datasets: &[(&str, &[(&str, &str)], &[(&str, &str)])],
) -> Value {
    let mut v = corpus_value("freebsd15");
    let all = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap();
    let home = all
        .iter()
        .find(|d| s(d, "name").as_deref() == Some("zroot/home"))
        .unwrap()
        .clone();
    for (name, fields, props) in datasets {
        let mut d = home.clone();
        d.put("name", *name);
        for (k, x) in *fields {
            d.put(
                k,
                x.parse::<u64>()
                    .map_or_else(|_| Value::from(*x), Value::UInt),
            );
        }
        let mut own = crate::json::Obj::new();
        for (k, x) in *props {
            own.put(
                k,
                crate::json::Obj::new()
                    .set("value", *x)
                    .set("source", "local"),
            );
        }
        d.put("properties", own);
        all.push(d);
    }
    let ms = at_mut(&mut v, &["storage", "mounts"])
        .as_array_mut()
        .unwrap();
    for (at, ds) in mounts {
        ms.push(
            crate::json::Obj::new()
                .set("target", *at)
                .set("source", *ds)
                .set("fstype", "zfs")
                .set("options", "rw")
                .build(),
        );
    }
    v
}

fn freebsd_plan(v: &Value) -> Built {
    let a = ["l.json", "--repo", "/r", "--password-file", "/p"].map(str::to_string);
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vtbd0".into(), "vtbd4".into())],
        ..Mapping::default()
    };
    build(&Layout::from_json(v.clone()).unwrap(), &o, &m)
}

fn words(b: &Built, stage: Stage) -> String {
    b.stage(stage)
        .iter()
        .map(|c| c.argv.join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}
