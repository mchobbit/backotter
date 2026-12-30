//! Tests of commands/close.rs.

use super::{
    add_disk_like, at_mut, built, built_from, built_on, corpus_json, corpus_value, fakes,
    freebsd_plan, freebsd_zfs_with, run_script, run_script_in, shells, text, zfsmirror_built,
};
use crate::load::Stage;
use crate::load::commands::atimes::assert_atimes_by_bash;
use crate::load::commands::build;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::Layout;
use crate::load::target::Mapping;

#[test]
fn mount_restore_boot_close() {
    let b = built(&["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    let m = text(b.stage(Stage::Mount));
    let root = m
        .find("mount -t btrfs -o subvol=@rootfs /dev/vdb3 /mnt/bko-target\n")
        .expect(&m);
    let boot = m
        .find("mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/boot\n")
        .expect(&m);
    assert!(root < boot);
    assert!(!m.contains("swap"));
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains(&format!("RUSTIC_STRICT_EXIT=true rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n", crate::load::archprofile::path())), "{r}");
    // An sftp repository (crate::sftp): rustic-bko's opendal:sftp, the
    // address and the key in the restore's variables.
    let sb = built(&[
        "--repo",
        "sftp://bko@nas.local:2222/srv/bko/l",
        "--password-file",
        "/run/pw",
        "--ssh-key",
        "/run/k",
    ]);
    let sr = text(sb.stage(Stage::Restore));
    assert!(sr.contains(&format!("RUSTIC_STRICT_EXIT=true OPENDAL_ENDPOINT=ssh://nas.local:2222 OPENDAL_ROOT=/srv/bko/l OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=bko OPENDAL_KEY=/run/k rustic-bko -P {} --repository opendal:sftp --password-file /run/pw --no-progress restore ", crate::load::archprofile::path())), "{sr}");
    // --repo-file (crate::repofile): no repository in any argument or
    // script, the file's path in the variables of every archiver step and
    // of no other; else the restore is --repo's.
    let fb = built(&["--repo-file", "/run/url", "--password-file", "/run/pw"]);
    let fc = fb.stage(Stage::Restore);
    let fr = text(fc);
    assert!(
        !fr.contains("--repository") && !fr.contains("rest:"),
        "{fr}"
    );
    assert_eq!(
        fr.replace("BKO_REPO_FILE=/run/url ", ""),
        r.replace("--repository /srv/repo ", "").replace(
            "of /srv/repo,",
            &format!("of {},", crate::repofile::STANDS_FOR)
        )
    );
    assert!(fr.contains(&format!("RUSTIC_STRICT_EXIT=true BKO_REPO_FILE=/run/url rustic-bko -P {} --password-file /run/pw --no-progress restore ", crate::load::archprofile::path())), "{fr}");
    for c in fc {
        let named = c
            .env
            .contains(&("BKO_REPO_FILE".to_string(), "/run/url".to_string()));
        assert_eq!(named, c.archiver, "{}", c.shell());
    }
    // The archiver's thread cap (archcap.rs): its variables in every
    // archiver step's, after the sftp ones; none without it, nor with 0.
    assert!(
        !r.contains("BKO_ARCHIVER_THREADS") && !r.contains("GOMAXPROCS"),
        "{r}"
    );
    let cb = built(&[
        "--repo",
        "/srv/repo",
        "--password-file",
        "/run/pw",
        "--archiver-threads",
        "2",
    ]);
    let cr = text(cb.stage(Stage::Restore));
    assert!(cr.contains(&format!("RUSTIC_STRICT_EXIT=true BKO_ARCHIVER_THREADS=2 GOMAXPROCS=2 RAYON_NUM_THREADS=2 rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id ", crate::load::archprofile::path())), "{cr}");
    let rc = cb.stage(Stage::Restore);
    let archivers: Vec<_> = rc.iter().filter(|c| c.archiver).collect();
    assert!(!archivers.is_empty());
    for c in archivers {
        assert_eq!(
            crate::load::archcap::of_env(&c.env),
            Some(2),
            "{}",
            c.shell()
        );
    }
    assert!(
        rc.iter()
            .filter(|c| !c.archiver)
            .all(|c| crate::load::archcap::of_env(&c.env).is_none())
    );
    let zero = built(&[
        "--repo",
        "/srv/repo",
        "--password-file",
        "/run/pw",
        "--archiver-threads",
        "0",
    ]);
    assert_eq!(text(zero.stage(Stage::Restore)), r);
    let scb = built(&[
        "--repo",
        "sftp://bko@nas.local:2222/srv/bko/l",
        "--password-file",
        "/run/pw",
        "--ssh-key",
        "/run/k",
        "--archiver-threads",
        "1",
    ]);
    let scr = text(scb.stage(Stage::Restore));
    assert!(scr.contains(" OPENDAL_KEY=/run/k BKO_ARCHIVER_THREADS=1 GOMAXPROCS=1 RAYON_NUM_THREADS=1 rustic-bko -P "), "{scr}");
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(bt.contains("chroot /mnt/bko-target update-initramfs -u -k all\n"));
    assert_atimes_by_bash(&r);
    assert_atimes_by_bash(&bt);
    let before = bt.find("atimes.before").expect(&bt);
    assert!(before < bt.find("update-initramfs").unwrap());
    assert!(
        bt.contains("gzip -dc /run/bko-holt/atimes.before.gz | LC_ALL=C comm -z -23 - <(")
            && bt.contains(" atimes-back'\n")
            && !bt.contains("> /run/bko-holt/atimes.after"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n"),
        "{bt}"
    );
    // The tree's umount --recursive, unless nothing is mounted there.
    let cl = text(b.stage(Stage::Close));
    let first = cl.lines().find(|l| !l.starts_with('#')).unwrap_or_default();
    assert!(
        first.starts_with("sh -c 'if mountpoint -q /mnt/bko-target; then umount --recursive /mnt/bko-target; else ")
            && first.ends_with(" umount-tree /mnt/bko-target; fi'"),
        "{cl}"
    );
    let none = built(&[]);
    assert!(text(none.stage(Stage::Restore)).contains("no --repo"));
}

/// Ubuntu Core mounts nothing at the target itself, only under
/// run/mnt: close takes those off with umount-tree, not `umount
/// --recursive` of the target (which fails, "not mounted").
#[test]
fn close_without_a_root_mount() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/uc24/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    assert!(
        !b.mount_points.iter().any(|p| p == "/mnt/bko-target")
            && b.mount_points
                .iter()
                .any(|p| p == "/mnt/bko-target/run/mnt/data"),
        "{:?}",
        b.mount_points
    );
    let c = text(b.stage(Stage::Close));
    let first = c
        .lines()
        .find(|l| !l.starts_with('#') && !l.is_empty())
        .unwrap();
    assert!(first.ends_with(" umount-tree /mnt/bko-target"), "{c}");
    assert!(!c.contains("umount --recursive /mnt/bko-target\n"), "{c}");
}

/// Close's other-namespaces script over a fake /proc, as on an ImgTest2
/// ubuntu24+img close (2026-12-15): the first process found in udevd's
/// namespace was a udev worker, gone before nsenter opened its
/// namespace; the namespace must still be done, by the next process in
/// it (udevd itself), or its copy of the target keeps the pool busy.
/// Each namespace is still done once (udevadm, a second live process in
/// udevd's, isn't entered again), and our own never (bash, in ours, has
/// the target too).
#[test]
fn close_namespaces_survive_a_process_gone() {
    use std::os::unix::fs::symlink;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/uc24/src.json"
    ))
    .unwrap();
    // (built, the target, the mount point under it the fake shows)
    let cases = [
        (built(&[]), "/mnt/bko-target", "/mnt/bko-target"),
        (
            built_from(&j, &[]),
            "/mnt/bko-target",
            "/mnt/bko-target/run/mnt/data",
        ),
        (
            built(&["--target", "/mnt/bko.t"]),
            "/mnt/bko.t",
            "/mnt/bko.t",
        ),
    ];
    let t = crate::testutil::TempDir::new("close-ns");
    for (n, (b, target, m)) in cases.iter().enumerate() {
        let close = b.stage(Stage::Close);
        let script = &close
            .iter()
            .find(|c| c.argv.len() == 3 && c.argv[0] == "sh" && c.argv[2].contains("nsenter -t"))
            .expect("the namespaces script")
            .argv[2];
        assert!(script.contains(target), "{script}");
        for (i, sh) in shells().into_iter().enumerate() {
            let d = t.path().join(format!("{n}-{i}"));
            let proc_ = d.join("proc");
            let log = d.join("log");
            let mi = format!("22 1 0:40 / {m} rw,relatime shared:9 - zfs rpool/ROOT/ubuntu rw\n");
            for (pid, ns, comm, info) in [
                (
                    "self",
                    "mnt:[1]",
                    "sh",
                    "21 1 0:20 / / rw - ext4 /dev/vda1 rw\n".to_string(),
                ),
                ("27677", "mnt:[2]", "(udev-worker)", mi.clone()),
                ("464", "mnt:[3]", "systemd-resolve", mi.clone()),
                ("468", "mnt:[2]", "systemd-udevd", mi.clone()),
                (
                    "500",
                    "mnt:[1]",
                    "bash",
                    "21 1 0:20 / / rw - ext4 /dev/vda1 rw\n".to_string(),
                ),
                ("510", "mnt:[2]", "udevadm", mi.clone()),
                ("520", "mnt:[1]", "bash", mi.clone()),
            ] {
                let p = proc_.join(pid);
                std::fs::create_dir_all(p.join("ns")).unwrap();
                symlink(ns, p.join("ns/mnt")).unwrap();
                std::fs::write(p.join("comm"), format!("{comm}\n")).unwrap();
                std::fs::write(p.join("mountinfo"), info).unwrap();
            }
            // nsenter -t PID -m umount --recursive M: the worker is gone
            // by the time nsenter opens its namespace.
            let bin = fakes(
                &d,
                &[(
                    "nsenter",
                    format!(
                        "if [ \"$2\" = 27677 ]; then rm -r {p}/27677; echo \"nsenter: cannot open /proc/$2/ns/mnt: No such file or directory\" >&2; exit 1; fi\necho \"$2 $6\" >> {l}",
                        p = proc_.display(),
                        l = log.display()
                    ),
                )],
            );
            let s = script.replace("/proc/", &format!("{}/", proc_.display()));
            let o = run_script_in(&sh, &s, &bin, &d, &d.join("tmp"), None);
            let done = std::fs::read_to_string(&log).unwrap_or_default();
            assert_eq!(
                done,
                format!("464 {m}\n468 {m}\n"),
                "{sh:?} {target}: {}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
        }
    }
}

