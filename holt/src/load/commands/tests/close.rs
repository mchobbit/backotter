//! Tests of commands/close.rs, and of the plan of the mount, restore and boot
//! stages before it.

use super::{
    add_disk_like, at_mut, built, built_from, built_on, corpus, err_of, fakes, freebsd_plan,
    freebsd_zfs_with, json, out_of, run_script, run_script_in, shells, steps, text,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::atimes::assert_atimes_by_bash;
use crate::load::{Stage, archcap, archprofile};
use crate::testutil::TempDir;

// A plan from the mount stage to the close stage.

const FROM_REPO: [&str; 4] = ["--repo", "/srv/repo", "--password-file", "/run/pw"];

fn restore_text(args: &[&str]) -> String {
    text(built(args).stage(Stage::Restore))
}

#[test]
fn root_is_mounted_before_boot_and_swap_not_at_all() {
    // autorewritten
    let mount = text(built(&FROM_REPO).stage(Stage::Mount));
    assert_order!(
        mount,
        [
            "mount -t btrfs -o subvol=@rootfs /dev/vdb3 /mnt/bko-target\n",
            "mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/boot\n",
        ]
    );
    assert_lacks!(mount, "swap");
}

/// Without the backup tool's own files.
#[test]
fn everything_is_restored_by_rustic() {
    // autorewritten
    let restore = restore_text(&FROM_REPO);
    assert_has!(
        restore,
        format!(
            "RUSTIC_STRICT_EXIT=true rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n",
            archprofile::path()
        )
    );
    assert_atimes_by_bash(&restore);
}

#[test]
fn without_a_repository_the_restore_stage_says_so() {
    assert_has!(restore_text(&[]), "no --repo");
}

const FROM_SFTP: [&str; 6] = [
    "--repo",
    "sftp://bko@nas.local:2222/srv/bko/l",
    "--password-file",
    "/run/pw",
    "--ssh-key",
    "/run/k",
];

/// An sftp repository (`crate::sftp`): rustic-bko's opendal:sftp, the
/// address and the key in the restore's variables.
#[test]
fn an_sftp_repositorys_address_is_in_the_restores_variables() {
    assert_has!(
        restore_text(&FROM_SFTP),
        format!(
            "RUSTIC_STRICT_EXIT=true OPENDAL_ENDPOINT=ssh://nas.local:2222 OPENDAL_ROOT=/srv/bko/l OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=bko OPENDAL_KEY=/run/k rustic-bko -P {} --repository opendal:sftp --password-file /run/pw --no-progress restore ",
            archprofile::path()
        )
    );
}

/// --repo-file (`crate::repofile`): no repository in any argument or
/// script, the file's path in the variables of every archiver step and
/// of no other; else the restore is --repo's.
#[test]
fn a_repo_files_repository_is_in_no_command() {
    // autorewritten
    let b = built(&["--repo-file", "/run/url", "--password-file", "/run/pw"]);
    let restore = text(b.stage(Stage::Restore));
    assert_lacks!(restore, "--repository");
    assert_lacks!(restore, "rest:");
    assert_has!(
        restore,
        format!(
            "RUSTIC_STRICT_EXIT=true BKO_REPO_FILE=/run/url rustic-bko -P {} --password-file /run/pw --no-progress restore ",
            archprofile::path()
        )
    );
    let of_file = format!("of {},", crate::repofile::STANDS_FOR);
    assert_eq!(
        restore.replace("BKO_REPO_FILE=/run/url ", ""),
        restore_text(&FROM_REPO)
            .replace("--repository /srv/repo ", "")
            .replace("of /srv/repo,", &of_file)
    );
    let variable = ("BKO_REPO_FILE".to_string(), "/run/url".to_string());
    for c in b.stage(Stage::Restore) {
        assert_eq!(c.env.contains(&variable), c.archiver, "{}", c.shell());
    }
}

/// The archiver's thread cap (archcap.rs): its variables in every archiver
/// step's, and in no other's.
#[test]
fn archiver_threads_are_in_the_archivers_variables() {
    // autorewritten
    let args = [&FROM_REPO[..], &["--archiver-threads", "2"]].concat();
    let b = built(&args);
    assert_has!(
        text(b.stage(Stage::Restore)),
        format!(
            "RUSTIC_STRICT_EXIT=true BKO_ARCHIVER_THREADS=2 GOMAXPROCS=2 RAYON_NUM_THREADS=2 rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id ",
            archprofile::path()
        )
    );
    assert!(b.stage(Stage::Restore).iter().any(|c| c.archiver));
    for c in b.stage(Stage::Restore) {
        let cap = c.archiver.then_some(2);
        assert_eq!(archcap::of_env(&c.env), cap, "{}", c.shell());
    }
}

#[test]
fn archiver_threads_come_after_the_sftp_variables() {
    let args = [&FROM_SFTP[..], &["--archiver-threads", "1"]].concat();
    assert_has!(
        restore_text(&args),
        " OPENDAL_KEY=/run/k BKO_ARCHIVER_THREADS=1 GOMAXPROCS=1 RAYON_NUM_THREADS=1 rustic-bko -P "
    );
}

#[test]
fn no_archiver_threads_and_0_of_them_set_nothing() {
    let restore = restore_text(&FROM_REPO);
    assert_lacks!(restore, "BKO_ARCHIVER_THREADS");
    assert_lacks!(restore, "GOMAXPROCS");
    let zero = [&FROM_REPO[..], &["--archiver-threads", "0"]].concat();
    assert_eq!(restore_text(&zero), restore);
}

#[test]
fn the_boot_stage_puts_the_atimes_back_that_it_moved() {
    // autorewritten
    let boot = text(built(&FROM_REPO).stage(Stage::Boot));
    assert_atimes_by_bash(&boot);
    assert_has!(
        boot,
        "chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"
    );
    assert_has!(boot, "chroot /mnt/bko-target env LANG=C update-grub\n");
    assert_order!(
        boot,
        [
            "atimes.before",
            "chroot /mnt/bko-target update-initramfs -u -k all\n",
            "gzip -dc /run/bko-holt/atimes.before.gz | LC_ALL=C comm -z -23 - <(",
            " atimes-back'\n",
        ]
    );
    assert_lacks!(boot, "> /run/bko-holt/atimes.after");
}

/// The first command of B's close stage.
fn first_of_close(b: &Built) -> String {
    let close = text(b.stage(Stage::Close));
    let mut commands = close.lines().filter(|l| !l.starts_with('#'));
    commands.next().unwrap_or_default().to_string()
}

/// The tree's umount --recursive, unless nothing is mounted there.
#[test]
fn close_unmounts_the_tree_first() {
    // autorewritten
    let first = first_of_close(&built(&FROM_REPO));
    assert!(
        first.starts_with("sh -c 'if mountpoint -q /mnt/bko-target; then umount --recursive /mnt/bko-target; else "),
        "{first}"
    );
    assert!(
        first.ends_with(" umount-tree /mnt/bko-target; fi'"),
        "{first}"
    );
}

/// Ubuntu Core mounts nothing at the target itself, only under
/// run/mnt: close takes those off with umount-tree, not `umount
/// --recursive` of the target (which fails, "not mounted").
#[test]
fn close_without_a_root_mount() {
    // autorewritten
    let b = built_from(&corpus("uc24"), &[]);
    assert!(!b.mount_points.contains(&"/mnt/bko-target".to_string()));
    assert_one_is!(b.mount_points, "/mnt/bko-target/run/mnt/data");
    let first = first_of_close(&b);
    assert!(first.ends_with(" umount-tree /mnt/bko-target"), "{first}");
    assert_lacks!(
        text(b.stage(Stage::Close)),
        "umount --recursive /mnt/bko-target\n"
    );
}

// Close's script for other mount namespaces that have the target.

/// Processes in a fake /proc: PID, mount namespace, name, and whether it has
/// the target mounted.  Ours is mnt:[1].
const PROCESSES: [(&str, &str, &str, bool); 7] = [
    ("self", "mnt:[1]", "sh", false),
    ("27677", "mnt:[2]", "(udev-worker)", true),
    ("464", "mnt:[3]", "systemd-resolve", true),
    ("468", "mnt:[2]", "systemd-udevd", true),
    ("500", "mnt:[1]", "bash", false),
    ("510", "mnt:[2]", "udevadm", true),
    ("520", "mnt:[1]", "bash", true),
];

/// What B's script for other namespaces unmounts by the shell SH, on a machine
/// of `PROCESSES` that have `MOUNT_POINT` mounted: "PID MOUNT POINT" each.
///
/// The worker (27677) is gone by the time nsenter opens its namespace.
fn unmounted_elsewhere(b: &Built, mount_point: &str, sh: &[&str]) -> String {
    // autorewritten
    let t = TempDir::new("close-ns");
    let (proc, log) = (t.path().join("proc"), t.path().join("log"));
    for (pid, namespace, name, has_target) in PROCESSES {
        let p = proc.join(pid);
        std::fs::create_dir_all(p.join("ns")).unwrap();
        std::os::unix::fs::symlink(namespace, p.join("ns/mnt")).unwrap();
        std::fs::write(p.join("comm"), format!("{name}\n")).unwrap();
        let mounts = if has_target {
            format!("22 1 0:40 / {mount_point} rw,relatime shared:9 - zfs rpool/ROOT/ubuntu rw\n")
        } else {
            "21 1 0:20 / / rw - ext4 /dev/vda1 rw\n".to_string()
        };
        std::fs::write(p.join("mountinfo"), mounts).unwrap();
    }
    // nsenter -t PID -m umount --recursive MOUNT_POINT
    let nsenter = r#"if [ "$2" = 27677 ]; then
    rm -r "$R/proc/27677"
    echo "nsenter: cannot open /proc/$2/ns/mnt: No such file or directory" >&2
    exit 1
fi
echo "$2 $6" >>"$R/log""#;
    let bin = fakes(t.path(), &[("nsenter", nsenter.into())]);

    let close = steps(b, Stage::Close);
    let script = close.iter().find(|c| c.contains("nsenter -t"));
    let script = script.expect("no script for other namespaces");
    let script = script.strip_prefix("sh -c ").unwrap();
    let script = script.replace("/proc/", &format!("{}/", proc.display()));
    let tmp = t.path().join("tmp");
    let o = run_script_in(sh, &script, &bin, t.path(), &tmp, None);
    std::fs::read_to_string(log)
        .unwrap_or_else(|_| panic!("{sh:?} {mount_point}: {}{}", out_of(&o), err_of(&o)))
}

/// As on an `ImgTest2` ubuntu24+img close (2026-12-15): the first process found
/// in udevd's namespace was a udev worker, gone before nsenter opened its
/// namespace; the namespace must still be done, by the next process in
/// it (udevd itself), or its copy of the target keeps the pool busy.
/// Each namespace is still done once (udevadm, a second live process in
/// udevd's, isn't entered again), and our own never (bash, in ours, has
/// the target too).
#[test]
fn close_namespaces_survive_a_process_gone() {
    // autorewritten
    for (b, mount_point) in [
        (built(&[]), "/mnt/bko-target"),
        (
            built_from(&corpus("uc24"), &[]),
            "/mnt/bko-target/run/mnt/data",
        ),
        (built(&["--target", "/mnt/bko.t"]), "/mnt/bko.t"),
    ] {
        for sh in shells() {
            assert_eq!(
                unmounted_elsewhere(&b, mount_point, &sh),
                format!("464 {mount_point}\n468 {mount_point}\n"),
                "{sh:?}"
            );
        }
    }
}

// The close stage really run by sh, ending at its first failure as exec does.

/// The programs that close runs, over what is there: files in $R.  `mounted`
/// is the tree, `busy-tree` keeps it so; `pool-P`, `md-N`, `open-NAME` (a LUKS
/// mapping) and `vg-VG` (a group in `md1_crypt`, up while `active-VG`) are what
/// is up, and `busy-X` keeps X so; `sb-DEV` is the superblock of an array's
/// member, and `bad-DEV` its wrong checksum.  Each call is written to
/// `calls`.  They fail as the real tools do.
const CLOSE_PROGRAMS: [(&str, &str); 13] = [
    (
        "umount",
        r#"echo "umount $*" >>"$R/calls"
for at; do :; done
[ ! -e "$R/busy-tree" ] || { echo "umount: $at: target is busy." >&2; exit 32; }
[ -e "$R/mounted" ] || { echo "umount: $at: not mounted." >&2; exit 32; }
rm "$R/mounted""#,
    ),
    // For a close that asks first.
    ("mountpoint", r#"[ -e "$R/mounted" ]"#),
    ("findmnt", r#"[ -e "$R/mounted" ]"#),
    (
        "bko-holt-fake",
        r#"echo "bko-holt $*" >>"$R/calls"
fail() { echo "bko-holt md-lbs: $1" >&2; exit 1; }
case $1 in
umount-tree) [ ! -e "$R/mounted" ] || rm "$R/mounted" ;;
md-lbs)
    [ -e "$R/sb-${2##*/}" ] || fail "$2: no md v1 superblock at byte $3"
    [ ! -e "$R/bad-${2##*/}" ] || fail "$2: the superblock's checksum doesn't match; left alone" ;;
esac"#,
    ),
    (
        "zpool",
        r#"echo "zpool $*" >>"$R/calls"
for p; do :; done
[ -e "$R/pool-$p" ] || { echo "cannot open '$p': no such pool" >&2; exit 1; }
[ "$1" = export ] || exit 0
[ ! -e "$R/busy-$p" ] || { echo "cannot export '$p': pool is busy" >&2; exit 1; }
rm "$R/pool-$p""#,
    ),
    (
        "mdadm",
        r#"echo "mdadm $*" >>"$R/calls"
fail() { echo "mdadm: $1" >&2; exit 1; }
case $1 in
--stop) [ -e "$2" ] || fail "error opening $2: No such file or directory"; rm "$2" ;;
--examine) [ -e "$R/sb-${2##*/}" ] || fail "No md superblock detected on $2." ;;
esac"#,
    ),
    (
        "cryptsetup",
        r#"echo "cryptsetup $*" >>"$R/calls"
case $1 in
status) [ -e "$R/open-$2" ] || { echo "/dev/mapper/$2 is inactive."; exit 4; } ;;
close)
    [ ! -e "$R/busy-$2" ] || { echo "Device $2 is still in use." >&2; exit 5; }
    [ -e "$R/open-$2" ] || { echo "Device $2 not found" >&2; exit 4; }
    rm "$R/open-$2" ;;
