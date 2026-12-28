//! bko-holt's JSON protocol for bko-rescue (docs/design/holt-json.md): the
//! documents `--json` writes, and the dry-run lock (`BKO_HOLT_NO_COMMIT`).
//!
//! Built so far: finding `--json` in an argument list by each command's
//! own table of the flags that take a value, the `bko-holt-error` document,
//! `bko-holt --version --json`'s `bko-holt-api` document, the dry-run lock,
//! and writing a document on standard output without ever panicking
//! (`RT10a`); the plan document and its hash (`RT10c`), with the size verdicts
//! of each candidate (`RT10d`).  The status document is status.rs's
//! (`RT10e`), made with header and line here.  The writing stages' events
//! (`RT10f`, `RT10g`) are made here and written by exec.rs as they happen.
//! `bko-holt stick --json`'s document is stick.rs's (`RT10k`), as is `stick
//! --copy`'s (open question 8), and `recovery-words`' recoverycmd.rs's
//! (`RT10p`).
//! Text mode never comes here: everything is behind `--json` or the
//! variable.

use super::Options;
use super::commands::{Cmd, GRUB_KEEP_FALLBACK, KeyAsk, LabelPool, label_pool};
use super::layout::{Disk, Layout};
use super::plan::Planned;
use super::target::{self, Mapping, System, TargetDisk};
use crate::covered;
use crate::json::{Obj, Value};
use crate::sys::Sys;
use std::io::Write;

/// The one schema of each document this bko-holt writes (J2).
pub const SCHEMA: u64 = 1;

/// The dry-run lock (rescue-tui.md's D14, the second of its two locks).
pub const NO_COMMIT_VAR: &str = "BKO_HOLT_NO_COMMIT";

/// What `features` in the api document names: the parts of the protocol
/// this bko-holt has, so a screen needing a later one can say "not on this
/// stick".  Grows with RT10's steps (`fit_per_disk`: `--fit SRC=PCT|fill`
/// and the verdicts' `fill` and `grow`, RT10n; `open_stage`: `--only open`
/// and status's `resume.stages`, RT10o; `layouts_since`: `stick --json`
/// passes each machine's `layouts_since` on, holt-json.md's open questions
/// 22 and 32; `fit_fill_lv`: `--fit SRC=fill-lv`, the verdicts' `grow.lv`
/// and the plan's `fit[].lv`, open question 37; `stick_boot_default`:
/// `stick --boot-default`, boot-menu.md's B4).  And the flags bko-rescue
/// passes that an older bko-holt refuses as unknown arguments, so a newer
/// bko-rescue refuses early instead (holt-json.md's open question 50):
/// `only_disk`: load's `--only-disk` (3997e3e5; any bko-holt listing
/// `open_stage` or `fit_per_disk` has it too); `wipe_secret`: load's
/// `--wipe-secret` (e6ad44ee; any listing `stick_boot_default` has it);
/// `ssh_key`: `--ssh-key` on load, luks-headers and snapshot-layout, and an
/// sftp repository through rustic-bko's opendal:sftp (open question 49);
/// `repo_file`: `--repo-file` on the same three (docs/design/bko-backup.md,
/// BB12).  And `loop_mounts`, which the image build asks for: a disk whose
/// file system bko-store mounted through a loop device counts as mounted.
pub const FEATURES: &[&str] = &[
    "no_commit_env",
    "stop",
    "progress",
    "candidates",
    "sizes",
    "stick",
    "recovery_words",
    "stick_copy",
    "luks_headers",
    "snapshot_layout",
    "open_stage",
    "fit_per_disk",
    "fit_fill_lv",
    "layouts_since",
    "stick_boot_default",
    "only_disk",
    "wipe_secret",
    "ssh_key",
    "repo_file",
    "loop_mounts",
];

/// The documents this bko-holt writes, each with the schemas it writes.
/// Grows with RT10's steps (plan: `RT10c`, status: `RT10e`, events: `RT10f`,
/// stick: `RT10k`, recovery: `RT10p`, `stick_copy`: open question 8,
/// `luks_headers`: open question 12, `snapshot_layout`: open question 15,
/// `source`: stick-stacks.md's S2, `bko-holt source open` and `close`;
/// `stick_boot`: boot-menu.md's B4, `bko-holt stick --boot-default`).
pub const DOCUMENTS: &[(&str, &[u64])] = &[
    ("plan", &[SCHEMA]),
    ("status", &[SCHEMA]),
    ("events", &[SCHEMA]),
    ("stick", &[SCHEMA]),
    ("recovery", &[SCHEMA]),
    ("stick_copy", &[SCHEMA]),
    ("luks_headers", &[SCHEMA]),
    ("snapshot_layout", &[SCHEMA]),
    ("source", &[SCHEMA]),
    ("stick_boot", &[SCHEMA]),
    ("error", &[SCHEMA]),
];

/// `bko-holt-error`'s codes (holt-json.md, "bko-holt-error").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    BadArgs,
    NoCommit,
    LayoutUnreadable,
    LayoutNotJson,
    LayoutRefused,
    ArchMismatch,
    SchemaUnknown,
    JsonNotHere,
    /// recovery-words' OUT isn't a new file in a private directory (`RT10p`).
    OutUnsafe,
    /// `stick --copy`'s refusals (exit 1, open question 8): the config
    /// partition isn't `ok`; no machine of that install ID; two directories
    /// named by it, case aside; the machine's row isn't `ok`; its
    /// system.json carries no layout; OUT couldn't be written (removed).
    ConfigNotOk,
    NoSuchMachine,
    TwoMachines,
    MachineNotOk,
    NoLayout,
    CopyFailed,
    /// `luks-headers`' refusals (exit 1, open question 12): the archiver
    /// couldn't read a header from the backup; one it read isn't the
    /// header the dump kept (its size or SHA-256).
    HeaderFetchFailed,
    HeaderMismatch,
    /// `snapshot-layout`'s refusals (exit 1, open question 15): the
    /// snapshot holds no system.json (a backup from before the backup tool
    /// kept one in each); the archiver couldn't read it; what it read isn't
    /// a system.json of the machine this bko-holt reads.
    NoSystemJson,
    SystemFetchFailed,
    SystemRefused,
    /// `source open` and `close` run as another user than root (exit 2).
    NotRoot,
    /// `stick --boot-default`: the stick's `backotter/boot.env` couldn't be
    /// written or removed, or what was read back isn't what was written
    /// (exit 1; boot-menu.md).
    BootWriteFailed,
    /// `stick --boot-default ID`: the stick's image has a boot menu from
    /// before it read `backotter/boot.env`, so nothing is written (exit 1;
    /// boot-menu.md).
    BootEnvUnread,
}

impl ErrorCode {
    pub const ALL: [Self; 23] = [
        Self::BadArgs,
        Self::NoCommit,
        Self::LayoutUnreadable,
        Self::LayoutNotJson,
        Self::LayoutRefused,
        Self::ArchMismatch,
        Self::SchemaUnknown,
        Self::JsonNotHere,
        Self::OutUnsafe,
        Self::ConfigNotOk,
        Self::NoSuchMachine,
        Self::TwoMachines,
        Self::MachineNotOk,
        Self::NoLayout,
        Self::CopyFailed,
        Self::HeaderFetchFailed,
        Self::HeaderMismatch,
        Self::NoSystemJson,
        Self::SystemFetchFailed,
        Self::SystemRefused,
        Self::NotRoot,
        Self::BootWriteFailed,
        Self::BootEnvUnread,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadArgs => "bad_args",
            Self::NoCommit => "no_commit",
            Self::LayoutUnreadable => "layout_unreadable",
            Self::LayoutNotJson => "layout_not_json",
            Self::LayoutRefused => "layout_refused",
            Self::ArchMismatch => "arch_mismatch",
            Self::SchemaUnknown => "schema_unknown",
            Self::JsonNotHere => "json_not_here",
            Self::OutUnsafe => "out_unsafe",
            Self::ConfigNotOk => "config_not_ok",
            Self::NoSuchMachine => "no_such_machine",
            Self::TwoMachines => "two_machines",
            Self::MachineNotOk => "machine_not_ok",
            Self::NoLayout => "no_layout",
            Self::CopyFailed => "copy_failed",
            Self::HeaderFetchFailed => "header_fetch_failed",
            Self::HeaderMismatch => "header_mismatch",
            Self::NoSystemJson => "no_system_json",
            Self::SystemFetchFailed => "system_fetch_failed",
            Self::SystemRefused => "system_refused",
            Self::NotRoot => "not_root",
            Self::BootWriteFailed => "boot_write_failed",
            Self::BootEnvUnread => "boot_env_unread",
        }
    }
}

/// `BKO_HOLT_NO_COMMIT`'s value when it is in force: set, not empty and not
/// `0`; any other value counts, so a typo can't turn the lock off (J12).
/// A value that isn't UTF-8 counts too, shown lossily.
pub fn no_commit_value(v: Option<&std::ffi::OsStr>) -> Option<String> {
    let v = v?;
    if v.is_empty() || v == "0" {
        return None;
    }
    Some(v.to_string_lossy().into_owned())
}

/// `BKO_HOLT_NO_COMMIT`'s value, when it is in force for this process.
pub fn no_commit() -> Option<String> {
    no_commit_value(std::env::var_os(NO_COMMIT_VAR).as_deref())
}

/// Whether this is a dry run: every document's `dry_run`.
pub fn dry_run() -> bool {
    no_commit().is_some()
}

/// The line load prints on standard error when the lock refuses --commit.
pub fn no_commit_refusal(value: &str) -> String {
    format!(
        "bko-holt load: {NO_COMMIT_VAR}={value} is set (a dry run), so --commit is refused; nothing was written to any disk"
    )
}

/// The line a hidden helper that writes prints when the lock is in force:
/// load never runs one without --commit, so only a bug or a hand would.
pub fn helper_refusal(helper: &str) -> String {
    format!("bko-holt {helper}: {NO_COMMIT_VAR} is set (a dry run), so nothing is written")
}

/// The line a command that writes a file where it's told prints when the
/// lock is in force and that file is already there (a device included).
pub fn exists_refusal(command: &str, path: &str) -> String {
    format!(
        "bko-holt {command}: {path}: {NO_COMMIT_VAR} is set (a dry run), so only a new file is written, and this one is there already"
    )
}

/// The first `--json` or `--json=N` in ARGS that stands in a flag's place:
/// an argument that is the value of one of `VALUE_FLAGS` (`--snapshot
/// --json` names a snapshot) isn't one.  The walk ends at `--`, after
/// which the arguments are another command's (report-bug's load
/// arguments).
pub fn find_json_flag<'a>(args: &'a [String], value_flags: &[&str]) -> Option<&'a str> {
    in_flag_place(args, value_flags)
        .into_iter()
        .find(|a| is_json_flag(a))
}

/// The first `--json=N` in a flag's place (as `find_json_flag` finds them)
/// that asks for a schema this bko-holt doesn't write, as `check_schema`
/// says it: wherever it stands, beside a good `--json` too.
pub fn schema_error(args: &[String], value_flags: &[&str]) -> Option<String> {
    in_flag_place(args, value_flags)
        .into_iter()
        .filter(|a| is_json_flag(a))
        .find_map(|a| check_schema(a).err())
}

/// Whether ARGS ask for the help (`-h` or `--help` in a flag's place): it
/// is for people, so `--json` beside it, wherever, prints the text help.
pub fn asks_for_help(args: &[String], value_flags: &[&str]) -> bool {
    in_flag_place(args, value_flags)
        .into_iter()
        .any(|a| a == "-h" || a == "--help")
}

/// Every argument of ARGS in a flag's place, up to `--`: an argument that
/// is the value of one of `VALUE_FLAGS` isn't one.
fn in_flag_place<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if a == "--" {
            break;
        }
        if value_flags.contains(&a) {
            it.next();
        }
        out.push(a);
    }
    out
}

/// Whether A is `--json` or `--json=N`.
pub fn is_json_flag(a: &str) -> bool {
    a == "--json" || a.starts_with("--json=")
}

/// Whether FLAG (`--json` or `--json=N`) asks for a schema this bko-holt
/// writes: plain `--json` means the oldest still written (J2), and only
/// schema 1 is.  The error is text mode's message without the program's
/// name.
pub fn check_schema(flag: &str) -> Result<(), String> {
    match flag.strip_prefix("--json=") {
        None => Ok(()),
        Some(n) if n.parse::<u64>().ok() == Some(SCHEMA) => Ok(()),
        Some(_) => Err(format!(
            "{flag}: this bko-holt writes schema {SCHEMA} of its JSON documents only"
        )),
    }
}

/// The fields every top-level document starts with.
pub fn header(format: &str) -> Obj {
    Obj::new()
        .set("format", format)
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("generated", crate::timestamp())
        .set("dry_run", dry_run())
}

/// One document as standard output carries it: one line, scrubbed of
/// recovery keys and secrets as text plans are (`redact::scrub_value`
/// over each string, so a heredoc's network mount line is seen as a line,
/// then `scrub_passwords` over the line), and of every repository URL's
/// password (`plan::text_repo_redacted`; each event's own text and tail
/// are redacted before their cut already, so this is a last net, ext-audit
/// 006).  `plan_sha256` is over the commands, not this text.
pub fn line(v: &Value) -> String {
    let v = crate::redact::scrub_value(v);
    let c = crate::redact::scrub_recovery_keys(&v.compact()).into_owned();
    let c = super::plan::text_repo_redacted(&c);
    crate::redact::scrub_passwords(&c).into_owned() + "\n"
}

/// The `bko-holt-error` document: the whole of standard output when a run
/// can't produce its own.  TEXT is the line text mode prints on standard
/// error, without the usage after it (a trailing newline is dropped).
pub fn error_doc(exit: u8, code: ErrorCode, text: &str) -> String {
    let v = header("bko-holt-error")
        .set("exit", exit)
        .set("code", code.as_str())
        .set("text", text.trim_end_matches('\n'))
        .build();
    line(&v)
}

/// The `bko-holt-api` document, `bko-holt --version --json`'s (J1).
pub fn api_doc() -> String {
    let mut docs = Obj::new();
    for (name, schemas) in DOCUMENTS {
        docs.put(name, schemas.to_vec());
    }
    let platform = Obj::new()
        .set("os", std::env::consts::OS)
        .set("arch", std::env::consts::ARCH);
    let v = header("bko-holt-api")
        .set("documents", docs)
        .set("dump_schemas", super::layout::DUMP_SCHEMAS.to_vec())
        .set("features", FEATURES.to_vec())
        .set("platform", platform)
        .set("run_dir", super::RUN_DIR)
        .set("no_commit", dry_run())
        .build();
    line(&v)
}

// ---- the plan document (RT10c, RT10d) ------------------------------------

/// A step's kind in the documents: run, write (a file load writes), check
/// (a read-back load makes in-process), note.
pub(crate) fn kind(c: &Cmd) -> &'static str {
    if c.check.is_some() {
        "check"
    } else if c.write.is_some() {
        "write"
    } else if c.is_note() {
        "note"
    } else {
        "run"
    }
}

/// A command's environment as it runs: `LC_ALL=C` first, which `run_cmd` adds
/// to every command, then the step's own.  Nothing for a step load makes
/// itself.
pub(crate) fn env_of(c: &Cmd) -> Value {
    if kind(c) != "run" {
        return Value::Arr(Vec::new());
    }
    let mut v = vec![Value::from(vec!["LC_ALL".to_string(), "C".to_string()])];
    v.extend(
        c.env
            .iter()
            .map(|(k, x)| Value::from(vec![k.clone(), x.clone()])),
    );
    Value::Arr(v)
}

/// A step as the plan document's `stages` carry it.  A private write's
/// text is never in it: its size and SHA-256 stand for it.
fn cmd_json(c: &Cmd) -> Value {
    let stdin = c.stdin.as_deref();
    let shown = c.shown_stdin().filter(|_| !c.private);
    Obj::new()
        .set("kind", kind(c))
        .set("argv", c.shown_argv())
        .set("env", env_of(c))
        .set("why", c.why.clone())
        .set("path", c.write.clone())
        .set("dev", c.check.as_ref().map(|(d, _)| d.clone()))
        .set("stdin", shown)
        .set("stdin_bytes", stdin.map(str::len))
        .set(
            "stdin_sha256",
            stdin.map(|t| crate::bytes::sha256_hex(t.as_bytes())),
        )
        .set("private", c.private)
        .set("archiver", c.archiver)
        .build()
}