/// Audit r2rerun-1: close run again, or run when the failure came before
/// mount, finds nothing mounted at the target.  Its first command there is a
/// bare `umount --recursive`, which exits 1 ("not mounted", util-linux
/// 2.41), so the stage ends before any closer; and a closer fails on what is
/// closed already.  Ubuntu's ZFS root (rpool, bpool): the close stage run by
/// sh, ending at its first failure as exec does, over a fake umount and a
/// fake zpool.
#[test]
fn audit_r2rerun1_close_can_be_run_again() {
    let t = crate::testutil::TempDir::new("close-again");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close)).replace(&exe, "bko-holt-fake")
    );
    let (r, bp) = (
        script.find("zpool export rpool").expect(&script),
        script.find("zpool export bpool").expect(&script),
    );
    assert!(r < bp, "{script}");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"for at; do :; done
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 1; }}
rm {d}/mounted"#
                ),
            ),
            (
                "zpool",
                format!(
                    r#"for p; do :; done
[ -e {d}/pool-$p ] || {{ echo "cannot open '$p': no such pool" >&2; exit 1; }}
case $1 in
export) [ ! -e {d}/busy-$p ] || {{ echo "cannot export '$p': pool is busy" >&2; exit 1; }}
    rm {d}/pool-$p ;;
esac"#
                ),
            ),
            // For a close that asks first, or takes mounts off itself.
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            ("findmnt", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!("[ \"$1\" != umount-tree ] || rm -f {d}/mounted"),
            ),
            ("zfs", String::new()),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let close = || run_script(&script, &bin, t.path(), &tmp, None);
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    // What the mount and assemble stages leave: MOUNTED or not, both pools.
    let left = |mounted: bool| {
        let _ = std::fs::remove_file(t.path().join("mounted"));
        if mounted {
            put("mounted");
        }
        put("pool-rpool");
        put("pool-bpool");
    };
    let closed = || !there("mounted") && !there("pool-rpool") && !there("pool-bpool");

    // Control: a close with nothing in its way passes.
    left(true);
    let o = close();
    assert!(
        o.status.success() && closed(),
        "{}\n{script}",
        String::from_utf8_lossy(&o.stderr)
    );

    let mut broken = Vec::new();
    let mut again = |what: &str| {
        let o = close();
        if !o.status.success() || !closed() {
            broken.push(format!(
                "{what}: {} (rpool imported: {}, bpool imported: {})",
                String::from_utf8_lossy(&o.stderr).trim(),
                there("pool-rpool"),
                there("pool-bpool")
            ));
        }
    };
    // The format stage failed: the pools are there, nothing was mounted.
    left(false);
    again("close after a failed format");
    // An export failed once, after the unmount: rpool's, then bpool's (rpool
    // exported by then).
    for pool in ["rpool", "bpool"] {
        left(true);
        put(&format!("busy-{pool}"));
        let first = close();
        let err = String::from_utf8_lossy(&first.stderr).into_owned();
        assert!(
            !first.status.success()
                && err.contains(&format!("cannot export '{pool}': pool is busy"))
                && !there("mounted"),
            "{err}\n{script}"
        );
        std::fs::remove_file(t.path().join(format!("busy-{pool}"))).unwrap();
        again(&format!("close again after {pool}'s export failed once"));
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// r2rerun-1's neighbours (open-findings-A 2), Ubuntu's ZFS root, its close
/// stage run by sh over fakes that log each call: a close with everything
/// there unmounts the tree with `umount --recursive` and exports both pools,
/// as before; a close run again after it does nothing and ends 0; a tree
/// that's busy fails the stage at its first command, loudly, before any
/// pool is touched, and a pool that stays busy fails it after its tries.
#[test]
fn close_again_is_quiet_and_close_of_a_busy_tree_or_pool_is_loud() {
    let t = crate::testutil::TempDir::new("close-neighbours");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close)).replace(&exe, "bko-holt-fake")
    );
    let log = format!("{d}/calls");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"echo "umount $*" >>{log}
