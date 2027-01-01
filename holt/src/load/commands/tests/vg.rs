//! Tests of commands/vg.rs: a volume group's commands, and its seqno.

use super::{
    at_mut, built_from, corpus, err_of, fakes, lv_mut, run_script_in, set, shells, steps, unset,
    vg_plan, vg_plan_fitted, vg0, vg0_read_only,
};
use crate::json::Value;
use crate::load::commands::lvmtext::{vg_metadata, vg_metadata_at};
use crate::load::commands::vg::{restore_seqno, seqno_check};
use crate::load::{RUN_DIR, Stage};
use crate::probe::lvm::sample::thin_vg;
use crate::testutil::TempDir;

/// The whole commands, word for word.
#[test]
fn a_group_is_made_with_the_sources_uuids_and_metadata() {
    // autorewritten
    let mut assemble = steps(&built_from(&corpus("rocky10-lvm"), &[]), Stage::Assemble);
    assemble.retain(|c| !c.is_empty()); // (The metadata file has no words.)
    let (lvm, file) = (
        "--devicesfile  --devices /dev/vdb3",
        format!("{RUN_DIR}/lvm/rl_host-1.vg"),
    );
    assert_eq!(
        assemble,
        [
            format!("mkdir -p -m 700 {RUN_DIR}/lvm"),
            format!(
                "pvcreate {lvm} --uuid bkoLVM-0000-0000-0000-0000-0000-000001 --restorefile {file} /dev/vdb3"
            ),
            format!("vgcfgrestore {lvm} --file {file} rl_host-1"),
            format!("vgchange {lvm} --activate y rl_host-1"),
        ]
    );
}

/// The metadata file that the plan for the group VG writes, where the fit
/// changed the groups FITTED.
#[track_caller]
fn metadata_file(vg: &Value, fitted: &[&str]) -> String {
    let steps = vg_plan_fitted(vg, fitted).1;
    let to_vg = |f: &String| f.ends_with(".vg");
    let mut written = steps.iter().filter(|c| c.write.as_ref().is_some_and(to_vg));
    let text = written.next().unwrap().stdin.clone().unwrap();
    assert_eq!(written.count(), 0);
    text
}

/// The metadata file vgcfgrestore reads is one commit short of the source's
/// seqno for each that follows it in the plan (vgcfgrestore's own, and
/// close's lvchanges), so the restored group comes out at the source's, as
/// the restored /etc/lvm/backup has it.
#[test]
fn vg_restored_at_the_source_seqno() {
    // autorewritten
    let vg = vg0();
    assert_has!(vg_metadata(&vg).unwrap(), "\tseqno = 3\n");
    let start = "vg0 {\n\tid = \"AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA\"\n\tseqno = 2\n";
    let file = metadata_file(&vg, &[]);
    assert!(file.starts_with(start), "{file}");
    assert_eq!(file, vg_metadata_at(&vg, 2).unwrap());

    // Close's two lvchanges (`lv_flag_closer`), one commit each.
    let vg = vg0_read_only();
    let file = metadata_file(&vg, &[]);
    assert_has!(file, "\tseqno = 0\n");
    assert_eq!(file, vg_metadata_at(&vg, 0).unwrap());
    let closers = vg_plan(&vg).0;
    let changes =
        |c: &&String| c.starts_with("sh -c lvs ") && c.contains("; lvchange --devicesfile ");
    assert_eq!(closers.iter().filter(changes).count(), 2, "{closers:#?}");
}

#[test]
fn restore_seqno_is_never_below_0() {
    // autorewritten
    for (seqno, lvchanges, at) in [
        (Some(2), 0, 1),
        (Some(9), 2, 6),
        (Some(1), 0, 0),
        (Some(1), 3, 0),
        (None, 0, 0),
    ] {
        assert_eq!(restore_seqno(seqno, lvchanges), at, "{seqno:?} {lvchanges}");
    }
}

/// Close checks the seqno, after the lvchanges (closers run last first),
/// before vgchange -an; a warning, never a failure.
#[test]
fn close_checks_the_seqno_after_its_lvchanges() {
    // autorewritten
    let closers = vg_plan(&vg0_read_only()).0;
    let is_check = |c: &String| c.contains("vg_seqno");
    let at = closers.iter().position(is_check).unwrap();
    let check = &closers[at];
    assert_order!(
        check,
        [
            "$(vgs --devicesfile '' --devices ",
            ") || { echo 'warning: volume group vg0: vgs failed",
            "exit 0; }",
            "[ \"$n\" = 3 ] || printf 'warning: ",
        ]
    );
    assert!(check.ends_with("; true"), "{check}");
    assert_lacks!(closers[..at], "lvchange");
    for change in &closers[at + 1..] {
        assert_has!(change, "; lvchange --devicesfile ");
    }
    assert_has!(vg_plan(&vg0()).0, "[ \"$n\" = 3 ]");
}

