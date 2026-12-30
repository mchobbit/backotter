//! Tests of commands/cmd.rs.

use super::{fakes, run_script, subvolume_plan};
use crate::load::commands::cmd::{Cmd, hostid_script, safe_target_subpath, under_hostid};
use crate::load::commands::md::md_layout_name;
use crate::load::commands::mount::{mount_options, view_options};
use crate::load::commands::names::part_path;
use crate::load::commands::partition::gpt_attrs;
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};

/// F6's spl_hostid, put back however the shell that set it ends (the
/// review of 2026-12-16): the script `under_hostid` makes traps SIGHUP,
/// SIGINT and SIGTERM (load passes its SIGTERM and SIGHUP to the shell
/// alone; a Ctrl-C reaches the group) and its own exit, puts the value
/// back once, after the command, keeping the command's status (128 + the
/// signal's number when one stopped it), warns when the put-back fails,
/// loads spl first, and holds a lock from the save to the put-back, which
/// the command doesn't hold.
#[test]
fn hostid_script_puts_spl_hostid_back() {
    let s = under_hostid(
        0x1234_5678,
        &["X=1".into()],
        "zpool create p d",
        &["Y=2".into()],
    );
    let p = "/sys/module/spl/parameters/spl_hostid";
    let at = |w: &str| s.find(w).unwrap_or_else(|| panic!("{w}: {s}"));
    // The put-back: the traps cleared and the signals ignored first, then
    // the value (a warning when it can't be written), then POST's.
    assert!(
        s.starts_with(
            r#"ho=; pb() { trap "" HUP INT TERM; trap - EXIT; [ -z "$ho" ] || { echo "$ho" > "#
        ),
        "{s}"
    );
    assert!(
        at(r#"2>/dev/null || echo "warning: spl_hostid can not be put back to $ho"#)
            < at("; Y=2; }; ")
    );
    for w in [
        r#"trap pb EXIT; "#,
        r#"trap "pb; exit 129" HUP; "#,
        r#"trap "pb; exit 130" INT; "#,
        r#"trap "pb; exit 143" TERM; "#,
    ] {
        assert!(at(w) < at("flock 9"), "{w}: {s}");
    }
    // The lock, then spl, then the save and set, PRE, the command without
    // the lock's descriptor, and the put-back with its status.
    let order = [
        "exec 9>>/run/bko-holt-spl-hostid.lock; flock 9; fi; ",
        &format!("[ -e {p} ] || modprobe -q zfs 2>/dev/null; "),
        &format!(
            "ho=$(cat {p} 2>/dev/null) && {{ echo 305419896 > {p}; }} 2>/dev/null || {{ ho=; echo \"warning: spl_hostid can not be set to the source hostid 0x12345678"
        ),
        "; X=1; zpool create p d 9>&-; s=$?; pb; exit $s",
    ];
    for w in order.windows(2) {
        assert!(at(w[0]) < at(w[1]), "{w:?}: {s}");
    }
    assert!(
        s.ends_with("; X=1; zpool create p d 9>&-; s=$?; pb; exit $s"),
        "{s}"
    );
}

/// `hostid_script` run by sh, with a parameter file of its own: put back
/// after the command (its status kept), after a SIGTERM to the shell alone
/// (143, once the command has ended), with a warning when the file can't be
/// written; and two at once take turns, so the second saves the first
/// value, not the first one's hostid.
#[test]
fn hostid_script_run_puts_the_value_back() {
    use std::process::{Command, Stdio};
    let t = crate::testutil::TempDir::new("hostid-script");
    let d = t.path();
    let param = d.join("spl_hostid");
    let (pp, lock) = (param.to_str().unwrap(), d.join("lock"));
    let read = || std::fs::read_to_string(&param).unwrap().trim().to_string();
    let start = |h: u64, cmd: &str| {
        Command::new("sh")
            .args([
                "-c",
                &hostid_script(pp, lock.to_str().unwrap(), h, &[], cmd, &[]),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let wait_for = |want: &str| {
        let t0 = std::time::Instant::now();
        while read() != want {
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(20),
                "{want}: {}",
                read()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    // Its end: the command saw the source's, then the value before is back.
    std::fs::write(&param, "7\n").unwrap();
    let seen = d.join("seen");
    let o = start(111, &format!("cat {pp} > {}; false", seen.display()))
        .wait_with_output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(
        (
            std::fs::read_to_string(&seen).unwrap().trim(),
            read().as_str()
        ),
        ("111", "7")
    );
    // A SIGTERM to the shell alone, while the command runs.
    let c = start(222, "sleep 1");
    wait_for("222");
    assert!(crate::sys::send_signal(
        i32::try_from(c.id()).unwrap(),
        crate::sys::SIGTERM
    ));
    let o = c.wait_with_output().unwrap();
    assert_eq!(
        o.status.code(),
        Some(143),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(read(), "7");
    // A put-back that can't be written: a warning (the command's status).
    // (A directory in its place: no write there, not even root's.)
    let o = start(333, &format!("rm {pp} && mkdir {pp}"))
        .wait_with_output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("warning: spl_hostid can not be put back to 7, so "),
        "{err}"
    );
    std::fs::remove_dir(&param).unwrap();
    // Two at once, where flock is: the second waits for the first's put-back.
    let have_flock = Command::new("sh")
        .args(["-c", "command -v flock"])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !have_flock {
        return;
    }
    std::fs::write(&param, "7\n").unwrap();
    let a = start(444, "sleep 1");
    wait_for("444");
    // Without the lock, B would save A's 444 and put it back last.
    let b = start(555, "sleep 1.5");
    assert_eq!(a.wait_with_output().unwrap().status.code(), Some(0));
    assert_eq!(b.wait_with_output().unwrap().status.code(), Some(0));
    assert_eq!(read(), "7");
}

/// QA 23: a script is sh's argument for as long as Linux takes it there, and
/// else in a file, never its input: the archiver may ask for the password.
#[test]
fn a_script_longer_than_an_argument_may_be_goes_in_a_file() {
    let file = format!("{RUN_DIR}/restore.sh");
    for (len, long) in [(131_071, false), (131_072, true), (1 << 20, true)] {
        let script = "x".repeat(len);
        let mut out = Vec::new();
        let c = Cmd::sh(&script, &mut out);
        assert_eq!(c.stdin, None, "{len}");
        if !long {
            assert!(c.argv == ["sh", "-c", &*script] && out.is_empty(), "{len}");
            continue;
        }
        assert_eq!(c.argv, ["sh", &*file], "{len}");
        let [dir, write] = &out[..] else {
            panic!("{len}: {} steps first", out.len());
        };
        assert_eq!(dir.argv, ["mkdir", "-p", "-m", "700", RUN_DIR]);
        assert_eq!(write.write.as_deref(), Some(&*file));
        assert!(write.stdin == Some(script + "\n"), "{len}");
    }
    // However many IDs before a snapshot's aren't used.
    let subs = [
        (256, "@".to_string(), 0),
        (257, "@/.snapshots".into(), 0),
        (2300, "@/.snapshots/5/snapshot".into(), 256),
    ];
    let b = subvolume_plan(&subs, "@", &["--repo", "/srv/repo"]);
    let cmds = b.stage(Stage::Restore);
    assert!(
        cmds.iter()
            .flat_map(|c| &c.argv)
            .all(|a| a.len() < 128 << 10)
    );
}

#[test]
fn helpers() {
    assert_eq!(part_path("vda", 3), "/dev/vda3");
    assert_eq!(part_path("nvme0n1", 2), "/dev/nvme0n1p2");
    assert_eq!(gpt_attrs(0), Ok(String::new()));
    assert_eq!(
        gpt_attrs(1 | 4 | (1 << 60)),
        Ok("RequiredPartition LegacyBIOSBootable GUID:60".into())
    );
    assert_eq!(gpt_attrs(1 << 10), Err(10));
    assert_eq!(
        md_layout_name("raid5", 2).as_deref(),
        Some("left-symmetric")
    );
    assert_eq!(md_layout_name("raid10", 0x102).as_deref(), Some("n2"));
    assert_eq!(md_layout_name("raid10", 0x201).as_deref(), Some("f2"));
    assert_eq!(md_layout_name("raid1", 0), None);
    assert_eq!(
        mount_options("defaults,noatime,x-systemd.device-timeout=5,nofail"),
        "noatime"
    );
    assert_eq!(mount_options("defaults"), "defaults");
    // The stage writes into every mount, ostree's ro `/` too.
    assert_eq!(
        mount_options("subvol=root,compress=zstd:1,ro"),
        "subvol=root,compress=zstd:1"
    );
    assert_eq!(mount_options("ro,noatime"), "noatime");
    assert_eq!(mount_options("ro"), "defaults");
    assert_eq!(mount_options("errors=remount-ro"), "errors=remount-ro");
    // libmount's X-* are userspace-only too (Nobara's btrfs lines).
    assert_eq!(
        mount_options(
            "subvol=/@,defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0"
        ),
        "subvol=/@,relatime,compress=zstd:1,discard=async"
    );
    assert_eq!(mount_options("X-mount.mkdir"), "defaults");
    // A comma in quotes is part of its option; one whose quotes aren't closed is
    // none, nor is any after it.
    assert_eq!(
        mount_options("x-a=\"b, main\",subvol=\"/a,ro\",ro"),
        "subvol=\"/a,ro\""
    );
    assert_eq!(
        mount_options("noatime,x-a=\"b, main,subvol=@old"),
        "noatime"
    );
    // Those that change what the mount shows: dropped too, but told
    // apart (a problem, `fstab_view_options_are_a_problem`).
    assert_eq!(
        mount_options("defaults,X-mount.subdir=data,x-mount.idmap=b:0:1000:1"),
        "defaults"
    );
    assert_eq!(
        view_options(
            "defaults,X-mount.subdir=data,X-mount.mkdir,x-mount.idmap=b:0:1000:1,X-mount.idmap=u:0:1:1,X-fstrim.notrim"
        ),
        vec![
            "X-mount.subdir=data",
            "x-mount.idmap=b:0:1000:1",
            "X-mount.idmap=u:0:1:1"
        ]
    );
    assert!(
        view_options("subvol=/@,X-fstrim.notrim,x-systemd.automount,X-mount.subdirx=1").is_empty()
    );
    assert_eq!(
        view_options("x-a=\"b,X-mount.subdir=c\",X-mount.subdir=\"d,e\",x-b=\"f,X-mount.subdir=g"),
        vec!["X-mount.subdir=\"d,e\""]
    );
    let c = Cmd::write_file("/run/x", "a\n".into());
    assert_eq!(c.shell(), "cat > /run/x <<'EOF'\na\nEOF\n");
}

#[test]
fn shell_heredoc_and_hostile_targets_are_quoted() {
    let mut c = Cmd::new(&["sfdisk", "/dev/vdb"]).input("label: gpt\nEOF\nEOF_1\n".into());
    c.env.push(("BAD;KEY".into(), "val".into()));
    let s = c.shell();
    assert!(
        s.starts_with("env 'BAD;KEY=val' sfdisk /dev/vdb <<'EOF_2'\n"),
        "{s}"
    );
    assert!(s.ends_with("\nEOF_2\n"), "{s}");
    assert!(
        std::process::Command::new("sh")
            .args(["-n", "-c", &s])
            .status()
            .unwrap()
            .success(),
        "{s}"
    );

    let hostile = "/mnt/new d'isk\"$HOME`id`\nz";
    let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".into(), "--target".into(), hostile.into()])
    else {
        unreachable!()
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Default::default()
        },
    );
    for st in Stage::ALL {
        for cmd in b.stage(st).iter().filter(|c| {
            c.argv.len() > 2 && matches!(c.argv[0].as_str(), "sh" | "bash") && c.argv[1] == "-c"
        }) {
            let script = &cmd.argv[2];
            assert!(
                !script.contains(hostile),
                "{} unquoted: {script}",
                st.name()
            );
            assert!(
                std::process::Command::new(&cmd.argv[0])
                    .args(["-n", "-c", script])
                    .status()
                    .unwrap()
                    .success(),
                "{} syntax: {script}",
                st.name()
            );
        }
    }
    assert!(!safe_target_subpath("/../../etc"));
    assert!(!safe_target_subpath("relative/path"));
    assert!(safe_target_subpath("/boot/efi"));
}

/// `Cmd::script`'s values reach its text as "$1", "$2" and "$@" as they are,
/// run from its argv and from the line the plan shows.
#[test]
fn a_fixed_script_reads_its_values_as_arguments() {
    let c = Cmd::script("printf '%s|' \"$2\" \"$@\"", &[ODD, "", "-n", "a\\nb\nc"]);
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    let want = format!("|{ODD}||-n|a\\nb\nc|");
    let shown = c.shell();
    for argv in [
        c.argv.iter().map(String::as_str).collect::<Vec<_>>(),
        vec!["sh", "-c", &shown],
    ] {
        let o = std::process::Command::new(argv[0])
            .args(&argv[1..])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{argv:?}");
    }
}

/// A name with a blank and what counts to sh inside '...' or "...", but a
/// backslash (which can't be in a directory's name on the ESP, as the dump
/// has it).  `shell_quote` and `dq_escape` both change it, so a script that
/// holds it as it is put it in unquoted.
const ODD: &str = "o'd \"$x`y";

/// S as it stands inside a JSON string.
fn in_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The corpus's dump GUEST with OLD, wherever it stands in the text, made
/// NEW, JSON too (`ODD` in it, `in_json`).
fn renamed(guest: &str, old: &[&str], new: &str) -> String {
    let mut j = std::fs::read_to_string(format!(
        "{}/tests/corpus/{guest}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for o in old {
        assert!(j.contains(o), "{guest}: {o}");
        j = j.replace(o, new);
    }
    j
}

/// The plan of dump J with ARGS, each of its disks on a target of its own.
fn built_on_all(j: &str, args: &[&str]) -> Built {
    let l = Layout::from_json(crate::json::parse(j).unwrap()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: l
            .disks
            .iter()
            .zip('q'..)
            .map(|(d, c)| (d.name.clone(), format!("sd{c}")))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// B's scripts of every stage: the shell, and the text after its -c, in a
/// chroot or not.
fn scripts(b: &Built) -> Vec<(Stage, String, String)> {
    Stage::ALL
        .into_iter()
        .flat_map(|st| b.stage(st).iter().map(move |c| (st, c)))
        .filter_map(|(st, c)| {
            let at = c
                .argv
                .windows(2)
                .position(|w| matches!(w[0].as_str(), "sh" | "bash" | "/bin/sh") && w[1] == "-c")?;
            Some((st, c.argv[at].clone(), c.argv.get(at + 2)?.clone()))
        })
        .collect()
}

/// The one of B's scripts that holds PART.
fn script_with(b: &Built, part: &str) -> String {
    let mut found = scripts(b).into_iter().filter(|(_, _, s)| s.contains(part));
    let one = found
        .next()
        .unwrap_or_else(|| panic!("no script with {part}"))
        .2;
    assert!(found.next().is_none(), "{part}: two scripts");
    one
}

/// A name of the source's that sh would read something into (a mount
/// point's, crypttab's, an md array's, a directory's on the ESP) stands in
/// every script quoted, and each script that has it is one its shell can
/// read.
#[test]
fn odd_names_are_quoted_in_every_script() {
    let odd = in_json(ODD);
    for (guest, old, new, args) in [
        (
            "elementary8-luks",
            &["EFI/ubuntu", "EFI\\\\ubuntu"][..],
            format!("EFI/{odd}"),
            &["--removable"][..],
        ),
        ("elementary8-luks", &["cryptdata"], odd.clone(), &[]),
        ("debian13-stack", &["md1_crypt"], odd.clone(), &[]),
        (
            "debian13-stack",
            &["\"devname\": \"0\""],
            format!("\"devname\": \"{odd}\""),
            &[],
        ),
        ("debian13-stack", &["/srv"], format!("/{odd}"), &[]),
        ("anduinos2", &["/home"], format!("/{odd}"), &[]),
    ] {
        let b = built_on_all(&renamed(guest, old, &new), args);
        let mut held = 0;
        for (st, sh, s) in scripts(&b) {
            assert!(
                !s.contains(ODD),
                "{guest} {old:?}, {}: unquoted: {s}",
                st.name()
            );
            // As `shell_quote` writes it, or `dq_escape`.
            if !s.contains("o'\\''d \"$x`y") && !s.contains("o'd \\\"\\$x\\`y") {
                continue;
            }
            held += 1;
            let ok = std::process::Command::new(&sh)
                .args(["-n", "-c", &s])
                .status()
                .unwrap()
                .success();
            assert!(ok, "{guest} {old:?}, {}: syntax: {s}", st.name());
        }
        assert!(held > 0, "{guest} {old:?}: in no script");
    }
}

/// The messages in scripts that name a directory on the ESP, the archiver,
/// or a disk say the name as it is, whatever is in it, and the check they
/// belong to still fails with its own status.
#[test]
fn odd_names_are_shown_as_they_are() {
    let dir = crate::testutil::TempDir::new("oddnames");
    let tmp = dir.path().join("tmp");
    let run = |s: &str, bin: &str| {
        let o = run_script(s, bin, dir.path(), &tmp, None);
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };

    // --removable: a grub-install that writes nothing.
    let j = renamed(
        "elementary8-luks",
        &["EFI/ubuntu", "EFI\\\\ubuntu"],
        &format!("EFI/{}", in_json(ODD)),
    );
    let s = script_with(&built_on_all(&j, &["--removable"]), "--removable: ");
    let bin = fakes(
        dir.path(),
        &[(
            "chroot",
            "case $* in *--help) echo --no-extra-removable ;; esac".into(),
        )],
    );
    assert_eq!(
        run(
            &s.replace("/mnt/bko-target", &format!("{}/t", dir.path().display())),
            &bin
        ),
        (
            Some(1),
            format!(
                "--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/{ODD}/shimx64.efi or grubx64.efi after grub-install\n"
            )
        )
    );

    // The archiver's options: one that has none of them.  (dash's echo
    // would end the message at \c.)
    let odd = format!("{ODD}\\cz");
    let bin = fakes(dir.path(), &[(&odd, "echo Usage".into())]);
    let arch = format!("{bin}/{odd}");
    let b = built_on_all(
        &renamed("anduinos2", &[], ""),
        &["--repo", "/srv/r", "--archiver", &arch],
    );
    // What the plan asks the archiver for: the shared snapshots' too.
    for o in [
        "--numeric-id",
        "--target-metadata",
        "--strict-exit",
        "--exact",
        "--clone-from",
    ] {
        assert!(
            b.restore_options.iter().any(|x| x == o),
            "{o}: {:?}",
            b.restore_options
        );
    }
    // (exec.rs tells the step by these words.)
    let s = script_with(&b, " restore --help > ");
    std::fs::create_dir_all(dir.path().join("run")).unwrap();
    assert_eq!(
        run(
            &s.replace(RUN_DIR, &format!("{}/run", dir.path().display())),
            &bin
        ),
        (
            Some(1),
            format!(
                "{arch} has no restore --exact, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\n"
            )
        )
    );

    // open's look at the LV's size: another size there.
    let b = built_on_all(
        &sample::fittable_lvm(false).replace("vda", &in_json(&odd)),
        &["--fit", &format!("{odd}=fill")],
    );
    let s = script_with(&b, "the table there is this layout's");
    let bin = fakes(dir.path(), &[("lvs", "echo '  5'".into())]);
    let (code, said) = run(&s, &bin);
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.starts_with(&format!("{odd} -> /dev/sdq: the table there is this layout's, and vg0/root is 5 bytes there, this plan makes it "))
            && said.contains(&format!(": --fit {odd}=fill-lv made it; run the stages with the fit that wrote it, or --erase /dev/sdq to start again\n")),
        "{said}"
    );
}

/// How many `sh -c` scripts each source file puts together from values, from
/// before `Cmd::script`: each value in one is quoted there by hand, or isn't.
/// A number may fall, never rise (one of commands/cmd.rs's is `Cmd::script`
/// itself, exec.rs's only tells such a step).  commands/keys.rs's two and
/// geli.rs's one more since: the restored key file's and GELI setkey's
/// scripts behind a link (keylink.rs), made beside this list, not after it.
/// So with open.rs's one more: an md array opened without a member that is
/// behind (`without_some`).
const HAND_QUOTED_SCRIPTS: &[(&str, usize)] = &[
    ("load/abroot.rs", 1),
    ("load/biosboot.rs", 1),
    ("load/commands/atimes.rs", 1),
    ("load/commands/boot.rs", 7),
    ("load/commands/close.rs", 2),
    ("load/commands/cmd.rs", 6),
    ("load/commands/datasets.rs", 2),
    ("load/commands/efientries.rs", 1),
    ("load/commands/fat.rs", 1),
    ("load/commands/grub.rs", 5),
    ("load/commands/initramfs.rs", 2),
    ("load/commands/keys.rs", 5),
    ("load/commands/keyslots.rs", 2),
    ("load/commands/lilo.rs", 1),
    ("load/commands/loaders.rs", 2),
    ("load/commands/mkfs.rs", 1),
    ("load/commands/mount.rs", 1),
    ("load/commands/partition.rs", 2),
    ("load/commands/pool.rs", 4),
    ("load/commands/restore.rs", 1),
    ("load/commands/slackware.rs", 4),
    ("load/commands/vg.rs", 1),
    ("load/commands/zero.rs", 2),
    ("load/deepin.rs", 1),
    ("load/easyos.rs", 5),
    ("load/espdir.rs", 3),
    ("load/exec.rs", 1),
    ("load/kdelinux.rs", 1),
    ("load/keptwipe.rs", 1),
    ("load/kernelfs.rs", 1),
    ("load/mkinitfs.rs", 1),
    ("load/nitrux.rs", 1),
    ("load/open.rs", 9),
    ("load/ostree.rs", 6),
    ("load/peppermint.rs", 1),
    ("load/puppy.rs", 1),
    ("load/qubes.rs", 3),
    ("load/rawvol.rs", 5),
    ("load/rewrite.rs", 3),
    ("load/snapcore.rs", 2),
    ("load/steamos.rs", 1),
    ("load/tinyhat.rs", 2),
    ("load/transactional.rs", 4),
    ("load/truenas.rs", 2),
    ("load/zfs_be.rs", 4),
    ("load/zfsbootmenu.rs", 1),
    ("other/geli.rs", 5),
    ("other/load.rs", 17),
    ("other/softraid.rs", 4),
];

/// A new step that needs a shell has a fixed text, a literal or a constant,
/// and its values as "$1", "$2": `Cmd::script`.
#[test]
fn no_new_hand_quoted_scripts() {
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let (p, name) = (e.path(), e.file_name());
            let name = name.to_str().unwrap();
            if p.is_dir() {
                if !["scenarios", "tests"].contains(&name) {
                    files(&p, out);
                }
            } else if name.ends_with(".rs")
                && !name.ends_with("tests.rs")
                && !["testutil.rs", "scenarios.rs"].contains(&name)
            {
                out.push(p);
            }
        }
    }
    // The scripts in TEXT, a source file's: an argument -c (or -ec) soon
    // after a shell's name, however the two are put together, and after it
    // no literal and no constant.
    fn hand_quoted(text: &str) -> usize {
        // (A test module may be `pub(crate)`, for others' tests: geli.rs's.)
        let code: String = text
            .split("\nmod tests {")
            .next()
            .unwrap_or_default()
            .split("\npub(crate) mod tests {")
            .next()
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .flat_map(|l| l.chars().filter(char::is_ascii_graphic))
            .collect();
        code.match_indices("\"-")
            .filter(|(at, _)| {
                let Some((option, mut after)) = code[at + 2..].split_once('"') else {
                    return false;
                };
                let before = &code[at.saturating_sub(60)..*at];
                if !option.ends_with('c')
                    || !option.bytes().all(|b| b.is_ascii_lowercase())
                    || !["\"sh\"", "/sh\"", "\"bash\"", "/bash\"", "\"dash\""]
                        .iter()
                        .any(|sh| before.contains(sh))
                {
                    return false;
                }
                while let Some(a) = [
                    ".into()",
                    ".to_string()",
                    ".to_owned()",
                    ",",
                    "&",
                    ")",
                    "]",
                    ".arg(",
                    ".args(",
                ]
                .iter()
                .find_map(|x| after.strip_prefix(x))
                {
                    after = a;
                }
                let path = after
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
                    .next()
                    .unwrap_or_default();
                let name = path.rsplit(':').next().unwrap_or_default();
                let constant = name.starts_with(|c: char| c.is_ascii_uppercase())
                    && !name.bytes().any(|b| b.is_ascii_lowercase());
                let literal = ["\"", "r\"", "r#"].iter().any(|q| after.starts_with(q));
                !constant && !literal
            })
            .count()
    }
    for (n, code) in [
        (1, "Cmd::new(&[\"sh\", \"-c\", &format!(\"rm {f}\")])"),
        (
            1,
            "vec![\"chroot\".into(), t, \"bash\".into(),\n    \"-ec\".into(), script]",
        ),
        (
            1,
            "a.push(\"sh\".to_string()); a.push(\"-c\".to_string()); a.push(text);",
        ),
        (
            1,
            "Command::new(\"/bin/sh\").env(\"A\", a).arg(\"-c\").arg(&script)",
        ),
        (
            0,
            "Cmd::new(&[\"chroot\", t, \"sh\", \"-c\", super::ONE_IMAGE, \"sh\", k])",
        ),
        (
            0,
            "Cmd::new(&[\"sh\", \"-c\", \"exec \\\"$@\\\"\", \"sh\", k])",
        ),
        (0, "Cmd::new(&[\"stat\", \"-c\", &format])"),
        (0, "// Cmd::new(&[\"sh\", \"-c\", &script])"),
    ] {
        assert_eq!(hand_quoted(code), n, "{code}");
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = Vec::new();
    files(&src, &mut all);
    let mut bad = Vec::new();
    for p in all {
        let n = hand_quoted(&std::fs::read_to_string(&p).unwrap());
        let name = p.strip_prefix(&src).unwrap().to_str().unwrap();
        let was = HAND_QUOTED_SCRIPTS
            .iter()
            .find(|(f, _)| *f == name)
            .map_or(0, |(_, n)| *n);
        if n > was {
            bad.push(format!("src/{name}: {n}, {was} before"));
        }
    }
    assert!(
        bad.is_empty(),
        "`sh -c` scripts put together from values: give a new one a fixed text and its values as \"$1\", \"$2\" (Cmd::script, load/commands.rs)\n{}",
        bad.join("\n")
    );
}