for at; do :; done
[ ! -e {d}/busy-tree ] || {{ echo "umount: $at: target is busy." >&2; exit 32; }}
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 32; }}
rm {d}/mounted"#
                ),
            ),
            (
                "zpool",
                format!(
                    r#"echo "zpool $*" >>{log}
for p; do :; done
[ -e {d}/pool-$p ] || {{ echo "cannot open '$p': no such pool" >&2; exit 1; }}
case $1 in
export) [ ! -e {d}/busy-$p ] || {{ echo "cannot export '$p': pool is busy" >&2; exit 1; }}
    rm {d}/pool-$p ;;
esac"#
                ),
            ),
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!(
                    "echo \"bko-holt $*\" >>{log}\n[ \"$1\" != umount-tree ] || [ ! -e {d}/mounted ] || rm {d}/mounted"
                ),
            ),
            ("zfs", String::new()),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let gone = |f: &str| {
        let _ = std::fs::remove_file(t.path().join(f));
    };
    // Each close: its exit, stderr, and the calls it made.
    let close = || {
        gone("calls");
        let o = run_script(&script, &bin, t.path(), &tmp, None);
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            calls,
        )
    };
    let closed = || !there("mounted") && !there("pool-rpool") && !there("pool-bpool");

    // A normal close: the tree mounted, both pools imported.
    put("mounted");
    put("pool-rpool");
    put("pool-bpool");
    let (ok, err, calls) = close();
    assert!(ok && closed(), "{err}\n{calls}\n{script}");
    assert!(
        calls.contains(&format!("umount --recursive {target}\n"))
            && !calls.contains("umount-tree")
            && calls.contains("zpool export rpool\n")
            && calls.contains("zpool export bpool\n"),
        "{calls}"
    );

    // Close run again after it: nothing to do, nothing done, 0.
    let (ok, err, calls) = close();
    assert!(ok && closed(), "close again: {err}\n{calls}");
    assert!(
        !calls.contains("umount ") && !calls.contains("zpool export"),
        "close again acts on what's closed: {calls}"
    );

    // The tree busy: the first command fails the stage; no pool is touched.
    put("mounted");
    put("pool-rpool");
    put("pool-bpool");
    put("busy-tree");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains(&format!("umount: {target}: target is busy.")),
        "a busy tree: {err}\n{calls}"
    );
    assert!(
        there("mounted") && there("pool-rpool") && there("pool-bpool"),
        "{calls}"
    );
    assert!(!calls.contains("zpool"), "{calls}");
    gone("busy-tree");
    let (ok, err, _) = close();
    assert!(ok && closed(), "the tree no longer busy: {err}");

    // A pool that stays busy, nothing mounted (a stop in format): the
    // export is tried five times and the stage fails; the other pool is
    // left imported for the next close.
    put("pool-rpool");
    put("pool-bpool");
    put("busy-rpool");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains("cannot export 'rpool': pool is busy"),
        "a busy pool: {err}\n{calls}"
    );
    assert_eq!(calls.matches("zpool export rpool\n").count(), 5, "{calls}");
    assert!(there("pool-rpool") && there("pool-bpool"), "{calls}");
    gone("busy-rpool");
    let (ok, err, _) = close();
    assert!(ok && closed(), "the pool no longer busy: {err}");
}

