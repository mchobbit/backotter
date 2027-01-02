//! Plans of a dump, and how the tests read them.

use super::dumps::{Dump, add_fstab, btrfs_line, json, set, subvolume, with_subvolumes};
use crate::json::Value;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::Names;
use crate::load::commands::{Builder, Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, Stage, parse_args};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// `bko-holt load l.json ARGS`'s options.
pub(super) fn options(args: &[&str]) -> Options {
    // autorewritten
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    match parse_args(&args) {
        Ok(Parsed::Run(options)) => options,
        _ => panic!("{args:?} isn't a run"),
    }
}

/// The disks PAIRS, each the source's name and the target's, mapped.
pub(super) fn mapping(pairs: &[(&str, &str)]) -> Mapping {
    Mapping {
        pairs: owned(pairs),
        ..Mapping::default()
    }
}

/// PAIRS as `Mapping` has them.
pub(super) fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = pairs.iter();
    pairs.map(|(a, b)| ((*a).into(), (*b).into())).collect()
}

/// The plan of `load DUMP ARGS` with the disk vda on vdb.
pub(crate) fn built_from(dump: &(impl Dump + ?Sized), args: &[&str]) -> Built {
    built_on(dump, &[("vda", "vdb")], args)
}

/// The plan of `load DUMP ARGS` with the disks PAIRS mapped.
pub(super) fn built_on(
    dump: &(impl Dump + ?Sized),
    pairs: &[(&str, &str)],
    args: &[&str],
) -> Built {
    build(&dump.layout(), &options(args), &mapping(pairs))
}

/// The plan of the sample `bios_mbr`.
pub(super) fn built(args: &[&str]) -> Built {
    built_from(&sample::bios_mbr(), args)
}

/// The plan of a FreeBSD dump on its second disk, from a repository.
pub(super) fn freebsd_plan(v: &Value) -> Built {
    built_on(
        v,
        &[("vtbd0", "vtbd4")],
        &["--repo", "/r", "--password-file", "/p"],
    )
}

/// The plan of `bios_mbr` with SUBS in its btrfs (ID, path, and the ID of the
/// one it is a snapshot of, or 0), / on ROOT, and @/.snapshots, if it is one
/// of them, at /.snapshots.
pub(super) fn subvolume_plan(subs: &[(u64, String, u64)], root: &str, args: &[&str]) -> Built {
    // autorewritten
    let list = subs.iter();
    let list: Vec<String> = list
        .map(|(id, path, of)| subvolume(*id, path, *of, false))
        .collect();
    let mut v = with_subvolumes(&list);
    let root = format!("defaults,subvol={root}");
    set(&mut v, "storage.fstab.0.options", root);
    if subs.iter().any(|(_, path, _)| path == "@/.snapshots") {
        let snapshots = btrfs_line("/.snapshots", "defaults,subvol=@/.snapshots");
        add_fstab(&mut v, [snapshots]);
    }
    let b = built_from(&v, args);
    assert_empty!(b.problems);
    b
}

/// A builder of LAYOUT's plan with nothing in it yet, for the tests of one of
/// its steps alone.
pub(super) fn builder<'a>(
    layout: &'a Layout,
    opts: &'a Options,
    mapping: &'a Mapping,
) -> Builder<'a> {
    // autorewritten
    Builder {
        layout,
        dumped: layout,
        opts,
        names: Names {
            layout,
            mapping,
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
        short: BTreeSet::new(),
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
        left_blank: vec![],
        unseen: vec![],
        bare_groups: vec![],
        refused_groups: BTreeSet::new(),
        unmounted: vec![],
        left_empty_paths: vec![],
        restore_options: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    }
}

/// Assemble's steps for volume group VG on a BIOS sample's plan: close's
/// steps (argv joined) and assemble's own.
pub(super) fn vg_plan(vg: &Value) -> (Vec<String>, Vec<Cmd>) {
    vg_plan_fitted(vg, &[])
}

/// `vg_plan` where the fit changed the groups FITTED.
pub(super) fn vg_plan_fitted(vg: &Value, fitted: &[&str]) -> (Vec<String>, Vec<Cmd>) {
    // autorewritten
    let (layout, options) = (json(&sample::bios_mbr()).layout(), options(&[]));
    let mapping = Mapping {
        fitted_vgs: fitted.iter().map(ToString::to_string).collect(),
        ..Mapping::default()
    };
    let mut b = builder(&layout, &options, &mapping);
    let mut out = vec![];
    b.vg(vg, &mut out);
    assert_empty!(b.problems);
    let closers = b.closers.iter().map(|c| c.argv.join(" ")).collect();
    (closers, out)
}

// What a plan says.

/// CMDS as the text plan has them, the whys as comments.
pub(super) fn text(cmds: &[Cmd]) -> String {
    cmds.iter().map(Cmd::shell).collect()
}

/// The first line of TEXT that has PART.
#[track_caller]
pub(super) fn line_of<'a>(text: &'a str, part: &str) -> &'a str {
    let line = text.lines().find(|l| l.contains(part));
    line.unwrap_or_else(|| panic!("no {part:?} in:\n{text}"))
}

/// Every step of every stage, as `text`.
pub(super) fn every_step(b: &Built) -> String {
    b.stages.iter().map(|(_, cmds)| text(cmds)).collect()
}

/// The boot stage's steps, as `text`.
pub(super) fn boot_text(b: &Built) -> String {
    text(b.stage(Stage::Boot))
}