esac"#,
    ),
    (
        "vgs",
        r#"echo "vgs $*" >>"$R/calls"
for vg; do :; done
[ -e "$R/open-md1_crypt" ] && [ -e "$R/vg-$vg" ] || { echo "Volume group \"$vg\" not found" >&2; exit 5; }"#,
    ),
    (
        "vgchange",
        r#"echo "vgchange $*" >>"$R/calls"
for vg; do :; done
[ -e "$R/open-md1_crypt" ] && [ -e "$R/vg-$vg" ] || { echo "Volume group \"$vg\" not found" >&2; exit 5; }
rm -f "$R/active-$vg""#,
    ),
    ("zfs", ""),
    ("udevadm", ""),
    ("nsenter", ""),
    ("sleep", ""),
];

/// What a run of the close stage did.
struct Closed {
    ok: bool,
    out: String,
    err: String,
    calls: String,
}

/// The close stage of a plan, over `CLOSE_PROGRAMS`.
struct CloseBench {
    t: TempDir,
    bin: String,
    script: String,
    plan: Built,
}

impl CloseBench {
    /// GUEST's dump, on the disks PAIRS.
    fn new(guest: &str, pairs: &[(&str, &str)]) -> Self {
        // autorewritten
        let t = TempDir::new("close");
        let d = t.path().display().to_string();
        let plan = built_on(&corpus(guest), pairs, &["--target", &format!("{d}/target")]);
        assert_empty!(plan.problems);
        let ourselves = std::env::current_exe().unwrap().display().to_string();
        let script = format!("set -e\n{}", text(plan.stage(Stage::Close)))
            .replace(&ourselves, "bko-holt-fake")
            .replace("/dev/md/", &format!("{d}/md-"));
        let bin = fakes(t.path(), &CLOSE_PROGRAMS.map(|(p, s)| (p, s.into())));
        Self {
            t,
            bin,
            script,
            plan,
        }
    }

