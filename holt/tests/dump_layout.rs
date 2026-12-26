//! `bko_holt::dump_layout` (bko-backup's dump, in-process) against
//! `bko-holt dump` (the binary) on the same sysroots: the same bytes, or the
//! same refusal (exit status, message, usage, report hint).
//!
//! What it shows: that the binary hands each flag to `dump_layout` as the
//! matching `DumpRequest` field, and prints its refusals as before.  The
//! fixture is made so that each flag tried changes the layout
//! (`--keyboard-desktop` a user's desktop layout, `--only-disk` a second
//! disk left out), so a flag dropped on either side fails here.  It does
//! not by itself show that `bko-holt dump`'s output is what it was before
//! BB0: the binary calls `dump_layout` too.  For that, set BKO_HOLT_BIN to
//! an older `bko-holt` (BB0's check ran it against the binary before it);
//! the layout's own contents are tested where they are made.
//!
//! One test in this file on purpose: it sets `SOURCE_DATE_EPOCH` in this
//! process, so that both sides stamp the same time, and nothing else may run
//! beside it.

use bko_holt::testutil::Tree;
use bko_holt::{DumpRequest, dump_layout};
use std::process::Command;

const EPOCH: &str = "1793828645";

/// `bko-holt dump ARGS` and `dump_layout(REQ)` agree.
fn same(args: &[&str], req: &DumpRequest) {
    let exe = std::env::var("BKO_HOLT_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string());
    let o = Command::new(exe)
        .arg("dump")
        .args(args)
        .env("SOURCE_DATE_EPOCH", EPOCH)
        .output()
        .unwrap();
    let out = String::from_utf8(o.stdout).unwrap();
    let err = String::from_utf8(o.stderr).unwrap();
    match dump_layout(req) {
        Ok(text) => {
            assert_eq!(o.status.code(), Some(0), "{args:?}: {err}");
            assert!(!text.is_empty());
            assert!(out == text, "{args:?}: the bytes differ");
        }
        Err(e) => {
            assert_eq!(o.status.code(), Some(i32::from(e.code)), "{args:?}: {err}");
            assert!(out.is_empty(), "{args:?}: {out}");
            let first = format!("bko-holt dump: {}\n", e.message);
            let rest = err
                .strip_prefix(&first)
                .unwrap_or_else(|| panic!("{args:?}: {e:?} vs {err:?}"));
            let hint = "bko-holt: if this looks like a bug in BackOtter, `bko-holt report-bug`";
            if e.usage {
                assert!(
                    rest.starts_with("\nUsage: bko-holt dump "),
                    "{args:?}: {rest}"
                );
            } else if e.report_hint {
                assert!(rest.starts_with(hint), "{args:?}: {rest}");
            } else {
                assert_eq!(rest, "", "{args:?}");
            }
            assert_eq!(rest.contains(hint), e.report_hint, "{args:?}: {rest}");
        }
    }
}

#[test]
fn dump_layout_is_bko_holt_dump() {
    // SAFETY: this file's only test sets it before it runs anything, and the
    // harness reads no environment variable after the tests have started;
    // dump_layout's timestamp() reads it, as the binary's does.
    unsafe { std::env::set_var("SOURCE_DATE_EPOCH", EPOCH) };

    let t = Tree::new("dl-cli-sysroot");
    // Two disks, and a user whose KDE layout --keyboard-desktop reads.
    t.debian13()
        .disk("vda", "254:0", &vec![0u8; 1 << 20], 512)
        .disk("vdb", "254:16", &vec![0u8; 1 << 20], 512)
        .file(
            "/etc/passwd",
            "root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/bash\n",
        )
        .file(
            "/home/alice/.config/kxkbrc",
            "[Layout]\nLayoutList=de\nUse=true\n",
        );
    let root = t.root().to_str().unwrap();
    let req = DumpRequest {
        sysroot: Some(root.to_string()),
        ..DumpRequest::default()
    };
    // A layout, indented and compact, with the keyboard flag, one disk kept;
    // each flag changes it.
    let text = dump_layout(&req).unwrap();
    assert!(text.starts_with("{\n  \"format\": \"bko-holt\",\n"));
    assert!(text.contains("\"vda\"") && text.contains("\"vdb\""), "{text}");
    assert!(!text.contains("kxkbrc"), "{text}");
    let kb = dump_layout(&DumpRequest {
        keyboard_desktop: true,
        ..req.clone()
    })
    .unwrap();
    assert!(kb.contains("\"kxkbrc\"") && kb.contains("\"de\""), "{kb}");
    let one = dump_layout(&DumpRequest {
        only: vec!["vda".into()],
        ..req.clone()
    })
    .unwrap();
    assert!(one.contains("\"vda\"") && !one.contains("vdb"), "{one}");
    same(&["--sysroot", root], &req);
    same(
        &["--compact", "--sysroot", root],
        &DumpRequest {
            compact: true,
            ..req.clone()
        },
    );
    same(
        &["--keyboard-desktop", "--sysroot", root],
        &DumpRequest {
            keyboard_desktop: true,
            ..req.clone()
        },
    );
    same(
        &["--only-disk", "vda", "--sysroot", root],
        &DumpRequest {
            only: vec!["vda".into()],
            ..req.clone()
        },
    );
    same(
        &["--only-disk", "vdz", "--sysroot", root],
        &DumpRequest {
            only: vec!["vdz".into()],
            ..req.clone()
        },
    );

    // The refusals.
    let buster = Tree::new("dl-cli-buster");
    buster.file(
        "/etc/os-release",
        "PRETTY_NAME=\"Debian GNU/Linux 10 (buster)\"\nID=debian\nVERSION_ID=\"10\"\n",
    );
    let broot = buster.root().to_str().unwrap();
    same(
        &["--sysroot", broot],
        &DumpRequest {
            sysroot: Some(broot.to_string()),
            ..DumpRequest::default()
        },
    );
    same(
        &["--sysroot", "/no/such/dir"],
        &DumpRequest {
            sysroot: Some("/no/such/dir".into()),
            ..DumpRequest::default()
        },
    );
    same(
        &["--keyboard-desktop", "--disk", "vdb"],
        &DumpRequest {
            keyboard_desktop: true,
            disks: vec!["vdb".into()],
            ..DumpRequest::default()
        },
    );
    same(
        &["--disk", "vdb", "--exclude-disk", "vdc", "--sysroot", root],
        &DumpRequest {
            disks: vec!["vdb".into()],
            exclude: vec!["vdc".into()],
            ..req.clone()
        },
    );
    same(
        &[
            "--disk",
            "vdb",
            "--luks-header-dir",
            "/run/x",
            "--sysroot",
            root,
        ],
        &DumpRequest {
            disks: vec!["vdb".into()],
            luks: bko_holt::luksheader::Options {
                keep: Vec::new(),
                dir: Some("/run/x".into()),
            },
            ..req.clone()
        },
    );
}
