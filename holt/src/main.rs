// As in lib.rs: each binary is a crate of its own, which lib.rs's attribute
// does not reach.
#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

use bko_holt::load::jsonout;
use bko_holt::{eprint, eprintln, print, println};
use std::io::Write;
use std::process::ExitCode;

const USAGE: &str = "Usage: bko-holt dump [--compact] [--sysroot DIR]
       bko-holt load LAYOUT.json [--through STAGE | --only STAGE] [--commit] ...
       bko-holt report-bug [--output FILE] [--stderr FILE]... [-- LOAD-ARGS...]
       bko-holt recovery-key-file OUT
       bko-holt stick --json
       bko-holt stick --copy INSTALL_ID OUT --json
       bko-holt recovery-words OUT --json
       bko-holt luks-headers LAYOUT DIR --repo REPO|--repo-file FILE [--json] ...
       bko-holt snapshot-layout OUT --repo REPO|--repo-file FILE [--json] ...
       bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR
       bko-holt source open --disk DISK... [--key-file NAME=FILE]... [--json] ...
       bko-holt source close [--json]
       bko-holt -h | --help | -V | --version | --license

  dump        writes a JSON description of this system's disk layout
              and boot setup to standard output
  load        rebuilds disks from such a description, in stages
  report-bug  gathers what a BackOtter bug report needs (versions, dump,
              the last load run, logs) into one redacted file to attach
  recovery-key-file
              turns Ubuntu Core's recovery key (on standard input) into the
              key file cryptsetup and `load --key-file` take
  stick       reads the rescue stick's config partition (its machines),
              as JSON, for bko-rescue; with --copy, writes one machine's
              disk layout from it to a file for load
  recovery-words
              checks a BackOtter recovery key (its words on standard input)
              and writes the repository password it stands for, for
              bko-rescue
  luks-headers
              fetches the LUKS2 headers a dump kept from the backup into a
              new private directory, for load's --luks-header-dir
  snapshot-layout
              writes the disk layout a snapshot's own system.json carries
              to a new private file, for load
  rawpart-stage
              copies the raw partitions a dump lists (sparse, checked
              against its sizes and SHA-256s) into DIR, for a backup to
              take with DIR bind-mounted at TREE/.bko-holt/rawpart
  source      opens a machine's internal disks read-only, layer by layer
              (md, LUKS, LVM, ZFS, btrfs), and mounts its installed system
              read-only for a backup to read; `source close` closes it all

`bko-holt dump --help`, `bko-holt load --help`, `bko-holt report-bug --help`
and `bko-holt source --help` say more.

bko-holt is free software under the GNU GPL, version 3 or later, and comes
with NO WARRANTY.  `bko-holt --license` prints the license.
Source: https://github.com/mchobbit/backotter
";

/// The GPL's text, carried in the binary so every image that ships bko-holt
/// ships its license too.
const LICENSE: &str = include_str!("../LICENSE");

const DUMP_USAGE: &str =
    "Usage: bko-holt dump [--compact] [--only-disk DISK]... [--exclude-disk DISK]...
                     [--sysroot DIR | --disk DEV...]
                     [--keep-luks-header DEV]... [--luks-header-dir DIR]
                     [--keyboard-desktop]

Writes a JSON description of this system's disk layout and boot
setup to standard output: disks and partition tables, boot code, md RAID,
device-mapper, LVM, LUKS, ZFS and btrfs, filesystems and their features,
mounts, fstab and crypttab, UEFI or BIOS boot entries, the boot loader and
its configuration, kernels and initramfs.