    /// Makes FILES of `CLOSE_PROGRAMS`' state.
    fn put(&self, files: &[&str]) {
        for f in files {
            std::fs::write(self.t.path().join(f), "").unwrap();
        }
    }

    fn remove(&self, file: &str) {
        std::fs::remove_file(self.t.path().join(file)).unwrap();
    }

    /// Those of FILES that are there.
    fn left<'a>(&self, files: &[&'a str]) -> Vec<&'a str> {
        let mut left = files.to_vec();
        left.retain(|f| self.t.path().join(f).exists());
        left
    }

    fn close(&self) -> Closed {
        // autorewritten
        let calls = self.t.path().join("calls");
        let _ = std::fs::remove_file(&calls);
        let tmp = self.t.path().join("tmp");
        let o = run_script(&self.script, &self.bin, self.t.path(), &tmp, None);
        Closed {
            ok: o.status.success(),
            out: out_of(&o),
            err: err_of(&o),
            calls: std::fs::read_to_string(&calls).unwrap_or_default(),
        }
    }

    /// `close`, which must work and leave none of UP.
    #[track_caller]
    fn closes(&self, up: &[&str]) -> Closed {
        let closed = self.close();
        assert!(closed.ok, "{}\n{}", closed.err, closed.calls);
        assert_empty!(self.left(up), "{}", closed.calls);
        closed
    }

    /// `close`, which must fail and say WHY.
    #[track_caller]
    fn fails(&self, why: &str) -> Closed {
        let closed = self.close();
        assert!(!closed.ok, "{}\n{}", closed.err, closed.calls);
        assert_has!(closed.err, why);
        closed
    }
}