/// r2rerun-1 on md, LUKS and LVM (open-findings-A 2): debian13-stack's
/// close (its VG on md1_crypt, LUKS on md/1, md/0 for /boot), run by sh over
/// fakes.  Assemble that failed after making the arrays and before opening
/// LUKS leaves nothing mounted, no mapping and no group: close stops the
/// arrays and ends 0.  A normal close, and close run again, as before and
/// quiet; a mapping still in use fails it, the arrays left running.
#[test]
fn close_after_a_partial_assemble_of_md_luks_and_lvm() {
    let t = crate::testutil::TempDir::new("close-stack");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let l = Layout::from_json(crate::json::parse(&corpus_json("debian13-stack")).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".into(), "--target".into(), target.clone()])
        .unwrap()
    {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into()), ("vdb".into(), "vdc".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close))
            .replace(&exe, "bko-holt-fake")
            .replace("/dev/md/", &format!("{d}/md-"))
    );
    for want in [
        " --devices /dev/mapper/md1_crypt --activate n host-1-vg;",
        "cryptsetup close md1_crypt",
        &format!("mdadm --stop {d}/md-1"),
        &format!("mdadm --stop {d}/md-0"),
    ] {
        assert!(script.contains(want), "{want}: {script}");
    }
    let log = format!("{d}/calls");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"echo "umount $*" >>{log}
