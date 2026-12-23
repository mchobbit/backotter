// As in lib.rs: each binary is a crate of its own, which lib.rs's attribute
// does not reach.
#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

use bko_holt::load::jsonout;
use bko_holt::sys::Sys;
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
       bko-holt luks-headers LAYOUT DIR --repo REPO [--password-file FILE] [--json] ...
       bko-holt snapshot-layout OUT --repo REPO [--password-file FILE] [--json] ...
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
                  leave out every other whole disk and its partitions (nvme0n1;
                  repeat for more), so that a rescue stick or a backup drive
                  plugged in stays out of the layout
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
const WRITING_HELPERS: [&str; 16] = [
    "snapcore-boot-areas",
    "boot-areas",
    "md-lbs",
    "umount-tree",
    "efi-dedupe",
    "grub-prefix",
    "luks1-digest",
    "raw-write",
    "write-table",
    "rewrite",
    "fat-set",
    "clear-restricting-flags",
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
    // std::env::args() would panic on an argument that isn't UTF-8.
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let args: Vec<String> = given
        .iter()
        .filter_map(|a| a.to_str().map(str::to_string))
        .collect();
    if let Some(i) = given.iter().position(|a| a.to_str().is_none()) {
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
    let Some(cmd) = args.first().map(String::as_str) else {
        return false;
    };
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--help") || has("-h") {
        return false;
    }
    WRITING_HELPERS.contains(&cmd)
        || matches!(
            cmd,
            "recovery-key-file" | "recovery-words" | "luks-headers" | "snapshot-layout"
        )
        || cmd == "source" && args.get(1).is_some_and(|a| a == "close")
        || cmd == "stick" && (has("--copy") || has("--boot-default"))
}

/// Argument N isn't UTF-8; READABLE are those that are.  It isn't quoted:
/// it may hold a repository's password.
fn not_utf8(n: usize, readable: &[String]) -> ExitCode {
    let line = format!(
        "bko-holt: argument {n} isn't UTF-8 text, which bko-holt can't take: give a file by a path in UTF-8, such as a symbolic link to it"
    );
    if readable.iter().any(|a| jsonout::is_json_flag(a)) {
        jsonout::write_stdout(&jsonout::error_doc(2, jsonout::ErrorCode::BadArgs, &line));
    }
    eprintln!("{line}");
    ExitCode::from(2)
}