Run it as root: partition tables, superblocks and LVM/ZFS labels are read
from the devices themselves.  As another user it falls back to udev's
records and says so under \"warnings\".

  --compact       one line of JSON instead of an indented document
  --only-disk DISK
                  leave out every other whole disk, its partitions and what
                  sits on such disks alone (an md array, an opened LUKS
                  container, a ZFS pool) (nvme0n1; repeat for more), so that
                  a rescue stick or a backup drive plugged in stays out of
                  the layout
  --exclude-disk DISK
                  leave out this whole disk and its partitions (repeat for
                  more), as --only-disk leaves out the disks it doesn't name:
                  --exclude-disk sdb.  Leaving out a disk the system needs is
                  refused, by either flag: one with a file system it mounts
                  at /, /boot, /usr, /var, /home and the like, a PV of a
                  volume group with an active LV, or a vdev of such a ZFS
                  pool; and for --exclude-disk, one with active swap.  For
                  both flags DISK is a kernel name (sdb; on FreeBSD da0), a
                  /dev path, a /dev/disk/by-id link or the disk's serial.
                  Linux and FreeBSD only
  --disk DEV      describe the system on these disks instead (Linux only):
                  one that can't run bko-holt itself (Redox, Sculpt OS), or
                  Tiny Hat offline, read off its disks attached here
  --sysroot DIR   describe the tree under DIR (its own sys/, proc/, dev/,
                  etc/, run/ and boot/) instead of this system, running no
                  commands; for tests
  --keep-luks-header DEV
                  save the LUKS2 header on DEV (vda5) byte for byte, for load
                  to write back instead of making a new one (its volume key,
                  keyslots and tokens kept); always done for Ubuntu Core's
                  encrypted partitions; `all` for every LUKS2 container
                  (LUKS1 ones are left to load, which makes them anew)
  --luks-header-dir DIR
                  where those header files go (default /run/bko-holt/luks-headers):
                  a directory of yours, under directories only root or you
                  can change, none sticky (never under /tmp); made 0700;
                  keep them with the dump: load looks beside it, or in its
                  --luks-header-dir; the backup keeps them in the snapshot at
                  /.bko-holt/luks-headers, where `bko-holt luks-headers` reads them
  --keyboard-desktop
                  the keyboard section lists the users' own desktop layouts
                  too (KDE, GNOME, Xfce, sway, Hyprland, COSMIC), read from
                  their homes: no user name is written; not with --disk
  -h, --help      show this help

Exit status: 0 on success, 2 for bad arguments, 3 when the system isn't
one bko-holt supports (the message then lists those it does).
SOURCE_DATE_EPOCH, when set, fixes the report's timestamp.
";

/// The hidden helpers load's stages run that write to a disk or a tree:
/// under `BKO_HOLT_NO_COMMIT` they refuse to run at all (load never runs them
/// without --commit, which the variable refuses, so only a bug or a hand
/// would).
const WRITING_HELPERS: [&str; 19] = [
    "snapcore-boot-areas",
    "boot-areas",
    "md-lbs",
    "umount-tree",
    "efi-dedupe",
    "grub-prefix",
    "grub-meta",
    "no-label",
    "luks1-digest",
    "raw-write",
    "write-table",
    "rewrite",
    "fat-set",
    "ufs-id",
    bko_holt::load::snapshots::VERB,
    "log-copy",
    "atimes-back",
    "ovl-origin",
    "root-meta",
];

/// The flags dump takes a value after, for `--json`'s first pass.
const DUMP_VALUE_FLAGS: &[&str] = &[
    "--disk",
    "--only-disk",
    "--exclude-disk",
    "--keep-luks-header",
    "--luks-header-dir",
    "--sysroot",
];

fn main() -> ExitCode {
    // autorewritten
    // std::env::args() would panic on an argument that isn't UTF-8.
    let given: Vec<_> = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect();
    let odd = given.iter().position(Result::is_err);
    let args: Vec<String> = given.into_iter().flatten().collect();
    if let Some(i) = odd {
        return not_utf8(i + 1, &args);
    }
    let code = command(&args);
    // What was printed is most commands' result: cut short, it doesn't end
    // with 0 (nor does load's, which looks itself).
    if args.first().is_some_and(|a| a == "load") {
        return code;
    }
    if let Some(e) = print::lost() {
        eprintln!("bko-holt: standard output: {e}");
        if code == ExitCode::SUCCESS && !tells_what_it_did(&args) {
            return ExitCode::from(1);
        }
    }
    code
}