// Audit r2rerun-1 and its neighbours (open-findings-A 2): close run again, or
// run when the failure came before mount, finds nothing mounted at the target,
// and some of what it closes closed.  A bare `umount --recursive` would exit 1
// there ("not mounted", util-linux 2.41), and the stage end before any closer.

/// What is up of Ubuntu's ZFS root before its close.
const ZFS_UP: [&str; 3] = ["mounted", "pool-rpool", "pool-bpool"];

fn zfs_root() -> CloseBench {
    CloseBench::new("ubuntu26-zfs", &[("vda", "vdb")])
}

#[test]
fn close_unmounts_the_tree_and_exports_the_pools() {
    // autorewritten
    let bench = zfs_root();
    bench.put(&ZFS_UP);
    let calls = bench.closes(&ZFS_UP).calls;
    let target = bench.t.path().join("target");
    assert_order!(
        calls,
        [
            &format!("umount --recursive {}\n", target.display()),
            "zpool export rpool\n",
            "zpool export bpool\n",
        ]
    );
    assert_lacks!(calls, "umount-tree");
}

#[test]
fn close_again_acts_on_nothing_that_is_closed() {
    let bench = zfs_root();
    bench.put(&ZFS_UP);
    bench.closes(&ZFS_UP);
    let calls = bench.closes(&ZFS_UP).calls;
    assert_lacks!(calls, "umount ");
    assert_lacks!(calls, "zpool export");
}