for at; do :; done
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 32; }}
rm {d}/mounted"#
                ),
            ),
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!(
                    "echo \"bko-holt $*\" >>{log}\n[ \"$1\" != umount-tree ] || [ ! -e {d}/mounted ] || rm {d}/mounted"
                ),
            ),
            (
                "mdadm",
                format!(
                    r#"echo "mdadm $*" >>{log}
[ "$1" = --stop ] || exit 0
[ -e "$2" ] || {{ echo "mdadm: error opening $2: No such file or directory" >&2; exit 1; }}
rm "$2""#
                ),
            ),
            (
                "cryptsetup",
                format!(
                    r#"echo "cryptsetup $*" >>{log}
case $1 in
status) [ -e {d}/open-$2 ] || {{ echo "/dev/mapper/$2 is inactive." ; exit 4; }} ;;
close) [ ! -e {d}/busy-$2 ] || {{ echo "Device $2 is still in use." >&2; exit 5; }}
    [ -e {d}/open-$2 ] || {{ echo "Device $2 not found" >&2; exit 4; }}
    rm {d}/open-$2 ;;
esac"#
                ),
            ),
            (
                "vgs",
                format!(
                    r#"echo "vgs $*" >>{log}
for vg; do :; done
[ -e {d}/open-md1_crypt ] && [ -e {d}/vg-$vg ] || {{ echo "Volume group \"$vg\" not found" >&2; exit 5; }}"#
                ),
            ),
            (
                "vgchange",
                format!(
                    r#"echo "vgchange $*" >>{log}
for vg; do :; done
[ -e {d}/open-md1_crypt ] && [ -e {d}/vg-$vg ] || {{ echo "Volume group \"$vg\" not found" >&2; exit 5; }}
rm -f {d}/active-$vg"#
                ),
            ),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let close = || {
        let _ = std::fs::remove_file(&log);
        let o = run_script(&script, &bin, t.path(), &tmp, None);
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    let open_all = || {
        for f in [
            "mounted",
            "md-0",
            "md-1",
            "open-md1_crypt",
            "vg-host-1-vg",
            "active-host-1-vg",
        ] {
            put(f);
        }
    };
    let closed = || {
        ![
            "mounted",
            "md-0",
            "md-1",
            "open-md1_crypt",
            "active-host-1-vg",
        ]
        .iter()
        .any(|f| there(f))
    };

    // A normal close: everything open.
    open_all();
    let (ok, err, calls) = close();
    assert!(ok && closed(), "{err}\n{calls}\n{script}");
    for want in [
        "vgchange --devicesfile  --devices /dev/mapper/md1_crypt --activate n host-1-vg\n",
        "cryptsetup close md1_crypt\n",
        &format!("mdadm --stop {d}/md-1\n"),
        &format!("mdadm --stop {d}/md-0\n"),
        "bko-holt md-lbs ",
    ] {
        assert!(calls.contains(want), "{want}: {calls}");
    }

    // Close run again: nothing left to let go of, and 0.
    let (ok, err, calls) = close();
    assert!(ok && closed(), "close again: {err}\n{calls}");
    assert!(
        !calls.contains("vgchange ")
            && !calls.contains("cryptsetup close")
            && !calls.contains("mdadm --stop"),
        "close again acts on what's closed: {calls}"
    );

    // Assemble failed after both arrays, before luksFormat: no mount, no
    // mapping, no group.
    put("md-0");
    put("md-1");
    let (ok, err, calls) = close();
    assert!(ok && closed(), "after a partial assemble: {err}\n{calls}");
    assert!(
        calls.contains(&format!("mdadm --stop {d}/md-1\n"))
            && calls.contains(&format!("mdadm --stop {d}/md-0\n")),
        "{calls}"
    );

    // The mapping in use: close fails there, loudly; the arrays under it
    // are left running.
    open_all();
    put("busy-md1_crypt");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains("Device md1_crypt is still in use."),
        "a busy mapping: {err}\n{calls}"
    );
    assert!(
        there("md-0") && there("md-1") && there("open-md1_crypt"),
        "{calls}"
    );
    std::fs::remove_file(t.path().join("busy-md1_crypt")).unwrap();
    let (ok, err, _) = close();
    assert!(ok && closed(), "the mapping no longer in use: {err}");
}

