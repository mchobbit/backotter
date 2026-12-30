//! Tests of commands/vg.rs.

use super::{fakes, run_script_in, shells, vg_plan, vg_plan_fitted};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::lvmtext::{vg_metadata, vg_metadata_at};
use crate::load::commands::names::num;
use crate::load::commands::vg::{restore_seqno, seqno_check};

/// The metadata file vgcfgrestore reads is one commit short of the source's
/// seqno for each that follows it in the plan (vgcfgrestore's own, and
/// close's lvchanges), so the restored group comes out at the source's, as
/// the restored /etc/lvm/backup has it.  A group with thin pools keeps the
/// dump's: lvcreate's commits aren't one per command.
#[test]
fn vg_restored_at_the_source_seqno() {
    assert_eq!(restore_seqno(Some(2), 0), 1);
    assert_eq!(restore_seqno(Some(9), 2), 6);
    assert_eq!(restore_seqno(Some(1), 0), 0);
    assert_eq!(restore_seqno(Some(1), 3), 0);
    assert_eq!(restore_seqno(None, 0), 0);
    let written_fitted = |vg: &Value, fitted: &[&str]| {
        let (_, out) = vg_plan_fitted(vg, fitted);
        let w: Vec<&Cmd> = out
            .iter()
            .filter(|c| c.write.as_deref().is_some_and(|f| f.ends_with(".vg")))
            .collect();
        assert_eq!(w.len(), 1, "{out:?}");
        w[0].stdin.clone().unwrap()
    };
    let written = |vg: &Value| written_fitted(vg, &[]);
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device_hint": "/dev/md0", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "creation_host": "h", "creation_time": 1700000000,
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap();
    // vgcfgrestore alone: 2 + 1.
    let t = written(&vg);
    assert!(
        t.starts_with("vg0 {\n\tid = \"AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA\"\n\tseqno = 2\n"),
        "{t}"
    );
    assert_eq!(t, vg_metadata_at(&vg, 2).unwrap());
    // The dump's own view is unchanged.
    assert!(vg_metadata(&vg).unwrap().contains("\tseqno = 3\n"));
    // A read-only LV with ACTIVATION_SKIP: close's two lvchanges, one
    // commit each (0 + 1 + 2), each where `lvs` finds the LV
    // (`lv_flag_closer`), as it does on a load that reaches close.
    let ro_skip = crate::json::parse(&vg.compact().replacen(
        "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[]",
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"]",
        1,
    ))
    .unwrap();
    assert_eq!(
        vg_plan(&ro_skip)
            .0
            .iter()
            .filter(|c| c.starts_with("sh -c lvs ") && c.contains("; lvchange --devicesfile "))
            .count(),
        2
    );
    let t = written(&ro_skip);
    assert!(t.contains("\tseqno = 0\n"), "{t}");
    // Close checks the seqno, after the lvchanges (closers run last
    // first), before vgchange -an; a warning, never a failure.
    let (cl, _) = vg_plan(&ro_skip);
    let check = cl.iter().position(|c| c.contains("vg_seqno")).unwrap();
    assert!(
        cl[check].contains("[ \"$n\" = 3 ] || printf 'warning: "),
        "{cl:?}"
    );
    assert!(
        cl[check].contains(") || { echo 'warning: volume group vg0: vgs failed"),
        "{cl:?}"
    );
    assert!(cl[check].contains("exit 0; }"), "{cl:?}");
    assert!(cl[check].ends_with("; true"), "{cl:?}");
    assert!(
        cl[check].contains("$(vgs --devicesfile '' --devices "),
        "{cl:?}"
    );
    // (The lvchanges each behind `lvs` asking for the LV: `lv_flag_closer`.)
    assert!(
        cl[..check].iter().all(|c| !c.contains("lvchange")),
        "{cl:?}"
    );
    assert!(
        cl[check + 1..]
            .iter()
            .all(|c| c.starts_with("sh -c lvs ") && c.contains("; lvchange --devicesfile ")),
        "{cl:?}"
    );
    let sh = &vg_plan(&vg).0;
    assert!(sh.iter().any(|c| c.contains("[ \"$n\" = 3 ]")), "{sh:?}");
    // A group the fit changed: the dump's seqno, so LVM writes the
    // restored backup (the source's, before the fit) anew; no check.
    let (cl, out) = vg_plan_fitted(&ro_skip, &["vg0"]);
    let w = out.iter().find(|c| c.write.is_some()).unwrap();
    assert_eq!(
        w.stdin.as_deref(),
        Some(vg_metadata(&ro_skip).unwrap().as_str())
    );
    assert!(!cl.iter().any(|c| c.contains("vg_seqno")), "{cl:?}");
    // Another group's fit changes nothing here.
    assert!(written_fitted(&vg, &["vg1"]).contains("\tseqno = 2\n"));
    // Thin pools: the dump's seqno, as before, and no check.
    let thin = crate::probe::lvm::sample::thin_vg();
    let want = num(&thin, "seqno").unwrap();
    let t = written(&thin);
    assert!(t.contains(&format!("\tseqno = {want}\n")), "{t}");
    assert_eq!(t, vg_metadata(&thin).unwrap());
    assert!(!vg_plan(&thin).0.iter().any(|c| c.contains("vg_seqno")));
}

/// Close's seqno check, run by sh with a fake vgs: silent at the source's
/// seqno, a warning (for the terminal: `warns`) at another one or where
/// vgs fails, and exit 0 each time.
#[test]
fn seqno_check_warns_never_fails() {
    let t = crate::testutil::TempDir::new("seqno-check");
    let c = seqno_check("vg0", "/dev/vdb3", 3);
    assert!(c.warns);
    let script = &c.argv[2];
    for (vgs, warn) in [
        ("echo '    3'", None),
        (
            "echo '    4'",
            Some(
                "warning: volume group vg0 is at seqno 4, not the source's 3 (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/vg0 is at 3, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\n",
            ),
        ),
        (
            "echo '  Volume group \"vg0\" not found' >&2; exit 5",
            Some(
                "warning: volume group vg0: vgs failed, so its seqno isn't checked against the source's 3\n",
            ),
        ),
    ] {
        let bin = fakes(
            t.path(),
            &[(
                "vgs",
                format!(
                    "[ \"$*\" = \"--devicesfile  --devices /dev/vdb3 --noheadings -o vg_seqno vg0\" ] || exit 9\n{vgs}"
                ),
            )],
        );
        for sh in shells() {
            let o = run_script_in(&sh, script, &bin, t.path(), &t.path().join("tmp"), None);
            assert_eq!(o.status.code(), Some(0), "{sh:?} {vgs}: {o:?}");
            let err = String::from_utf8_lossy(&o.stderr);
            let err = err
                .lines()
                .filter(|l| l.contains("warning:"))
                .map(|l| format!("{l}\n"))
                .collect::<String>();
            assert_eq!(err, warn.unwrap_or(""), "{sh:?} {vgs}");
            assert!(o.stdout.is_empty(), "{sh:?} {vgs}: {o:?}");
        }
    }
}