fn command(args: &[String]) -> ExitCode {
    if let Some(h) = args
        .first()
        .filter(|a| WRITING_HELPERS.contains(&a.as_str()))
    {
        if jsonout::no_commit().is_some() {
            eprintln!("{}", jsonout::helper_refusal(h));
            return ExitCode::from(2);
        }
    }
    match args.first().map(String::as_str) {
        Some("dump") => dump(&args[1..]),
        Some("load") => {
            let code = bko_holt::load::main(&args[1..]);
            if matches!(
                code,
                bko_holt::load::EXIT_FAILED
                    | bko_holt::load::EXIT_UNSUPPORTED
                    | bko_holt::load::EXIT_PANIC
            ) {
                eprint!("{}", report_hint());
            }
            ExitCode::from(code)
        }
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
        Some("fat-set") => ExitCode::from(bko_holt::load::fatset::main(&args[1..])),
        Some("clear-restricting-flags") => ExitCode::from(bko_holt::load::unflag::main(&args[1..])),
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
        // `--version --json` (or -V --json): which documents and schemas
        // this bko-holt speaks (J1).  An older one prints its text line to
        // this too, which bko-rescue reads as "too old".
        Some("-V" | "--version") if args.get(1).is_some_and(|a| jsonout::is_json_flag(a)) => {
            let flag = &args[1];
            match jsonout::check_schema(flag) {
                Ok(()) => {
                    jsonout::write_stdout(&jsonout::api_doc());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    let line = format!("bko-holt: {e}");
                    jsonout::write_stdout(&jsonout::error_doc(
                        2,
                        jsonout::ErrorCode::SchemaUnknown,
                        &line,
                    ));
                    eprintln!("{line}");
                    ExitCode::from(2)
                }
            }
        }
        Some("-V" | "--version") => {
            println!("bko-holt {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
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

/// After a fatal error: how to report it, if it's a bug.
fn report_hint() -> String {
    format!(
        "bko-holt: if this looks like a bug in BackOtter, `bko-holt report-bug` gathers what a report\nneeds into one redacted file; attach it to an issue at {}\n",
        bko_holt::bugreport::ISSUES
    )
}

fn dump(args: &[String]) -> ExitCode {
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
                None => {
                    eprintln!("bko-holt dump: --disk needs a device\n\n{DUMP_USAGE}");
                    return ExitCode::from(2);
                }
            },
            "--only-disk" | "--exclude-disk" => match args.next() {
                Some(d) if a == "--only-disk" => only.push(d.clone()),
                Some(d) => exclude.push(d.clone()),
                None => {
                    eprintln!("bko-holt dump: {a} needs a disk\n\n{DUMP_USAGE}");
                    return ExitCode::from(2);
                }
            },
            "--keep-luks-header" => match args.next() {
                Some(d) => luks.keep.push(d.clone()),
                None => {
                    eprintln!("bko-holt dump: --keep-luks-header needs a device\n\n{DUMP_USAGE}");
                    return ExitCode::from(2);
                }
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
            other => {
                eprintln!("bko-holt dump: unknown argument {other:?}\n\n{DUMP_USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    if keyboard_desktop && !disks.is_empty() {
        // The systems --disk describes get no keyboard section.
        eprintln!("bko-holt dump: --keyboard-desktop doesn't go with --disk\n\n{DUMP_USAGE}");
        return ExitCode::from(2);
    }
    let sys = match sysroot {
        Some(d) => {
            if !std::path::Path::new(&d).is_dir() {
                eprintln!("bko-holt dump: --sysroot {d}: not a directory");
                return ExitCode::from(2);
            }
            Sys::sysroot(d, bko_holt::sys::euid() == 0)
        }
        // Chrooted into a system `bko-holt source open` mounted (the
        // stick's dump), the dump reads from the disks what the stick's own
        // boot would show; on the running system this is None.
        None => {
            let source = bko_holt::source::chrooted_source();
            if source.is_some() {
                if let Err(e) = bko_holt::source::enter_source_view() {
                    eprintln!(
                        "bko-holt dump: the opened system's own mounts (its /usr, /etc and /opt are layers) can't be made for the dump: {e}"
                    );
                    return ExitCode::from(3);
                }
            }
            Sys::host().with_source(source)
        }
    }
    .with_keyboard_desktop(keyboard_desktop);
    if !disks.is_empty() {
        for (flag, l) in [("--only-disk", &only), ("--exclude-disk", &exclude)] {
            if !l.is_empty() {
                eprintln!("bko-holt dump: {flag} and --disk don't go together\n\n{DUMP_USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    // Every form of a disk's name as its kernel name, the exclusions as
    // what's kept, and a disk the system needs refused (bko_holt::choose_disks).
    let chosen = match bko_holt::choose_disks(&sys, &only, &exclude) {
        Ok(o) => o,
        Err((code, e)) => {
            eprintln!("bko-holt dump: {e}");
            if code == 3 {
                eprint!("{}", report_hint());
            }
            return ExitCode::from(code);
        }
    };
    if !disks.is_empty() && (!luks.keep.is_empty() || luks.dir.is_some()) {
        eprintln!(
            "bko-holt dump: --keep-luks-header and --luks-header-dir don't go with --disk\n\n{DUMP_USAGE}"
        );
        return ExitCode::from(2);
    }
    let result = if disks.is_empty() {
        bko_holt::dump_with(&sys, &chosen, &luks)
    } else {
        bko_holt::other::offline::report(&sys, &disks, &bko_holt::timestamp())
    };
    // Also in the layout's "warnings": a person who runs dump sees them here,
    // and a refused dump has no layout.
    let warnings = || {
        for w in sys.warnings() {
            let w: String = bko_holt::redact::scrub_recovery_keys(&w)
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            // The layout is written: a closed standard error is no failure.
            let _ = writeln!(std::io::stderr(), "bko-holt dump: warning: {w}");
        }
    };
    let report = match result {
        Ok(r) => r,
        Err(e) => {
            warnings();
            bko_holt::sys::end_if_stopped(&format!("bko-holt dump: {e}"));
            eprintln!("bko-holt dump: {e}");
            eprint!("{}", report_hint());
            return ExitCode::from(3);
        }
    };
    let text = if compact {
        report.compact() + "\n"
    } else {
        report.pretty()
    };
    // Never a recovery key, whatever a file the dump read held.
    let text = bko_holt::redact::scrub_recovery_keys(&text);
    if text.len() as u64 > bko_holt::LAYOUT_MAX {
        eprintln!(
            "bko-holt dump: the layout is {} bytes, more than load reads ({}): not written",
            text.len(),
            bko_holt::LAYOUT_MAX
        );
        eprint!("{}", report_hint());
        return ExitCode::from(3);
    }
    // A zfs that failed or hung: load refuses this layout, and who runs dump
    // hears it now, not at the restore.  Written with exit 0 all the same.
    // (A layout with `restore_refused` is a dump that says its warnings.)
    if let Some(e) = report
        .str_at(&["storage", "zfs", "tools", "error"])
        .filter(|_| report.get("restore_refused").is_none())
    {
        // A closed standard error is no failure.
        let _ = writeln!(std::io::stderr(), "bko-holt dump: warning: {e}");
    }
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        print::keep(e); // told by main
        return ExitCode::from(1);
    }
    warnings();
    ExitCode::SUCCESS
}