/// Audit review I-1 (LA2's gap): debian13-stack's assemble made md/0 and
/// stopped (or failed) at md/1's `mdadm --create`, then `--only close`
/// (bko-rescue's Start again).  md/1's members hold no superblock (the
/// partition stage zeroed them), and the real `bko-holt md-lbs` exits 1
/// there ("no md v1 superblock at byte OFF"): the fakes here fail as the
/// real tools do (LA2's test faked bko-holt as always succeeding).  Close
/// skips those members, saying so, and ends 0; md/0's members are still
/// set; with both arrays made every member is set; and a superblock md-lbs
/// refuses (its checksum) still fails close.
#[test]
fn close_after_a_stop_at_the_second_md_create_ends_0() {
    // autorewritten
    let t = crate::testutil::TempDir::new("close-md-half");
    let d = t.path().display().to_string();
    let b = built_on(
        &corpus_value("debian13-stack"),
        &[("vda", "vdb"), ("vdb", "vdc")],
        &["--target", &format!("{d}/target")],
    );
    // Each array's members, as assemble's create names them.
    let [m0, m1] = ["/dev/md/0", "/dev/md/1"].map(|md| {
        let create = ["mdadm", "--create", md].map(String::from);
        let mut cmds = b.stage(Stage::Assemble).iter();
        let c = cmds.find(|c| c.argv.starts_with(&create));
        let args = c.unwrap_or_else(|| panic!("{md}")).argv.iter().rev();
        args.map_while(|a| a.strip_prefix("/dev/").filter(|a| a.starts_with("vd")))
            .collect::<Vec<_>>()
    });
    assert!(m0.len() == 2 && m1.len() == 2, "{m0:?} {m1:?}");
    let all = [&m0[..], &m1[..]].concat();
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!("set -e\n{}", text(b.stage(Stage::Close)))
        .replace(&exe, "bko-holt-fake")
        .replace("/dev/md/", &format!("{d}/md-"));

    // The fakes' state, in $R (`run_script`'s, here D): an array md-N, a
    // member's superblock sb-DEV, one with a wrong checksum bad-DEV; what was
    // called is in calls.
    let holt = r#"echo "bko-holt $*" >>"$R/calls"
[ "$1" = md-lbs ] || exit 0
fail() { echo "bko-holt md-lbs: $1" >&2; exit 1; }
[ -e "$R/sb-${2##*/}" ] || fail "$2: no md v1 superblock at byte $3"
[ ! -e "$R/bad-${2##*/}" ] || fail "$2: the superblock's checksum doesn't match; left alone""#;
    let mdadm = r#"echo "mdadm $*" >>"$R/calls"
fail() { echo "mdadm: $1" >&2; exit 1; }
case $1 in
--stop) [ -e "$2" ] || fail "error opening $2: No such file or directory"; rm "$2" ;;
--examine) [ -e "$R/sb-${2##*/}" ] || fail "No md superblock detected on $2." ;;
esac"#;
    let cryptsetup = r#"[ "$1" = status ] || { echo "Device $2 not found" >&2; exit 4; }