/// The commands alone: `every_step` without its comment lines.
pub(super) fn every_command(b: &Built) -> String {
    let all = every_step(b);
    let commands = all.lines().filter(|l| !l.starts_with('#'));
    commands.flat_map(|l| [l, "\n"]).collect()
}

/// The arguments of each of STAGE's steps, unquoted, with a space between.
pub(super) fn steps(b: &Built, stage: Stage) -> Vec<String> {
    b.stage(stage).iter().map(|c| c.argv.join(" ")).collect()
}

/// `steps`, a step to a line.
pub(super) fn words(b: &Built, stage: Stage) -> String {
    steps(b, stage).join("\n")
}

/// Whether a problem or a note of B is what SAID looks for.
pub(super) fn told(b: &Built, said: impl Fn(&str) -> bool) -> bool {
    b.problems.iter().chain(&b.notes).any(|m| said(m))
}

/// The notes that begin with START.
pub(super) fn notes_of(b: &Built, start: &str) -> Vec<String> {
    let notes = b.notes.iter().filter(|n| n.starts_with(start));
    notes.cloned().collect()
}

/// The `LuksPbkdf` notes of B.
pub(super) fn pbkdf_notes(b: &Built) -> Vec<String> {
    let notes = notes_with(b, NoteCode::LuksPbkdf);
    notes.into_iter().map(|n| n.text).collect()
}

/// B's coded notes with CODE.
pub(super) fn notes_with(b: &Built, code: NoteCode) -> Vec<Note> {
    let mut notes = b.coded_notes().0;
    notes.retain(|n| n.code == code);
    notes
}

/// B's coded problems with CODE.
pub(super) fn problems_with(b: &Built, code: ProblemCode) -> Vec<Problem> {
    let mut problems = b.coded_problems().0;
    problems.retain(|p| p.code == code);
    problems
}

/// The one --bootloader-id of B's grub-install (--removable's step tries
/// several commands).
pub(super) fn id_written(b: &Built) -> String {
    let boot = boot_text(b);
    let ids = boot.split("--bootloader-id=").skip(1);
    let ids: BTreeSet<&str> = ids.filter_map(|x| x.split_whitespace().next()).collect();
    assert_eq!(ids.len(), 1, "{ids:?} in {boot}");
    ids.into_iter().collect()
}

// The keyslots a plan makes.

fn every_cmd(b: &Built) -> impl Iterator<Item = &Cmd> {
    b.stages.iter().flat_map(|(_, cmds)| cmds)
}

/// The commands that set a passphrase typed at the terminal on DEV: a
/// luksFormat with no --key-file, or a luksAddKey naming the device alone
/// after its options.
pub(super) fn typed_keyslots<'a>(b: &'a Built, dev: &str) -> Vec<&'a Cmd> {
    // autorewritten
    let is_typed = |c: &&Cmd| {
        let [tool, command, options @ .., last] = &c.argv[..] else {
            return false;
        };
        let keyed = options.iter().any(|o| o.starts_with("--key-file="));
        let sets = match command.as_str() {
            "luksFormat" => !keyed,
            "luksAddKey" => options.iter().all(|o| o.starts_with("--")),
            _ => false,
        };
        tool == "cryptsetup" && last == dev && sets
    };
    every_cmd(b).filter(is_typed).collect()
}

/// The one command that sets a typed passphrase on the test root's
/// container (`typed_keyslots`).
#[track_caller]
pub(super) fn root_passphrase(b: &Built) -> String {
    let typed = typed_keyslots(b, "/dev/vdb3");
    assert_eq!(typed.len(), 1, "{}", every_command(b));
    typed[0].shell()
}

/// The arguments of the plan's first luksFormat.
pub(super) fn luks_format_of(b: &Built) -> Vec<String> {
    let format = every_cmd(b).find(|c| c.argv.get(1).is_some_and(|a| a == "luksFormat"));
    format.map(|c| c.argv.clone()).unwrap_or_default()
}

/// The boot stage's scripts that add a keyslot.
pub(super) fn boot_key_adds(b: &Built) -> Vec<String> {
    // autorewritten
    let scripts = b
        .stage(Stage::Boot)
        .iter()
        .filter_map(|c| match &c.argv[..] {
            [sh, .., script] if sh == "sh" => Some(script),
            _ => None,
        });
    let adds = scripts.filter(|script| script.contains("luksAddKey"));
    adds.cloned().collect()
}

/// The first step of STAGE whose command starts with WORDS.
#[track_caller]
pub(super) fn step_of<'a>(b: &'a Built, stage: Stage, words: &[&str]) -> &'a Cmd {
    let mut steps = b.stage(stage).iter();
    let starts =
        |c: &&Cmd| c.argv.len() >= words.len() && c.argv.iter().zip(words).all(|(a, w)| a == w);
    steps
        .find(starts)
        .unwrap_or_else(|| panic!("no {words:?} in:\n{}", text(b.stage(stage))))
}

/// The `mount` command of B's mount stage for the source's PATH.
pub(super) fn mount_of<'a>(b: &'a Built, path: &str) -> &'a Cmd {
    let on = format!("/mnt/bko-target{}", path.trim_end_matches('/'));
    let mut mounts = b.stage(Stage::Mount).iter();
    mounts
        .find(|c| c.argv[0] == "mount" && c.argv.last() == Some(&on))
        .unwrap_or_else(|| panic!("nothing is mounted at {on}"))
}

/// The texts of B's coded problems of the kind WHAT.
pub(super) fn problems_of(b: &Built, what: &str) -> Vec<String> {
    let mut problems = b.coded_problems();
    problems.retain(|p| p.str_field("what") == Some(what));
    problems.into_iter().map(|p| p.text).collect()
}