/// Whether ARGS' status says what the command made, wrote or closed: true
/// still when its text was cut short (`source close`'s 1 would have the
/// stick call for a reboot over disks that are closed).  `source open`'s
/// isn't one: what it opened is only in its text.
fn tells_what_it_did(args: &[String]) -> bool {
    // autorewritten
    let Some((cmd, rest)) = args.split_first() else {
        return false;
    };
    let has = |flag: &str| rest.iter().any(|a| a == flag);
    if has("--help") || has("-h") {
        return false;
    }
    match cmd.as_str() {
        "recovery-key-file" | "recovery-words" | "luks-headers" | "snapshot-layout" => true,
        "source" => rest.first().is_some_and(|a| a == "close"),
        "stick" => has("--copy") || has("--boot-default"),
        cmd => WRITING_HELPERS.contains(&cmd),
    }
}

/// Argument N isn't UTF-8; READABLE are those that are.  It isn't quoted:
/// it may hold a repository's password.
fn not_utf8(n: usize, readable: &[String]) -> ExitCode {
    // autoreviewed: original kept
    let line = format!(
        "bko-holt: argument {n} isn't UTF-8 text, which bko-holt can't take: give a file by a path in UTF-8, such as a symbolic link to it"
    );
    if readable.iter().any(|a| jsonout::is_json_flag(a)) {
        jsonout::write_stdout(&jsonout::error_doc(2, jsonout::ErrorCode::BadArgs, &line));
    }
    eprintln!("{line}");
    ExitCode::from(2)
}