/// A group the fit changed: LVM writes the restored backup (the source's,
/// before the fit) anew.  One with thin pools: lvcreate's commits aren't one
/// per command.
#[test]
fn a_changed_or_thin_group_keeps_the_dumps_seqno_unchecked() {
    // autorewritten
    let fitted = vg0_read_only();
    let thin = thin_vg();
    for (vg, fitted, seqno) in [(&fitted, &["vg0"][..], 3), (&thin, &[], 9)] {
        let file = metadata_file(vg, fitted);
        assert_has!(file, format!("\tseqno = {seqno}\n"));
        assert_eq!(file, vg_metadata(vg).unwrap());
        assert_lacks!(vg_plan_fitted(vg, fitted).0, "vg_seqno");
    }
    // Another group's fit changes nothing here.
    assert_eq!(metadata_file(&vg0(), &["vg1"]), metadata_file(&vg0(), &[]));
}

/// The thin pools and LVs that `vgcfgrestore` can't make, for the group VG.
fn thin_steps(vg: &Value) -> Vec<String> {
    let steps = vg_plan(vg).1.into_iter().map(|c| c.argv.join(" "));
    steps
        .filter(|c| c.starts_with("lvcreate") || c.starts_with("lvchange"))
        .collect()
}

/// Made as the source's were, the pool's flags said either way.
#[test]
fn a_thin_pool_is_made_with_the_sources_geometry_and_flags() {
    // autorewritten
    let mut vg = thin_vg();
    let lvm = "--devicesfile  --devices <>";
    let thin_lvs = [
        format!("lvcreate {lvm} --type thin -V 19456m -n root-a --thinpool root vos-root"),
        format!("lvcreate {lvm} --type thin -V 19456m -n root-b --thinpool root vos-root"),
    ];
    let pool = format!("lvcreate {lvm} --yes --type thin-pool -n root");
    let steps = thin_steps(&vg);
    assert_eq!(
        steps[0],
        format!(
            "{pool} -L 19456m --poolmetadatasize 1024m --chunksize 64k --discards passdown --zero y --poolmetadataspare y vos-root"
        )
    );
    assert_eq!(steps[1..], thin_lvs);

    let lvs = at_mut(&mut vg, "logical_volumes").as_array_mut().unwrap();
    lvs.retain(|lv| lv.get_str("name") != Some("lvol0_pmspare"));
    let striped = lv_mut(&mut vg, "root_tdata");
    set(striped, "segments.0.stripe_count", 2u64);
    set(striped, "segments.0.stripe_size", 128u64);
    let root = lv_mut(&mut vg, "root");
    unset(root, "segments.0.zero_new_blocks");
    set(
        root,
        "status",
        vec!["READ", "WRITE", "VISIBLE", "ERROR_WHEN_FULL"],
    );
    let steps = thin_steps(&vg);
    assert_eq!(
        steps[0],
        format!(
            "{pool} -L 19456m --poolmetadatasize 1024m -i 2 -I 64k --chunksize 64k --discards passdown --zero n --poolmetadataspare n vos-root"
        )
    );
    let when_full = format!("lvchange {lvm} --errorwhenfull y vos-root/root");
    assert_eq!(steps[1], when_full);
    assert_eq!(steps[2..], thin_lvs);
}

/// lvcreate doesn't take --setautoactivation for them.
#[test]
fn a_thin_lv_is_made_with_its_tags_and_then_without_autoactivation() {
    // autorewritten
    let mut vg = thin_vg();
    let a = lv_mut(&mut vg, "root-a");
    set(a, "tags", vec!["one", "two"]);
    set(
        a,
        "status",
        vec!["READ", "WRITE", "VISIBLE", "NOAUTOACTIVATE"],
    );
    let lvm = "--devicesfile  --devices <>";
    assert_eq!(
        thin_steps(&vg)[1..3],
        [
            format!(
                "lvcreate {lvm} --type thin -V 19456m -n root-a --thinpool root --addtag one --addtag two vos-root"
            ),
            format!("lvchange {lvm} --setautoactivation n vos-root/root-a"),
        ]
    );
}

/// Close's seqno check, run by sh with a fake vgs: silent at the source's
/// seqno, a warning (for the terminal: `warns`) at another one or where
/// vgs fails, and exit 0 each time.
#[test]
fn seqno_check_warns_never_fails() {
    // autorewritten
    let t = TempDir::new("seqno-check");
    let check = seqno_check("vg0", "/dev/vdb3", 3);
    assert!(check.warns);
    for (vgs, warning) in [
        ("echo '    3'", ""),
        (
            "echo '    4'",
            "warning: volume group vg0 is at seqno 4, not the source's 3 (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/vg0 is at 3, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\n",
        ),
        (
            "echo '  Volume group \"vg0\" not found' >&2; exit 5",
            "warning: volume group vg0: vgs failed, so its seqno isn't checked against the source's 3\n",
        ),
    ] {
        let vgs = format!(
            "[ \"$*\" = \"--devicesfile  --devices /dev/vdb3 --noheadings -o vg_seqno vg0\" ] || exit 9\n{vgs}"
        );
        let bin = fakes(t.path(), &[("vgs", vgs.clone())]);
        for sh in shells() {
            let tmp = t.path().join("tmp");
            let o = run_script_in(&sh, &check.argv[2], &bin, t.path(), &tmp, None);
            assert_ran!(o, "{sh:?} {vgs}");
            assert_empty!(o.stdout, "{sh:?} {vgs}");
            let err = err_of(&o);
            let warnings = err.lines().filter(|l| l.contains("warning:"));
            let warnings: String = warnings.map(|l| format!("{l}\n")).collect();
            assert_eq!(warnings, warning, "{sh:?} {vgs}");
        }
    }
}
