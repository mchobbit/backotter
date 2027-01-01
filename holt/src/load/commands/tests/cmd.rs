//! Tests of commands/cmd.rs, and of how every stage's scripts quote the names
//! that a dump and the command line give.

use super::{
    built, corpus_json, err_of, fakes, json, mapping, options, out_of, run_script, subvolume_plan,
};
use crate::load::commands::cmd::{Cmd, hostid_script, safe_target_subpath, under_hostid};
use crate::load::commands::names::part_path;
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

/// SH can read SCRIPT.
#[track_caller]
fn assert_syntax(sh: &str, script: &str, case: &str) {
    let read = Command::new(sh).args(["-n", "-c", script]).status();
    assert!(read.unwrap().success(), "{case}: {script}");
}

#[test]
fn a_partitions_device_has_a_p_after_a_digit() {
    assert_eq!(part_path("vda", 3), "/dev/vda3");
    assert_eq!(part_path("nvme0n1", 2), "/dev/nvme0n1p2");
}

#[test]
fn only_a_path_under_the_target_is_a_safe_subpath() {
    assert!(safe_target_subpath("/boot/efi"));
    assert!(!safe_target_subpath("/../../etc"));
    assert!(!safe_target_subpath("relative/path"));
}

// `Cmd` itself.

#[test]
fn a_file_is_written_by_a_heredoc() {
    let c = Cmd::write_file("/run/x", "a\n".into());
    assert_eq!(c.shell(), "cat > /run/x <<'EOF'\na\nEOF\n");
}

#[test]
fn a_heredocs_end_is_no_line_of_its_text() {
    let mut c = Cmd::new(&["sfdisk", "/dev/vdb"]).input("label: gpt\nEOF\nEOF_1\n".into());
    c.env.push(("BAD;KEY".into(), "val".into()));
    let shown = c.shell();
    assert_eq!(
        shown,
        "env 'BAD;KEY=val' sfdisk /dev/vdb <<'EOF_2'\nlabel: gpt\nEOF\nEOF_1\nEOF_2\n"
    );
    assert_syntax("sh", &shown, "a heredoc");
}

/// QA 23: a script is sh's argument for as long as Linux takes it there, and
/// else in a file, never its input: the archiver may ask for the password.
#[test]
fn a_script_longer_than_an_argument_may_be_goes_in_a_file() {
    // autorewritten
    const LONGEST: usize = 131_071;
    let mut before = Vec::new();
    let script = "x".repeat(LONGEST);
    let c = Cmd::sh(&script, &mut before);
    assert!(
        c.argv == ["sh", "-c", &script],
        "{:?}",
        c.argv[..2].to_vec()
    );
    assert_eq!(c.stdin, None);
    assert_empty!(before);

    let file = format!("{RUN_DIR}/restore.sh");
    for len in [LONGEST + 1, 1 << 20] {
        let mut before = Vec::new();
        let script = "x".repeat(len);
        let c = Cmd::sh(&script, &mut before);
        assert_eq!(c.argv, ["sh", &*file], "{len}");
        assert_eq!(c.stdin, None, "{len}");
        let [dir, write] = &before[..] else {
            panic!("{len}: {} steps first", before.len());
        };
        assert_eq!(dir.argv, ["mkdir", "-p", "-m", "700", RUN_DIR]);
        assert_eq!(write.write.as_deref(), Some(&*file));
        assert!(write.stdin == Some(script + "\n"), "{len}");
    }
}

/// However many IDs before a snapshot's aren't used.
#[test]
fn no_restore_scripts_argument_is_too_long() {
    let subvolumes = [
        (256, "@".to_string(), 0),
        (257, "@/.snapshots".into(), 0),
        (2300, "@/.snapshots/5/snapshot".into(), 256),
    ];
    let b = subvolume_plan(&subvolumes, "@", &["--repo", "/srv/repo"]);
    let mut args = b.stage(Stage::Restore).iter().flat_map(|c| &c.argv);
    assert!(args.all(|a| a.len() < 128 << 10));
}