/// Runs the command ARGS names: its exit status.
fn command(args: &[String]) -> ExitCode {
    // autorewritten
    if let Some(verb) = args.first()
        && WRITING_HELPERS.contains(&verb.as_str())
        && jsonout::no_commit().is_some()
    {
        eprintln!("{}", jsonout::helper_refusal(verb));
        return ExitCode::from(2);
    }
    match args.first().map(String::as_str) {
        Some("dump") => dump(&args[1..]),
        Some("load") => load(&args[1..]),
        Some("report-bug") => bko_holt::bugreport::main(&args[1..]),
        Some("recovery-key-file") => {
            ExitCode::from(bko_holt::snapcore::recovery_key_main(&args[1..]))
        }
        Some("stick") => ExitCode::from(bko_holt::stick::main(&args[1..])),
        Some("recovery-words") => ExitCode::from(bko_holt::recoverycmd::main(&args[1..])),
        Some("luks-headers") => ExitCode::from(bko_holt::luksfetch::main(&args[1..])),
        Some("snapshot-layout") => ExitCode::from(bko_holt::snaplayout::main(&args[1..])),
        Some("source") => ExitCode::from(bko_holt::source::main(&args[1..])),
        // Not in the usage: run by load's close, partition and boot stages.
        Some("snapcore-boot-areas" | "boot-areas") => {
            ExitCode::from(bko_holt::load::snapcore::boot_areas_main(&args[1..]))
        }
        Some("md-lbs") => ExitCode::from(bko_holt::mdsb::main(&args[1..])),
        Some("umount-tree") => ExitCode::from(bko_holt::load::umounttree::main(&args[1..])),
        Some("efi-dedupe") => ExitCode::from(bko_holt::load::efidedupe::main(&args[1..])),
        Some("grub-prefix") => ExitCode::from(bko_holt::load::grubprefix::main(&args[1..])),
        Some("grub-meta") => ExitCode::from(bko_holt::load::grubmeta::main(&args[1..])),
        Some("no-label") => ExitCode::from(bko_holt::load::nolabel::main(&args[1..])),
        Some("luks1-digest") => ExitCode::from(bko_holt::load::luks1digest::main(&args[1..])),
        Some("raw-write") => ExitCode::from(bko_holt::load::rawvol::main(&args[1..])),
        // Reads and writes nothing but its report: load's boot stage on
        // GNOME OS (load/gnomeos.rs).
        Some("gnomeos-check") => ExitCode::from(bko_holt::load::gnomeos::main(&args[1..])),
        // Reads and writes nothing but its report: load's boot stage on
        // ZimaOS (load/zimaos.rs).
        Some("zimaos-check") => ExitCode::from(bko_holt::load::zimaos::main(&args[1..])),
        // Reads one disk's GPT for the ZimaOS dump's scan of this machine's
        // disks, in a process of its own (zimaos.rs `host_disks`).
        Some(bko_holt::zimaos::READ_GPT) => {
            ExitCode::from(bko_holt::zimaos::read_gpt_main(&args[1..]))
        }
        Some("rawpart-stage") => ExitCode::from(bko_holt::rawpart::main(&args[1..])),
        Some("write-table") => ExitCode::from(bko_holt::load::writetable::main(&args[1..])),
        Some("rewrite") => ExitCode::from(bko_holt::load::rewrite::main(&args[1..])),
        Some("ufs-id") => ExitCode::from(bko_holt::load::ufsid::main(&args[1..])),
        Some("fat-set") => ExitCode::from(bko_holt::load::fatset::main(&args[1..])),
        Some(bko_holt::load::snapshots::VERB) => {
            ExitCode::from(bko_holt::load::snapshots::main(&args[1..]))
        }
        Some("log-copy") => ExitCode::from(bko_holt::load::logcopy::main(&args[1..])),
        Some("atimes-back") => ExitCode::from(bko_holt::load::atimesback::main(&args[1..])),
        // The snapshot's root directory's own metadata, after the restore
        // (load/rootmeta.rs): load's restore stage.
        Some("root-meta") => ExitCode::from(bko_holt::load::rootmeta::main(&args[1..])),
        // An overlay upper root's trusted.overlay.origin, after a restore
        // (ovlorigin.rs): load's boot stage on SteamOS.
        Some("ovl-origin") => ExitCode::from(bko_holt::ovlorigin::main(&args[1..])),
        // Nor here: an illumos backup's (README.md) and load's mount stage's.
        // Its read-write form refuses under BKO_HOLT_NO_COMMIT itself.
        Some("zfs-mount") => ExitCode::from(bko_holt::load::zfsmount::main(&args[1..])),
        // Nor here: a backup's read-only mount of an XFS that isn't mounted
        // (a dump's mount hint names it; README.md).  It writes no disk.
        Some("xfs-mount") => ExitCode::from(bko_holt::xfslog::main(&args[1..])),
        // Nor here: a backup's read-only mount of an XFS, ext3, ext4 or
        // btrfs that isn't mounted (a dump's mount hint names it; README.md).
        // It writes no disk.
        Some("ro-mount") => ExitCode::from(bko_holt::rolog::main(&args[1..])),
        // Nor here: load's boot stage's key steps (keylink.rs): a key file
        // of the restored tree as the restored system reads it.  Reads only.
        Some("key-path") => ExitCode::from(bko_holt::keylink::main(&args[1..])),
        Some("-h" | "--help") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("-V" | "--version") => version(&args[1..]),
        Some("--license") => {
            print!("{LICENSE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("bko-holt: unknown argument {other:?}\n\n{USAGE}");
            ExitCode::from(2)
        }
        None => {
            eprintln!("bko-holt: say dump or load\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `load`, and after a failure that may be a bug, how to report it.
fn load(args: &[String]) -> ExitCode {
    // autorewritten
    use bko_holt::load::{EXIT_FAILED, EXIT_PANIC, EXIT_SNAPSHOTS, EXIT_UNSUPPORTED};
    let code = bko_holt::load::main(args);
    if matches!(
        code,
        EXIT_FAILED | EXIT_SNAPSHOTS | EXIT_UNSUPPORTED | EXIT_PANIC
    ) {
        eprint!("{}", report_hint());
    }
    ExitCode::from(code)
}

/// `--version`, and `--version --json` (or -V --json): which documents and
/// schemas this bko-holt speaks (J1).  An older one prints its text line to
/// this too, which bko-rescue reads as "too old".
fn version(args: &[String]) -> ExitCode {
    // autorewritten
    let Some(flag) = args.first().filter(|a| jsonout::is_json_flag(a)) else {
        println!("bko-holt {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    };
    if let Err(e) = jsonout::check_schema(flag) {
        let line = format!("bko-holt: {e}");
        let code = jsonout::ErrorCode::SchemaUnknown;
        jsonout::write_stdout(&jsonout::error_doc(2, code, &line));
        eprintln!("{line}");
        return ExitCode::from(2);
    }
    jsonout::write_stdout(&jsonout::api_doc());
    ExitCode::SUCCESS
}

/// After a fatal error: how to report it, if it's a bug.
fn report_hint() -> String {
    format!(
        "bko-holt: if this looks like a bug in BackOtter, `bko-holt report-bug` gathers what a report\nneeds into one redacted file; attach it to an issue at {}\n",
        bko_holt::bugreport::ISSUES
    )
}

fn dump(args: &[String]) -> ExitCode {
    // autorewritten
    // dump writes JSON already: --json is refused, as a document; beside
    // --help, the help, which is for people.
    if let Some(flag) = jsonout::find_json_flag(args, DUMP_VALUE_FLAGS) {
        if jsonout::asks_for_help(args, DUMP_VALUE_FLAGS) {
            print!("{DUMP_USAGE}");
            return ExitCode::SUCCESS;
        }
        let line =
            format!("bko-holt dump: {flag}: dump writes JSON already; run it without --json");
        jsonout::write_stdout(&jsonout::error_doc(
            2,
            jsonout::ErrorCode::JsonNotHere,
            &line,
        ));
        eprintln!("{line}");
        return ExitCode::from(2);
    }
    let misused = |why: &str| {
        eprintln!("bko-holt dump: {why}\n\n{DUMP_USAGE}");
        ExitCode::from(2)
    };
    // cryptsetup's children hold keys, and a LUKS header's copy is in memory
    // (lukscopy.rs).
    bko_holt::sys::no_core_dumps();
    let mut compact = false;
    let mut sysroot: Option<String> = None;
    let mut disks: Vec<String> = Vec::new();
    let mut only: Vec<String> = Vec::new();
    let mut exclude: Vec<String> = Vec::new();
    let mut luks = bko_holt::luksheader::Options::default();
    let mut keyboard_desktop = false;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--compact" => compact = true,
            "--keyboard-desktop" => keyboard_desktop = true,
            "--disk" => match args.next() {
                Some(d) => disks.push(d.clone()),
                None => return misused("--disk needs a device"),
            },
            "--only-disk" => match args.next() {
                Some(d) => only.push(d.clone()),
                None => return misused("--only-disk needs a disk"),
            },
            "--exclude-disk" => match args.next() {
                Some(d) => exclude.push(d.clone()),
                None => return misused("--exclude-disk needs a disk"),
            },
            "--keep-luks-header" => match args.next() {
                Some(d) => luks.keep.push(d.clone()),
                None => return misused("--keep-luks-header needs a device"),
            },
            "--luks-header-dir" => match args.next() {
                Some(d) if d.starts_with('/') => luks.dir = Some(d.clone()),
                _ => {
                    eprintln!(
                        "bko-holt dump: --luks-header-dir needs an absolute directory\n\n{DUMP_USAGE}"
                    );
                    return ExitCode::from(2);
                }
            },
            "--sysroot" => match args.next() {
                Some(d) => sysroot = Some(d.clone()),
                None => {
                    eprintln!("bko-holt dump: --sysroot needs a directory\n\n{DUMP_USAGE}");
                    return ExitCode::from(2);
                }
            },
            "-h" | "--help" => {
                print!("{DUMP_USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return misused(&format!("unknown argument {other:?}")),
        }
    }
    write_layout(&bko_holt::DumpRequest {
        no_sizes: false,
        compact,
        sysroot,
        disks,
        only,
        exclude,
        luks,
        keyboard_desktop,
    })
}

/// The whole dump but its arguments: the layout REQ asks for
/// (`bko_holt::dump_layout`, which bko-backup runs in-process too) on
/// standard output, and what there is to say on standard error.
fn write_layout(req: &bko_holt::DumpRequest) -> ExitCode {
    // autorewritten
    let mut warned = Vec::new();
    let text = match bko_holt::dump_layout_warned(req, &mut warned) {
        Ok(text) => text,
        Err(e) => {
            print_warnings(&warned);
            return refused(&e);
        }
    };
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        print::keep(e); // told by main
        return ExitCode::from(1);
    }
    print_warnings(&warned);
    ExitCode::SUCCESS
}

/// What the dump warned of, on standard error.  Also in the layout's
/// "warnings": a person who runs dump sees them here, and a refused dump has
/// no layout.
fn print_warnings(warned: &[String]) {
    for w in warned {
        let w = bko_holt::redact::scrub_recovery_keys(w).replace(char::is_control, " ");
        // The layout is written: a closed standard error is no failure.
        let _ = writeln!(std::io::stderr(), "bko-holt dump: warning: {w}");
    }
}

/// Why there is no layout; or the end by the signal that stopped the dump.
fn refused(e: &bko_holt::DumpError) -> ExitCode {
    // autorewritten
    let line = format!("bko-holt dump: {}", e.message);
    bko_holt::sys::end_if_stopped(&line);
    if e.usage {
        eprintln!("{line}\n\n{DUMP_USAGE}");
    } else {
        eprintln!("{line}");
    }
    if e.report_hint {
        eprint!("{}", report_hint());
    }
    ExitCode::from(e.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::Tree;
    use std::process::{Command, Stdio};

    /// The arguments of `child`, joined by ASCII's unit separator.
    const ARGS: &str = "BKO_HOLT_TEST_COMMAND";
    /// What `child` prints first: the test runner's own lines end here.
    const FROM_HERE: &str = "\u{1e}";

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// In a process that `run` started: `command`, and its status.
    #[test]
    fn child() {
        let Ok(args) = std::env::var(ARGS) else {
            return;
        };
        std::print!("{FROM_HERE}");
        let args = args.split('\u{1f}').filter(|a| !a.is_empty());
        let code = command(&args.map(str::to_string).collect::<Vec<_>>());
        let _ = std::io::stdout().flush();
        let status = (0..=u8::MAX).find(|n| ExitCode::from(*n) == code);
        std::process::exit(status.unwrap().into());
    }

    /// `run_words` of LINE's words.
    fn run(line: &str, dry: bool) -> (i32, String, String) {
        run_words(&words(line), dry)
    }

    /// `command` of ARGS in a process of its own, in a DRY run or not: its
    /// status, standard output and standard error.
    fn run_words(args: &[String], dry: bool) -> (i32, String, String) {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "tests::child", "--nocapture"])
            .env(ARGS, args.join("\u{1f}"))
            .env(jsonout::NO_COMMIT_VAR, if dry { "1" } else { "" })
            .stdin(Stdio::null());
        let o = c.output().unwrap();
        let [out, err] = [o.stdout, o.stderr].map(|b| String::from_utf8(b).unwrap());
        let (_, out) = out.split_once(FROM_HERE).expect("the child ran");
        (o.status.code().unwrap(), out.to_string(), err)
    }

    #[test]
    fn whose_status_tells_what_was_done() {
        for helper in WRITING_HELPERS {
            for (rest, tells) in [
                ("", true),
                ("/dev/x y", true),
                ("--help", false),
                ("x -h", false),
            ] {
                let line = format!("{helper} {rest}");
                assert_eq!(tells_what_it_did(&words(&line)), tells, "{line}");
            }
        }
        for (line, tells) in [
            ("recovery-key-file out", true),
            ("recovery-words out --json", true),
            ("luks-headers l d", true),
            ("snapshot-layout out", true),
            ("source close", true),
            ("source close -h", false),
            ("source open --disk close", false),
            ("source --json close", false),
            ("stick --json", false),
            ("stick --copy id out --json", true),
            ("stick --json --boot-default x", true),
            ("stick close", false),
            ("dump --copy", false),
            ("load --boot-default", false),
            ("zfs-mount a b", false),
            ("rawpart-stage a b", false),
            ("", false),
        ] {
            assert_eq!(tells_what_it_did(&words(line)), tells, "{line}");
        }
    }

    /// The flags `dump --json`'s first pass skips the value of are those the
    /// usage shows with one.
    #[test]
    fn dumps_flags_with_a_value() {
        let mut shown: Vec<&str> = DUMP_USAGE
            .lines()
            .filter_map(|l| l.strip_prefix("  ").filter(|l| l.starts_with("--")))
            .filter_map(|l| l.split_once(' '))
            .filter(|(_, v)| v.starts_with(|c: char| c.is_ascii_uppercase()))
            .map(|(flag, _)| flag)
            .collect();
        shown.sort_unstable();
        let mut skipped = DUMP_VALUE_FLAGS.to_vec();
        skipped.sort_unstable();
        assert_eq!(shown, skipped);
    }

    /// Every command reaches its own program, seen by its usage; a helper
    /// that writes doesn't run at all in a dry run.
    #[test]
    fn each_command_is_its_own() {
        // Here, too, the helpers that write to disks run outside a dry run.
        // Only this keeps it harmless: none gets an argument it could work
        // with, so each only says how it is used.  One that isn't in this list,
        // and might need no argument, fails the test before any runs.
        let writers = "snapcore-boot-areas boot-areas md-lbs umount-tree efi-dedupe grub-prefix \
            grub-meta no-label luks1-digest raw-write write-table rewrite fat-set ufs-id \
            btrfs-snapshot log-copy atimes-back ovl-origin root-meta";
        let known: Vec<&str> = writers.split_whitespace().collect();
        for verb in WRITING_HELPERS {
            assert!(
                known.contains(&verb),
                "{verb}: what does it do without arguments?"
            );
        }

        let public = "load report-bug recovery-key-file stick recovery-words luks-headers";
        for name in public.split(' ').chain(["snapshot-layout", "source"]) {
            let (code, out, err) = run(&format!("{name} --help"), false);
            let usage = format!("Usage: bko-holt {name} ");
            assert!(out.starts_with(&usage), "{name}: {out}");
            assert_eq!((code, err.as_str()), (0, ""), "{name}");
        }
        let readers =
            "gnomeos-check zimaos-check zimaos-read-gpt zfs-mount xfs-mount ro-mount key-path";
        let others = readers.split(' ').chain(["rawpart-stage"]);
        for verb in others.chain(known) {
            let (line, status, says) = match verb {
                "snapcore-boot-areas" => (verb, 2, "usage: bko-holt boot-areas "),
                "btrfs-snapshot" => (verb, 1, "bko-holt btrfs-snapshot: no VERB"),
                // (It takes no argument, and refuses any; without one it
                // would read its work on standard input.)
                "atimes-back" => ("atimes-back x", 2, "| bko-holt atimes-back "),
                _ => (verb, 2, &*format!("usage: bko-holt {verb} ")),
            };
            let (code, out, err) = run(line, false);
            assert!(err.contains(says) && out.is_empty(), "{verb}: {out}{err}");
            assert_eq!(code, status, "{verb}");
        }
        for verb in WRITING_HELPERS {
            let refused = jsonout::helper_refusal(verb) + "\n";
            assert_eq!(run(verb, true), (2, String::new(), refused));
        }
    }

    #[test]
    fn version_and_wrong_words() {
        let version = format!("bko-holt {}\n", env!("CARGO_PKG_VERSION"));
        for flag in ["-V", "--version"] {
            // --json counts right after it only.
            for line in [flag, &format!("{flag} x --json")] {
                assert_eq!(run(line, false), (0, version.clone(), String::new()));
            }
            let (code, out, err) = run(&format!("{flag} --json=1"), false);
            assert!(out.contains("\"bko-holt-api\""), "{out}");
            assert_eq!((code, err.as_str()), (0, ""));
            let (code, out, err) = run(&format!("{flag} --json=7"), false);
            assert!(out.contains(r#""exit":2,"code":"schema_unknown""#), "{out}");
            assert!(err.starts_with("bko-holt: --json=7: ") && err.lines().count() == 1);
            assert_eq!(code, 2);
        }
        let err = |why: &str| format!("bko-holt: {why}\n\n{USAGE}\n");
        let none = err("say dump or load");
        assert_eq!(run("", false), (2, String::new(), none));
        let wrong = err("unknown argument \"Dump\"");
        assert_eq!(run("Dump", false), (2, String::new(), wrong));
    }

    /// dump's bad arguments: each line, then what is said of it.  Those with
    /// --disk show where each flag's value goes; no disk is looked at.
    #[test]
    fn dump_arguments() {
        const BAD: &str = "--disk: --disk needs a device
            --compact --only-disk: --only-disk needs a disk
            --exclude-disk: --exclude-disk needs a disk
            --keep-luks-header: --keep-luks-header needs a device
            --luks-header-dir: --luks-header-dir needs an absolute directory
            --luks-header-dir run/x: --luks-header-dir needs an absolute directory
            --sysroot: --sysroot needs a directory
            --disk vdb x: unknown argument \"x\"
            --disk vdb --keyboard-desktop: --keyboard-desktop doesn't go with --disk
            --sysroot ROOT --disk vdb --only-disk a: --only-disk and --disk don't go together
            --sysroot ROOT --disk vdb --exclude-disk b: --exclude-disk and --disk don't go together
            --sysroot ROOT --disk vdb --keep-luks-header a: --keep-luks-header and --luks-header-dir don't go with --disk
            --sysroot ROOT --disk vdb --luks-header-dir /x: --keep-luks-header and --luks-header-dir don't go with --disk";
        let t = Tree::new("main-dump");
        // ROOT is the tree's path, put in after the split: it may have a space.
        let dump = |line: &str| {
            let args = words(&format!("dump {line}")).into_iter();
            let root = t.root().to_str().unwrap();
            let args: Vec<_> = args.map(|w| w.replace("ROOT", root)).collect();
            run_words(&args, false)
        };
        for (line, why) in BAD.lines().map(|l| l.split_once(": ").unwrap()) {
            let err = format!("bko-holt dump: {why}\n\n{DUMP_USAGE}\n");
            assert_eq!(dump(line), (2, String::new(), err), "{line}");
        }
        for line in ["-h", "--compact --help x", "--json --help", "--help --json"] {
            let help = (0, DUMP_USAGE.to_string(), String::new());
            assert_eq!(dump(line), help, "{line}");
        }
        let (code, out, err) = dump("--compact --json=1");
        assert!(out.contains(r#""exit":2,"code":"json_not_here""#), "{out}");
        let why = "--json=1: dump writes JSON already; run it without --json";
        assert_eq!((code, err), (2, format!("bko-holt dump: {why}\n")));
        // As a flag's value it is no --json.
        let err = "bko-holt dump: --sysroot --json: not a directory\n".to_string();
        assert_eq!(dump("--sysroot --json"), (2, String::new(), err));
        // An empty tree: no system bko-holt knows; how to report a bug.
        let (code, out, err) = dump("--sysroot ROOT");
        assert!(!cfg!(target_os = "linux") || err.ends_with(&report_hint()));
        assert_eq!((code, out.as_str()), (3, ""), "{err}");
    }
}