echo "/dev/mapper/$2 is inactive."; exit 4"#;
    let vgs = r#"for vg; do :; done; echo "Volume group \"$vg\" not found" >&2; exit 5"#;
    let tools = [
        ("bko-holt-fake", holt),
        ("mdadm", mdadm),
        ("cryptsetup", cryptsetup),
        ("vgs", vgs),
        ("vgchange", "exit 5"),
        ("lvs", "exit 5"),
        ("lvchange", "exit 5"),
        ("mountpoint", "exit 1"),
        ("umount", ""),
        ("udevadm", ""),
        ("nsenter", ""),
        ("sleep", ""),
    ];
    let bin = fakes(t.path(), &tools.map(|(name, body)| (name, body.into())));

    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let make = |md: &str, members: &[&str]| {
        put(md);
        members.iter().for_each(|x| put(&format!("sb-{x}")));
    };
    let close = || {
        let log = t.path().join("calls");
        let _ = std::fs::remove_file(&log);
        let o = run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
        let [out, err] = [&o.stdout, &o.stderr].map(|s| String::from_utf8_lossy(s).into_owned());
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        (o.status.success(), out, err, calls)
    };
    // The members that md-lbs was run on.
    let set = |calls: &str| {
        let mut on = all.clone();
        on.retain(|x| calls.contains(&format!("bko-holt md-lbs /dev/{x} ")));
        on
    };

    // Assemble made md/0 and stopped at md/1's create: md/1's members have
    // no superblock and there is no md/1.
    make("md-0", &m0);
    let (ok, out, err, calls) = close();
    assert!(
        ok,
        "a stop at the second create: {err}\n{out}\n{calls}\n{script}"
    );
    assert!(!t.path().join("md-0").exists(), "{calls}");
    assert_eq!(set(&calls), m0, "{calls}");
    for x in &m1 {
        let skipped =
            format!("/dev/{x}: no md superblock (its array wasn't made), nothing to set\n");
        assert!(out.contains(&skipped), "{x}: {out}");
    }
    assert!(
        out.contains(&format!("{d}/md-1: not there, nothing to stop\n")),
        "{out}"
    );

    // Both arrays made (a normal close, or a stop after the creates): every
    // member set, as before.
    make("md-0", &m0);
    make("md-1", &m1);
    let (ok, out, err, calls) = close();
    assert!(ok, "both made: {err}\n{out}\n{calls}");
    assert_eq!(set(&calls), all, "{calls}");
    assert!(!out.contains("nothing to set"), "{out}");

    // A superblock md-lbs won't touch still fails close, loudly.
    put(&format!("bad-{}", m1[0]));
    let (ok, out, err, calls) = close();
    let refusal = format!(
        "bko-holt md-lbs: /dev/{}: the superblock's checksum doesn't match",
        m1[0]
    );
    assert!(
        !ok && err.contains(&refusal),
        "a bad superblock: {err}\n{out}\n{calls}"
    );
}