/// The pools are there, nothing was mounted.
#[test]
fn audit_r2rerun1_close_after_a_failed_format() {
    let bench = zfs_root();
    bench.put(&["pool-rpool", "pool-bpool"]);
    bench.closes(&ZFS_UP);
}

/// After the unmount: rpool's export, then bpool's (rpool exported by then).
#[test]
fn audit_r2rerun1_close_again_after_an_export_failed() {
    // autorewritten
    for pool in ["rpool", "bpool"] {
        let bench = zfs_root();
        bench.put(&ZFS_UP);
        let busy = format!("busy-{pool}");
        bench.put(&[&busy]);
        bench.fails(&format!("cannot export '{pool}': pool is busy"));
        assert_empty!(bench.left(&["mounted"]), "{pool}");
        bench.remove(&busy);
        bench.closes(&ZFS_UP);
    }
}

/// The first command fails the stage, loudly.
#[test]
fn close_of_a_busy_tree_touches_no_pool() {
    // autorewritten
    let bench = zfs_root();
    bench.put(&ZFS_UP);
    bench.put(&["busy-tree"]);
    let target = bench.t.path().join("target");
    let failed = bench.fails(&format!("umount: {}: target is busy.", target.display()));
    assert_eq!(bench.left(&ZFS_UP), ZFS_UP);
    assert_lacks!(failed.calls, "zpool");
    bench.remove("busy-tree");
    bench.closes(&ZFS_UP);
}

