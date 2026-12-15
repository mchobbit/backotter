//! `bko_holt::dump_layout` (bko-backup's dump, in-process) against
//! `bko-holt dump` (the binary) on the same sysroots: the same bytes, or the
//! same refusal (exit status, message, usage, report hint).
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
    t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
    let root = t.root().to_str().unwrap();
    let req = DumpRequest {
        sysroot: Some(root.to_string()),
        ..DumpRequest::default()
    };
    // A layout, indented and compact, with the keyboard flag, one disk kept.
    let text = dump_layout(&req).unwrap();
    assert!(text.starts_with("{\n  \"format\": \"bko-holt\",\n"));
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