/// The member close's step C gives `bko-holt md-lbs` (guarded by `mdadm
/// --examine`, `unless_gone`), or None for another step.
fn md_lbs_dev(c: &Cmd) -> Option<String> {
    let s = c.argv.get(2)?;
    let rest = s.split(" md-lbs ").nth(1)?;
    Some(rest.split(' ').next()?.to_string())
}

/// cmds-1, the faulty member on a VM: RAID10 with a hot spare and a member
/// the kernel had marked faulty and taken out of its slot.  The faulty one
/// is left out of the create, so close gives md-lbs (which fixes a v1
/// superblock's logical block size) only the members made: one on the left
/// out member's target found no superblock and failed the load after a
/// restore that booted.  The others, the spare among them, still get it.
#[test]
fn md_close_leaves_out_a_faulty_member() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    add_disk_like(&mut v, "vdd", "vdf");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    let slaves = at_mut(md, &["slaves"]).as_array_mut().unwrap();
    slaves.push("vde2".into());
    slaves.push("vdf2".into());
    let members = at_mut(md, &["md", "members"]).as_array_mut().unwrap();
    members.push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    members.push(
        crate::json::parse(r#"{"device": "vdf2", "slot": "none", "state": "faulty"}"#).unwrap(),
    );
    let pairs = [
        ("vda", "vda"),
        ("vdb", "vdb"),
        ("vdc", "vdc"),
        ("vdd", "vdd"),
        ("vde", "vde"),
        ("vdf", "vdf"),
    ];
    let b = zfsmirror_built(&v.compact(), &pairs);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(b.md_left_out, ["vdf2"]);
    let lbs: Vec<String> = b
        .stage(Stage::Close)
        .iter()
        .filter_map(|c| md_lbs_dev(c))
        .collect();
    assert_eq!(
        lbs,
        [
            "/dev/vda2",
            "/dev/vdb2",
            "/dev/vdc2",
            "/dev/vdd2",
            "/dev/vde2"
        ],
        "{lbs:?}"
    );
    // The same array with no faulty member: every member, as before.
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"])
        .as_array_mut()
        .unwrap()
        .push("vde2".into());
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    let b = zfsmirror_built(&v.compact(), &pairs[..5]);
    assert!(b.md_left_out.is_empty(), "{:?}", b.md_left_out);
    let n = b
        .stage(Stage::Close)
        .iter()
        .filter_map(|c| md_lbs_dev(c))
        .count();
    assert_eq!(n, 5);
}

/// BSD night Z: close's list of what is mounted under the target, by its own
/// words, on MidnightBSD 4.1's `mount`: `mount -p`'s second word was "space"
/// for a dataset with a space in its name, and the rest was then busy.
#[test]
fn a_freebsd_mount_with_a_space_is_unmounted_at_the_close() {
    let v = freebsd_zfs_with(&[], &[]);
    let b = freebsd_plan(&v);
    let script = b
        .stage(Stage::Close)
        .iter()
        .find(|c| c.argv[0] == "sh")
        .unwrap()
        .argv[2]
        .clone();
    let list = script
        .split_once(" | awk ")
        .unwrap()
        .0
        .replace("LC_ALL=C.UTF-8 mount |", "cat |");
    let said = "zroot/ROOT/default on /mnt/bko-target (zfs, local, noatime, nfsv4acls)\ndevfs on /dev (devfs)\nzroot/with space on /mnt/bko-target/zroot/with space (zfs, local, nfsv4acls)\n/dev/gpt/a on b on /mnt/bko-target/x (1) (ufs, local, soft-updates)\ndata on /mnt/bko-target/donn\u{e9}es (zfs, local)\n";
    let out = std::process::Command::new("sh")
        .args(["-c", &format!("printf '%s' \"$0\" | {list}"), said])
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "/mnt/bko-target\n/dev\n/mnt/bko-target/zroot/with space\n/mnt/bko-target/x (1)\n/mnt/bko-target/donn\u{e9}es\n"
    );
}