/// What the kernel says of target T, as the partition record names it
/// (`target::table_record_text)`: its serial and WWID from sysfs, empty when
/// its driver gives none.  Off Linux, the scan's.
fn kernel_identity(sys: &Sys, t: &TargetDisk) -> (String, String) {
    if crate::other::Family::current().is_some() {
        return (
            t.b.serial.clone().unwrap_or_default(),
            t.b.wwid.clone().unwrap_or_default(),
        );
    }
    let attr = |a: &str| {
        sys.read_trim(&format!("/sys/block/{}/device/{a}", t.b.name))
            .unwrap_or_default()
    };
    (attr("serial"), attr("wwid"))
}

/// The plan's hash (J20): SHA-256 over a canonical form of what the run
/// would do and to what: each stage's steps (kind, argv, environment, path,
/// device, and their input's SHA-256), and each target's node, by-id link,
/// size, kernel serial and WWID.  Not over the time, the text, the notes or
/// the candidates; and not over whether the backup has a raw image's SHA-256
/// beside it (`planned_argv`), which a stage after restore, alone, doesn't
/// look for, nor over where a kept LUKS2 header's file is (`planned_argv`
/// again: the SHA-256 the dump kept stands for it), so a plan has the same
/// hash on every run of it.
pub fn plan_sha256(
    built: &super::commands::Built,
    mapping: &Mapping,
    system: &System,
    sys: &Sys,
) -> String {
    let stages: Vec<Value> = built
        .stages
        .iter()
        .map(|(st, cmds)| {
            let cmds: Vec<Value> = cmds
                .iter()
                .map(|c| {
                    Obj::new()
                        .set("kind", kind(c))
                        .set("argv", c.planned_argv.as_ref().unwrap_or(&c.argv).clone())
                        .set("env", env_of(c))
                        .set("path", c.write.clone())
                        .set("dev", c.check.as_ref().map(|(d, _)| d.clone()))
                        .set(
                            "stdin_sha256",
                            c.stdin
                                .as_deref()
                                .map(|t| crate::bytes::sha256_hex(t.as_bytes())),
                        )
                        .build()
                })
                .collect();
            Obj::new()
                .set("stage", st.name())
                .set("commands", cmds)
                .build()
        })
        .collect();
    let targets: Vec<Value> = mapping
        .pairs
        .iter()
        .filter_map(|(src, tgt)| {
            let t = system.disk(tgt)?;
            let (serial, wwid) = kernel_identity(sys, t);
            Some(
                Obj::new()
                    .set("source", src)
                    .set("node", tgt)
                    .set("by_id", target::by_id(t))
                    .set("size_bytes", t.b.size_bytes)
                    .set("serial", serial)
                    .set("wwid", wwid)
                    .build(),
            )
        })
        .collect();
    crate::bytes::sha256_hex(
        Obj::new()
            .set("stages", stages)
            .set("targets", targets)
            .build()
            .compact()
            .as_bytes(),
    )
}

/// What a disk here is, as the plan's targets and candidates both say it.
fn disk_json(t: &TargetDisk) -> Obj {
    let mut o = Obj::new()
        .set("node", t.b.name.as_str())
        .set("path", t.path())
        .set("by_id", target::by_id(t))
        .set("size_bytes", t.b.size_bytes)
        .set("model", t.b.model.clone())
        .set("serial", t.b.serial.clone())
        .set("wwid", t.b.wwid.clone())
        .set("sector", t.b.logical_block_size.max(512))
        .set("transport", t.b.transport())
        .set("removable", t.b.removable);
    o.put_some("unread", t.unread.clone());
    o
}

/// This machine (`here`): its DMI UUID as the dump reads it, how it booted,
/// whether UEFI variables can be written here.
/// How this machine booted: uefi, bios, or None where it can't be told.
fn boot_mode_here(sys: &Sys) -> Option<&'static str> {
    use crate::other::Family;
    let bootmethod =
        |out: Option<String>| match out.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("uefi") => Some("uefi"),
            Some("bios") => Some("bios"),
            _ => None,
        };
    match Family::current() {
        None => Some(if sys.exists("/sys/firmware/efi") {
            "uefi"
        } else {
            "bios"
        }),
        Some(Family::FreeBsd | Family::NetBsd) => {
            bootmethod(sys.run("sysctl", &["-n", "machdep.bootmethod"]))
        }
        Some(Family::OpenBsd) => sys.run("dmesg", &[]).map(|t| {
            if t.contains("efi0 at ") {
                "uefi"
            } else {
                "bios"
            }
        }),
        Some(Family::DragonFly) => {
            crate::other::dfly::by_uefi(sys).map(|u| if u { "uefi" } else { "bios" })
        }
        Some(Family::Illumos) => sys.run("prtconf", &["-v"]).map(|t| {
            if t.contains("efi-systab") {
                "uefi"
            } else {
                "bios"
            }
        }),
        _ => None,
    }
}

/// Whether UEFI variables can be written here (the plan's `here.efivars`,
/// and a failed efibootmgr's or grub-install's `efi_vars`).
pub(crate) fn efivars_here(sys: &Sys) -> Option<bool> {
    use crate::other::Family;
    let boot_mode = boot_mode_here(sys);
    match Family::current() {
        None => {
            let mounts = sys
                .read("/proc/self/mountinfo")
                .map(|t| crate::mounts::parse_mountinfo(&t))
                .unwrap_or_default();
            match mounts.iter().find(|m| m.fstype == "efivarfs") {
                Some(m) => Some(m.options.split(',').any(|o| o == "rw")),
                None => Some(
                    boot_mode == Some("uefi") && !sys.list("/sys/firmware/efi/efivars").is_empty(),
                ),
            }
        }
        // FreeBSD's efibootmgr writes them through the kernel's EFI runtime.
        // (DragonFly's too.)
        Some(Family::FreeBsd | Family::DragonFly) => boot_mode.map(|m| m == "uefi"),
        // load writes none elsewhere.
        Some(_) => Some(false),
    }
}