/// Nothing mounted (a stop in format).  The other pool is left imported for
/// the next close.
#[test]
fn close_tries_a_busy_pool_five_times() {
    // autorewritten
    let bench = zfs_root();
    let pools = ["pool-rpool", "pool-bpool"];
    bench.put(&pools);
    bench.put(&["busy-rpool"]);
    let calls = bench.fails("cannot export 'rpool': pool is busy").calls;
    let tries = calls.matches("zpool export rpool\n").count();
    assert_eq!(tries, 5, "{calls}");
    assert_eq!(bench.left(&pools), pools);
    bench.remove("busy-rpool");
    bench.closes(&pools);
}

// The same on md, LUKS and LVM: debian13-stack's close (its VG on md1_crypt,
// LUKS on md/1, md/0 for /boot).

/// What is up of debian13-stack before its close, but for its arrays'
/// superblocks.
const STACK_UP: [&str; 5] = [
    "mounted",
    "md-0",
    "md-1",
    "open-md1_crypt",
    "active-host-1-vg",
];

fn stack() -> CloseBench {
    CloseBench::new("debian13-stack", &[("vda", "vdb"), ("vdb", "vdc")])
}

/// The members of the array MD, as assemble's create names them.
fn members(bench: &CloseBench, md: &str) -> Vec<String> {
    let create = format!("mdadm --create {md} ");
    let assemble = steps(&bench.plan, Stage::Assemble);
    let create = assemble.iter().find(|c| c.starts_with(&create)).unwrap();
    let members = create.split(" /dev/").skip(2).map(str::to_string);
    let members: Vec<String> = members.collect();
    assert_eq!(members.len(), 2, "{create}");
    members
}

/// The array MD made, as far as FILE says it is up, with its superblocks.
fn make_array(bench: &CloseBench, md: &str, file: &str) {
    bench.put(&[file]);
    for member in members(bench, md) {
        bench.put(&[&format!("sb-{member}")]);
    }
}

fn open_stack(bench: &CloseBench) {
    make_array(bench, "/dev/md/0", "md-0");
    make_array(bench, "/dev/md/1", "md-1");
    bench.put(&["vg-host-1-vg"]);
    bench.put(&STACK_UP);
}

/// The members that md-lbs was run on, by CALLS.
fn sector_size_set(bench: &CloseBench, calls: &str) -> Vec<String> {
    let mut all = [members(bench, "/dev/md/0"), members(bench, "/dev/md/1")].concat();
    all.retain(|x| calls.contains(&format!("bko-holt md-lbs /dev/{x} ")));
    all
}