/// `Cmd::script`'s values reach its text as "$1", "$2" and "$@" as they are,
/// run from its argv and from the line the plan shows.
#[test]
fn a_fixed_script_reads_its_values_as_arguments() {
    // autorewritten
    let c = Cmd::script(r#"printf '%s|' "$2" "$@""#, &[ODD, "", "-n", "a\\nb\nc"]);
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    let want = format!("|{ODD}||-n|a\\nb\nc|");
    let run = |argv: &[String]| {
        let o = Command::new(&argv[0]).args(&argv[1..]).output();
        out_of(&o.unwrap())
    };
    assert_eq!(run(&c.argv), want);
    assert_eq!(run(&["sh".into(), "-c".into(), c.shell()]), want);
}

// F6's spl_hostid, put back however the shell that set it ends (the review of
// 2026-12-16): the script `under_hostid` makes traps SIGHUP, SIGINT and
// SIGTERM (load passes its SIGTERM and SIGHUP to the shell alone; a Ctrl-C
// reaches the group) and its own exit, puts the value back once, after the
// command, keeping the command's status (128 + the signal's number when one
// stopped it), warns when the put-back fails, loads spl first, and holds a
// lock from the save to the put-back, which the command doesn't hold.

/// `under_hostid`'s script with a PRE of `X=1` and a POST of `Y=2`.
fn pool_create_under_hostid() -> String {
    let (pre, post) = (["X=1".into()], ["Y=2".into()]);
    under_hostid(0x1234_5678, &pre, "zpool create p d", &post)
}

/// The put-back: the traps cleared and the signals ignored first, then the
/// value (a warning when it can't be written), then POST's.
#[test]
fn spl_hostids_put_back_ignores_signals_and_warns() {
    // autorewritten
    let script = pool_create_under_hostid();
    let put_back =
        r#"ho=; pb() { trap "" HUP INT TERM; trap - EXIT; [ -z "$ho" ] || { echo "$ho" > "#;
    assert!(script.starts_with(put_back), "{script}");
    assert_order!(
        script,
        [
            r#"2>/dev/null || echo "warning: spl_hostid can not be put back to $ho"#,
            "; Y=2; }; ",
        ]
    );
}

#[test]
fn spl_hostids_traps_are_set_before_its_lock_is_taken() {
    // autorewritten
    let script = pool_create_under_hostid();
    for trap in [
        "trap pb EXIT; ",
        r#"trap "pb; exit 129" HUP; "#,
        r#"trap "pb; exit 130" INT; "#,
        r#"trap "pb; exit 143" TERM; "#,
    ] {
        assert_order!(script, [trap, "flock 9"]);
    }
}

/// The lock, then spl, then the save and set, PRE, the command without the
/// lock's descriptor, and the put-back with its status.
#[test]
fn spl_hostid_is_set_under_a_lock_with_spl_loaded() {
    // autorewritten
    let script = pool_create_under_hostid();
    let p = "/sys/module/spl/parameters/spl_hostid";
    let end = "; X=1; zpool create p d 9>&-; s=$?; pb; exit $s";
    assert_order!(
        script,
        [
            "exec 9>>/run/bko-holt-spl-hostid.lock; flock 9; fi; ",
            &format!("[ -e {p} ] || modprobe -q zfs 2>/dev/null; "),
            &format!(
                "ho=$(cat {p} 2>/dev/null) && {{ echo 305419896 > {p}; }} 2>/dev/null || {{ ho=; echo \"warning: spl_hostid can not be set to the source hostid 0x12345678"
            ),
            end,
        ]
    );
    assert!(script.ends_with(end), "{script}");
}

/// `hostid_script` run by sh, with a parameter file of its own that holds 7.
struct HostidBench {
    t: TempDir,
    parameter: PathBuf,
}

impl HostidBench {
    fn new() -> Self {
        let t = TempDir::new("hostid-script");
        let parameter = t.path().join("spl_hostid");
        std::fs::write(&parameter, "7\n").unwrap();
        Self { t, parameter }
    }

    /// Starts COMMAND under HOSTID.
    fn start(&self, hostid: u64, command: &str) -> Child {
        let lock = self.t.path().join("lock");
        let (parameter, lock) = (self.parameter.to_str().unwrap(), lock.to_str().unwrap());
        let script = hostid_script(parameter, lock, hostid, &[], command, &[]);
        let mut sh = Command::new("sh");
        sh.args(["-c", &script]);
        sh.stdout(Stdio::null()).stderr(Stdio::piped());
        sh.spawn().unwrap()
    }

    /// A command that runs until `let_end` NAME, or until a failed test's
    /// directory goes.
    fn until_let_end(&self, name: &str) -> String {
        let dir = self.t.path().display();
        format!("while [ -d {dir} ] && ! [ -e {dir}/{name} ]; do sleep 0.02; done")
    }

    fn let_end(&self, name: &str) {
        std::fs::write(self.t.path().join(name), "").unwrap();
    }

    fn value(&self) -> String {
        let value = std::fs::read_to_string(&self.parameter).unwrap();
        value.trim().to_string()
    }

    /// Waits until the parameter is WANT.
    fn wait_for(&self, want: &str) {
        let start = std::time::Instant::now();
        while self.value() != want {
            let waited = start.elapsed().as_secs();
            assert!(waited < 20, "{want}: {}", self.value());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

fn ended(c: Child) -> Output {
    c.wait_with_output().unwrap()
}

#[test]
fn spl_hostid_is_the_sources_for_the_command_alone() {
    // autorewritten
    let bench = HostidBench::new();
    let seen = bench.t.path().join("seen");
    let look = format!(
        "cat {} > {}; false",
        bench.parameter.display(),
        seen.display()
    );
    let o = ended(bench.start(111, &look));
    assert_eq!(o.status.code(), Some(1), "false's own status");
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), "111\n");
    assert_eq!(bench.value(), "7");
}

/// To the shell alone, while the command runs: once that has ended.
#[test]
fn spl_hostid_is_put_back_after_a_sigterm() {
    // autorewritten
    let bench = HostidBench::new();
    let sh = bench.start(222, &bench.until_let_end("command"));
    bench.wait_for("222");
    let pid = i32::try_from(sh.id()).unwrap();
    assert!(crate::sys::send_signal(pid, crate::sys::SIGTERM));
    bench.let_end("command");
    let o = ended(sh);
    assert_eq!(o.status.code(), Some(143), "{}", err_of(&o));
    assert_eq!(bench.value(), "7");
}

/// And the command's status is kept.  (A directory in the file's place: no
/// write there, not even root's.)
#[test]
fn an_spl_hostid_that_cant_be_put_back_is_a_warning() {
    let bench = HostidBench::new();
    let p = bench.parameter.display();
    let o = ended(bench.start(333, &format!("rm {p} && mkdir {p}")));
    assert_eq!(o.status.code(), Some(0));
    let warning = "warning: spl_hostid can not be put back to 7, so ";
    assert_has!(err_of(&o), warning);
}

/// The second waits for the first's put-back.  Without the lock it would save
/// the first one's 444 and put it back last.
#[test]
fn two_commands_under_a_hostid_take_turns() {
    // autorewritten
    let flock = Command::new("sh").args(["-c", "command -v flock"]).output();
    if !flock.unwrap().status.success() {
        eprintln!("skipped: no flock");
        return;
    }
    let bench = HostidBench::new();
    let first = bench.start(444, &bench.until_let_end("first"));
    bench.wait_for("444");
    let second = bench.start(555, &bench.until_let_end("second"));
    // Time for the second to go on, if nothing held it.
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(bench.value(), "444");
    bench.let_end("first");
    assert_eq!(ended(first).status.code(), Some(0));
    bench.wait_for("555");
    bench.let_end("second");
    assert_eq!(ended(second).status.code(), Some(0));
    assert_eq!(bench.value(), "7");
}

// Names that sh would read something into.

/// A name with a blank and what counts to sh inside '...' or "...", but a
/// backslash (which can't be in a directory's name on the ESP, as the dump
/// has it).  `shell_quote` and `dq_escape` both change it, so a script that
/// holds it as it is put it in unquoted.
const ODD: &str = "o'd \"$x`y";

/// `ODD` in a script, as `shell_quote` writes it and as `dq_escape` does.
const ODD_QUOTED: [&str; 2] = [r#"o'\''d "$x`y"#, r#"o'd \"\$x\`y"#];

/// S as it stands inside a JSON string.
fn in_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The corpus's dump GUEST with each of OLD, wherever it stands in the text,
/// made NEW, JSON too (`in_json`).
fn renamed(guest: &str, old: &[&str], new: &str) -> String {
    let mut j = corpus_json(guest);
    for o in old {
        assert!(j.contains(o), "{guest}: {o}");
        j = j.replace(o, new);
    }
    j
}

/// The plan of dump J with ARGS, its disks on sdq, sdr and so on.
fn built_on_all(j: &str, args: &[&str]) -> Built {
    let layout = Layout::from_json(json(j)).unwrap();
    let targets = ('q'..='z').map(|c| format!("sd{c}"));
    let mut on = mapping(&[]);
    let disks = layout.disks.iter().map(|d| d.name.clone());
    on.pairs = disks.zip(targets).collect();
    assert_eq!(on.pairs.len(), layout.disks.len());
    build(&layout, &options(args), &on)
}

/// B's scripts of every stage, each with its stage's name and its shell: the
/// text after the shell's -c, in a chroot or not.
fn scripts(b: &Built) -> Vec<(&'static str, &str, &str)> {
    // autorewritten
    let mut scripts = Vec::new();
    for stage in Stage::ALL {
        for c in b.stage(stage) {
            let shell = c
                .argv
                .windows(3)
                .find(|w| ["sh", "bash", "/bin/sh"].contains(&&*w[0]) && w[1] == "-c");
            if let Some([sh, _, script]) = shell {
                scripts.push((stage.name(), &**sh, &**script));
            }
        }
    }
    scripts
}

/// The one of B's scripts that holds PART.
fn script_with(b: &Built, part: &str) -> String {
    let mut found = scripts(b);
    found.retain(|(_, _, script)| script.contains(part));
    // (The archiver is looked at again before the snapshots stage.)
    found.dedup_by(|a, b| a.2 == b.2);
    assert_eq!(found.len(), 1, "scripts with {part}: {found:?}");
    found[0].2.to_string()
}

#[test]
fn an_odd_target_is_quoted_in_every_script() {
    let target = "/mnt/new d'isk\"$HOME`id`\nz";
    let b = built(&["--target", target]);
    let scripts = scripts(&b);
    assert!(!scripts.is_empty());
    for (stage, sh, script) in scripts {
        assert_lacks!(script, target, "{stage}, unquoted");
        assert_syntax(sh, script, stage);
    }
}

/// A name of the source's (a mount point's, crypttab's, an md array's, a
/// directory's on the ESP) stands in every script quoted, and each script
/// that has it is one its shell can read.
#[test]
fn odd_names_are_quoted_in_every_script() {
    // autorewritten
    let odd = in_json(ODD);
    let (mount_point, esp_dir) = (format!("/{odd}"), format!("EFI/{odd}"));
    let array = format!("\"devname\": \"{odd}\"");
    let ubuntu = ["EFI/ubuntu", "EFI\\\\ubuntu"];
    for (guest, old, new, args) in [
        (
            "elementary8-luks",
            &ubuntu[..],
            &esp_dir,
            &["--removable"][..],
        ),
        ("elementary8-luks", &["cryptdata"], &odd, &[]),
        ("debian13-stack", &["md1_crypt"], &odd, &[]),
        ("debian13-stack", &["\"devname\": \"0\""], &array, &[]),
        ("debian13-stack", &["/srv"], &mount_point, &[]),
        ("anduinos2", &["/home"], &mount_point, &[]),
    ] {
        let b = built_on_all(&renamed(guest, old, new), args);
        let mut held = 0;
        for (stage, sh, script) in scripts(&b) {
            let case = format!("{guest} {old:?}, {stage}");
            assert_lacks!(script, ODD, "{case}, unquoted");
            if ODD_QUOTED.iter().any(|quoted| script.contains(quoted)) {
                held += 1;
                assert_syntax(sh, script, &case);
            }
        }
        assert!(held > 0, "{guest} {old:?}: in no script");
    }
}

// The messages in scripts that name a directory on the ESP, the archiver, or
// a disk say the name as it is, whatever is in it, and the check they belong
// to still fails with its own status.

/// SCRIPT run over the programs in BIN: its status and what it said.
fn run_check(t: &TempDir, script: &str, bin: &str) -> (Option<i32>, String) {
    let o = run_script(script, bin, t.path(), &t.path().join("tmp"), None);
    (o.status.code(), err_of(&o))
}

/// By a grub-install that writes nothing.
#[test]
fn removables_check_shows_an_odd_directory_as_it_is() {
    // autorewritten
    let t = TempDir::new("odd-esp-dir");
    let ubuntu = ["EFI/ubuntu", "EFI\\\\ubuntu"];
    let j = renamed(
        "elementary8-luks",
        &ubuntu,
        &format!("EFI/{}", in_json(ODD)),
    );
    let script = script_with(&built_on_all(&j, &["--removable"]), "--removable: ");
    let target = format!("{}/t", t.path().display());
    let grub_install = "case $* in *--help) echo --no-extra-removable ;; esac";
    let bin = fakes(t.path(), &[("chroot", grub_install.into())]);
    let (code, said) = run_check(&t, &script.replace("/mnt/bko-target", &target), &bin);
    assert_eq!(
        said,
        format!(
            "--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/{ODD}/shimx64.efi or grubx64.efi after grub-install\n"
        )
    );
    assert_eq!(code, Some(1));
}

/// An archiver that has none of the options.  (dash's echo would end the
/// message at \c.)
#[test]
fn the_archivers_check_shows_an_odd_archiver_as_it_is() {
    // autorewritten
    let t = TempDir::new("odd-archiver");
    let odd = format!("{ODD}\\cz");
    let bin = fakes(t.path(), &[(&odd, "echo Usage".into())]);
    let archiver = format!("{bin}/{odd}");
    let args = ["--repo", "/srv/r", "--archiver", &archiver];
    let b = built_on_all(&corpus_json("anduinos2"), &args);
    // What the plan asks the archiver for: the shared snapshots' too.
    for option in [
        "--numeric-id",
        "--target-metadata",
        "--strict-exit",
        "--exact",
        "--clone-from",
    ] {
        assert_one_is!(b.restore_options, option);
    }
    // (exec.rs tells the step by these words.)
    let script = script_with(&b, " restore --help > ");
    let run_dir = t.path().join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let script = script.replace(RUN_DIR, run_dir.to_str().unwrap());
    let (code, said) = run_check(&t, &script, &bin);
    assert_eq!(
        said,
        format!(
            "{archiver} has no restore --exact, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\n"
        )
    );
    assert_eq!(code, Some(1));
}

/// open's look at the LV's size: another size there.
#[test]
fn opens_check_shows_an_odd_disk_as_it_is() {
    // autorewritten
    let t = TempDir::new("odd-disk");
    let odd = format!("{ODD}\\cz");
    let j = sample::fittable_lvm(false).replace("vda", &in_json(&odd));
    let b = built_on_all(&j, &["--fit", &format!("{odd}=fill")]);
    let script = script_with(&b, "the table there is this layout's");
    let bin = fakes(t.path(), &[("lvs", "echo '  5'".into())]);
    let (code, said) = run_check(&t, &script, &bin);
    assert_eq!(code, Some(1), "{said}");
    let start = format!(
        "{odd} -> /dev/sdq: the table there is this layout's, and vg0/root is 5 bytes there, this plan makes it "
    );
    assert!(said.starts_with(&start), "{said}");
    assert_has!(
        said,
        format!(
            ": --fit {odd}=fill-lv made it; run the stages with the fit that wrote it, or --erase /dev/sdq to start again\n"
        )
    );
}

// New scripts take their values as arguments.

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

/// The source files under DIR, without those of tests, into OUT.
fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    // autorewritten
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_str().unwrap();
        if path.is_dir() {
            if !["scenarios", "tests"].contains(&name) {
                source_files(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.ends_with("tests.rs")
            && !["testutil.rs", "scenarios.rs"].contains(&name)
        {
            out.push(path);
        }
    }
}

/// The scripts in TEXT, a source file's: an argument -c (or -ec) soon after a
/// shell's name, however the two are put together, and after it no literal
/// and no constant.
fn hand_quoted(text: &str) -> usize {
    // autorewritten
    const SHELLS: [&str; 5] = ["\"sh\"", "/sh\"", "\"bash\"", "/bash\"", "\"dash\""];
    // (A test module may be `pub(crate)`, for others' tests: geli.rs's.)
    let code = text.split("\nmod tests {").next().unwrap_or_default();
    let code = code.split("\npub(crate) mod tests {").next();
    let lines = code.unwrap_or_default().lines();
    let code: String = lines
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(|l| l.chars().filter(char::is_ascii_graphic))
        .collect();
    let is_hand_quoted = |at: usize| {
        let Some((option, after)) = code[at + 2..].split_once('"') else {
            return false;
        };
        let before = &code[at.saturating_sub(60)..at];
        option.ends_with('c')
            && option.bytes().all(|b| b.is_ascii_lowercase())
            && SHELLS.iter().any(|sh| before.contains(sh))
            && !starts_with_fixed_text(after)
    };
    let options = code.match_indices("\"-");
    options.filter(|(at, _)| is_hand_quoted(*at)).count()
}

/// Whether the argument after an option, in CODE without blanks, is a literal
/// or a constant.
fn starts_with_fixed_text(mut code: &str) -> bool {
    // autorewritten
    const BETWEEN: [&str; 9] = [
        ".into()",
        ".to_string()",
        ".to_owned()",
        ",",
        "&",
        ")",
        "]",
        ".arg(",
        ".args(",
    ];
    while let Some(rest) = BETWEEN.iter().find_map(|x| code.strip_prefix(x)) {
        code = rest;
    }
    let in_path = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':';
    let path = code.split(|c| !in_path(c)).next().unwrap_or_default();
    let name = path.rsplit(':').next().unwrap_or_default();
    let is_constant = name.starts_with(|c: char| c.is_ascii_uppercase())
        && !name.bytes().any(|b| b.is_ascii_lowercase());
    is_constant
        || ["\"", "r\"", "r#"]
            .iter()
            .any(|quote| code.starts_with(quote))
}

#[test]
fn a_hand_quoted_script_is_told_from_a_fixed_one() {
    // autorewritten
    for code in [
        r#"Cmd::new(&["sh", "-c", &format!("rm {f}")])"#,
        "vec![\"chroot\".into(), t, \"bash\".into(),\n    \"-ec\".into(), script]",
        r#"a.push("sh".to_string()); a.push("-c".to_string()); a.push(text);"#,
        r#"Command::new("/bin/sh").env("A", a).arg("-c").arg(&script)"#,
    ] {
        assert_eq!(hand_quoted(code), 1, "{code}");
    }
    for code in [
        r#"Cmd::new(&["chroot", t, "sh", "-c", super::ONE_IMAGE, "sh", k])"#,
        r#"Cmd::new(&["sh", "-c", "exec \"$@\"", "sh", k])"#,
        r#"Cmd::new(&["stat", "-c", &format])"#,
        r#"// Cmd::new(&["sh", "-c", &script])"#,
    ] {
        assert_eq!(hand_quoted(code), 0, "{code}");
    }
}

/// A new step that needs a shell has a fixed text, a literal or a constant,
/// and its values as "$1", "$2": `Cmd::script`.
#[test]
fn no_new_hand_quoted_scripts() {
    // autorewritten
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_files(&src, &mut files);
    let mut too_many = Vec::new();
    for path in files {
        let name = path.strip_prefix(&src).unwrap().to_str().unwrap();
        let is = hand_quoted(&std::fs::read_to_string(&path).unwrap());
        let listed = HAND_QUOTED_SCRIPTS.iter().find(|(file, _)| *file == name);
        let was = listed.map_or(0, |(_, n)| *n);
        if is > was {
            too_many.push(format!("src/{name}: {is}, {was} before"));
        }
    }
    assert_empty!(
        too_many,
        "`sh -c` scripts put together from values: give a new one a fixed text and its values as \"$1\", \"$2\" (Cmd::script, load/commands.rs)\n"
    );
}