fn here_json(layout: &Layout, sys: &Sys) -> Value {
    let fam = crate::other::Family::current();
    let dmi = if fam.is_none() {
        sys.read_trim("/sys/class/dmi/id/product_uuid")
    } else {
        None
    };
    let boot_mode = boot_mode_here(sys);
    let efivars = efivars_here(sys);
    let src = layout.str_at(&["host", "dmi", "product_uuid"]);
    let same = matches!((src, dmi.as_deref()), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
    Obj::new()
        .set("dmi_uuid", dmi.clone())
        .set("boot_mode", boot_mode)
        .set("efivars", efivars)
        .set("arch", std::env::consts::ARCH)
        .set("privileged", sys.privileged)
        .set("same_machine", same)
        .build()
}

/// The source, from the dump (`source`).
fn source_json(layout: &Layout) -> Value {
    let v = &layout.v;
    let family = crate::other::Family::of_layout(v).map_or("linux", |f| f.name());
    let boot_mode = match layout
        .str_at(&["firmware", "mode"])
        .or(layout.str_at(&["boot", "loader", "firmware"]))
    {
        Some("unknown") => "unknown",
        _ if layout.uefi() => "uefi",
        _ => "bios",
    };
    let arch = layout
        .str_at(&["os", "machine"])
        .or(layout.str_at(&["os", "architecture"]));
    Obj::new()
        .set("hostname", layout.str_at(&["host", "hostname"]))
        .set(
            "os",
            Obj::new()
                .set("id", layout.str_at(&["os", "id"]))
                .set("version_id", layout.str_at(&["os", "version_id"]))
                .set("name", layout.os_name()),
        )
        .set("family", family)
        .set("arch", arch)
        .set("boot_mode", boot_mode)
        .set("loader", layout.str_at(&["boot", "loader", "name"]))
        .set("generated", layout.str_at(&["generated"]))
        .set("dmi_uuid", layout.str_at(&["host", "dmi", "product_uuid"]))
        .set("reformat_possible", reformat_possible(v))
        .build()
}

/// Whether --reformat is built for this source at all: not off Linux, not
/// for ostree, `ABRoot`, KDE Linux, `SteamOS`, NixOS or Guix (their own
/// tools write what names their filesystems).  A layout --reformat edited
/// already is one it is.
fn reformat_possible(v: &Value) -> bool {
    if v.get("load_reformat").is_some() {
        return true;
    }
    let trial = super::reformat::work_out(v, &[("/".to_string(), "ext4".to_string())]);
    !trial
        .problems
        .iter()
        .any(|p| matches!(p.str_field("reason"), Some("not_linux" | "own_tools")))
}

/// START and every source device under it: the slaves of a mapping, the members
/// of an array, the chunks of a softraid volume, and the array or volume that a
/// partition is on.
fn stacked_on(layout: &Layout, start: &str) -> Vec<String> {
    let mut all = vec![start.to_string()];
    let mut i = 0;
    while i < all.len() && i < 64 {
        let mut under = layout.slaves(&all[i]);
        for sect in ["md_arrays", "softraid_volumes"] {
            for v in layout.arr(&["storage", sect]) {
                if v.get_str("name") == Some(all[i].as_str()) {
                    let chunks = v.arr_at(&["softraid", "chunks"]).iter();
                    under.extend(chunks.filter_map(Value::as_str).map(str::to_string));
                } else if ["partitions", "label_partitions"].iter().any(|k| {
                    let mut parts = v.arr_at(&[k]).iter();
                    parts.any(|p| p.get_str("name") == Some(all[i].as_str()))
                }) {
                    under.extend(v.get_str("name").map(str::to_string));
                }
            }
        }
        for s in under {
            if !all.contains(&s) {
                all.push(s);
            }
        }
        i += 1;
    }
    all
}

/// The mount points of the source's fstab (non-swap, absolute) that sit on
/// any of DEVS (source names) or on what's stacked under them.
fn mounts_on(layout: &Layout, devs: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for e in layout.arr(&["storage", "fstab"]) {
        let (Some(file), Some(r)) = (e.get_str("file"), e.get_str("resolves_to")) else {
            continue;
        };
        if !file.starts_with('/')
            || e.get_str("type") == Some("swap")
            || out.iter().any(|m| m == file)
        {
            continue;
        }
        if stacked_on(layout, r).iter().any(|x| devs.contains(x)) {
            out.push(file.to_string());
        }
    }
    out
}

/// What the source disk D held: the mount points on it (the plan's
/// `source.mounts`), and whether it held the system (`source.system`).
///
/// fstab's lines come first, but many systems have none for their root (ZFS,
/// GNOME OS, Ubuntu Core), so what was mounted follows, without the second
/// views of a directory (`alias_of`).  Then the datasets of a ZFS pool that
/// weren't mounted, but none at `/` (an old boot environment, another machine's
/// copy) or where something else was.
fn held_by(layout: &Layout, d: &Disk) -> (Vec<String>, bool) {
    // Its partitions, the BSDs' disklabel partitions, where their filesystems
    // are, and what GELI opened of them.
    let mut devs: Vec<String> = Vec::new();
    for x in layout.device(&d.name) {
        let parts = ["partitions", "label_partitions"];
        let parts = parts.iter().flat_map(|k| x.arr_at(&[k]));
        for y in std::iter::once(x).chain(parts) {
            let names = [y.get_str("name"), y.str_at(&["geli", "provider"])];
            devs.extend(names.into_iter().flatten().map(str::to_string));
        }
    }
    let on = |x: &str| stacked_on(layout, x).iter().any(|y| devs.contains(y));

    let imported = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    let labels = layout.arr(&["storage", "zfs", "pools_from_labels"]).iter();
    let pools: Vec<&str> = labels
        .filter(|l| {
            !matches!(
                label_pool(l, imported),
                LabelPool::Aux | LabelPool::Namesake(_)
            )
        })
        .filter(|l| {
            let mut members = l.arr_at(&["member_devices"]).iter();
            members.any(|m| m.as_str().is_some_and(on))
        })
        .filter_map(|l| l.get_str("name"))
        .collect();
    let in_pool = |name: &str| pools.contains(&name.split('/').next().unwrap_or(name));

    let mounts = layout.arr(&["storage", "mounts"]);
    let mounted = mounts
        .iter()
        .filter(|m| m.get("alias_of").is_none())
        .filter(|m| match m.get_str("fstype") {
            Some("zfs") => m.get_str("source").is_some_and(in_pool),
            _ => covered::devices(&layout.v, m).into_iter().any(on),
        })
        .filter_map(|m| m.get_str("target"));
    let datasets = layout.arr(&["storage", "zfs", "tools", "datasets"]).iter();
    let idle = datasets
        .filter(|x| x.get_str("name").is_some_and(in_pool) && x.get_str("canmount") != Some("off"))
        .filter_map(|x| x.get_str("mountpoint"))
        .filter(|at| *at != "/" && !mounts.iter().any(|m| m.get_str("target") == Some(*at)));
    let mut out = mounts_on(layout, &devs);
    for at in mounted.chain(idle).filter(|at| at.starts_with('/')) {
        if !out.iter().any(|m| m == at) {
            out.push(at.to_string());
        }
    }

    // A system whose backup is its own tree may have had no `/` on a disk (Tiny
    // Hat, Ubuntu Core, ZimaOS): all files backed up there are the system's.  An
    // image of a raw volume or partition may be a data disk's.
    let own = covered::tree_of(&layout.v).is_some();
    let mut sources = layout.arr(&["storage", "backup_sources"]).iter();
    let system = out.iter().any(|m| m == "/")
        || sources.any(|b| {
            let of_it = if own {
                b.get_str("fstype") != Some("raw")
            } else {
                b.get_str("path") == Some("/")
            };
            of_it && b.get_str("device").is_some_and(on)
        });
    (out, system)
}

/// The keys a person answers, grouped (holt-json.md, the plan's `keys`):
/// the builders' (LUKS, kept headers, GELI, softraid), then each ZFS
/// encryption root the plan makes.
fn keys_json(layout: &Layout, opts: &Options, p: &Planned) -> Value {
    let mut asks: Vec<KeyAsk> = p.built.keys.clone();
    asks.extend(zfs_key_asks(layout, opts, &p.built, &p.problems));
    let mut groups: Vec<(String, Vec<&KeyAsk>)> = Vec::new();
    for a in &asks {
        match groups
            .iter_mut()
            .find(|(g, members)| *g == a.group && members.first().is_some_and(|m| m.kind == a.kind))
        {
            Some((_, members)) => members.push(a),
            None => groups.push((a.group.clone(), vec![a])),
        }
    }
    let datasets = layout.arr(&["storage", "zfs", "tools", "datasets"]);
    let out: Vec<Value> = groups
        .iter()
        .map(|(g, members)| {
            let first = members[0];
            let mut names: Vec<String> = Vec::new();
            let mut devices: Vec<String> = Vec::new();
            for m in members {
                for n in &m.names {
                    if !names.contains(n) {
                        names.push(n.clone());
                    }
                }
                for d in &m.devices {
                    if !devices.contains(d) {
                        devices.push(d.clone());
                    }
                }
            }
            let provides: Vec<String> = members
                .iter()
                .flat_map(|m| m.provides.iter().cloned())
                .collect();
            let holds: Vec<String> = if first.kind == "zfs" {
                // Each mount point once, of the datasets that mount (a
                // pool's own dataset at / with canmount=off holds nothing).
                let mut holds: Vec<String> = Vec::new();
                for m in datasets
                    .iter()
                    .filter(|d| {
                        d.get_str("name")
                            .is_some_and(|n| n == g || n.starts_with(&format!("{g}/")))
                            && d.get_str("canmount") != Some("off")
                    })
                    .filter_map(|d| d.get_str("mountpoint").filter(|m| m.starts_with('/')))
                {
                    if !holds.iter().any(|h| h == m) {
                        holds.push(m.to_string());
                    }
                }
                holds
            } else {
                mounts_on(layout, &provides)
            };
            let unlock = if members.iter().any(|m| m.unlock == "passphrase") {
                "passphrase"
            } else {
                first.unlock
            };
            Obj::new()
                .set("group", g.as_str())
                .set("kind", first.kind)
                .set("names", names)
                .set("devices", devices)
                .set("holds", holds)
                .set("unlock", unlock)
                .set("given", members.iter().all(|m| m.given))
                .set("new_ok", first.kind != "luks_kept_header")
                .set(
                    "min_bytes",
                    members.iter().map(|m| m.min_bytes).max().unwrap_or(1),
                )
                .set(
                    "max_bytes",
                    members.iter().map(|m| m.max_bytes).min().unwrap_or(512),
                )
                .set("shared_at_boot", members.len() > 1)
                .build()
        })
        .collect();
    Value::Arr(out)
}

/// Each ZFS encryption root the plan makes, as a key ask (the plan's
/// `keys`; status's `temporary_keys` too): keyformat passphrase asks for
/// one, raw or hex without --key-file is load's random key at
/// `RUN_DIR/keys/NAME` (commands.rs, `Builder::new_key`), `temporary`.
pub(crate) fn zfs_key_asks(
    layout: &Layout,
    opts: &Options,
    built: &super::commands::Built,
    problems: &super::codes::Problems,
) -> Vec<KeyAsk> {
    let mut asks = Vec::new();
    for ds in layout.arr(&["storage", "zfs", "tools", "datasets"]) {
        let Some(name) = ds.get_str("name") else {
            continue;
        };
        if ds.get_str("encryptionroot") != Some(name) {
            continue;
        }
        let pool = name.split('/').next().unwrap_or(name);
        // A pool's own dataset (rpool, the usual encryption root) is made
        // by zpool create: it's in `pools`, not `datasets`.
        let here = |n: &str| built.datasets.iter().chain(&built.pools).any(|d| d == n);
        let renamed = format!("{}{}", target::temp_pool_name(pool), &name[pool.len()..]);
        if !here(name) && !here(&renamed) {
            continue;
        }
        let fmt = ds.get_str("keyformat").unwrap_or_default();
        let refused = problems.iter().any(|x| {
            x.code == super::codes::ProblemCode::KeyNeeded && x.str_field("name") == Some(name)
        });
        let unlock = match fmt {
            "passphrase" => "passphrase",
            _ if refused => "key_file_elsewhere",
            _ => "temporary",
        };
        let (min, max) = match fmt {
            "raw" => (32, 32),
            "hex" => (64, 64),
            _ => (8, 512),
        };
        let mut devices = Vec::new();
        for d in &layout.disks {
            for (dev, c) in std::iter::once((&d.name, &d.content))
                .chain(d.parts.iter().map(|x| (&x.name, &x.content)))
            {
                if c.get_str("type") == Some("zfs_member") && c.get_str("label") == Some(pool) {
                    devices.push(dev.clone());
                }
            }
        }
        asks.push(KeyAsk {
            kind: "zfs",
            group: name.to_string(),
            names: vec![name.to_string()],
            devices,
            provides: Vec::new(),
            unlock,
            given: opts.key_file(name).is_some(),
            min_bytes: min,
            max_bytes: max,
        });
    }
    asks
}

/// The LUKS2 tokens the restore doesn't bring back (TPM2, FIDO2, a
/// recovery key's): each to enrol again.  A kept header brings its own.
/// LAYOUT is the one the stages build from: a disk that --leave-out-disk or
/// --pools leaves out stays as it is, with its enrolments.
pub(crate) fn tokens_json(layout: &Layout) -> Vec<Value> {
    let v = &layout.v;
    let mut out = Vec::new();
    let mut devs: Vec<(String, Value)> = Vec::new();
    for sect in ["disks", "md_arrays", "dm_devices"] {
        for d in layout.arr(&["storage", sect]) {
            for x in std::iter::once(d).chain(
                d.get("partitions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            ) {
                if let (Some(n), Some(c)) = (x.get_str("name"), x.get("content")) {
                    devs.push((n.to_string(), c.clone()));
                }
            }
        }
    }
    for (name, c) in devs {
        if c.get_str("type") != Some("crypto_LUKS") || crate::luksheader::kept(v, &name).is_some() {
            continue;
        }
        let container = layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| {
                d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                    && d.get("slaves")
                        .and_then(Value::as_array)
                        .is_some_and(|s| s.iter().any(|x| x.as_str() == Some(name.as_str())))
            })
            .and_then(|d| {
                d.at(&["dm", "dm_name"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or(name);
        for t in c
            .get("tokens")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            out.push(
                Obj::new()
                    .set("container", container.as_str())
                    .set("kind", t.get_str("type"))
                    .build(),
            );
        }
    }
    out
}

/// For each mount point --reformat could name, the types it could become
/// and, per type, null or the refusal it would get: `reformat::work_out` as a
/// trial.  With --reformat given, the trials are the dump's (`LAYOUT_TEXT`,
/// as read), each with the run's other --reformat choices beside it, and
/// `type` the dump's.  Empty where --reformat isn't built for the source,
/// and for a layout that was edited by --reformat before it was given.
fn reformat_json(layout: &Layout, layout_text: &str, opts: &Options) -> Value {
    let dump;
    let layout = if layout.v.get("load_reformat").is_some() && !opts.reformats.is_empty() {
        match crate::json::parse(layout_text)
            .ok()
            .and_then(|j| Layout::from_json(j).ok())
        {
            Some(l) => {
                dump = l;
                &dump
            }
            None => return Value::Arr(Vec::new()),
        }
    } else {
        layout
    };
    let v = &layout.v;
    if v.get("load_reformat").is_some() || !reformat_possible(v) {
        return Value::Arr(Vec::new());
    }
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for e in layout.arr(&["storage", "fstab"]) {
        let (Some(file), Some(r)) = (e.get_str("file"), e.get_str("resolves_to")) else {
            continue;
        };
        if !file.starts_with('/')
            || e.get_str("type") == Some("swap")
            || seen.iter().any(|m| m == file)
        {
            continue;
        }
        let Some(ty) = layout
            .content(r)
            .and_then(|c| c.get_str("type"))
            .filter(|t| super::reformat::TYPES.contains(t))
        else {
            continue;
        };
        seen.push(file.to_string());
        let mut to = Obj::new();
        for other in super::reformat::TYPES.iter().filter(|t| **t != ty) {
            let mut choices: Vec<(String, String)> = opts
                .reformats
                .iter()
                .filter(|(m, _)| m != file)
                .cloned()
                .collect();
            choices.push((file.to_string(), other.to_string()));
            let trial = super::reformat::work_out(v, &choices);
            // This mount's refusal (or one of the whole layout's), not
            // another choice's.
            let refusal = trial
                .problems
                .iter()
                .find(|p| p.str_field("mount").is_none_or(|m| m == file))
                .map(|p| {
                    Obj::new()
                        .set("code", p.code.as_str())
                        .set("reason", p.str_field("reason").unwrap_or("other"))
                        .set("text", p.text.as_str())
                        .build()
                });
            to.put(other, refusal);
        }
        out.push(
            Obj::new()
                .set("mount", file)
                .set("type", ty)
                .set("to", to)
                .build(),
        );
    }
    Value::Arr(out)
}

/// What --fit-largest or --fit makes of each disk (`Fit::report`'s
/// figures); `pct` is the disk's own, "fill" or "fill-lv", `flag` the
/// flag, and `lv` the logical volume fill-lv grew (null for any other).
fn fit_json(opts: &Options, fit: &super::fit::Fit) -> Value {
    if !opts.fitting() {
        return Value::Arr(Vec::new());
    }
    let disks: Vec<Value> = fit
        .disks
        .iter()
        .map(|d| {
            let part = d.part.as_ref().map(|p| {
                Obj::new()
                    .set("number", p.number)
                    .set("name", p.name.as_str())
                    .set("what", p.what.as_str())
                    .set("old_sectors", p.old_sectors)
                    .set("new_sectors", p.new_sectors)
                    .build()
            });
            let moved: Vec<Value> = d
                .moved
                .iter()
                .map(|(n, by)| Obj::new().set("number", *n).set("sectors", *by).build())
                .collect();
            let fits: Vec<Value> = d
                .fits
                .iter()
                .map(|f| {
                    Obj::new()
                        .set("dev", f.dev.as_str())
                        .set("kind", f.kind.as_str())
                        .set("size_bytes", f.size)
                        .set("shrink_bytes", f.shrink)
                        .set("used_bytes", f.used)
                        .set("free_bytes", f.free)
                        .set("need_bytes", f.need)
                        .build()
                })
                .collect();
            Obj::new()
                .set("disk", d.disk.as_str())
                .set("target", d.target.as_str())
                .set("pct", d.by.to_json())
                .set("flag", d.by.flag(&d.disk))
                .set("sector", d.sector)
                .set("old_bytes", d.old_size)
                .set("new_bytes", d.new_size)
                .set("old_last_sector", d.old_last)
                .set("new_last_sector", d.new_last)
                .set("partition", part)
                .set("moved", moved)
                .set("data", fits)
                .set(
                    "lv",
                    d.lv.as_ref().map(|l| {
                        Obj::new()
                            .set("name", l.name.as_str())
                            .set("mount", l.mount.clone())
                            .set("what", l.what.as_str())
                            .set("old_bytes", l.old_bytes)
                            .set("new_bytes", l.new_bytes)
                            .build()
                    }),
                )
                .set("notes", d.notes.clone())
                .build()
        })
        .collect();
    Value::Arr(disks)
}

/// The `bko-holt-plan` document (holt-json.md): P, the --json run's checks
/// of LAYOUT (`LAYOUT_TEXT` as read), with TEXT, what text mode prints for
/// these arguments (J18), and CODE, the run's exit status.
pub fn plan_doc(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    layout_text: &str,
    p: &Planned,
    code: u8,
    text: &str,
) -> String {
    let v = &layout.v;
    let facts = p.json.as_ref();
    let uuids = target::layout_uuids(layout);
    let used: Vec<&Disk> = layout.disks.iter().filter(|d| d.used).collect();
    let recorded = |node: &str| facts.is_some_and(|f| f.recorded.iter().any(|r| r == node));
    let sizes = |t: &TargetDisk| -> Vec<Value> {
        used.iter()
            .map(|d| super::fit::verdict(v, &d.name, &t.b.name, t.b.size_bytes).to_json())
            .collect()
    };
    let disks: Vec<Value> =
        used.iter()
            .map(|d| {
                let largest = super::fit::largest(v, &d.name).map(|(name, _, bytes)| {
                    let at = super::fit::mount_of(v, &name);
                    let used_bytes = super::fit::used_at_mount(v, &name)
                        .or_else(|| super::fit::used_beyond_mounts(v, &name));
                    Obj::new()
                        .set("partition", name.as_str())
                        .set("size_bytes", bytes)
                        .set("holds", super::fit::holds(v, &name))
                        .set("mount", at)
                        .set("used_bytes", used_bytes)
                        .build()
                });
                let table = d.table.as_ref().map(|t| match t.kind {
                    super::layout::TableKind::Gpt => "gpt",
                    super::layout::TableKind::Mbr => "dos",
                });
                let (mounts, system) = held_by(layout, d);
                let source = Obj::new()
                    .set("name", d.name.as_str())
                    .set("size_bytes", d.size_bytes)
                    .set("model", d.model.clone())
                    .set("serial", d.serial.clone())
                    .set("wwid", d.wwid.clone())
                    .set("sector", d.sector_size)
                    .set("table", table)
                    .set("mounts", mounts)
                    .set("system", system)
                    .set("largest", largest);
                let tgt =
                    p.mapping
                        .target_of(&d.name)
                        .and_then(|n| p.system.disk(n))
                        .map(|t| {
                            let node = t.b.name.as_str();
                            let matched_by =
                                if opts.maps.iter().any(|(s, _)| *s == d.name) {
                                    "map"
                                } else if d.wwid.as_deref().is_some_and(|w| {
                                    !w.is_empty() && t.b.wwid.as_deref() == Some(w)
                                }) {
                                    "wwid"
                                } else {
                                    "serial"
                                };
                            let verdict = super::fit::verdict(v, &d.name, node, t.b.size_bytes);
                            let writes: Vec<&str> = facts
                                .and_then(|f| f.writes.iter().find(|(n, _)| n == node))
                                .map(|(_, w)| w.clone())
                                .unwrap_or_default();
                            disk_json(t)
                                .set("matched_by", matched_by)
                                .set("same_identity", target::same_identity(d, &t.b))
                                .set("blank", t.blank())
                                .set("contents", target::contents(sys, t))
                                .set("ours", t.is_ours(d, &uuids))
                                .set("recorded", recorded(node))
                                .set("erase", target::is_erased(opts, t, sys))
                                .set("will_erase", facts.is_some_and(|f| f.partition_runs))
                                .set("writes", writes)
                                .set(
                                    "size",
                                    (verdict.verdict != "same").then(|| verdict.to_json()),
                                )
                                .build()
                        });
                Obj::new().set("source", source).set("target", tgt).build()
            })
            .collect();
    let candidates: Vec<Value> = p
        .system
        .disks
        .iter()
        .map(|t| {
            let node = t.b.name.as_str();
            let target_of = p
                .mapping
                .pairs
                .iter()
                .find(|(_, x)| x == node)
                .map(|(s, _)| s.clone());
            let ours = match target_of.as_deref().and_then(|s| layout.disk(s)) {
                Some(d) => t.is_ours(d, &uuids),
                None => used.iter().any(|d| t.is_ours(d, &uuids)),
            };
            let rec = if target_of.is_some() {
                recorded(node)
            } else {
                target::recorded_for_any(layout, t, sys)
            };
            let shared =
                t.b.serial
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .is_some_and(|sn| {
                        p.system
                            .disks
                            .iter()
                            .any(|o| o.b.name != t.b.name && o.b.serial.as_deref() == Some(sn))
                    });
            let refused = target::refusal(layout, opts, &p.system, sys, t)
                .map(|(c, text)| Obj::new().set("code", c.as_str()).set("text", text).build());
            disk_json(t)
                .set("serial_shared", shared)
                .set("target_of", target_of)
                .set("ours", ours)
                .set("blank", t.blank())
                .set("contents", target::contents(sys, t))
                .set("refused", refused)
                .set("erase_needed", !t.blank() && !rec)
                .set("sizes", sizes(t))
                .build()
        })
        .collect();
    let stages: Vec<Value> = p
        .built
        .stages
        .iter()
        .map(|(st, cmds)| {
            Obj::new()
                .set("name", st.name())
                .set("commands", cmds.iter().map(cmd_json).collect::<Vec<_>>())
                .build()
        })
        .collect();
    // What `--only open` would run (load/open.rs, J14; open question 38):
    // from the same layout, mapping and keys as assemble's, for Go on's
    // Commands screen.  Outside `plan_sha256`, which is the writing
    // stages' (J20); empty when there is nothing to open.
    let open: Vec<Value> = p.built.open.iter().map(cmd_json).collect();
    let mut args = vec!["load".to_string()];
    args.extend(super::plan::args_shown(&opts.argv));
    let doc = header("bko-holt-plan")
        .set("ok", p.problems.is_empty())
        .set("exit", code)
        .set("plan_sha256", facts.map(|f| f.plan_sha256.clone()))
        .set(
            "layout",
            Obj::new()
                .set("path", opts.layout.as_str())
                .set("sha256", crate::bytes::sha256_hex(layout_text.as_bytes())),
        )
        .set("args", args)
        .set("source", source_json(layout))
        .set("here", here_json(layout, sys))
        .set("disks", disks)
        .set("candidates", candidates)
        .set("erase", opts.erase.clone())
        .set("keys", keys_json(layout, opts, p))
        .set(
            "tokens",
            facts.map_or_else(|| tokens_json(layout), |f| f.tokens.clone()),
        )
        .set("reformat", reformat_json(layout, layout_text, opts))
        .set("fit", fit_json(opts, &p.fit))
        .set("problems", p.problems.to_json())
        .set("notes", p.notes.to_json())
        .set("stages", stages)
        .set("open", open)
        .set("text", text)
        .build();
    line(&doc)
}

/// Writes TEXT on standard output.  An error stops nothing here (a reader
/// gone or a full RAM disk must not end a run): the program's end tells it
/// and judges by it (`crate::print::lost`; main.rs, `load::main`).
pub fn write_stdout(text: &str) {
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        crate::print::keep(e);
    }
}

// ---- the events (RT10f, RT10g) -------------------------------------------

/// The longest event line a reader takes (rescue-tui.md, "Security"; the
/// demo's `EVENT_LINE_MAX`).
pub const EVENT_LINE_MAX: usize = 64 << 10;

/// An argv element (or other long text) over this is given in an event as
/// `{"bytes": N, "sha256": "..."}`: the full text is in the plan and the
/// log (holt-json.md, "Common rules").
pub const EVENT_TEXT_MAX: usize = 16 << 10;

/// An event: an object with `event` first.
pub fn event(name: &str) -> Obj {
    Obj::new().set("event", name)
}

/// TEXT as an event carries it: itself, or over MAX bytes its size and
/// SHA-256.
fn bounded(text: &str, max: usize) -> Value {
    if text.len() <= max {
        Value::from(text)
    } else {
        Obj::new()
            .set("bytes", text.len())
            .set("sha256", crate::bytes::sha256_hex(text.as_bytes()))
            .build()
    }
}

/// TEXT cut to at most MAX bytes, on a character's boundary.
pub(crate) fn clipped(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Every string in V longer than MAX as `bounded()` gives it, for an event
/// line that would be too long for a reader.
fn shrink(v: Value, max: usize) -> Value {
    match v {
        Value::Str(s) if s.len() > max => bounded(&s, max),
        Value::Arr(a) => Value::Arr(a.into_iter().map(|x| shrink(x, max)).collect()),
        Value::Obj(kv) => Value::Obj(kv.into_iter().map(|(k, x)| (k, shrink(x, max))).collect()),
        x => x,
    }
}

/// One event as the stream carries it: one line, scrubbed of recovery keys
/// as every document is, and within `EVENT_LINE_MAX` (its long strings given
/// by size and hash, smaller and smaller, until it fits).
pub fn event_line(v: Value) -> String {
    let l = line(&v);
    if l.len() <= EVENT_LINE_MAX {
        return l;
    }
    let mut max = 1024;
    let mut v = v;
    loop {
        v = shrink(v, max);
        let l = line(&v);
        if l.len() <= EVENT_LINE_MAX || max <= 64 {
            return l;
        }
        max /= 4;
    }
}

/// A step's argv in an event: each element over `EVENT_TEXT_MAX` by size
/// and hash.
fn argv_json(c: &Cmd) -> Value {
    let argv = c.shown_argv();
    Value::Arr(argv.iter().map(|a| bounded(a, EVENT_TEXT_MAX)).collect())
}

/// The `start` event.  STAGES: the stages the run asks for, with the
/// number of steps each would run.
pub fn start_event(
    layout: &Layout,
    opts: &Options,
    stages: &[(&str, usize)],
    plan_sha256: Option<&str>,
) -> Value {
    let mut counts = Obj::new();
    for (s, n) in stages {
        counts.put(s, *n);
    }
    let log = opts
        .commit
        .then(|| format!("{}/log/load.log", super::RUN_DIR));
    event("start")
        .set("format", "bko-holt-events")
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("generated", crate::timestamp())
        .set("pid", std::process::id())
        .set("commit", opts.commit)
        .set("dry_run", dry_run())
        .set(
            "stages",
            stages
                .iter()
                .map(|(s, _)| s.to_string())
                .collect::<Vec<_>>(),
        )
        .set("stage_commands", counts)
        .set("plan_sha256", plan_sha256)
        .set("log", log)
        .set(
            "layout",
            Obj::new()
                .set("hostname", layout.str_at(&["host", "hostname"]))
                .set("generated", layout.str_at(&["generated"])),
        )
        .build()
}

/// The `cmd` event for step N of OF in STAGE; WOULD in a dry run (no
/// `cmd_done` follows); PART, for a step that runs the archiver, which of
/// the stage's archiver steps it is.
pub fn cmd_event(
    stage: &str,
    n: usize,
    of: usize,
    c: &Cmd,
    would: bool,
    part: Option<(usize, usize)>,
) -> Value {
    event("cmd")
        .set("stage", stage)
        .set("n", n)
        .set("of", of)
        .set("kind", kind(c))
        .set("argv", argv_json(c))
        .set("env", env_of(c))
        .set("why", c.why.clone())
        .set("path", c.write.clone())
        .set("dev", c.check.as_ref().map(|(d, _)| d.clone()))
        .set("stdin_bytes", c.stdin.as_deref().map(str::len))
        .set("private", c.private)
        .set(
            "archiver",
            part.map(|(p, ps)| Obj::new().set("part", p).set("parts", ps).build()),
        )
        .set("would", would)
        .build()
}

/// What a failed step tells the `failed` event: its exit status or signal,
/// and its standard error's last lines.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FailFacts {
    pub status: Option<i32>,
    pub signal: Option<i32>,
    pub tail: Vec<String>,
}

/// The `failed` event: CODE in STAGE at step N (none for a failure of the
/// run's own, a lock or a write after the steps: then `program` and
/// `argv` are null), C the step, TEXT the
/// failure as text mode's standard error words it, LOG the log's path.
pub fn failed_event(
    stage: Option<&str>,
    n: Option<usize>,
    code: super::codes::FailureCode,
    c: Option<&Cmd>,
    facts: &FailFacts,
    text: &str,
    log: Option<&str>,
) -> Obj {
    let program = c.and_then(program_of);
    event("failed")
        .set("stage", stage)
        .set("n", n)
        .set("code", code.as_str())
        .set("program", program)
        .set("argv", c.map_or(Value::Null, argv_json))
        .set("status", facts.status)
        .set("signal", facts.signal)
        .set("text", clipped(text, EVENT_TEXT_MAX))
        .set(
            "tail",
            facts
                .tail
                .iter()
                .map(|l| clipped(l, 4096))
                .collect::<Vec<_>>(),
        )
        .set("log", log)
}

/// The program step C runs, by its file name: past a leading `chroot DIR`
/// and `env NAME=VALUE...` (`chroot /mnt/bko-target grub-install ...` is
/// grub-install's), and past `sh -c GRUB_KEEP_FALLBACK sh`, which runs
/// grub-install as its arguments say; vgcfgrestore's behind its look at the
/// mappings (load/vgname.rs) is vgcfgrestore's.  None for a step that runs
/// nothing.
pub fn program_of(c: &Cmd) -> Option<String> {
    if let Some(argv) = super::vgname::vgcfgrestore_of(c) {
        return argv.first().cloned();
    }
    let base = |a: &str| a.rsplit('/').next().unwrap_or(a).to_string();
    let mut i = 0;
    while i < c.argv.len() {
        match base(&c.argv[i]).as_str() {
            "chroot" => i += 2,
            "env" => {
                i += 1;
                while c
                    .argv
                    .get(i)
                    .is_some_and(|a| a.contains('=') && !a.starts_with('-'))
                {
                    i += 1;
                }
            }
            "sh" if c.argv.get(i + 2).map(String::as_str) == Some(GRUB_KEEP_FALLBACK) => i += 4,
            p => return Some(p.to_string()),
        }
    }
    c.argv.first().map(|a| base(a))
}

/// The `end` event.
/// The last event; LACKING: how many btrfs snapshots the restored system lacks.
pub fn end_event(exit: u8, stopped: bool, secs: f64, lacking: usize) -> Value {
    event("end")
        .set("exit", exit)
        .set("stopped", stopped)
        .set("secs", secs)
        .set_some("snapshots_missing", Some(lacking).filter(|n| *n > 0))
        .build()
}

/// Seconds as the events give them: to the hundredth.
pub fn secs(d: std::time::Duration) -> f64 {
    (d.as_secs_f64() * 100.0).round() / 100.0
}

/// LINE without its terminal colour codes (ESC [ ... final byte).
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&d) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// What one of rustic-bko's `--json-progress` lines on its standard output
/// says: (bytes done, total bytes, seconds elapsed), each null where it
/// doesn't say; None for any other line (its text output, a line that
/// isn't JSON or isn't a status).
pub fn archiver_status(line: &str) -> Option<(Option<u64>, Option<u64>, Option<u64>)> {
    let l = line.trim();
    if !l.starts_with('{') {
        return None;
    }
    let v = crate::json::parse(l).ok()?;
    if v.get_str("message_type") != Some("status") {
        return None;
    }
    Some((
        v.get_u64("bytes_done"),
        v.get_u64("total_bytes"),
        v.get_u64("seconds_elapsed"),
    ))
}

/// One of the archiver's warning lines on its standard error, colour codes
/// stripped: (its text, after `[WARN] `, and the item a restore's names,
/// `[WARN] restore PATH: ...`'s PATH).  None for any other line.
pub fn archiver_warning(line: &str) -> Option<(String, Option<String>)> {
    let l = strip_ansi(line);
    let (_, rest) = l.split_once("[WARN] ")?;
    let text = rest.trim_end().to_string();
    let item = text
        .strip_prefix("restore ")
        .and_then(|r| r.split_once(": "))
        .map(|(p, _)| p.to_string());
    Some((text, item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    /// Every --json line is redacted once more: a repository URL's password
    /// as `REDACTED` wherever it is in the document, the line still JSON.
    #[test]
    fn a_line_holds_no_url_password() {
        let v = Obj::new()
            .set("text", "x rest:https://u:s3cret@h/r y")
            .set("tail", Value::Arr(vec![Value::from("\"sftp://a:b\\\"c@h/\" said")]))
            .build();
        let l = line(&v);
        assert!(!l.contains("s3cret"), "{l}");
        let back = crate::json::parse(l.trim_end()).unwrap();
        assert_eq!(back.get_str("text"), Some("x rest:https://u:REDACTED@h/r y"));
    }

    /// A --json line hides what load.log and a bug report hide (audit
    /// P-7): a heredoc's CIFS fstab line inside a string, a pass= item;
    /// the line is still JSON, and a document with none is as it was.
    #[test]
    fn a_line_holds_no_mount_secret() {
        let text = "cat > /mnt/bko-target/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs username=u,pass=Pw'1,uid=1 0 0\nEOF\n";
        let v = Obj::new()
            .set("text", text)
            .set(
                "argv",
                Value::Arr(vec![Value::from("--secret"), Value::from("Pw2")]),
            )
            .build();
        let l = line(&v);
        assert!(!l.contains("Pw"), "{l}");
        let back = crate::json::parse(l.trim_end()).unwrap();
        assert_eq!(
            back.get_str("text"),
            Some(
                "cat > /mnt/bko-target/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs <mount-options> 0 0\nEOF\n"
            )
        );
        let plain = Obj::new()
            .set("text", "mkfs.ext4 -L root /dev/sdq2")
            .build();
        assert_eq!(line(&plain), plain.compact() + "\n");
    }

    #[test]
    fn no_commit_values() {
        assert_eq!(no_commit_value(None), None);
        assert_eq!(no_commit_value(Some(OsStr::new(""))), None);
        assert_eq!(no_commit_value(Some(OsStr::new("0"))), None);
        for v in ["1", "yes", "true", "00", " 0", "0 ", "no", "false"] {
            assert_eq!(
                no_commit_value(Some(OsStr::new(v))).as_deref(),
                Some(v),
                "{v:?}"
            );
        }
        use std::os::unix::ffi::OsStrExt;
        assert!(no_commit_value(Some(OsStr::from_bytes(b"\xff"))).is_some());
        assert_eq!(
            no_commit_refusal("1"),
            "bko-holt load: BKO_HOLT_NO_COMMIT=1 is set (a dry run), so --commit is refused; nothing was written to any disk"
        );
        assert_eq!(
            helper_refusal("raw-write"),
            "bko-holt raw-write: BKO_HOLT_NO_COMMIT is set (a dry run), so nothing is written"
        );
    }

    #[test]
    fn json_in_a_flags_place_only() {
        let vf = &["--snapshot", "--map"];
        assert_eq!(
            find_json_flag(&s(&["l.json", "--json"]), vf),
            Some("--json")
        );
        assert_eq!(
            find_json_flag(&s(&["--json=1", "l.json"]), vf),
            Some("--json=1")
        );
        assert_eq!(
            find_json_flag(&s(&["l.json", "--snapshot", "--json"]), vf),
            None
        );
        assert_eq!(
            find_json_flag(&s(&["l.json", "--snapshot", "--json", "--json"]), vf),
            Some("--json")
        );
        assert_eq!(
            find_json_flag(&s(&["l.json", "--map", "--json", "--frob"]), vf),
            None
        );
        assert_eq!(find_json_flag(&s(&["--", "--json"]), vf), None);
        assert_eq!(find_json_flag(&s(&["--jsonx", "--JSON"]), vf), None);
        assert_eq!(find_json_flag(&s(&["l.json", "--snapshot"]), vf), None);
        assert_eq!(find_json_flag(&s(&[]), vf), None);
        // A bad schema wherever it stands; the help in a flag's place only.
        assert_eq!(
            schema_error(&s(&["l.json", "--json", "--json=2"]), vf).as_deref(),
            Some("--json=2: this bko-holt writes schema 1 of its JSON documents only")
        );
        assert_eq!(
            schema_error(&s(&["--json=1", "l.json", "--json"]), vf),
            None
        );
        assert_eq!(
            schema_error(&s(&["--snapshot", "--json=2", "--json"]), vf),
            None
        );
        assert_eq!(schema_error(&s(&["--", "--json=2"]), vf), None);
        assert!(
            asks_for_help(&s(&["--json=2", "--help"]), vf)
                && asks_for_help(&s(&["-h", "--json"]), vf)
        );
        assert!(
            !asks_for_help(&s(&["--snapshot", "--help", "--json"]), vf)
                && !asks_for_help(&s(&["--json", "--", "-h"]), vf)
        );
    }

    #[test]
    fn schemas() {
        assert!(check_schema("--json").is_ok());
        assert!(check_schema("--json=1").is_ok());
        for f in [
            "--json=2",
            "--json=0",
            "--json=",
            "--json=one",
            "--json=01x",
        ] {
            assert_eq!(
                check_schema(f).unwrap_err(),
                format!("{f}: this bko-holt writes schema 1 of its JSON documents only")
            );
        }
    }

    #[test]
    fn error_document() {
        let codes: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            codes,
            [
                "bad_args",
                "no_commit",
                "layout_unreadable",
                "layout_not_json",
                "layout_refused",
                "arch_mismatch",
                "schema_unknown",
                "json_not_here",
                "out_unsafe",
                "config_not_ok",
                "no_such_machine",
                "two_machines",
                "machine_not_ok",
                "no_layout",
                "copy_failed",
                "header_fetch_failed",
                "header_mismatch",
                "no_system_json",
                "system_fetch_failed",
                "system_refused",
                "not_root",
                "boot_write_failed",
                "boot_env_unread"
            ]
        );
        let d = error_doc(
            2,
            ErrorCode::BadArgs,
            "bko-holt load: unknown argument \"--frob\"\n",
        );
        assert!(d.ends_with('\n') && d.matches('\n').count() == 1, "{d}");
        let v = crate::json::parse(&d).unwrap();
        assert_eq!(v.get_str("format"), Some("bko-holt-error"));
        assert_eq!(v.get_u64("schema"), Some(1));
        assert_eq!(v.get_str("version"), Some(env!("CARGO_PKG_VERSION")));
        assert!(v.get_str("generated").unwrap().ends_with('Z'));
        assert!(v.get_bool("dry_run").is_some());
        assert_eq!(v.get_u64("exit"), Some(2));
        assert_eq!(v.get_str("code"), Some("bad_args"));
        assert_eq!(
            v.get_str("text"),
            Some("bko-holt load: unknown argument \"--frob\"")
        );
        let keys: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "format",
                "schema",
                "version",
                "generated",
                "dry_run",
                "exit",
                "code",
                "text"
            ]
        );
    }

    #[test]
    fn api_document() {
        let d = api_doc();
        assert_eq!(d.matches('\n').count(), 1);
        let v = crate::json::parse(&d).unwrap();
        assert_eq!(v.get_str("format"), Some("bko-holt-api"));
        assert_eq!(v.get_u64("schema"), Some(1));
        assert_eq!(v.get_str("version"), Some(env!("CARGO_PKG_VERSION")));
        let schemas = |doc: &str| {
            v.at(&["documents", doc])
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>())
        };
        assert_eq!(schemas("error"), Some(vec![1]));
        // Only what this bko-holt writes is listed: a reader that needs a
        // plan stops before its first plan (J2).
        assert_eq!(
            v.get("documents").and_then(Value::as_object).map(Vec::len),
            Some(DOCUMENTS.len())
        );
        assert!(
            v.get_arr("features")
                .unwrap()
                .iter()
                .any(|f| f.as_str() == Some("no_commit_env"))
        );
        // The dump schemas load reads, which marker.py copies into the
        // stick's marker (open question 11).
        let dumps: Vec<u64> = v
            .get_arr("dump_schemas")
            .unwrap()
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        assert_eq!(dumps, crate::load::layout::DUMP_SCHEMAS);
        assert_eq!(dumps, [crate::load::layout::SCHEMA]);
        assert_eq!(v.str_at(&["platform", "os"]), Some(std::env::consts::OS));
        assert_eq!(
            v.str_at(&["platform", "arch"]),
            Some(std::env::consts::ARCH)
        );
        assert_eq!(v.get_str("run_dir"), Some(super::super::RUN_DIR));
        assert_eq!(v.get_bool("no_commit"), v.get_bool("dry_run"));
    }

    // ---- the plan document (RT10c, RT10d) --------------------------------

    use crate::load::layout::sample;
    use crate::load::{Parsed, parse_args};
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;

    const TOOLS: [&str; 19] = [
        "wipefs",
        "dd",
        "sfdisk",
        "udevadm",
        "mke2fs",
        "tune2fs",
        "mkswap",
        "mkfs.btrfs",
        "btrfs",
        "mkdir",
        "mount",
        "umount",
        "chroot",
        "cp",
        "sh",
        "bash",
        "cryptsetup",
        "grub-install",
        "update-grub",
    ];

    /// A rescue system: vdb blank and 16 GiB (the sample's size), its udev
    /// by-id link and serial; vdc 8 GiB with an ext4 on it; sda the stick;
    /// every tool, and `BackOtter`'s rustic-bko.
    fn rescue(name: &str) -> Tree {
        let t = Tree::new(name);
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file(
            "/run/udev/data/b253:16",
            "S:disk/by-id/virtio-SER1\nE:ID_SERIAL_SHORT=SER1\n",
        );
        let ext = crate::probe::ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "photos");
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "16777216\n")
            .file("/dev/vdc", &ext);
        t.disk("sda", "8:0", &[], 512)
            .file("/sys/block/sda/size", "30000000\n");
        t.partition("sda", "sda3", "8:3", 3, 2048, 65536, &[]);
        t.file(
            "/run/udev/data/b8:3",
            "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=BACKOTTER\n",
        );
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in TOOLS.iter().chain(["rustic-bko"].iter()) {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        t
    }

    fn sys_of(t: &Tree) -> Sys {
        Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            )),
            true,
        )
    }

    fn opts(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// `load::run` with A: its exit, and its standard output as a document.
    fn plan(layout: &str, a: &[&str], s: &Sys) -> (u8, Value, String) {
        let (code, out, err) = crate::load::run(&opts(a), layout, s);
        assert!(
            out.ends_with('\n') && out.matches('\n').count() == 1,
            "not one line: {out}"
        );
        (
            code,
            crate::json::parse(&out).unwrap_or_else(|e| panic!("{}: {out}", e.message)),
            err,
        )
    }

    fn codes(v: &Value) -> Vec<String> {
        v.arr_at(&["problems"])
            .iter()
            .filter_map(|p| p.get_str("code").map(str::to_string))
            .collect()
    }

    fn dump(name: &str) -> Value {
        let at = env!("CARGO_MANIFEST_DIR");
        let p = format!("{at}/tests/corpus/{name}/src.json");
        crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    /// What each used disk of dump V held, as `disks[].source` says it.
    fn held(v: Value) -> Vec<(String, Vec<String>, bool)> {
        let l = Layout::from_json(v).unwrap();
        let used = l.disks.iter().filter(|d| d.used);
        used.map(|d| {
            let (mounts, system) = held_by(&l, d);
            (d.name.clone(), mounts, system)
        })
        .collect()
    }

    /// In every recorded dump a disk held the system, and no disk is said to have
    /// held nothing: whatever the system names its root by.
    #[test]
    fn every_dump_has_its_system_on_a_disk() {
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let (mut dumps, mut bad) = (0, Vec::new());
        for e in std::fs::read_dir(corpus).unwrap() {
            let e = e.unwrap();
            if !e.path().join("src.json").is_file() {
                continue;
            }
            dumps += 1;
            let name = e.file_name().to_string_lossy().into_owned();
            let disks = held(dump(&name));
            let nothing = |d: &(String, Vec<String>, bool)| d.1.is_empty() && !d.2;
            if !disks.iter().any(|d| d.2) || disks.iter().any(nothing) {
                bad.push((name, disks));
            }
        }
        assert!(dumps > 100, "{dumps}");
        assert!(bad.is_empty(), "{} of {dumps}: {bad:#?}", bad.len());
    }

    /// Where the root has no fstab line that leads to a partition of the disk: a
    /// ZFS mirror, the BSDs' labels, a system with no `/` on a disk.
    #[test]
    fn what_a_disk_held_without_an_fstab_line() {
        let all = |name: &str| held(dump(name));
        for (name, disks) in [
            ("freebsd15-mirror", 2),
            ("freebsd15-geli", 1),
            ("omnios58-mirror", 2),
            ("proxmox9-mirror", 2),
            ("fedora44-raid", 2),
            ("netbsd11", 1),
            ("openbsd8", 1),
            ("dragonfly6", 1),
            ("gnomeos51", 1),
        ] {
            let got = all(name);
            assert_eq!(got.len(), disks, "{name}: {got:?}");
            for (disk, mounts, system) in got {
                assert!(system && mounts.iter().any(|m| m == "/"), "{name}: {disk} {mounts:?}");
            }
        }
        // No second views, and no `/`, which wasn't on the disk.
        let (_, mounts, system) = all("tinyhat64").remove(0);
        assert_eq!((mounts, system), (s(&["/persist", "/media/vda1"]), true));
        let (_, mounts, system) = all("steamos3").remove(0);
        assert!(system && mounts.iter().any(|m| m == "/home"), "{mounts:?}");
        assert!(!mounts.iter().any(|m| m == "/nix"), "{mounts:?}");
    }

    /// OpenBSD's encrypted root is on a softraid volume, whose chunk is on the
    /// disk.
    #[test]
    fn a_softraid_volumes_mounts_are_its_chunks_disks() {
        let mut v = dump("openbsd8");
        let text = r#"[{"name": "sd1", "label_partitions": [{"name": "sd1a"}], "softraid": {"chunks": ["sd0a"]}}]"#;
        let storage = v.at_mut(&["storage"]).unwrap();
        storage.put("softraid_volumes", crate::json::parse(text).unwrap());
        storage.put("fstab", Value::Arr(vec![]));
        let mounts = r#"[{"target": "/", "source": "/dev/sd1a", "device": "sd1a", "fstype": "ffs"}]"#;
        storage.put("mounts", crate::json::parse(mounts).unwrap());
        assert_eq!(held(v), [("sd0".to_string(), s(&["/"]), true)]);
    }

    /// Where the backup is the system's own tree, a data disk that it has only an
    /// image from, of a raw volume or of a raw partition, isn't the system's.
    #[test]
    fn a_raw_image_beside_an_own_tree_isnt_the_system() {
        let mut v = dump("tinyhat64");
        for (at, new) in [
            ("disks", r#"{"name": "sdy", "size_bytes": 1000204886016, "content": {"type": "LVM2_member"}}"#),
            ("disks", r#"{"name": "sdz", "size_bytes": 1000204886016, "partition_table": {"type": "gpt"}, "partitions": [{"name": "sdz1"}]}"#),
            ("dm_devices", r#"{"name": "dm-9", "slaves": ["sdy"], "raw_volume": {"image": "/.bko-holt/raw/nas/blob.img"}}"#),
            ("backup_sources", r#"{"path": "/.bko-holt/raw/nas/blob.img", "device": "dm-9", "fstype": "raw"}"#),
            ("backup_sources", r#"{"path": "/.bko-holt/rawpart/x.img", "device": "sdz1", "fstype": "raw"}"#),
        ] {
            let new = crate::json::parse(new).unwrap();
            let all = v.at_mut(&["storage", at]).and_then(Value::as_array_mut);
            all.unwrap().push(new);
        }
        let system: Vec<(String, bool)> = held(v).into_iter().map(|(d, _, s)| (d, s)).collect();
        let want = [("vda", true), ("sdy", false), ("sdz", false)];
        assert_eq!(system, want.map(|(d, s)| (d.to_string(), s)));
    }

    /// A data disk is told from the system's: by what was mounted from it without
    /// an fstab line, and by its pool's datasets, but not by one that would be
    /// mounted where the system's own is (another machine's copy, received).
    #[test]
    fn a_data_disk_isnt_the_system() {
        let mut v = dump("proxmox9-mirror");
        let list = |v: &mut Value, at: &[&str], new: &str| {
            let new = crate::json::parse(new).unwrap();
            v.at_mut(at).and_then(Value::as_array_mut).unwrap().push(new);
        };
        for disk in [
            r#"{"name": "sdy", "size_bytes": 1000204886016, "content": {"type": "zfs_member", "label": "tank"}}"#,
            r#"{"name": "sdz", "size_bytes": 1000204886016, "content": {"type": "ext4"}}"#,
        ] {
            list(&mut v, &["storage", "disks"], disk);
        }
        let mounted = r#"{"target": "/media/photos", "source": "/dev/sdz", "device": "sdz", "fstype": "ext4"}"#;
        list(&mut v, &["storage", "mounts"], mounted);
        let zfs = ["storage", "zfs"];
        let label = r#"{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": ["sdy"]}"#;
        list(&mut v, &[zfs[0], zfs[1], "pools_from_labels"], label);
        let pool = r#"{"name": "tank", "properties": {"guid": "77"}}"#;
        list(&mut v, &[zfs[0], zfs[1], "tools", "imported_pools"], pool);
        for (name, at, canmount) in [
            ("tank", "/tank", "on"),
            ("tank/copy/ROOT/pve-1", "/", "noauto"),
            ("tank/copy/data", "/var/lib/vz", "on"),
            ("tank/empty", "/tank/empty", "off"),
        ] {
            let d = format!(r#"{{"name": "{name}", "mountpoint": "{at}", "canmount": "{canmount}"}}"#);
            list(&mut v, &[zfs[0], zfs[1], "tools", "datasets"], &d);
        }
        let got = held(v);
        assert!(got[0].2 && got[1].2, "{got:?}");
        assert_eq!(got[2], ("sdy".to_string(), s(&["/tank"]), false));
        assert_eq!(got[3], ("sdz".to_string(), s(&["/media/photos"]), false));
    }

    /// The largest partition's mount and space in use are those of a place where
    /// it was seen.  Where another mount hid it, the dump has the size of that:
    /// hidden everywhere, how full it was isn't known.
    #[test]
    fn the_largest_partition_isnt_as_full_as_what_hid_it() {
        let t = rescue("json-hidden");
        let sys = sys_of(&t);
        let mount = |at: &str, used: u64, over: &str| {
            let of = r#""source": "/dev/vda3", "device": "vda3", "fstype": "btrfs", "root": "/""#;
            format!(
                r#"{{"target": "{at}", {of}, "size_bytes": 14178844672, "used_bytes": {used}{over}}}"#
            )
        };
        let over = r#", "covered_by": {"target": "/a", "source": "/dev/x1", "fstype": "ext4", "device": null, "root": "/", "seen": "all"}"#;
        let largest = |mounts: &[String]| {
            let dump = sample::fittable();
            let (before, rest) = dump.split_once("\"mounts\": [").unwrap();
            let (_, after) = rest.split_once(']').unwrap();
            let mounts = mounts.join(", ");
            let dump = format!("{before}\"backup_sources\": [], \"mounts\": [{mounts}]{after}");
            let (_, doc, _) = plan(&dump, &["--map", "vda=vdb", "--json"], &sys);
            let of = doc.arr_at(&["disks"])[0].at(&["source", "largest"]);
            let of = of.unwrap();
            let at = of.get_str("mount").map(str::to_string);
            (at, of.get_u64("used_bytes"))
        };
        let (hidden, seen) = (mount("/a", 7, over), mount("/mnt/b", 9, ""));
        for mounts in [[hidden.clone(), seen.clone()], [seen, hidden.clone()]] {
            assert_eq!(largest(&mounts), (Some("/mnt/b".to_string()), Some(9)));
        }
        assert_eq!(largest(&[hidden]), (Some("/a".to_string()), None));
        let told = largest(&[mount("/a", 7, "")]);
        assert_eq!(told, (Some("/a".to_string()), Some(7)));
    }

    /// Every field of the plan document, in the spec's order, and what text
    /// mode prints for the same arguments in its `text`.
    #[test]
    fn plan_document() {
        let t = rescue("json-plan");
        let s = sys_of(&t);
        let l = sample::fittable();
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--json"];
        let (code, v, err) = plan(&l, &a, &s);
        let keys: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "format",
                "schema",
                "version",
                "generated",
                "dry_run",
                "ok",
                "exit",
                "plan_sha256",
                "layout",
                "args",
                "source",
                "here",
                "disks",
                "candidates",
                "erase",
                "keys",
                "tokens",
                "reformat",
                "fit",
                "problems",
                "notes",
                "stages",
                "open",
                "text"
            ]
        );
        assert_eq!(v.get_str("format"), Some("bko-holt-plan"));
        // Under --json nothing asks: no --password-file is a problem.
        assert_eq!(
            (code, v.get_bool("ok"), v.get_u64("exit")),
            (4, Some(false), Some(4))
        );
        assert_eq!(codes(&v), ["password_needed"]);
        // Standard error is text mode's, which finds no problem here.
        assert_eq!(err, "");
        // The text plan, byte for byte, as text mode prints it.
        let (tcode, text, terr) = crate::load::run(&opts(&a[..4]), &l, &s);
        assert_eq!((tcode, terr.as_str()), (0, err.as_str()));
        assert_eq!(v.get_str("text"), Some(text.as_str()));
        assert!(text.contains("--no-progress restore"), "{text}");
        assert_eq!(
            v.arr_at(&["args"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            [
                "load", "l.json", "--map", "vda=vdb", "--repo", "/srv/r", "--json"
            ]
        );
        assert_eq!(v.str_at(&["layout", "path"]), Some("l.json"));
        assert_eq!(
            v.str_at(&["layout", "sha256"]),
            Some(crate::bytes::sha256_hex(l.as_bytes()).as_str())
        );
        let sha = v.get_str("plan_sha256").unwrap();
        assert!(
            sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "{sha}"
        );
        // The source and here.
        assert_eq!(
            (
                v.str_at(&["source", "hostname"]),
                v.str_at(&["source", "family"]),
                v.str_at(&["source", "boot_mode"])
            ),
            (Some("deb13"), Some("linux"), Some("bios"))
        );
        assert_eq!(
            (
                v.str_at(&["source", "loader"]),
                v.bool_at(&["source", "reformat_possible"])
            ),
            (Some("grub"), Some(true))
        );
        assert_eq!(
            (
                v.str_at(&["here", "boot_mode"]),
                v.bool_at(&["here", "efivars"]),
                v.bool_at(&["here", "same_machine"])
            ),
            (Some("bios"), Some(false), Some(false))
        );
        // The one disk: its source, its largest partition and the target.
        let d = &v.arr_at(&["disks"])[0];
        assert_eq!(d.str_at(&["source", "name"]), Some("vda"));
        assert_eq!(d.str_at(&["source", "table"]), Some("dos"));
        assert_eq!(
            d.arr_at(&["source", "mounts"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["/", "/boot"]
        );
        assert_eq!(
            (
                d.str_at(&["source", "largest", "partition"]),
                d.str_at(&["source", "largest", "holds"]),
                d.str_at(&["source", "largest", "mount"])
            ),
            (Some("vda3"), Some("btrfs"), Some("/"))
        );
        assert_eq!(
            d.u64_at(&["source", "largest", "used_bytes"]),
            Some(2_147_483_648)
        );
        let tg = d.get("target").unwrap();
        assert_eq!(
            (tg.get_str("node"), tg.get_str("path"), tg.get_str("by_id")),
            (
                Some("vdb"),
                Some("/dev/vdb"),
                Some("/dev/disk/by-id/virtio-SER1")
            )
        );
        assert_eq!(
            (
                tg.get_str("serial"),
                tg.get_str("matched_by"),
                tg.get_bool("same_identity"),
                tg.get_bool("blank")
            ),
            (Some("SER1"), Some("map"), Some(false), Some(true))
        );
        assert_eq!(
            (
                tg.get_bool("ours"),
                tg.get_bool("recorded"),
                tg.get_bool("erase"),
                tg.get_bool("will_erase")
            ),
            (Some(false), Some(false), Some(false), Some(true))
        );
        assert_eq!(
            tg.arr_at(&["writes"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["partition", "format"]
        );
        assert!(
            tg.get("size").is_some_and(Value::is_null),
            "the same size: {tg:?}"
        );
        // The candidates: every disk here, the target among them.
        let c = |n: &str| {
            v.arr_at(&["candidates"])
                .iter()
                .find(|c| c.get_str("node") == Some(n))
                .cloned()
                .unwrap_or_else(|| panic!("no {n}"))
        };
        assert_eq!(v.arr_at(&["candidates"]).len(), 3);
        let vdb = c("vdb");
        assert_eq!(
            (
                vdb.get_str("target_of"),
                vdb.get_bool("erase_needed"),
                vdb.get("refused").map(Value::is_null)
            ),
            (Some("vda"), Some(false), Some(true))
        );
        assert_eq!(vdb.arr_at(&["sizes"])[0].get_str("verdict"), Some("same"));
        let stick = c("sda");
        assert_eq!(stick.str_at(&["refused", "code"]), Some("boot_disk"));
        let vdc = c("vdc");
        assert!(vdc.get("target_of").is_some_and(Value::is_null));
        assert_eq!(
            (
                vdc.get_bool("blank"),
                vdc.get_bool("erase_needed"),
                vdc.get_u64("size_bytes")
            ),
            (Some(false), Some(true), Some(8 << 30))
        );
        let ct = &vdc.arr_at(&["contents"])[0];
        assert_eq!(
            (ct.get_str("dev"), ct.get_str("type"), ct.get_str("label")),
            (Some("vdc"), Some("ext4"), Some("photos"))
        );
        assert!(ct.get_u64("used_bytes").is_some(), "{ct:?}");
        // Half the size: the 13 GiB root would have to give up 8 GiB of 13,
        // more than --fit-largest takes, and its 2 GiB fit: since RT10n
        // `--fit vda=61` takes it, so it's smaller, not beyond_limit.
        let z = &vdc.arr_at(&["sizes"])[0];
        assert_eq!(
            (
                z.get_str("source"),
                z.get_str("verdict"),
                z.get_bool("data_fits")
            ),
            (Some("vda"), Some("smaller"), Some(true)),
            "{z:?}"
        );
        assert!(z.get_u64("fit_pct").is_some_and(|p| p > 50), "{z:?}");
        // Stages: the --json run's argv, the archiver tagged.
        let stages = v.arr_at(&["stages"]);
        assert_eq!(
            stages
                .iter()
                .filter_map(|s| s.get_str("name"))
                .collect::<Vec<_>>(),
            [
                "partition",
                "assemble",
                "format",
                "mount",
                "restore",
                "boot",
                "close"
            ]
        );
        let restore = stages[4]
            .arr_at(&["commands"])
            .iter()
            .find(|c| c.get_bool("archiver") == Some(true))
            .cloned()
            .unwrap();
        let argv: Vec<&str> = restore
            .arr_at(&["argv"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let profile = super::super::archprofile::path();
        assert_eq!(
            argv,
            [
                "rustic-bko",
                "-P",
                profile.as_str(),
                "--repository",
                "/srv/r",
                "--json-progress",
                "--progress-interval",
                "1s",
                "restore",
                "--numeric-id",
                "--target-metadata",
                "--glob",
                "!/.bko-holt/luks-headers/**",
                "--glob",
                "!/.bko-holt/luks-headers",
                "--glob",
                "!/.bko-holt/system.json",
                "--glob",
                "!/.bko-holt/source-open.json",
                "--glob",
                "!/.bko-holt/**",
                "--glob",
                "!/.bko-holt",
                "latest",
                "/mnt/bko-target"
            ]
        );
        assert_eq!(
            restore.get("env").unwrap().compact(),
            r#"[["LC_ALL","C"],["RUSTIC_STRICT_EXIT","true"]]"#
        );
        assert_eq!(restore.get_str("kind"), Some("run"));
        // No key here, no token, no fit; the reformat options per mount.
        assert!(
            v.arr_at(&["keys"]).is_empty()
                && v.arr_at(&["tokens"]).is_empty()
                && v.arr_at(&["fit"]).is_empty()
        );
        let rf = v.arr_at(&["reformat"]);
        let root = rf.iter().find(|r| r.get_str("mount") == Some("/")).unwrap();
        assert_eq!(root.get_str("type"), Some("btrfs"));
        assert!(
            root.at(&["to", "ext4"]).is_some() && root.at(&["to", "xfs"]).is_some(),
            "{root:?}"
        );
        // With a --reformat given, the options are still the dump's: the
        // second plan's for / as the first's, its type the dump's.
        let (_, v3, _) = plan(
            &l,
            &[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--reformat",
                "/=ext4",
                "--json",
            ],
            &s,
        );
        let root3 = v3
            .arr_at(&["reformat"])
            .iter()
            .find(|r| r.get_str("mount") == Some("/"))
            .cloned()
            .unwrap_or_else(|| panic!("{:?}", v3.get("reformat")));
        assert_eq!(root3.compact(), root.compact());
        assert_eq!(v3.arr_at(&["reformat"]).len(), rf.len());
        // A password file that isn't there is unsafe; a private one is
        // what was missing: no problem, exit 0.
        let (code, v2, _) = plan(
            &l,
            &[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/srv/pw",
                "--json",
            ],
            &s,
        );
        assert_eq!((code, codes(&v2)), (4, vec!["key_file_unsafe".to_string()]));
        t.file("/k/pw", "pw");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let (code, v2, _) = plan(
            &l,
            &[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--json",
            ],
            &s,
        );
        assert_eq!((code, codes(&v2)), (0, Vec::<String>::new()));
        assert_eq!(v2.get_bool("ok"), Some(true));
    }

    /// A BIOS dump of two 4 GiB disks, vda and vdb, each with one
    /// partition (vda1, vdb1) holding VDA1 and VDB1, and STORAGE's other
    /// fields (`md_arrays`, `dm_devices`, fstab, crypttab).
    fn two_disks(vda1: &str, vdb1: &str, storage: &str) -> String {
        two_named([("vda", "vda1"), ("vdb", "vdb1")], vda1, vdb1, storage)
    }

    /// `two_disks` with the disks and their partitions named NAMES.
    fn two_named(names: [(&str, &str); 2], vda1: &str, vdb1: &str, storage: &str) -> String {
        let disk = |(n, p): (&str, &str), sig: &str, content: &str| {
            format!(
                r#"{{"name": "{n}", "kind": "disk", "size_bytes": 4294967296, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null,
                  "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "{sig}"}},
                  "partitions": [{{"name": "{p}", "number": 1, "start_lba": 2048, "sectors": 8386560, "type": "0x83", "bootable": true, "content": {content}}}],
                  "content": null, "boot_code": {{"kind": "grub2"}}}}"#
            )
        };
        format!(
            r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "two"}}, "os": {{"id": "debian", "version_id": "13"}}, "firmware": {{"mode": "bios"}},
              "storage": {{"disks": [{}, {}], "lvm": {{"volume_groups": []}}, "zfs": {{"pools_from_labels": [], "tools": null}}, "btrfs": [], "xfs_external_logs": [], "mounts": [], "swaps": [], {storage}}},
              "boot": {{"loader": {{"name": "grub", "firmware": "bios", "via_shim": false}}, "efi": null, "grub": {{"debconf": {{"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}}},
                       "kernels": {{"installed": [{{"version": "6.12.48+deb13-amd64", "running": true}}]}}}}}}"#,
            disk(names[0], "1f2e3d4c", vda1),
            disk(names[1], "1f2e3d4d", vdb1)
        )
    }

    /// An ext4 of UUID U, as the sample's.
    fn ext4(u: &str) -> String {
        format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "{u}", "label": null, "block_size": 4096, "inode_size": 256, "inodes": 61056, "blocks_per_group": 32768,
               "features": ["has_journal", "ext_attr", "resize_inode", "dir_index", "filetype", "extent", "64bit", "flex_bg", "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize", "metadata_csum"],
               "hash_seed": "9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd", "flex_bg_size": 16, "reserved_blocks": 12211, "blocks": 244224}}"#
        )
    }

    /// Each target's `writes` in the plan of LAYOUT with vda on vdb and
    /// vdb on vdc.
    fn writes_of(name: &str, layout: &str) -> Vec<(String, Vec<String>)> {
        writes_mapped(name, layout, ["vda", "vdb"])
    }

    /// `writes_of` with source disks SRC on vdb and vdc.
    fn writes_mapped(name: &str, layout: &str, src: [&str; 2]) -> Vec<(String, Vec<String>)> {
        let t = rescue(name);
        let s = sys_of(&t);
        let (m0, m1) = (format!("{}=vdb", src[0]), format!("{}=vdc", src[1]));
        let (_, v, _) = plan(layout, &["--map", &m0, "--map", &m1, "--json"], &s);
        v.arr_at(&["disks"])
            .iter()
            .map(|d| {
                (
                    d.str_at(&["target", "node"])
                        .unwrap_or_default()
                        .to_string(),
                    d.arr_at(&["target", "writes"])
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                )
            })
            .collect()
    }

    /// `RustAudit1` HD2-01: an md RAID1 over both disks, its ext4 made on
    /// /dev/md/0, which names neither target: both targets are written by
    /// assemble (mdadm --create) and by format (mke2fs on the array).
    #[test]
    fn writes_md_raid1_on_two_targets() {
        let member = |n: u32| {
            format!(
                r#"{{"type": "linux_raid_member", "usage": "raid", "uuid": "bc000000-0000-4000-8000-000000000003", "label": "two:0", "version": "1.2", "metadata": "1.2", "level": "raid1", "raid_disks": 2, "device_number": {n}}}"#
            )
        };
        let md = format!(
            r#""md_arrays": [{{"name": "md0", "kind": "md", "size_bytes": 4291821568, "slaves": ["vda1", "vdb1"], "partitions": [], "content": {},
                "md": {{"level": "raid1", "raid_disks": 2, "metadata_version": "1.2", "chunk_size": 0, "layout": "0", "uuid": "bc000000:00004000:80000000:00000003", "name": "two:0", "devname": "0",
                        "members": [{{"device": "vda1", "slot": "0", "state": "in_sync"}}, {{"device": "vdb1", "slot": "1", "state": "in_sync"}}]}}}}],
              "dm_devices": [], "crypttab": null,
              "fstab": [{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "md0"}}]"#,
            ext4("0b0e2c6e-1111-4222-8333-444455556666")
        );
        let w = writes_of("json-writes-md", &two_disks(&member(0), &member(1), &md));
        assert_eq!(w.len(), 2, "{w:?}");
        for (t, w) in &w {
            assert!(
                w.iter().any(|s| s == "assemble") && w.iter().any(|s| s == "format"),
                "{t}: {w:?}"
            );
        }
    }

    /// `RustAudit1` HD2-01: LUKS on vda1 (its ext4 made on /dev/mapper/NAME)
    /// beside a plain ext4 on vdb1: vda's target is written by assemble and
    /// format, vdb's by format alone.
    #[test]
    fn writes_luks_beside_plain() {
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "bc000000-0000-4000-8000-000000000011", "label": null, "version": "2"}"#;
        let rest = format!(
            r#""md_arrays": [],
              "dm_devices": [{{"name": "dm-0", "kind": "dm", "size_bytes": 4275044352, "slaves": ["vda1"], "partitions": [], "content": {},
                              "dm": {{"dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot", "target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "bc000000-0000-4000-8000-000000000011"}}}}],
              "crypttab": [{{"name": "cryptroot", "device": "UUID=bc000000-0000-4000-8000-000000000011", "key_file": null, "options": ["luks"], "resolves_to": "vda1"}}],
              "fstab": [{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "dm-0"}},
                        {{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556667", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vdb1"}}]"#,
            ext4("0b0e2c6e-1111-4222-8333-444455556666")
        );
        let w = writes_of(
            "json-writes-luks",
            &two_disks(luks, &ext4("0b0e2c6e-1111-4222-8333-444455556667"), &rest),
        );
        let of = |t: &str| {
            w.iter()
                .find(|(n, _)| n == t)
                .map_or_else(|| panic!("no {t}: {w:?}"), |(_, w)| w.clone())
        };
        let (vdb, vdc) = (of("vdb"), of("vdc"));
        assert!(
            vdb.iter().any(|s| s == "assemble") && vdb.iter().any(|s| s == "format"),
            "vdb: {vdb:?}"
        );
        assert!(
            vdc.iter().any(|s| s == "format") && !vdc.iter().any(|s| s == "assemble"),
            "vdc: {vdc:?}"
        );
    }

    /// `RustAudit1` HD2-01: a stage is a target's only where it makes
    /// something on that target's source disk: vdb1 holds nothing to
    /// format, so vdb's target gets no format.
    #[test]
    fn writes_only_where_made() {
        let empty = r"null";
        let rest = r#""md_arrays": [], "dm_devices": [], "crypttab": null,
              "fstab": [{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "vda1"}]"#;
        let w = writes_of(
            "json-writes-only",
            &two_disks(&ext4("0b0e2c6e-1111-4222-8333-444455556666"), empty, rest),
        );
        let of = |t: &str| {
            w.iter()
                .find(|(n, _)| n == t)
                .map_or_else(|| panic!("no {t}: {w:?}"), |(_, w)| w.clone())
        };
        assert!(of("vdb").iter().any(|s| s == "format"), "{w:?}");
        assert!(
            !of("vdc").iter().any(|s| s == "format" || s == "assemble"),
            "{w:?}"
        );
    }

    /// `RustAudit1` HD2-01's over-report half: source disks whose names
    /// start alike (sda and sdab, nvme0n1 and nvme0n10) are each their own,
    /// whichever of the two holds the filesystem: the other's target gets
    /// no format.
    #[test]
    fn writes_prefix_alike_disks() {
        let fs = ext4("0b0e2c6e-1111-4222-8333-444455556666");
        for (i, (a, b)) in [
            (("sda", "sda1"), ("sdab", "sdab1")),
            (("nvme0n1", "nvme0n1p1"), ("nvme0n10", "nvme0n10p1")),
        ]
        .into_iter()
        .enumerate()
        {
            for (made, on) in [(a, "vdb"), (b, "vdc")] {
                let (one, two) = if made == a {
                    (fs.as_str(), "null")
                } else {
                    ("null", fs.as_str())
                };
                let rest = format!(
                    r#""md_arrays": [], "dm_devices": [], "crypttab": null,
                      "fstab": [{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "{}"}}]"#,
                    made.1
                );
                let w = writes_mapped(
                    &format!("json-writes-prefix-{i}-{on}"),
                    &two_named([a, b], one, two, &rest),
                    [a.0, b.0],
                );
                assert_eq!(w.len(), 2, "{made:?}: {w:?}");
                for (t, w) in &w {
                    assert_eq!(
                        w.iter().any(|s| s == "format"),
                        t == on,
                        "{} made, {t}: {w:?}",
                        made.1
                    );
                }
            }
        }
    }

    /// The plan's hash binds the run to what was reviewed (J20): the same
    /// for the same plan; another for another target size or serial, and
    /// then --expect-plan with the old one is `plan_changed`.
    #[test]
    fn plan_hash() {
        let t = rescue("json-plan-hash");
        let s = sys_of(&t);
        let l = sample::bios_mbr();
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--json"];
        let sha = |a: &[&str]| {
            plan(&l, a, &s)
                .1
                .get_str("plan_sha256")
                .unwrap()
                .to_string()
        };
        let first = sha(&a);
        assert_eq!(sha(&a), first);
        let mut with = a.to_vec();
        with.extend(["--expect-plan", &first]);
        let (_, v, _) = plan(&l, &with, &s);
        assert!(
            !codes(&v).contains(&"plan_changed".to_string()),
            "{:?}",
            codes(&v)
        );
        // The disk swapped for one of another size.
        t.file("/sys/block/vdb/size", "33554440\n");
        let (_, v, _) = plan(&l, &with, &s);
        let p = v
            .arr_at(&["problems"])
            .iter()
            .find(|p| p.get_str("code") == Some("plan_changed"))
            .cloned()
            .unwrap_or_else(|| panic!("{:?}", codes(&v)));
        assert_eq!(
            (p.get_str("expected"), p.get_str("got")),
            (Some(first.as_str()), v.get_str("plan_sha256"))
        );
        t.file("/sys/block/vdb/size", "33554432\n");
        assert_eq!(sha(&a), first);
        // Its kernel serial.
        t.file("/sys/block/vdb/device/serial", "OTHER\n");
        assert_ne!(sha(&a), first);
        // A malformed one, or one without --json, is a bad argument.
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(
            parse_args(&args(&["l", "--json", "--expect-plan", "abc"]))
                .unwrap_err()
                .contains("64 lower-case hex digits")
        );
        assert!(
            parse_args(&args(&["l", "--expect-plan", &first]))
                .unwrap_err()
                .contains("is for --json runs")
        );
    }

    /// `open` (open question 38): what `--only open` would run, a stage's
    /// commands, listed beside the stages and outside `plan_sha256`: the
    /// hash is the same with them as without.  Empty with nothing to open.
    #[test]
    fn open_is_listed_not_hashed() {
        let t = rescue("json-plan-open");
        let s = sys_of(&t);
        let l = sample::luks_keyfile();
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--json"];
        let (_, v, _) = plan(&l, &a, &s);
        let open = v.arr_at(&["open"]);
        // The container read back, then opened with load's temporary key.
        assert_eq!(open.len(), 2, "{}", v.get("open").unwrap().compact());
        assert_eq!(open[0].get_str("kind"), Some("check"));
        assert_eq!(open[0].get_str("dev"), Some("/dev/vdb3"));
        let argv: Vec<&str> = open[1].arr_at(&["argv"]).iter().filter_map(Value::as_str).collect();
        assert!(
            argv[0] == "sh" && argv[2].contains("|| cryptsetup open --key-file="),
            "{argv:?}"
        );
        // As `--only open` plans them.
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let o = opts(&["--map", "vda=vdb", "--repo", "/srv/r", "--only", "open"]);
        let p = super::super::plan::check(&lay, &o, &s);
        let want: Vec<Value> = p.built.stage(crate::load::Stage::Open).iter().map(cmd_json).collect();
        assert_eq!(v.get("open").unwrap().compact(), Value::Arr(want).compact());
        // Not hashed: the same hash with open's commands gone.
        let o = opts(&a);
        let mut p = super::super::plan::check(&lay, &o, &s);
        let with = plan_sha256(&p.built, &p.mapping, &p.system, &s);
        assert_eq!(v.get_str("plan_sha256"), Some(with.as_str()));
        assert!(!p.built.open.is_empty());
        p.built.open.clear();
        assert_eq!(plan_sha256(&p.built, &p.mapping, &p.system, &s), with);
        // Nothing to open: an empty list.
        let (_, v, _) = plan(&sample::bios_mbr(), &a, &s);
        assert_eq!(v.get("open").unwrap().compact(), "[]");
    }

    /// Open question 50: each flag bko-rescue passes that an older bko-holt
    /// refuses has its api feature, and load takes it (a value flag, so
    /// `--json`'s first pass skips its value).
    #[test]
    fn the_flag_features_are_listed_and_taken() {
        for (feature, flag) in [
            ("only_disk", "--only-disk"),
            ("wipe_secret", "--wipe-secret"),
            ("ssh_key", "--ssh-key"),
            ("repo_file", "--repo-file"),
        ] {
            assert!(FEATURES.contains(&feature), "{feature}");
            assert!(crate::load::VALUE_FLAGS.contains(&flag), "{flag}");
        }
        let mut seen = std::collections::HashSet::new();
        assert!(FEATURES.iter().all(|f| seen.insert(*f)), "each feature once");
    }

    /// `--fit SRC=fill-lv` (open question 37) in the plan document: `fit[].lv`
    /// (null for fill), `grow.lv` on the bigger candidate, the api's
    /// `fit_fill_lv`, and a `plan_sha256` of its own (the group's metadata
    /// and the mkfs size differ).  The open stage's LV size gate, before
    /// the group is activated, for both flags.
    #[test]
    fn fill_lv_in_the_plan() {
        assert!(FEATURES.contains(&"fit_fill_lv"));
        let t = rescue("json-plan-fill-lv");
        t.file("/sys/block/vdb/size", format!("{}\n", 33_554_432 + 2_097_152));
        let s = sys_of(&t);
        let l = sample::fittable_lvm(false);
        let a = |f: &str| ["--map", "vda=vdb", "--repo", "/srv/r", "--json", "--fit", f].map(str::to_string);
        let run = |f: &str| {
            let a = a(f);
            let a: Vec<&str> = a.iter().map(String::as_str).collect();
            plan(&l, &a, &s).1
        };
        let (fill, lv) = (run("vda=fill"), run("vda=fill-lv"));
        assert!(!codes(&lv).contains(&"fit_refused".to_string()), "{:?}", codes(&lv));
        let f = &fill.arr_at(&["fit"])[0];
        assert_eq!((f.get_str("pct"), f.get("lv")), (Some("fill"), Some(&Value::Null)));
        let f = &lv.arr_at(&["fit"])[0];
        assert_eq!((f.get_str("pct"), f.get_str("flag")), (Some("fill-lv"), Some("--fit vda=fill-lv")));
        let (old, new) = (3252 * 4_194_304u64, 3508 * 4_194_304u64);
        assert_eq!(
            f.get("lv").unwrap().compact(),
            format!(r#"{{"name":"vg0/root","mount":"/","what":"ext4","old_bytes":{old},"new_bytes":{new}}}"#)
        );
        assert!(
            f.arr_at(&["notes"]).iter().any(|n| n.as_str() == Some("vg0/root grows by 1 GiB (all 256 new extents), and its ext4 with it")),
            "{}",
            f.compact()
        );
        assert_ne!(fill.get_str("plan_sha256"), lv.get_str("plan_sha256"));
        // The candidate's verdict: fill leaves / its size, fill-lv grows it.
        let vdb = fill
            .arr_at(&["candidates"])
            .iter()
            .find(|c| c.get_str("node") == Some("vdb"))
            .cloned()
            .unwrap();
        let z = vdb.arr_at(&["sizes"]).iter().find(|z| z.get_str("source") == Some("vda")).cloned().unwrap();
        assert!(z.at(&["grow", "mount_stays"]).and_then(Value::as_str).is_some(), "{}", z.compact());
        assert_eq!(
            z.at(&["grow", "lv"]).unwrap().compact(),
            format!(r#"{{"possible":true,"name":"vg0/root","mount":"/","old_bytes":{old},"to_bytes":{new},"why":null,"luks":false}}"#)
        );
        // The open stage: the LV's size checked before vgchange, this
        // plan's for each flag.
        for (flag, bytes, other) in [("vda=fill", old, "--fit vda=fill-lv"), ("vda=fill-lv", new, "--fit vda=fill")] {
            let doc = run(flag);
            let open = doc.arr_at(&["open"]);
            let at = open
                .iter()
                .position(|c| c.arr_at(&["argv"]).get(2).and_then(Value::as_str).is_some_and(|x| x.contains("-o lv_size vg0/root")))
                .unwrap_or_else(|| panic!("{flag}: no gate in {open:?}"));
            let script = open[at].arr_at(&["argv"])[2].as_str().unwrap().to_string();
            assert!(script.contains(&format!("[ \"$s\" = {bytes} ]")) && script.contains(&format!("{other} made it")), "{script}");
            let vgchange = open
                .iter()
                .position(|c| c.arr_at(&["argv"]).first().and_then(Value::as_str) == Some("vgchange"))
                .unwrap();
            assert!(at < vgchange, "{open:?}");
            // Run, with lvs saying the LV's size there: this plan's passes,
            // the other flag's is refused, named.
            assert_eq!(lv_gate(&script, bytes), (true, String::new()));
            let (ok, err) = lv_gate(&script, if bytes == old { new } else { old });
            assert!(!ok && err.contains(&format!("{other} made it")) && err.contains("--erase /dev/vdb"), "{err}");
        }
        // Without fill or fill-lv: no gate.
        let doc = run("vda=60");
        let open = doc.arr_at(&["open"]);
        assert!(!open.iter().any(|c| c.compact().contains("lv_size")), "{open:?}");
        // The PV inside LUKS on the partition, which status can't read
        // before the unlock: the gate comes after the open, before vgchange.
        let l = sample::fittable_lvm(true);
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--json", "--fit", "vda=fill-lv"];
        let doc = plan(&l, &a, &s).1;
        let open = doc.arr_at(&["open"]);
        let pos = |f: &dyn Fn(&Value) -> bool| open.iter().position(|c| f(c)).unwrap_or_else(|| panic!("{open:?}"));
        let unlock = pos(&|c| c.compact().contains("cryptsetup open"));
        let gate = pos(&|c| c.compact().contains("-o lv_size vg0/root"));
        let vgchange = pos(&|c| c.arr_at(&["argv"]).first().and_then(Value::as_str) == Some("vgchange"));
        assert!(unlock < gate && gate < vgchange, "{open:?}");
        let script = open[gate].arr_at(&["argv"])[2].as_str().unwrap().to_string();
        assert!(script.contains("/dev/mapper/"), "{script}");
        let (ok, err) = lv_gate(&script, old);
        assert!(!ok && err.contains("--fit vda=fill made it"), "{err}");
    }

    /// The open stage's LV size gate SCRIPT run by sh, `lvs` a shell
    /// function that says THERE bytes: whether it passes, and what it says.
    fn lv_gate(script: &str, there: u64) -> (bool, String) {
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("lvs() {{ echo '  {there}'; }}; {script}")])
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// The erase gate (J19): the source's own disk as found (its table the
    /// layout's, so `is_ours`) needs --erase or this session's record, under
    /// --json and, since audit mut-1, in text mode too.
    #[test]
    fn erase_gate() {
        let t = rescue("json-plan-gate");
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for (slot, start, n) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        t.file("/dev/vdb", &table);
        let s = sys_of(&t);
        let l = sample::bios_mbr();
        let a = [
            "--map",
            "vda=vdb",
            "--repo",
            "/srv/r",
            "--password-file",
            "/k/pw",
            "--json",
        ];
        t.file("/k/pw", "pw");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(t.p("/k/pw"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(t.p("/k"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let (code, v, _) = plan(&l, &a, &s);
        assert_eq!((code, codes(&v)), (4, vec!["erase_required".to_string()]));
        let p = &v.arr_at(&["problems"])[0];
        assert_eq!(
            (
                p.get_str("disk"),
                p.get_str("target"),
                p.get_bool("ours"),
                p.get_bool("same_identity")
            ),
            (Some("vda"), Some("vdb"), Some(true), Some(false))
        );
        assert!(
            p.get_str("text")
                .unwrap()
                .contains("give --erase /dev/vdb to wipe it"),
            "{p:?}"
        );
        let tg = v.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(
            (
                tg.get_bool("ours"),
                tg.get_bool("blank"),
                tg.get_bool("recorded")
            ),
            (Some(true), Some(false), Some(false))
        );
        assert_eq!(
            v.at(&["candidates"])
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c.get_str("node") == Some("vdb"))
                .and_then(|c| c.get_bool("erase_needed")),
            Some(true)
        );
        // Text mode: the same gate (audit mut-1; it had none, and took the
        // source's own disk as found for load's own).
        let (tcode, out, err) = crate::load::run(&opts(&a[..6]), &l, &s);
        assert!(
            tcode == 4 && format!("{out}{err}").contains("--erase /dev/vdb to wipe it"),
            "{tcode}: {out}{err}"
        );
        // --erase passes it, and the plan wipes.
        let mut erase = a.to_vec();
        erase.extend(["--erase", "/dev/vdb"]);
        let (code, v, _) = plan(&l, &erase, &s);
        assert_eq!(code, 0, "{:?}", codes(&v));
        assert_eq!(
            v.at(&["disks", "0", "target"])
                .and_then(|t| t.get_bool("will_erase")),
            Some(true)
        );
        assert_eq!(
            v.arr_at(&["erase"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["/dev/vdb"]
        );
        // This session's record of the table: passes without --erase, and
        // the partition stage is done.
        let o = opts(&erase);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let m = target::prepare(&lay, &o, &s).mapping;
        let (path, text) = &m.records[0];
        t.file(path, text.as_str());
        let (code, v, _) = plan(&l, &a, &s);
        assert_eq!(code, 0, "{:?}", codes(&v));
        let tg = v.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(
            (tg.get_bool("recorded"), tg.get_bool("will_erase")),
            (Some(true), Some(false))
        );
        // A blank disk needs nothing.
        std::fs::remove_file(t.p(path)).unwrap();
        t.file("/dev/vdb", "");
        let (code, v, _) = plan(&l, &a, &s);
        assert_eq!(code, 0, "{:?}", codes(&v));
    }

    /// Two LUKS2 containers on the sample's disk, cryptswap (vda2) and
    /// cryptroot (vda3, holding /): crypttab's OPTIONS for both.
    fn two_luks(options: &str) -> String {
        let luks = |uuid: &str| {
            format!(
                r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{uuid}", "label": null, "version": "2", "tokens": [{{"type": "systemd-tpm2"}}]}}"#
            )
        };
        sample::bios_mbr()
            .replace(r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#, &luks("a1a1a1a1-0000-4000-8000-000000000002"))
            .replacen(
                r#""content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003""#,
                &format!(r#"{}, "x": {{"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003""#, luks("a3a3a3a3-0000-4000-8000-000000000003")),
                1,
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [
                  {"name": "dm-0", "kind": "dm", "size_bytes": 1980000000, "slaves": ["vda2"], "holders": [],
                   "content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096},
                   "dm": {"dm_name": "cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS2"}},
                  {"name": "dm-1", "kind": "dm", "size_bytes": 14178844672, "slaves": ["vda3"], "holders": [],
                   "content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, "node_size": 16384, "sector_size": 4096, "checksum": "crc32c", "devid": 1, "features": [], "compat_ro_features": []},
                   "dm": {"dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot", "target": "crypt", "crypt_type": "LUKS2"}}]"#,
            )
            .replace(r#""devices": ["vda3"]"#, r#""devices": ["dm-1"]"#)
            .replace(r#""resolves_to": "vda3""#, r#""resolves_to": "dm-1""#)
            .replace(r#""resolves_to": "vda2""#, r#""resolves_to": "dm-0""#)
            .replace(
                r#""crypttab": null"#,
                &format!(
                    r#""crypttab": [{{"name": "cryptswap", "device": "UUID=a1a1a1a1-0000-4000-8000-000000000002", "key_file": "none", "options": {options}, "resolves_to": "vda2"}},
                                   {{"name": "cryptroot", "device": "UUID=a3a3a3a3-0000-4000-8000-000000000003", "key_file": "none", "options": {options}, "resolves_to": "vda3"}}]"#
                ),
            )
    }

    /// holt-json.md's open question 25: once boot's key steps ran in this
    /// RUN_DIR for this layout on these targets (keys.done holds the copy
    /// marks' text), a status or a run of boot or close asks for no key
    /// (boot skips its key steps), and so does a plan of a run that skips
    /// every stage before boot (the copy complete, no partition stage); a
    /// run that makes the containers again (anything before boot), a plan
    /// of one, or a marker another restore left still does.
    #[test]
    fn no_key_needed_once_boots_key_steps_ran() {
        let t = rescue("json-plan-keys-done");
        let s = sys_of(&t);
        let l = two_luks(r#"["luks"]"#);
        let lay = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let needed = |a: &[&str]| -> usize {
            let (_, v, _) = plan(&l, a, &s);
            v.arr_at(&["problems"])
                .iter()
                .filter(|p| p.get_str("code") == Some("key_needed"))
                .count()
        };
        let late = |o: &Options| {
            let p = super::super::plan::check(&lay, o, &s);
            crate::load::plan::keys_done_late(&lay, o, &s, &p.system, &p.mapping)
        };
        let through = ["--map", "vda=vdb", "--json"];
        let boot = ["--map", "vda=vdb", "--only", "boot", "--json"];
        assert_eq!(needed(&through), 2);
        let marker = crate::load::status::keys_done_marker();
        let mark = crate::load::status::restore_mark_text(
            &lay,
            &super::super::plan::check(&lay, &opts(&through), &s).mapping,
        );
        // Not this restore's marker: an older bko-holt's empty one, or
        // another layout's on other targets.
        for other in ["", "layout other 2026-01-01T00:00:00Z\ntarget vda vdc\n"] {
            t.file(&marker, other);
            assert!(!late(&opts(&boot)), "{other:?}");
        }
        t.file(&marker, &mark);
        let mut o = opts(&boot);
        assert!(late(&o));
        o.only = Some(crate::load::Stage::Close);
        assert!(late(&o));
        for early in [
            crate::load::Stage::Partition,
            crate::load::Stage::Assemble,
            crate::load::Stage::Restore,
        ] {
            o.only = Some(early);
            assert!(!late(&o), "{early:?}");
        }
        // A mount stage only with this copy complete (below).
        o.only = Some(crate::load::Stage::Mount);
        assert!(!late(&o));
        let all = opts(&["--map", "vda=vdb", "--repo", "/r", "--through", "close", "--json"]);
        assert!(!late(&all));
        // A plan: its run would make the disks again (no table there yet,
        // no copy complete), so the keys are asked for.
        assert_eq!(needed(&through), 2);
        // The layout's table on the target and this copy complete: the
        // planned run skips every stage before boot.
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for (slot, start, n) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, n);
        }
        t.file("/dev/vdb", &table);
        t.file(&crate::load::status::restore_done_marker(), &mark);
        assert_eq!(needed(&through), 0);
        // Go on's mount, boot, close once the tree was closed after a
        // failed boot stage (audit review P-1): its mount asks for none.
        let mount = opts(&["--map", "vda=vdb", "--only", "mount", "--json"]);
        let keys = |o: &Options| {
            super::super::plan::check(&lay, o, &s)
                .problems
                .0
                .iter()
                .filter(|p| p.code == super::super::codes::ProblemCode::KeyNeeded)
                .count()
        };
        assert_eq!(keys(&mount), 0);
        assert!(late(&mount));
        // Without this copy's restore.done, its mount asks for them.
        let done = std::fs::read(t.p(&crate::load::status::restore_done_marker())).unwrap();
        std::fs::remove_file(t.p(&crate::load::status::restore_done_marker())).unwrap();
        assert_eq!(keys(&mount), 2);
        t.file(&crate::load::status::restore_done_marker(), done);
        // Begun again with --erase: the partition stage runs, so it does.
        assert_eq!(needed(&["--map", "vda=vdb", "--erase", "/dev/vdb", "--json"]), 2);
        std::fs::remove_file(t.p(&marker)).unwrap();
        assert_eq!(needed(&through), 2);
        assert!(!late(&opts(&boot)));
    }

    /// The keys: one group per container, or one for the containers the
    /// source unlocked with one passphrase (`decrypt_keyctl`); `key_needed`
    /// under --json for each without --key-file; the key files' checks;
    /// the tokens not restored.
    #[test]
    fn keys_and_their_files() {
        let t = rescue("json-plan-keys");
        let s = sys_of(&t);
        let keys = |v: &Value| v.arr_at(&["keys"]).to_vec();
        let base = ["--map", "vda=vdb", "--json"];
        // Each its own.
        let l = two_luks(r#"["luks"]"#);
        let (_, v, _) = plan(&l, &base, &s);
        let k = keys(&v);
        assert_eq!(k.len(), 2, "{k:?}");
        assert_eq!(
            (
                k[0].get_str("group"),
                k[0].get_str("kind"),
                k[0].get_str("unlock"),
                k[0].get_bool("given")
            ),
            (
                Some("cryptswap"),
                Some("luks"),
                Some("passphrase"),
                Some(false)
            )
        );
        assert_eq!(
            (
                k[0].get_bool("new_ok"),
                k[0].get_u64("min_bytes"),
                k[0].get_u64("max_bytes"),
                k[0].get_bool("shared_at_boot")
            ),
            (Some(true), Some(1), Some(512), Some(false))
        );
        assert_eq!(
            k[1].arr_at(&["holds"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["/"]
        );
        assert_eq!(
            k[1].arr_at(&["devices"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["vda3"]
        );
        let needed: Vec<(Option<&str>, Option<&str>)> = v
            .arr_at(&["problems"])
            .iter()
            .filter(|p| p.get_str("code") == Some("key_needed"))
            .map(|p| (p.get_str("name"), p.get_str("group")))
            .collect();
        assert_eq!(
            needed,
            [
                (Some("cryptswap"), Some("cryptswap")),
                (Some("cryptroot"), Some("cryptroot"))
            ]
        );
        // Text mode asks on the terminal, as ever: no problem.
        let (code, out, _) = crate::load::run(&opts(&base[..2]), &l, &s);
        assert!(
            !out.contains("give its new passphrase with --key-file"),
            "{code}: {out}"
        );
        // The tokens a new LUKS2 header doesn't have.
        assert_eq!(
            v.get("tokens").unwrap().compact(),
            r#"[{"container":"cryptswap","kind":"systemd-tpm2"},{"container":"cryptroot","kind":"systemd-tpm2"}]"#
        );
        // One passphrase for both at boot: one group.
        let l = two_luks(r#"["luks", "keyscript=decrypt_keyctl"]"#);
        let (_, v, _) = plan(&l, &base, &s);
        let k = keys(&v);
        assert_eq!(k.len(), 1, "{k:?}");
        assert_eq!(
            k[0].arr_at(&["names"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["cryptswap", "cryptroot"]
        );
        assert_eq!(
            (
                k[0].get_str("group"),
                k[0].get_bool("shared_at_boot"),
                k[0].get_str("unlock")
            ),
            (Some("cryptswap"), Some(true), Some("passphrase"))
        );
        // The key files: private, of this user, no newline at the end of
        // a passphrase's.
        let l = two_luks(r#"["luks"]"#);
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &str, m: u32| {
            std::fs::set_permissions(t.p(p), std::fs::Permissions::from_mode(m)).unwrap();
        };
        t.file("/k/0", "secret");
        mode("/k", 0o700);
        mode("/k/0", 0o600);
        let with = |extra: &[&str]| {
            let mut a = base.to_vec();
            a.extend([
                "--key-file",
                "cryptswap=/k/0",
                "--key-file",
                "cryptroot=/k/0",
            ]);
            a.extend(extra);
            plan(&l, &a, &s).1
        };
        let v = with(&[]);
        assert!(codes(&v).is_empty(), "{:?}", codes(&v));
        assert!(keys(&v).iter().all(|k| k.get_bool("given") == Some(true)));
        let unsafe_check = |v: &Value| {
            v.arr_at(&["problems"])
                .iter()
                .filter(|p| p.get_str("code") == Some("key_file_unsafe"))
                .filter_map(|p| p.get_str("check").map(str::to_string))
                .collect::<Vec<_>>()
        };
        t.file("/k/0", "secret\n");
        mode("/k/0", 0o600);
        assert_eq!(unsafe_check(&with(&[])), ["newline", "newline"]);
        t.file("/k/0", "secret");
        mode("/k/0", 0o644);
        assert_eq!(unsafe_check(&with(&[])), ["mode", "mode"]);
        mode("/k/0", 0o600);
        mode("/k", 0o755);
        assert_eq!(unsafe_check(&with(&[])), ["dir_mode", "dir_mode"]);
        mode("/k", 0o700);
        t.symlink("/k/1", "0");
        let mut a = base.to_vec();
        a.extend([
            "--key-file",
            "cryptswap=/k/1",
            "--key-file",
            "cryptroot=k/0",
        ]);
        assert_eq!(unsafe_check(&plan(&l, &a, &s).1), ["regular", "absolute"]);
        // An sftp repository's key file is checked as one (crate::sftp).
        t.file("/k/ssh", "-----BEGIN OPENSSH PRIVATE KEY-----\n");
        mode("/k/ssh", 0o644);
        let mut a = base.to_vec();
        a.extend(["--repo", "sftp://nas/bko", "--password-file", "/k/0", "--ssh-key", "/k/ssh"]);
        let v = plan(&l, &a, &s).1;
        assert_eq!(unsafe_check(&v), ["mode"]);
        assert!(
            v.arr_at(&["problems"])
                .iter()
                .any(|p| p.get_str("text").is_some_and(|t| t.starts_with("--ssh-key /k/ssh: "))),
            "{v:?}"
        );
        // --repo-file: the file checked as a key file, then that it holds a
        // rest-server's address; the plan names the file, never the address
        // nor its login (crate::repofile).
        let address = crate::repofile::tests::ADDRESS;
        t.file("/k/url", format!("{address}\n"));
        let mut a = base.to_vec();
        a.extend(["--repo-file", "/k/url", "--password-file", "/k/0"]);
        mode("/k/url", 0o644);
        let v = plan(&l, &a, &s).1;
        assert_eq!(unsafe_check(&v), ["mode"]);
        mode("/k/url", 0o600);
        let (_, v, err) = plan(&l, &a, &s);
        assert_eq!(unsafe_check(&v), Vec::<String>::new());
        assert!(!codes(&v).contains(&"repo_has_password".to_string()));
        let all = format!("{}{err}", v.compact());
        assert!(!all.contains("nas.local") && !all.contains("s3"), "{all}");
        assert!(all.contains(r#"["BKO_REPO_FILE","/k/url"]"#), "{all}");
        assert!(
            v.get_str("text")
                .unwrap()
                .contains("export RUSTIC_REPOSITORY=\"$(cat /k/url)\""),
            "{all}"
        );
        // By hand, restic reads its own variable.
        let mut r = a.clone();
        r.extend(["--archiver", "/opt/restic-bko"]);
        let v = plan(&l, &r, &s).1;
        let text = v.get_str("text").unwrap();
        assert!(
            text.contains("export RESTIC_REPOSITORY=\"$(cat /k/url)\"")
                && !text.contains("RUSTIC_REPOSITORY"),
            "{text}"
        );
        t.file("/k/url", "sftp://nas/bko\n");
        mode("/k/url", 0o600);
        let v = plan(&l, &a, &s).1;
        assert_eq!(unsafe_check(&v), ["address"]);
        // A password in the repository's URL: refused, and nowhere in the
        // document (args, the commands, their reasons, text), nor on
        // standard error.
        let mut a = base.to_vec();
        a.extend([
            "--key-file",
            "cryptswap=/k/0",
            "--key-file",
            "cryptroot=/k/0",
            "--repo",
            "rest:https://me:hunter2@nas:8000/r",
            "--password-file",
            "/k/0",
        ]);
        let (code, v, err) = plan(&l, &a, &s);
        let c = codes(&v);
        assert!(
            code == 4 && c.contains(&"repo_has_password".to_string()),
            "{code}: {c:?}"
        );
        assert!(
            !v.compact().contains("hunter2") && !err.contains("hunter2"),
            "{}",
            v.compact()
        );
        assert!(
            v.arr_at(&["args"])
                .iter()
                .any(|x| x.as_str() == Some("rest:https://me:REDACTED@nas:8000/r")),
            "{:?}",
            v.get("args")
        );
        assert!(
            v.get_str("text")
                .unwrap()
                .contains("rest:https://me:REDACTED@nas:8000/r")
        );
        assert!(
            v.compact()
                .contains(r#""--repository","rest:https://me:REDACTED@nas:8000/r""#),
            "{}",
            v.compact()
        );
        for (r, has) in [
            ("sftp://u:p@h/x", true),
            ("rest:https://u@h/", false),
            ("/srv/r", false),
            ("sftp:u@h:/x", false),
            ("s3:https://h/b", false),
        ] {
            assert_eq!(crate::load::plan::repo_has_password(r), has, "{r}");
        }
    }

    /// A password in --repo that isn't refused, as the address isn't a URL's,
    /// is nowhere in the document either (third review of QA 30).  Its hash
    /// is of what would run.
    #[test]
    fn a_password_that_is_not_refused_is_not_shown() {
        let t = rescue("json-repo-password");
        let s = sys_of(&t);
        let l = sample::bios_mbr();
        let doc = |repo: &str| {
            let base = ["--map", "vda=vdb", "--json", "--password-file", "/k/0"];
            let (_, v, err) = plan(&l, &[&base[..], &["--repo", repo]].concat(), &s);
            assert!(!codes(&v).contains(&"repo_has_password".to_string()));
            (v.get_str("plan_sha256").unwrap().to_string(), v, err)
        };
        for (repo, shown) in [
            (
                "rest:me:my Tr1f@0rce w1sdom@nas:8000/r",
                "rest:me:REDACTED@nas:8000/r",
            ),
            (
                "rclone::smb,host=nas,pass=Tr1f@0rce w1sdom:r",
                "rclone::smb,host=nas,pass=<password>",
            ),
        ] {
            let (hash, v, err) = doc(repo);
            let all = v.compact() + &err;
            for word in ["Tr1f", "0rce", "w1sdom"] {
                assert!(!all.contains(word), "{word}: {all}");
            }
            assert!(all.contains(&format!(r#""--repo","{shown}""#)), "{all}");
            assert!(
                all.contains(&format!(r#""--repository","{shown}""#)),
                "{all}"
            );
            assert!(
                all.contains(&format!("snapshot latest of {shown}, with")),
                "{all}"
            );
            assert_ne!(hash, doc(shown).0);
            // Nor where a step writes it to a file.
            let mut cmd = Cmd::write_file("/run/bko-holt/a.sh", format!("-r '{repo}'"));
            cmd.repo = Some(repo.into());
            let shown = shown.replace("<password>", "REDACTED");
            let json = cmd_json(&cmd);
            assert_eq!(json.get_str("stdin"), Some(&*format!("-r {shown}")));
        }
    }

    /// A private write's text is in neither the plan's stages nor its text.
    #[test]
    fn private_writes_are_not_shown() {
        use crate::load::commands::Cmd;
        let c = Cmd::write_file(
            "/mnt/bko-target/etc/lilo.conf.bko-holt",
            "password=hunter2\nimage=/vmlinuz\n".to_string(),
        )
        .private();
        assert_eq!(
            c.shell_elided(),
            "cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\n# (32 bytes, private: not shown)\nEOF\n"
        );
        assert!(c.shell().contains("hunter2"));
        let j = cmd_json(&c);
        assert!(!j.compact().contains("hunter2"), "{}", j.compact());
        assert_eq!(
            (
                j.get_str("kind"),
                j.get("stdin").map(Value::is_null),
                j.get_u64("stdin_bytes")
            ),
            (Some("write"), Some(true), Some(32))
        );
        assert_eq!(
            j.get_str("stdin_sha256"),
            Some(crate::bytes::sha256_hex(b"password=hunter2\nimage=/vmlinuz\n").as_str())
        );
        // Any other step is shell()'s.
        let n = Cmd::new(&["mkdir", "-p", "/x"]);
        assert_eq!(n.shell_elided(), n.shell());
    }

    /// OG4 cnames-2: the dump's `ambiguous` fstab entry is a
    /// `duplicate_name` Note in the plan document, with its fields, and in
    /// its `text`; no Problem of it.  Only vda is restored, so only vda1
    /// keeps the name.
    #[test]
    fn duplicate_name_note_in_the_document() {
        let tree = rescue("json-dup-name");
        let sys = sys_of(&tree);
        let layout = sample::fittable().replace(
            "\"spec\": \"UUID=0b0e2c6e-1111-4222-8333-444455556666\", \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\"",
            "\"spec\": \"PARTLABEL=a\\\"b\", \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\", \"ambiguous\": {\"devices\": [\"vda1\", \"sdb1\", \"sdc1\"], \"picked_by\": \"first\", \"link\": \"/dev/disk/by-partlabel/a\\\\x22b\"}",
        );
        let args = ["--map", "vda=vdb", "--repo", "/srv/r", "--json"];
        let (_, v, _) = plan(&layout, &args, &sys);
        let notes: Vec<&Value> = v
            .arr_at(&["notes"])
            .iter()
            .filter(|x| x.get_str("code") == Some("duplicate_name"))
            .collect();
        assert_eq!(notes.len(), 1, "{}", v.pretty());
        let note = notes[0];
        let text = "fstab's /boot (PARTLABEL=a\"b): three partitions have that GPT name, vda1, sdb1 and sdc1; vda1 is taken as the one it names, the first found: nothing in the dump says which one udev's link /dev/disk/by-partlabel/a\\x22b pointed to; only vda1 of them is restored, so the restored system has the name once";
        assert_eq!(note.get_str("text"), Some(text));
        assert_eq!(
            (
                note.get_str("spec"),
                note.get_str("mount"),
                note.get_str("picked"),
                note.get_str("picked_by"),
                note.get_str("link")
            ),
            (
                Some("PARTLABEL=a\"b"),
                Some("/boot"),
                Some("vda1"),
                Some("first"),
                Some("/dev/disk/by-partlabel/a\\x22b")
            )
        );
        assert_eq!(
            note.arr_at(&["devices"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            ["vda1", "sdb1", "sdc1"]
        );
        assert_eq!(codes(&v), ["password_needed"]);
        assert!(
            v.get_str("text")
                .is_some_and(|t| t.contains(&format!("#   - {text}\n")))
        );
    }
}