#[test]
fn close_takes_a_group_a_mapping_and_the_arrays_down() {
    // autorewritten
    let bench = stack();
    open_stack(&bench);
    let calls = bench.closes(&STACK_UP).calls;
    let d = bench.t.path().display();
    assert_order!(
        calls,
        [
            "vgchange --devicesfile  --devices /dev/mapper/md1_crypt --activate n host-1-vg\n",
            "cryptsetup close md1_crypt\n",
            &format!("mdadm --stop {d}/md-1\n"),
            &format!("mdadm --stop {d}/md-0\n"),
        ]
    );

    let again = bench.closes(&STACK_UP).calls;
    for never in ["vgchange ", "cryptsetup close", "mdadm --stop"] {
        assert_lacks!(again, never, "close again");
    }
}

/// Assemble failed after making the arrays and before luksFormat: nothing
/// mounted, no mapping and no group.
#[test]
fn close_after_a_partial_assemble_stops_the_arrays() {
    let bench = stack();
    make_array(&bench, "/dev/md/0", "md-0");
    make_array(&bench, "/dev/md/1", "md-1");
    let calls = bench.closes(&STACK_UP).calls;
    for md in ["md-0", "md-1"] {
        let d = bench.t.path().display();
        assert_has!(calls, format!("mdadm --stop {d}/{md}\n"));
    }
}

/// Close fails there, loudly; the arrays under it are left running.
#[test]
fn close_of_a_mapping_in_use_leaves_the_arrays_running() {
    let bench = stack();
    open_stack(&bench);
    bench.put(&["busy-md1_crypt"]);
    bench.fails("Device md1_crypt is still in use.");
    let under = ["md-0", "md-1", "open-md1_crypt"];
    assert_eq!(bench.left(&under), under);
    bench.remove("busy-md1_crypt");
    bench.closes(&STACK_UP);
}

// Audit review I-1 (LA2's gap): debian13-stack's assemble made md/0 and
// stopped (or failed) at md/1's `mdadm --create`, then `--only close`
// (bko-rescue's Start again).  md/1's members hold no superblock (the
// partition stage zeroed them), and the real `bko-holt md-lbs` exits 1 there
// ("no md v1 superblock at byte OFF").

/// Close skips those members, saying so, and ends 0; md/0's members are still
/// set.
#[test]
fn close_after_a_stop_at_the_second_md_create_ends_0() {
    // autorewritten
    let bench = stack();
    make_array(&bench, "/dev/md/0", "md-0");
    let Closed { out, calls, .. } = bench.closes(&STACK_UP);
    assert_eq!(
        sector_size_set(&bench, &calls),
        members(&bench, "/dev/md/0"),
        "{calls}"
    );
    for x in members(&bench, "/dev/md/1") {
        assert_has!(
            out,
            format!("/dev/{x}: no md superblock (its array wasn't made), nothing to set\n")
        );
    }
    let md1 = bench.t.path().join("md-1");
    assert_has!(
        out,
        format!("{}: not there, nothing to stop\n", md1.display())
    );
}

/// A normal close, or one after a stop after the creates.
#[test]
fn close_sets_every_members_sector_size_when_both_arrays_were_made() {
    let bench = stack();
    make_array(&bench, "/dev/md/0", "md-0");
    make_array(&bench, "/dev/md/1", "md-1");
    let Closed { out, calls, .. } = bench.closes(&STACK_UP);
    assert_eq!(sector_size_set(&bench, &calls).len(), 4, "{calls}");
    assert_lacks!(out, "nothing to set");
}

#[test]
fn close_fails_on_a_superblock_that_md_lbs_refuses() {
    let bench = stack();
    make_array(&bench, "/dev/md/0", "md-0");
    make_array(&bench, "/dev/md/1", "md-1");
    let bad = &members(&bench, "/dev/md/1")[0];
    bench.put(&[&format!("bad-{bad}")]);
    bench.fails(&format!(
        "bko-holt md-lbs: /dev/{bad}: the superblock's checksum doesn't match"
    ));
}

// cmds-1, the faulty member on a VM: RAID10 with a hot spare and a member the
// kernel had marked faulty and taken out of its slot.

/// The devices whose sector size close sets (`bko-holt md-lbs`).
fn md_lbs_devices(b: &Built) -> Vec<String> {
    let close = steps(b, Stage::Close);
    let args = close.iter().filter_map(|c| c.split(" md-lbs ").nth(1));
    args.map(|a| a.split(' ').next().unwrap().to_string())
        .collect()
}

/// Adds to V, ubuntu26-raid, a disk like vdd whose partition 2 is a member of
/// STATE in no slot of the array.
fn add_member(v: &mut Value, disk: &str, state: &str) {
    // autorewritten
    add_disk_like(v, "vdd", disk);
    let mut add = |path: &str, x: Value| at_mut(v, path).as_array_mut().unwrap().push(x);
    add("storage.md_arrays.0.slaves", format!("{disk}2").into());
    add(
        "storage.md_arrays.0.md.members",
        json(&format!(
            r#"{{"device": "{disk}2", "slot": "none", "state": "{state}"}}"#
        )),
    );
}

const ON_THEMSELVES: [(&str, &str); 6] = [
    ("vda", "vda"),
    ("vdb", "vdb"),
    ("vdc", "vdc"),
    ("vdd", "vdd"),
    ("vde", "vde"),
    ("vdf", "vdf"),
];

/// The faulty one is left out of the create, so close gives md-lbs (which
/// fixes a v1 superblock's logical block size) only the members made: one on
/// the left out member's target found no superblock and failed the load after
/// a restore that booted.  The others, the spare among them, still get it.
#[test]
fn md_close_leaves_out_a_faulty_member() {
    // autorewritten
    let mut v = corpus("ubuntu26-raid");
    add_member(&mut v, "vde", "spare");
    add_member(&mut v, "vdf", "faulty");
    let b = built_on(&v, &ON_THEMSELVES, &[]);
    assert_empty!(b.problems);
    assert_eq!(b.md_left_out, ["vdf2"]);
    assert_eq!(
        md_lbs_devices(&b),
        [
            "/dev/vda2",
            "/dev/vdb2",
            "/dev/vdc2",
            "/dev/vdd2",
            "/dev/vde2"
        ]
    );
}

#[test]
fn md_close_sets_every_member_when_none_is_faulty() {
    let mut v = corpus("ubuntu26-raid");
    add_member(&mut v, "vde", "spare");
    let b = built_on(&v, &ON_THEMSELVES[..5], &[]);
    assert_empty!(b.md_left_out);
    assert_eq!(md_lbs_devices(&b).len(), 5);
}

/// BSD night Z: close's list of what is mounted under the target, by its own
/// words, on `MidnightBSD` 4.1's `mount`: `mount -p`'s second word was "space"
/// for a dataset with a space in its name, and the rest was then busy.
#[test]
fn a_freebsd_mount_with_a_space_is_unmounted_at_the_close() {
    // autorewritten
    let mounts = "zroot/ROOT/default on /mnt/bko-target (zfs, local, noatime, nfsv4acls)
devfs on /dev (devfs)
zroot/with space on /mnt/bko-target/zroot/with space (zfs, local, nfsv4acls)
/dev/gpt/a on b on /mnt/bko-target/x (1) (ufs, local, soft-updates)
data on /mnt/bko-target/donn\u{e9}es (zfs, local)
";
    let close = steps(&freebsd_plan(&freebsd_zfs_with(&[], &[])), Stage::Close);
    let script = close.iter().find_map(|c| c.strip_prefix("sh -c ")).unwrap();
    let (list, _) = script.split_once(" | awk ").unwrap();
    let list = list.replace("LC_ALL=C.UTF-8 mount |", "cat |");
    let mut sh = std::process::Command::new("sh");
    sh.args(["-c", &format!("printf '%s' \"$0\" | {list}"), mounts]);
    let o = sh.env("LC_ALL", "C").output().unwrap();
    assert_eq!(
        out_of(&o),
        "/mnt/bko-target\n/dev\n/mnt/bko-target/zroot/with space\n/mnt/bko-target/x (1)\n/mnt/bko-target/donn\u{e9}es\n"
    );
}
