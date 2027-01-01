//! bko-holt's JSON protocol for bko-rescue (docs/design/holt-json.md): the
//! documents `--json` writes, and the dry-run lock (`BKO_HOLT_NO_COMMIT`).
//! Text mode never comes here: everything is behind `--json` or the
//! variable.
//!
//! Made here:
//!   - finding `--json` in an argument list, by each command's own table of
//!     the flags that take a value; the dry-run lock; the `bko-holt-error`
//!     document, and `bko-holt --version --json`'s `bko-holt-api`; writing
//!     a document on standard output without ever panicking (`RT10a`);
//!   - the plan document and its hash (`RT10c`), with the size verdicts of
//!     each candidate (`RT10d`);
//!   - the writing stages' events (`RT10f`, `RT10g`), which exec.rs writes
//!     as they happen.
//!
//! Made elsewhere, with `header` and `line` from here: status.rs's status
//! (`RT10e`), stick.rs's `bko-holt stick --json` (`RT10k`) and `stick
//! --copy` (open question 8), recoverycmd.rs's `recovery-words` (`RT10p`).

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
/// stick".  It grows with RT10's steps, among them:
///   - `open_stage`: `--only open` and status's `resume.stages` (`RT10o`);
///   - `fit_per_disk`: `--fit SRC=PCT|fill` and the verdicts' `fill` and
///     `grow` (`RT10n`);
///   - `fit_fill_lv`: `--fit SRC=fill-lv`, the verdicts' `grow.lv` and the
///     plan's `fit[].lv` (holt-json.md's open question 37);
///   - `layouts_since`: `stick --json` passes each machine's
///     `layouts_since` on (open questions 22 and 32);
///   - `stick_boot_default`: `stick --boot-default` (boot-menu.md's B4).
///
/// Then the flags bko-rescue passes that an older bko-holt refuses as
/// unknown arguments, so that a newer bko-rescue refuses early instead (open
/// question 50):
///   - `only_disk`: load's `--only-disk` (3997e3e5; any bko-holt listing
///     `open_stage` or `fit_per_disk` has it too);
///   - `wipe_secret`: load's `--wipe-secret` (e6ad44ee; any listing
///     `stick_boot_default` has it);
///   - `ssh_key`: `--ssh-key` on load, luks-headers and snapshot-layout, and
///     an sftp repository through rustic-bko's opendal:sftp (open question
///     49);
///   - `repo_file`: `--repo-file` on the same three
///     (docs/design/bko-backup.md, BB12).
///
/// And `loop_mounts`, which the image build asks for: a disk whose file
/// system bko-store mounted through a loop device counts as mounted.
///
/// And `snapshots_stage`: load may have the stage `snapshots` after boot, and status
/// `resume.ask_again` (docs/design/live-first.md).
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
    "snapshots_stage",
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

/// `ErrorCode`, from its one table: each code and how the document spells
/// it.  A new code is a line there: `ALL` and `as_str` follow.
macro_rules! error_codes {
    ($($(#[$doc:meta])* $code:ident => $text:literal,)*) => {
        /// `bko-holt-error`'s codes (holt-json.md, "bko-holt-error").
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode {
            $($(#[$doc])* $code,)*
        }

        impl ErrorCode {
            pub const ALL: [Self; [$($text),*].len()] = [$(Self::$code),*];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$code => $text,)*
                }
            }
        }
    };
}

error_codes! {
    BadArgs => "bad_args",
    NoCommit => "no_commit",
    LayoutUnreadable => "layout_unreadable",
    LayoutNotJson => "layout_not_json",
    LayoutRefused => "layout_refused",
    ArchMismatch => "arch_mismatch",
    SchemaUnknown => "schema_unknown",
    JsonNotHere => "json_not_here",
    /// `recovery-words`: OUT isn't a new file in a private directory
    /// (`RT10p`).
    OutUnsafe => "out_unsafe",

    // `stick --copy`'s refusals (exit 1, open question 8).
    /// The config partition isn't `ok`.
    ConfigNotOk => "config_not_ok",
    /// No machine of that install ID.
    NoSuchMachine => "no_such_machine",
    /// Two directories named by it, case aside.
    TwoMachines => "two_machines",
    /// The machine's row isn't `ok`.
    MachineNotOk => "machine_not_ok",
    /// Its system.json carries no layout.
    NoLayout => "no_layout",
    /// OUT couldn't be written (removed).
    CopyFailed => "copy_failed",

    // `luks-headers`' refusals (exit 1, open question 12).
    /// The archiver couldn't read a header from the backup.
    HeaderFetchFailed => "header_fetch_failed",
    /// One it read isn't the header the dump kept (its size or SHA-256).
    HeaderMismatch => "header_mismatch",

    // `snapshot-layout`'s refusals (exit 1, open question 15).
    /// The snapshot holds no system.json: a backup from before the backup
    /// tool kept one in each.
    NoSystemJson => "no_system_json",
    /// The archiver couldn't read it.
    SystemFetchFailed => "system_fetch_failed",
    /// What it read isn't a system.json of the machine this bko-holt reads.
    SystemRefused => "system_refused",

    /// `source open` and `close` run as another user than root (exit 2).
    NotRoot => "not_root",

    // `stick --boot-default`'s (exit 1; boot-menu.md).
    /// The stick's `backotter/boot.env` couldn't be written or removed, or
    /// what was read back isn't what was written.
    BootWriteFailed => "boot_write_failed",
    /// With an ID: the stick's image has a boot menu from before it read
    /// `backotter/boot.env`, so nothing is written.
    BootEnvUnread => "boot_env_unread",
}

/// `BKO_HOLT_NO_COMMIT`'s value when it is in force: set, not empty and not
/// `0`; any other value counts, so a typo can't turn the lock off (J12).
/// A value that isn't UTF-8 counts too, shown lossily.
pub fn no_commit_value(v: Option<&std::ffi::OsStr>) -> Option<String> {
    v.filter(|v| !v.is_empty() && *v != "0")
        .map(|v| v.to_string_lossy().into_owned())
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

/// The arguments of ARGS that stand in a flag's place: not the value of one
/// of `VALUE_FLAGS` (`--snapshot --json` names a snapshot).  They end at
/// `--`, after which the arguments are another command's (report-bug's load
/// arguments).
fn in_flags_place<'a>(args: &'a [String], value_flags: &[&str]) -> impl Iterator<Item = &'a str> {
    // autorewritten
    let mut args = args.iter().map(String::as_str);
    std::iter::from_fn(move || {
        let arg = args.next().filter(|a| *a != "--")?;
        if value_flags.contains(&arg) {
            args.next();
        }
        Some(arg)
    })
    .fuse()
}

/// The first `--json` or `--json=N` in ARGS that stands in a flag's place,
/// `VALUE_FLAGS` being the flags that take a value.
pub fn find_json_flag<'a>(args: &'a [String], value_flags: &[&str]) -> Option<&'a str> {
    in_flags_place(args, value_flags).find(|a| is_json_flag(a))
}

/// What `check_schema` says of the first `--json=N` in a flag's place that
/// asks for a schema this bko-holt doesn't write: wherever it stands, beside
/// a good `--json` too.
pub fn schema_error(args: &[String], value_flags: &[&str]) -> Option<String> {
    in_flags_place(args, value_flags)
        .filter(|a| is_json_flag(a))
        .find_map(|a| check_schema(a).err())
}

/// Whether ARGS ask for the help (`-h` or `--help` in a flag's place): it
/// is for people, so `--json` beside it, wherever, prints the text help.
pub fn asks_for_help(args: &[String], value_flags: &[&str]) -> bool {
    in_flags_place(args, value_flags).any(|a| a == "-h" || a == "--help")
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
        Some(n) if n.parse() != Ok(SCHEMA) => Err(format!(
            "{flag}: this bko-holt writes schema {SCHEMA} of its JSON documents only"
        )),
        _ => Ok(()),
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

/// One document as standard output carries it: one line, scrubbed as text
/// plans are.  `plan_sha256` is over the commands, not this text.
pub fn line(v: &Value) -> String {
    // Each string by itself, so that a heredoc's network mount line is seen
    // as a line; then the whole: recovery keys, every repository URL's
    // password (a last net: each event's own text and tail are redacted
    // before their cut already, ext-audit 006), and secrets.
    let text = crate::redact::scrub_value(v).compact();
    let text = crate::redact::scrub_recovery_keys(&text);
    let text = super::plan::text_repo_redacted(&text);
    crate::redact::scrub_passwords(&text).into_owned() + "\n"
}

/// The `bko-holt-error` document: the whole of standard output when a run
/// can't produce its own.  TEXT is the line text mode prints on standard
/// error, without the usage after it (a trailing newline is dropped).
pub fn error_doc(exit: u8, code: ErrorCode, text: &str) -> String {
    let doc = header("bko-holt-error")
        .set("exit", exit)
        .set("code", code.as_str())
        .set("text", text.trim_end_matches('\n'));
    line(&doc.build())
}

/// The `bko-holt-api` document, `bko-holt --version --json`'s (J1).
pub fn api_doc() -> String {
    // autorewritten
    let mut documents = Obj::new();
    for (name, schemas) in DOCUMENTS {
        documents.put(name, schemas.to_vec());
    }
    let platform = Obj::new()
        .set("os", std::env::consts::OS)
        .set("arch", std::env::consts::ARCH);
    let doc = header("bko-holt-api")
        .set("documents", documents)
        .set("dump_schemas", super::layout::DUMP_SCHEMAS.to_vec())
        .set("features", FEATURES.to_vec())
        .set("platform", platform)
        .set("run_dir", super::RUN_DIR)
        .set("no_commit", dry_run());
    line(&doc.build())
}

// ---- the plan document (RT10c, RT10d) ------------------------------------

/// A step's kind in the documents: run, write (a file load writes), check
/// (a read-back load makes in-process), note.
pub(crate) fn kind(c: &Cmd) -> &'static str {
    // autorewritten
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
    let mut env = vec![vec!["LC_ALL", "C"]];
    env.extend(c.env.iter().map(|(name, value)| vec![name.as_str(), value]));
    env.into()
}

/// The device step C reads back, for a check.
fn checked_dev(c: &Cmd) -> Option<&str> {
    c.check.as_ref().map(|(dev, _)| dev.as_str())
}

/// The SHA-256 of a step's input: a command's standard input, or the text of
/// a file load writes.
fn stdin_sha256(c: &Cmd) -> Option<String> {
    let stdin = c.stdin.as_deref()?;
    Some(crate::bytes::sha256_hex(stdin.as_bytes()))
}

/// A step as the plan document's `stages` carry it.  A private write's
/// text is never in it: its size and SHA-256 stand for it.
fn cmd_json(c: &Cmd) -> Value {
    // autorewritten
    let stdin = if c.private { None } else { c.shown_stdin() };
    Obj::new()
        .set("kind", kind(c))
        .set("argv", c.shown_argv())
        .set("env", env_of(c))
        .set("why", c.why.as_deref())
        .set("path", c.write.as_deref())
        .set("dev", checked_dev(c))
        .set("stdin", stdin)
        .set("stdin_bytes", c.stdin.as_deref().map(str::len))
        .set("stdin_sha256", stdin_sha256(c))
        .set("private", c.private)
        .set("archiver", c.archiver)
        .build()
}

/// The plan's hash (J20): SHA-256 over a canonical form of what the run
/// would do (`hashed_step`) and to what (`hashed_target`).  Not over the
/// time, the text, the notes or the candidates.  A plan has the same hash on
/// every run of it.
pub fn plan_sha256(
    built: &super::commands::Built,
    mapping: &Mapping,
    system: &System,
    sys: &Sys,
) -> String {
    // autorewritten
    let stages: Vec<Obj> = built
        .stages
        .iter()
        .map(|(stage, cmds)| {
            Obj::new()
                .set("stage", stage.name())
                .set("commands", cmds.iter().map(hashed_step).collect::<Vec<_>>())
        })
        .collect();
    let targets: Vec<Obj> = mapping
        .pairs
        .iter()
        .filter_map(|(source, node)| Some(hashed_target(source, system.disk(node)?, sys)))
        .collect();
    let plan = Obj::new().set("stages", stages).set("targets", targets);
    crate::bytes::sha256_hex(plan.build().compact().as_bytes())
}

/// What `plan_sha256` takes of step C.  Its argv is `planned_argv` where it
/// has one, without what may differ between runs of one plan.  That is
/// whether the backup has a raw image's SHA-256 beside it, which a stage
/// after restore, alone, doesn't look for.  And it is where a kept LUKS2
/// header's file is: the SHA-256 the dump kept stands for it.
fn hashed_step(c: &Cmd) -> Obj {
    Obj::new()
        .set("kind", kind(c))
        .set("argv", c.planned_argv.as_ref().unwrap_or(&c.argv).clone())
        .set("env", env_of(c))
        .set("path", c.write.as_deref())
        .set("dev", checked_dev(c))
        .set("stdin_sha256", stdin_sha256(c))
}

/// What `plan_sha256` takes of target T, which source disk SOURCE goes to.
fn hashed_target(source: &str, t: &TargetDisk, sys: &Sys) -> Obj {
    let (serial, wwid) = kernel_identity(sys, t);
    Obj::new()
        .set("source", source)
        .set("node", t.b.name.as_str())
        .set("by_id", target::by_id(t))
        .set("size_bytes", t.b.size_bytes)
        .set("serial", serial)
        .set("wwid", wwid)
}

/// The serial and the WWID of target T, for `plan_sha256`, empty where it has
/// none.  On Linux those the partition record goes by
/// (`target::kernel_identity`).  Off Linux the scan's, OpenBSD's and NetBSD's
/// serial too, which that leaves out: the partition stage writes it, but
/// between a plan's review and its run it tells one disk from another.
fn kernel_identity(sys: &Sys, t: &TargetDisk) -> (String, String) {
    // autorewritten
    if crate::other::Family::current().is_none() {
        return target::kernel_identity(sys, t);
    }
    let or_empty = |id: &Option<String>| id.clone().unwrap_or_default();
    (or_empty(&t.b.serial), or_empty(&t.b.wwid))
}

/// What a disk here is, as the plan's targets and candidates both say it.
fn disk_json(t: &TargetDisk) -> Obj {
    // autorewritten
    Obj::new()
        .set("node", t.b.name.as_str())
        .set("path", t.path())
        .set("by_id", target::by_id(t))
        .set("size_bytes", t.b.size_bytes)
        .set("model", t.b.model.as_deref())
        .set("serial", t.b.serial.as_deref())
        .set("wwid", t.b.wwid.as_deref())
        .set("sector", t.b.logical_block_size.max(512))
        .set("transport", t.b.transport())
        .set("removable", t.b.removable)
        .set_some("unread", t.unread.as_deref())
}

/// How this machine booted: uefi, bios, or None where it can't be told.
pub(crate) fn boot_mode_here(sys: &Sys) -> Option<&'static str> {
    // autorewritten
    use crate::other::Family;
    let uefi = match Family::current() {
        None => sys.exists("/sys/firmware/efi"),
        Some(Family::FreeBsd | Family::NetBsd) => {
            let method = sys.run("sysctl", &["-n", "machdep.bootmethod"])?;
            match method.trim().to_ascii_lowercase().as_str() {
                "uefi" => true,
                "bios" => false,
                _ => return None,
            }
        }
        Some(Family::OpenBsd) => sys.run("dmesg", &[])?.contains("efi0 at "),
        Some(Family::DragonFly) => crate::other::dfly::by_uefi(sys)?,
        Some(Family::Illumos) => sys.run("prtconf", &["-v"])?.contains("efi-systab"),
        Some(_) => return None,
    };
    Some(if uefi { "uefi" } else { "bios" })
}

/// Whether UEFI variables can be written here (the plan's `here.efivars`,
/// and a failed efibootmgr's or grub-install's `efi_vars`).
pub(crate) fn efivars_here(sys: &Sys) -> Option<bool> {
    // autorewritten
    use crate::other::Family;
    let uefi = boot_mode_here(sys).map(|mode| mode == "uefi");
    match Family::current() {
        None => {
            let mountinfo = sys.read("/proc/self/mountinfo").unwrap_or_default();
            let mounts = crate::mounts::parse_mountinfo(&mountinfo);
            Some(match mounts.iter().find(|m| m.fstype == "efivarfs") {
                Some(m) => m.options.split(',').any(|o| o == "rw"),
                None => uefi == Some(true) && !sys.list("/sys/firmware/efi/efivars").is_empty(),
            })
        }
        // FreeBSD's and DragonFly's efibootmgr write them through the kernel's
        // EFI runtime.
        Some(Family::FreeBsd | Family::DragonFly) => uefi,
        // load writes none elsewhere.
        Some(_) => Some(false),
    }
}

/// This machine (`here`): its DMI UUID as the dump reads it, how it booted,
/// whether UEFI variables can be written here, and whether it is the source
/// (by that UUID).
fn here_json(layout: &Layout, sys: &Sys) -> Value {
    // autorewritten
    let dmi_uuid = match crate::other::Family::current() {
        None => sys.read_trim("/sys/class/dmi/id/product_uuid"),
        Some(_) => None,
    };
    let same_machine = layout
        .str_at(&["host", "dmi", "product_uuid"])
        .zip(dmi_uuid.as_deref())
        .is_some_and(|(source, here)| source.eq_ignore_ascii_case(here));
    Obj::new()
        .set("dmi_uuid", dmi_uuid)
        .set("boot_mode", boot_mode_here(sys))
        .set("efivars", efivars_here(sys))
        .set("arch", std::env::consts::ARCH)
        .set("privileged", sys.privileged)
        .set("same_machine", same_machine)
        .build()
}

/// The source, from the dump (`source`).
fn source_json(layout: &Layout) -> Value {
    // autorewritten
    let either = |a: &[&str], b: &[&str]| layout.str_at(a).or_else(|| layout.str_at(b));
    let os = Obj::new()
        .set("id", layout.str_at(&["os", "id"]))
        .set("version_id", layout.str_at(&["os", "version_id"]))
        .set("name", layout.os_name());
    let family = crate::other::Family::of_layout(&layout.v).map_or("linux", |f| f.name());
    let boot_mode = match either(&["firmware", "mode"], &["boot", "loader", "firmware"]) {
        Some("unknown") => "unknown",
        _ if layout.uefi() => "uefi",
        _ => "bios",
    };
    Obj::new()
        .set("hostname", layout.str_at(&["host", "hostname"]))
        .set("os", os)
        .set("family", family)
        .set("arch", either(&["os", "machine"], &["os", "architecture"]))
        .set("boot_mode", boot_mode)
        .set("loader", layout.str_at(&["boot", "loader", "name"]))
        .set("generated", layout.str_at(&["generated"]))
        .set("dmi_uuid", layout.str_at(&["host", "dmi", "product_uuid"]))
        .set("reformat_possible", reformat_possible(&layout.v))
        .build()
}

/// Whether --reformat is built for this source at all: not off Linux, not
/// for ostree, `ABRoot`, KDE Linux, `SteamOS`, NixOS or Guix (their own
/// tools write what names their filesystems).  A layout that --reformat has
/// edited is one it is built for.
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

/// The partitions of DEVICE, a BSD disklabel's too.
fn partitions_of(device: &Value) -> impl Iterator<Item = &Value> {
    let kinds = ["partitions", "label_partitions"];
    kinds.into_iter().flat_map(|kind| device.arr_at(&[kind]))
}

/// The source devices right under DEV: the slaves of a mapping, the members
/// of an array, the chunks of a softraid volume, and the array or volume that
/// a partition is on.
fn right_under(layout: &Layout, dev: &str) -> Vec<String> {
    // autorewritten
    let is_dev = |d: &Value| d.get_str("name") == Some(dev);
    let mut under = layout.slaves(dev);
    for section in ["md_arrays", "softraid_volumes"] {
        for volume in layout.arr(&["storage", section]) {
            if is_dev(volume) {
                let chunks = volume.arr_at(&["softraid", "chunks"]).iter();
                under.extend(chunks.filter_map(Value::as_str).map(str::to_string));
            } else if partitions_of(volume).any(is_dev) {
                under.extend(volume.get_str("name").map(str::to_string));
            }
        }
    }
    under
}

/// START and every source device under it, level by level (`right_under`).
/// Only the first 64 are looked under, whatever the dump says.
fn stacked_on(layout: &Layout, start: &str) -> Vec<String> {
    // autorewritten
    let mut stack = vec![start.to_string()];
    for i in 0..64 {
        let Some(dev) = stack.get(i) else { break };
        for under in right_under(layout, dev) {
            if !stack.contains(&under) {
                stack.push(under);
            }
        }
    }
    stack
}

/// The mount points of the source's fstab (non-swap, absolute) that sit on
/// any of DEVS (source names) or on what's stacked under them.
fn mounts_on(layout: &Layout, devs: &[String]) -> Vec<String> {
    // autorewritten
    let mut mounts: Vec<String> = Vec::new();
    for entry in layout.arr(&["storage", "fstab"]) {
        let (Some(at), Some(dev)) = (entry.get_str("file"), entry.get_str("resolves_to")) else {
            continue;
        };
        if at.starts_with('/')
            && entry.get_str("type") != Some("swap")
            && !mounts.iter().any(|m| m == at)
            && stacked_on(layout, dev).iter().any(|d| devs.contains(d))
        {
            mounts.push(at.to_string());
        }
    }
    mounts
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
    // autorewritten
    let devs = devices_of(layout, d);
    let on_disk = |dev: &str| stacked_on(layout, dev).iter().any(|x| devs.contains(x));
    let pools = pools_on(layout, on_disk);
    let in_pool = |dataset: &str| pools.contains(&pool_of(dataset));

    let mounts = layout.arr(&["storage", "mounts"]);
    let mounted = mounts
        .iter()
        .filter(|m| m.get("alias_of").is_none())
        .filter(|m| match m.get_str("fstype") {
            Some("zfs") => m.get_str("source").is_some_and(in_pool),
            _ => covered::devices(&layout.v, m).into_iter().any(on_disk),
        })
        .filter_map(|m| m.get_str("target"));
    let taken = |at: &str| mounts.iter().any(|m| m.get_str("target") == Some(at));
    let not_mounted = layout
        .arr(&["storage", "zfs", "tools", "datasets"])
        .iter()
        .filter(|ds| ds.get_str("name").is_some_and(in_pool))
        .filter(|ds| ds.get_str("canmount") != Some("off"))
        .filter_map(|ds| ds.get_str("mountpoint"))
        .filter(|at| *at != "/" && !taken(at));
    let in_fstab = mounts_on(layout, &devs);
    let seen = mounted.chain(not_mounted).filter(|at| at.starts_with('/'));
    let held = each_once(in_fstab.iter().map(String::as_str).chain(seen));

    // A system whose backup is its own tree may have had no `/` on a disk (Tiny
    // Hat, Ubuntu Core, ZimaOS): all files backed up there are the system's.  An
    // image of a raw volume or partition may be a data disk's.
    let own_tree = covered::tree_of(&layout.v).is_some();
    let of_system = |source: &Value| {
        if own_tree {
            source.get_str("fstype") != Some("raw")
        } else {
            source.get_str("path") == Some("/")
        }
    };
    let mut sources = layout.arr(&["storage", "backup_sources"]).iter();
    let system = held.iter().any(|at| at == "/")
        || sources.any(|b| of_system(b) && b.get_str("device").is_some_and(on_disk));
    (held, system)
}

/// The source devices that are disk D's own: itself, its partitions, the BSDs'
/// disklabel partitions, where their filesystems are, and what GELI opened of
/// them.
fn devices_of(layout: &Layout, d: &Disk) -> Vec<String> {
    // autorewritten
    let Some(disk) = layout.device(&d.name) else {
        return Vec::new();
    };
    std::iter::once(disk)
        .chain(partitions_of(disk))
        .flat_map(|x| [x.get_str("name"), x.str_at(&["geli", "provider"])])
        .flatten()
        .map(str::to_string)
        .collect()
}

/// The ZFS pools with a member that is `ON_DISK`, by their labels: not a hot
/// spare's or a cache device's label, nor that of another pool with an
/// imported one's name.
fn pools_on(layout: &Layout, on_disk: impl Fn(&str) -> bool) -> Vec<&str> {
    // autorewritten
    let imported = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    layout
        .arr(&["storage", "zfs", "pools_from_labels"])
        .iter()
        .filter(|label| match label_pool(label, imported) {
            LabelPool::Aux | LabelPool::Namesake(_) => false,
            LabelPool::Imported | LabelPool::NotImported => true,
        })
        .filter(|label| {
            let mut members = label.arr_at(&["member_devices"]).iter();
            members.any(|m| m.as_str().is_some_and(&on_disk))
        })
        .filter_map(|label| label.get_str("name"))
        .collect()
}

/// The pool that ZFS dataset DATASET is in.
fn pool_of(dataset: &str) -> &str {
    dataset.split_once('/').map_or(dataset, |(pool, _)| pool)
}

/// Each of NAMES once, where it comes first.
fn each_once<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut once: Vec<String> = Vec::new();
    for name in names {
        if !once.iter().any(|n| n == name) {
            once.push(name.to_string());
        }
    }
    once
}

/// The keys a person answers, grouped (holt-json.md, the plan's `keys`):
/// the builders' (LUKS, kept headers, GELI, softraid), then each ZFS
/// encryption root the plan makes.
fn keys_json(layout: &Layout, opts: &Options, p: &Planned) -> Value {
    // autorewritten
    let zfs = zfs_key_asks(layout, opts, &p.built, &p.problems);
    let mut groups: Vec<Vec<&KeyAsk>> = Vec::new();
    for ask in p.built.keys.iter().chain(&zfs) {
        match groups
            .iter_mut()
            .find(|g| g[0].group == ask.group && g[0].kind == ask.kind)
        {
            Some(group) => group.push(ask),
            None => groups.push(vec![ask]),
        }
    }
    Value::Arr(groups.iter().map(|g| key_json(layout, g)).collect())
}

/// One of the plan's `keys`: the asks of one group (at least one), all of one
/// kind.
fn key_json(layout: &Layout, asks: &[&KeyAsk]) -> Value {
    // autorewritten
    let (group, kind) = (asks[0].group.as_str(), asks[0].kind);
    let names = asks.iter().flat_map(|a| &a.names).map(String::as_str);
    let devices = asks.iter().flat_map(|a| &a.devices).map(String::as_str);
    let holds = if kind == "zfs" {
        mounts_below(layout, group)
    } else {
        let provides = asks.iter().flat_map(|a| a.provides.iter().cloned());
        mounts_on(layout, &provides.collect::<Vec<_>>())
    };
    let unlock = if asks.iter().any(|a| a.unlock == "passphrase") {
        "passphrase"
    } else {
        asks[0].unlock
    };
    Obj::new()
        .set("group", group)
        .set("kind", kind)
        .set("names", each_once(names))
        .set("devices", each_once(devices))
        .set("holds", holds)
        .set("unlock", unlock)
        .set("given", asks.iter().all(|a| a.given))
        .set("new_ok", kind != "luks_kept_header")
        // What every one of them takes.
        .set("min_bytes", asks.iter().map(|a| a.min_bytes).max())
        .set("max_bytes", asks.iter().map(|a| a.max_bytes).min())
        .set("shared_at_boot", asks.len() > 1)
        .build()
}

/// Each mount point once, of ZFS dataset ROOT and those below it that mount
/// (a pool's own dataset at / with canmount=off holds nothing).
fn mounts_below(layout: &Layout, root: &str) -> Vec<String> {
    // autorewritten
    let in_root = |name: &str| {
        name.strip_prefix(root)
            .is_some_and(|below| below.is_empty() || below.starts_with('/'))
    };
    let datasets = layout.arr(&["storage", "zfs", "tools", "datasets"]).iter();
    let mounts = datasets
        .filter(|ds| ds.get_str("name").is_some_and(in_root))
        .filter(|ds| ds.get_str("canmount") != Some("off"))
        .filter_map(|ds| ds.get_str("mountpoint"));
    each_once(mounts.filter(|at| at.starts_with('/')))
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
    // autorewritten
    use super::codes::ProblemCode;
    // A pool's own dataset (rpool, the usual encryption root) is made by zpool
    // create: it's in `pools`, not `datasets`.
    let made = |name: &str| built.datasets.iter().chain(&built.pools).any(|d| d == name);
    let mut asks = Vec::new();
    for ds in layout.arr(&["storage", "zfs", "tools", "datasets"]) {
        let Some(name) = ds.get_str("name") else {
            continue;
        };
        if ds.get_str("encryptionroot") != Some(name) {
            continue;
        }
        let pool = pool_of(name);
        let renamed = target::temp_pool_name(pool) + &name[pool.len()..];
        if !made(name) && !made(&renamed) {
            continue;
        }
        let format = ds.get_str("keyformat");
        let refused = problems
            .iter()
            .any(|p| p.code == ProblemCode::KeyNeeded && p.str_field("name") == Some(name));
        let unlock = if format == Some("passphrase") {
            "passphrase"
        } else if refused {
            "key_file_elsewhere"
        } else {
            "temporary"
        };
        let (min_bytes, max_bytes) = match format {
            Some("raw") => (32, 32),
            Some("hex") => (64, 64),
            _ => (8, 512),
        };
        asks.push(KeyAsk {
            kind: "zfs",
            group: name.to_string(),
            names: vec![name.to_string()],
            devices: members_of(layout, pool),
            provides: Vec::new(),
            unlock,
            given: opts.key_file(name).is_some(),
            min_bytes,
            max_bytes,
        });
    }
    asks
}

/// The disks and partitions that are members of ZFS pool POOL.
fn members_of(layout: &Layout, pool: &str) -> Vec<String> {
    // autorewritten
    let devices = layout.disks.iter().flat_map(|d| {
        let parts = d.parts.iter().map(|p| (&p.name, &p.content));
        std::iter::once((&d.name, &d.content)).chain(parts)
    });
    devices
        .filter(|(_, c)| c.get_str("type") == Some("zfs_member"))
        .filter(|(_, c)| c.get_str("label") == Some(pool))
        .map(|(name, _)| name.clone())
        .collect()
}

/// The LUKS2 tokens the restore doesn't bring back (TPM2, FIDO2, a
/// recovery key's): each to enrol again.  A kept header brings its own.
/// LAYOUT is the one the stages build from: a disk that --leave-out-disk or
/// --pools leaves out stays as it is, with its enrolments.
pub(crate) fn tokens_json(layout: &Layout) -> Vec<Value> {
    // autorewritten
    let mut out = Vec::new();
    for dev in super::layout::all_devices(&layout.v) {
        let (Some(name), Some(content)) = (dev.get_str("name"), dev.get("content")) else {
            continue;
        };
        if content.get_str("type") != Some("crypto_LUKS")
            || crate::luksheader::kept(&layout.v, name).is_some()
        {
            continue;
        }
        let container = mapping_of(layout, name).unwrap_or(name);
        for token in content.arr_at(&["tokens"]) {
            out.push(
                Obj::new()
                    .set("container", container)
                    .set("kind", token.get_str("type"))
                    .build(),
            );
        }
    }
    out
}

/// The name of the mapping that opened LUKS container DEV on the source.
fn mapping_of<'a>(layout: &'a Layout, dev: &str) -> Option<&'a str> {
    // autorewritten
    let on_dev = |d: &Value| {
        let mut slaves = d.arr_at(&["slaves"]).iter();
        slaves.any(|s| s.as_str() == Some(dev))
    };
    layout
        .arr(&["storage", "dm_devices"])
        .iter()
        .find(|d| d.str_at(&["dm", "target"]) == Some("crypt") && on_dev(d))?
        .str_at(&["dm", "dm_name"])
}

/// For each mount point --reformat could name, the types it could become
/// (`reformat_choices`).  With --reformat given, those of the dump as read
/// (`LAYOUT_TEXT`), so `type` is the dump's.  Empty for a layout that was
/// edited by --reformat before it was given, and where `LAYOUT_TEXT` can't be
/// read.
fn reformat_json(layout: &Layout, layout_text: &str, opts: &Options) -> Value {
    // autorewritten
    let edited = |l: &Layout| l.v.get("load_reformat").is_some();
    if !edited(layout) {
        return Value::Arr(reformat_choices(layout, opts));
    }
    if opts.reformats.is_empty() {
        return Value::Arr(Vec::new());
    }
    let dump = crate::json::parse(layout_text)
        .ok()
        .and_then(|v| Layout::from_json(v).ok())
        .filter(|dump| !edited(dump));
    Value::Arr(dump.map_or_else(Vec::new, |dump| reformat_choices(&dump, opts)))
}

/// Each mount point of LAYOUT's fstab that --reformat could name, its type
/// and, per other type, null or the refusal it would get (`reformat_refusal`).
/// None where --reformat isn't built for the source.
fn reformat_choices(layout: &Layout, opts: &Options) -> Vec<Value> {
    // autorewritten
    use super::reformat::TYPES;
    if !reformat_possible(&layout.v) {
        return Vec::new();
    }
    let mut choices = Vec::new();
    let mut seen = Vec::new();
    for entry in layout.arr(&["storage", "fstab"]) {
        let (Some(mount), Some(dev)) = (entry.get_str("file"), entry.get_str("resolves_to")) else {
            continue;
        };
        if !mount.starts_with('/') || entry.get_str("type") == Some("swap") || seen.contains(&mount)
        {
            continue;
        }
        let fs = layout.content(dev).and_then(|c| c.get_str("type"));
        let Some(fs) = fs.filter(|t| TYPES.contains(t)) else {
            continue;
        };
        seen.push(mount);
        let mut to = Obj::new();
        for other in TYPES.into_iter().filter(|t| *t != fs) {
            to.put(other, reformat_refusal(layout, opts, mount, other));
        }
        choices.push(
            Obj::new()
                .set("mount", mount)
                .set("type", fs)
                .set("to", to)
                .build(),
        );
    }
    choices
}

/// Why --reformat MOUNT=TO is refused, if it is: `reformat::work_out` as a
/// trial, with the run's --reformat choices for the other mounts beside it.
fn reformat_refusal(layout: &Layout, opts: &Options, mount: &str, to: &str) -> Option<Value> {
    // autorewritten
    let others = opts.reformats.iter().filter(|(m, _)| m != mount);
    let this = (mount.to_string(), to.to_string());
    let choices: Vec<(String, String)> = others.cloned().chain([this]).collect();
    let trial = super::reformat::work_out(&layout.v, &choices);
    // This mount's refusal (or one of the whole layout's), not another
    // choice's.
    let mut problems = trial.problems.iter();
    let refusal = problems.find(|p| p.str_field("mount").is_none_or(|m| m == mount))?;
    Some(
        Obj::new()
            .set("code", refusal.code.as_str())
            .set("reason", refusal.str_field("reason").unwrap_or("other"))
            .set("text", refusal.text.as_str())
            .build(),
    )
}

/// What --fit-largest or --fit makes of each disk (`Fit::report`'s
/// figures).
fn fit_json(opts: &Options, fit: &super::fit::Fit) -> Value {
    if !opts.fitting() {
        return Value::Arr(Vec::new());
    }
    Value::Arr(fit.disks.iter().map(fitted_disk).collect())
}

/// One disk's fit: `pct` is the disk's own, "fill" or "fill-lv", `flag` the
/// flag, and `lv` the logical volume fill-lv grew (null for any other).
fn fitted_disk(d: &super::fit::DiskFit) -> Value {
    // autorewritten
    let partition = d.part.as_ref().map(|p| {
        Obj::new()
            .set("number", p.number)
            .set("name", p.name.as_str())
            .set("what", p.what.as_str())
            .set("old_sectors", p.old_sectors)
            .set("new_sectors", p.new_sectors)
    });
    let moved = d
        .moved
        .iter()
        .map(|(number, by)| Obj::new().set("number", *number).set("sectors", *by));
    let data = d.fits.iter().map(|f| {
        Obj::new()
            .set("dev", f.dev.as_str())
            .set("kind", f.kind.as_str())
            .set("size_bytes", f.size)
            .set("shrink_bytes", f.shrink)
            .set("used_bytes", f.used)
            .set("free_bytes", f.free)
            .set("need_bytes", f.need)
    });
    let lv = d.lv.as_ref().map(|lv| {
        Obj::new()
            .set("name", lv.name.as_str())
            .set("mount", lv.mount.as_deref())
            .set("what", lv.what.as_str())
            .set("old_bytes", lv.old_bytes)
            .set("new_bytes", lv.new_bytes)
    });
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
        .set("partition", partition)
        .set("moved", moved.collect::<Vec<_>>())
        .set("data", data.collect::<Vec<_>>())
        .set("lv", lv)
        .set("notes", d.notes.clone())
        .build()
}

/// The rows of the plan document's `disks` and `candidates`, and what they
/// are told from.
struct DiskRows<'a> {
    layout: &'a Layout,
    opts: &'a Options,
    sys: &'a Sys,
    planned: &'a Planned,
    /// The source disks that hold anything.
    used: Vec<&'a Disk>,
    uuids: target::LayoutUuids,
}

impl DiskRows<'_> {
    /// One of `disks`: the source disk D and its target.
    fn disk(&self, d: &Disk) -> Value {
        Obj::new()
            .set("source", self.source(d))
            .set("target", self.target(d))
            .build()
    }

    /// D as `disks[].source`.
    fn source(&self, d: &Disk) -> Value {
        // autorewritten
        let table = d.table.as_ref().map(|t| match t.kind {
            super::layout::TableKind::Gpt => "gpt",
            super::layout::TableKind::Mbr => "dos",
        });
        let (mounts, system) = held_by(self.layout, d);
        Obj::new()
            .set("name", d.name.as_str())
            .set("size_bytes", d.size_bytes)
            .set("model", d.model.as_deref())
            .set("serial", d.serial.as_deref())
            .set("wwid", d.wwid.as_deref())
            .set("sector", d.sector_size)
            .set("table", table)
            .set("mounts", mounts)
            .set("system", system)
            .set("largest", self.largest(d))
            .build()
    }

    /// The partition of D that fit would change, and how full it was.
    fn largest(&self, d: &Disk) -> Option<Value> {
        // autorewritten
        use super::fit;
        let v = &self.layout.v;
        let (name, _, bytes) = fit::largest(v, &d.name)?;
        let used_bytes = fit::used_at_mount(v, &name).or_else(|| fit::used_beyond_mounts(v, &name));
        Some(
            Obj::new()
                .set("partition", name.as_str())
                .set("size_bytes", bytes)
                .set("holds", fit::holds(v, &name))
                .set("mount", fit::mount_of(v, &name))
                .set("used_bytes", used_bytes)
                .build(),
        )
    }

    /// The disk that D goes to, if any, as `disks[].target`.
    fn target(&self, d: &Disk) -> Option<Value> {
        // autorewritten
        let node = self.planned.mapping.target_of(&d.name)?;
        let t = self.planned.system.disk(node)?;
        let facts = self.planned.json.as_ref();
        let writes = facts
            .and_then(|f| f.writes.iter().find(|(n, _)| n == node))
            .map(|(_, stages)| stages.clone());
        let size = self.verdict(d, t);
        Some(
            disk_json(t)
                .set("matched_by", self.matched_by(d, t))
                .set("same_identity", target::same_identity(d, &t.b))
                .set("blank", t.blank())
                .set("contents", target::contents(self.sys, t))
                .set("ours", t.is_ours(d, &self.uuids))
                .set("recorded", self.recorded(t))
                .set("erase", target::is_erased(self.opts, t, self.sys))
                .set("will_erase", facts.is_some_and(|f| f.partition_runs))
                .set("writes", writes.unwrap_or_default())
                .set("size", (size.verdict != "same").then(|| size.to_json()))
                .build(),
        )
    }

    /// How T came to be D's target.
    fn matched_by(&self, d: &Disk, t: &TargetDisk) -> &'static str {
        let wwid = d.wwid.as_ref().filter(|w| !w.is_empty());
        if self.opts.maps.iter().any(|(source, _)| *source == d.name) {
            "map"
        } else if wwid.is_some() && wwid == t.b.wwid.as_ref() {
            "wwid"
        } else {
            "serial"
        }
    }

    /// Whether this session's partition stage recorded T.
    fn recorded(&self, t: &TargetDisk) -> bool {
        let facts = self.planned.json.as_ref();
        facts.is_some_and(|f| f.recorded.contains(&t.b.name))
    }

    /// How D's layout fits on T.
    fn verdict(&self, d: &Disk, t: &TargetDisk) -> super::fit::Verdict {
        super::fit::verdict(&self.layout.v, &d.name, &t.b.name, t.b.size_bytes)
    }

    /// One of `candidates`: T, a disk here, whether a target or not.
    fn candidate(&self, t: &TargetDisk) -> Value {
        // autorewritten
        let mut pairs = self.planned.mapping.pairs.iter();
        let target_of = pairs
            .find(|(_, node)| *node == t.b.name)
            .map(|(source, _)| source.as_str());
        let ours = match target_of.and_then(|source| self.layout.disk(source)) {
            Some(d) => t.is_ours(d, &self.uuids),
            None => self.used.iter().any(|d| t.is_ours(d, &self.uuids)),
        };
        let recorded = if target_of.is_some() {
            self.recorded(t)
        } else {
            target::recorded_for_any(self.layout, t, self.sys)
        };
        let system = &self.planned.system;
        let refused = target::refusal(self.layout, self.opts, system, self.sys, t)
            .map(|(code, text)| Obj::new().set("code", code.as_str()).set("text", text));
        let sizes = self.used.iter().map(|d| self.verdict(d, t).to_json());
        disk_json(t)
            .set("serial_shared", self.serial_shared(t))
            .set("target_of", target_of)
            .set("ours", ours)
            .set("blank", t.blank())
            .set("contents", target::contents(self.sys, t))
            .set("refused", refused)
            .set("erase_needed", !t.blank() && !recorded)
            .set("sizes", sizes.collect::<Vec<_>>())
            .build()
    }

    /// Whether another disk here has T's serial.
    fn serial_shared(&self, t: &TargetDisk) -> bool {
        let serial = t.b.serial.as_ref().filter(|s| !s.is_empty());
        let mut disks = self.planned.system.disks.iter();
        serial.is_some() && disks.any(|o| o.b.name != t.b.name && o.b.serial.as_ref() == serial)
    }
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
    // autorewritten
    let rows = DiskRows {
        layout,
        opts,
        sys,
        planned: p,
        used: layout.disks.iter().filter(|d| d.used).collect(),
        uuids: target::layout_uuids(layout),
    };
    let disks: Vec<Value> = rows.used.iter().map(|d| rows.disk(d)).collect();
    let candidates: Vec<Value> = p.system.disks.iter().map(|t| rows.candidate(t)).collect();

    let commands = |steps: &[Cmd]| Value::Arr(steps.iter().map(cmd_json).collect());
    let stages = p.built.stages.iter().map(|(stage, steps)| {
        Obj::new()
            .set("name", stage.name())
            .set("commands", commands(steps))
    });
    let mut args = vec!["load".to_string()];
    args.extend(super::plan::args_shown(&opts.argv));
    let layout_file = Obj::new()
        .set("path", opts.layout.as_str())
        .set("sha256", crate::bytes::sha256_hex(layout_text.as_bytes()));
    let facts = p.json.as_ref();
    let tokens = facts.map_or_else(|| tokens_json(layout), |f| f.tokens.clone());

    let doc = header("bko-holt-plan")
        .set("ok", p.problems.is_empty())
        .set("exit", code)
        .set("plan_sha256", facts.map(|f| f.plan_sha256.as_str()))
        .set("layout", layout_file)
        .set("args", args)
        .set("source", source_json(layout))
        .set("here", here_json(layout, sys))
        .set("disks", disks)
        .set("candidates", candidates)
        .set("erase", opts.erase.clone())
        .set("keys", keys_json(layout, opts, p))
        .set("tokens", tokens)
        .set("reformat", reformat_json(layout, layout_text, opts))
        .set("fit", fit_json(opts, &p.fit))
        .set("problems", p.problems.to_json())
        .set("notes", p.notes.to_json())
        .set("stages", stages.collect::<Vec<_>>())
        // What `--only open` would run (load/open.rs, J14; open question 38):
        // from the same layout, mapping and keys as assemble's, for Go on's
        // Commands screen.  Outside `plan_sha256`, which is the writing
        // stages' (J20); empty when there is nothing to open.
        .set("open", commands(&p.built.open))
        .set("text", text);
    line(&doc.build())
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
        return Value::from(text);
    }
    Obj::new()
        .set("bytes", text.len())
        .set("sha256", crate::bytes::sha256_hex(text.as_bytes()))
        .build()
}

/// TEXT cut to at most MAX bytes, on a character's boundary.
pub(crate) fn clipped(text: &str, max: usize) -> String {
    text[..text.floor_char_boundary(max)].to_string()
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

/// One event as the stream carries it: one line, scrubbed as every document
/// is (`line`).  Over `EVENT_LINE_MAX`, its long strings are given by size and
/// hash: those over 1024 bytes, then over 256, then over 64, until it fits.
/// Shorter ones stay, so a line of very many strings may still be longer.
pub fn event_line(mut v: Value) -> String {
    // autorewritten
    let mut text = line(&v);
    for max in [1024, 256, 64] {
        if text.len() <= EVENT_LINE_MAX {
            break;
        }
        v = shrink(v, max);
        text = line(&v);
    }
    text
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
    // autorewritten
    let names: Vec<&str> = stages.iter().map(|(name, _)| *name).collect();
    let mut counts = Obj::new();
    for (name, steps) in stages {
        counts.put(name, *steps);
    }
    let log = opts
        .commit
        .then(|| format!("{}/log/load.log", super::RUN_DIR));
    let source = Obj::new()
        .set("hostname", layout.str_at(&["host", "hostname"]))
        .set("generated", layout.str_at(&["generated"]));
    event("start")
        .set("format", "bko-holt-events")
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("generated", crate::timestamp())
        .set("pid", std::process::id())
        .set("commit", opts.commit)
        .set("dry_run", dry_run())
        .set("stages", names)
        .set("stage_commands", counts)
        .set("plan_sha256", plan_sha256)
        .set("log", log)
        .set("layout", source)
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
    // autorewritten
    let archiver = part.map(|(part, parts)| Obj::new().set("part", part).set("parts", parts));
    event("cmd")
        .set("stage", stage)
        .set("n", n)
        .set("of", of)
        .set("kind", kind(c))
        .set("argv", argv_json(c))
        .set("env", env_of(c))
        .set("why", c.why.as_deref())
        .set("path", c.write.as_deref())
        .set("dev", checked_dev(c))
        .set("stdin_bytes", c.stdin.as_deref().map(str::len))
        .set("private", c.private)
        .set("archiver", archiver)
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

/// The longest line of standard error in a `failed` event's `tail`, in bytes.
const TAIL_LINE_MAX: usize = 4 << 10;

/// The `failed` event: CODE in STAGE at step N, which is C; TEXT the failure
/// as text mode's standard error words it, LOG the log's path.  A failure of
/// the run's own (a lock, a write after the steps) has no N and no C: then
/// `program` and `argv` are null.
pub fn failed_event(
    stage: Option<&str>,
    n: Option<usize>,
    code: super::codes::FailureCode,
    c: Option<&Cmd>,
    facts: &FailFacts,
    text: &str,
    log: Option<&str>,
) -> Obj {
    // autorewritten
    let tail = facts.tail.iter().map(|l| clipped(l, TAIL_LINE_MAX));
    event("failed")
        .set("stage", stage)
        .set("n", n)
        .set("code", code.as_str())
        .set("program", c.and_then(program_of))
        .set("argv", c.map(argv_json))
        .set("status", facts.status)
        .set("signal", facts.signal)
        .set("text", clipped(text, EVENT_TEXT_MAX))
        .set("tail", tail.collect::<Vec<_>>())
        .set("log", log)
}

/// The program step C runs, by its file name; None for a step that runs
/// nothing.  Past a leading `chroot DIR` and `env NAME=VALUE...` (`chroot
/// /mnt/bko-target grub-install ...` is grub-install's), and past `sh -c
/// GRUB_KEEP_FALLBACK sh`, which runs grub-install as its arguments say;
/// vgcfgrestore's behind its look at the mappings (load/vgname.rs) is
/// vgcfgrestore's.
pub fn program_of(c: &Cmd) -> Option<String> {
    // autorewritten
    if let Some(argv) = super::vgname::vgcfgrestore_of(c) {
        return argv.first().cloned();
    }
    let mut argv = c.argv.as_slice();
    while let [program, args @ ..] = argv {
        argv = match file_name(program) {
            "chroot" => args.get(1..).unwrap_or_default(),
            "env" => {
                let is_setting = |a: &&String| a.contains('=') && !a.starts_with('-');
                &args[args.iter().take_while(is_setting).count()..]
            }
            "sh" if args.get(1).map(String::as_str) == Some(GRUB_KEEP_FALLBACK) => {
                args.get(3..).unwrap_or_default()
            }
            name => return Some(name.to_string()),
        };
    }
    // Nothing behind them: the first is the program.
    c.argv.first().map(|a| file_name(a).to_string())
}

/// The last part of PATH, a program's.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The `end` event, the last.  LACKING: how many btrfs snapshots the restored
/// system lacks (`snapshots_missing`, there only when it lacks any).
pub fn end_event(exit: u8, stopped: bool, secs: f64, lacking: usize) -> Value {
    event("end")
        .set("exit", exit)
        .set("stopped", stopped)
        .set("secs", secs)
        .set_some("snapshots_missing", (lacking > 0).then_some(lacking))
        .build()
}

/// Seconds as the events give them: to the hundredth.
pub fn secs(d: std::time::Duration) -> f64 {
    (d.as_secs_f64() * 100.0).round() / 100.0
}

/// LINE without its terminal colour codes (ESC [ ... final byte), and without
/// any other ESC.
pub fn strip_ansi(line: &str) -> String {
    // autorewritten
    let mut out = String::with_capacity(line.len());
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if rest.next_if_eq(&'[').is_some() {
            // Up to the final byte, that one too.
            rest.by_ref().find(|c| ('@'..='~').contains(c));
        }
    }
    out
}

/// What one of rustic-bko's `--json-progress` lines on its standard output
/// says: (bytes done, total bytes, seconds elapsed), each null where it
/// doesn't say; None for any other line (its text output, a line that
/// isn't JSON or isn't a status).
pub fn archiver_status(line: &str) -> Option<(Option<u64>, Option<u64>, Option<u64>)> {
    // autorewritten
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let v = crate::json::parse(line).ok()?;
    (v.get_str("message_type") == Some("status")).then(|| {
        (
            v.get_u64("bytes_done"),
            v.get_u64("total_bytes"),
            v.get_u64("seconds_elapsed"),
        )
    })
}

/// One of the archiver's warning lines on its standard error, colour codes
/// stripped: (its text, after `[WARN] `, and the item a restore's names,
/// `[WARN] restore PATH: ...`'s PATH).  None for any other line.
pub fn archiver_warning(line: &str) -> Option<(String, Option<String>)> {
    let line = strip_ansi(line);
    let (_, text) = line.split_once("[WARN] ")?;
    let text = text.trim_end();
    let item = text
        .strip_prefix("restore ")
        .and_then(|rest| rest.split_once(": "))
        .map(|(path, _)| path.to_string());
    Some((text.to_string(), item))
}

#[cfg(test)]
mod tests {
    use super::super::codes::{FailureCode, ProblemCode};
    use super::super::fit::{self, By, DataFit, DiskFit, Fit, LvFit, PartFit};
    use super::super::layout::sample;
    use super::super::plan::{self, JsonFacts};
    use super::super::{Parsed, RUN_DIR, Stage, parse_args, status};
    use super::*;
    use crate::bytes::sha256_hex;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::ffi::OsStr;
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, ChildStdout, Command, Stdio};

    // ---- helpers -----------------------------------------------------------

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    fn parsed(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{}: {text}", e.message))
    }

    /// GOT is WANT, a JSON text (its white space aside): every key, in this
    /// order, and null told from absent.
    #[track_caller]
    fn assert_json(got: impl Into<Value>, want: &str) {
        assert_eq!(got.into().compact(), parsed(want).compact());
    }

    /// The strings of V's list at PATH.
    fn list<'a>(v: &'a Value, path: &[&str]) -> Vec<&'a str> {
        v.arr_at(path).iter().filter_map(Value::as_str).collect()
    }

    /// The first of V's list at LIST whose KEY is IS.
    #[track_caller]
    fn entry<'a>(v: &'a Value, list: &str, key: &str, is: &str) -> &'a Value {
        let mut all = v.arr_at(&[list]).iter();
        all.find(|x| x.get_str(key) == Some(is))
            .unwrap_or_else(|| panic!("no {list} with {key} {is}"))
    }

    fn keys_of(v: &Value) -> Vec<&str> {
        let kv = v.as_object().unwrap();
        kv.iter().map(|(k, _)| k.as_str()).collect()
    }

    /// The codes of a plan document's problems.
    fn codes(doc: &Value) -> Vec<&str> {
        let problems = doc.arr_at(&["problems"]).iter();
        problems.filter_map(|p| p.get_str("code")).collect()
    }

    fn layout(text: &str) -> Layout {
        Layout::from_json(parsed(text)).unwrap()
    }

    /// The layout of a Debian dump whose `storage` is STORAGE.
    fn debian(storage: &str) -> Layout {
        layout(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {storage}}}"#
        ))
    }

    /// The recorded dump NAME.
    fn corpus(name: &str) -> Value {
        let at = env!("CARGO_MANIFEST_DIR");
        parsed(&std::fs::read_to_string(format!("{at}/tests/corpus/{name}/src.json")).unwrap())
    }

    /// Adds NEW, a JSON text, to V's list at PATH.
    fn add(v: &mut Value, path: &[&str], new: &str) {
        let list = v.at_mut(path).and_then(Value::as_array_mut);
        list.unwrap().push(parsed(new));
    }

    /// load's options for `l.json` and ARGS.
    fn options(args: &[&str]) -> Options {
        match parse_args(&strings(&[&["l.json"], args].concat())) {
            Ok(Parsed::Run(o)) => o,
            _ => panic!("{args:?}"),
        }
    }

    /// A rescue system: vdb blank and 16 GiB (the sample's size), its udev
    /// by-id link and serial; vdc 8 GiB with an ext4 on it; sda the stick;
    /// every tool, and `BackOtter`'s rustic-bko.
    struct Rescue {
        tree: Tree,
        sys: Sys,
    }

    impl Rescue {
        fn new(tag: &str) -> Self {
            // autorewritten
            const TOOLS: &str = "wipefs dd sfdisk udevadm mke2fs tune2fs mkswap mkfs.btrfs btrfs \
                mkdir mount umount chroot cp sh bash cryptsetup grub-install update-grub rustic-bko";
            let tree = Tree::new(tag);
            tree.disk("vdb", "253:16", &[], 512)
                .file("/sys/block/vdb/size", "33554432\n")
                .file(
                    "/run/udev/data/b253:16",
                    "S:disk/by-id/virtio-SER1\nE:ID_SERIAL_SHORT=SER1\n",
                );
            let ext4 = crate::probe::ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "photos");
            tree.disk("vdc", "253:32", &[], 512)
                .file("/sys/block/vdc/size", "16777216\n")
                .file("/dev/vdc", &ext4);
            tree.disk("sda", "8:0", &[], 512)
                .file("/sys/block/sda/size", "30000000\n")
                .partition("sda", "sda3", "8:3", 3, 2048, 65536, &[])
                .file(
                    "/run/udev/data/b8:3",
                    "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=BACKOTTER\n",
                );
            tree.file("/proc/self/mountinfo", "")
                .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
            for tool in TOOLS.split_whitespace() {
                tree.file(&format!("/usr/sbin/{tool}"), "");
            }
            tree.bko_holt();
            let rustic = (
                "/usr/sbin/rustic-bko --version",
                "rustic 0.12.0+backotter.4\n",
            );
            let runner = FakeRunner::default().with(rustic.0, rustic.1);
            let sys = Sys::new(tree.root(), Box::new(runner), true);
            Self { tree, sys }
        }

        /// `load::run` of LAYOUT with ARGS, --json among them: its exit, its
        /// document and its standard error.
        fn run(&self, layout: &str, args: &[&str]) -> (u8, Value, String) {
            let (code, out, err) = crate::load::run(&options(args), layout, &self.sys);
            assert!(
                out.ends_with('\n') && out.matches('\n').count() == 1,
                "not one line: {out}"
            );
            (code, parsed(&out), err)
        }

        /// The document of LAYOUT with ARGS, a line of them, and --json.
        fn doc(&self, layout: &str, args: &str) -> Value {
            let mut args: Vec<&str> = args.split_whitespace().collect();
            args.push("--json");
            self.run(layout, &args).1
        }

        /// What `load::run` checks for the document of LAYOUT with ARGS.
        fn check(&self, layout: &Layout, args: &str) -> (Options, Planned) {
            let opts = options(&args.split_whitespace().collect::<Vec<_>>());
            let planned = plan::check(layout, &opts, &self.sys);
            (opts, planned)
        }

        /// The document of LAYOUT with P, what a check with OPTS found.
        fn doc_of(&self, layout: &Layout, opts: &Options, p: &Planned) -> Value {
            parsed(&plan_doc(layout, opts, &self.sys, "", p, 0, ""))
        }

        fn mode(&self, path: &str, mode: u32) {
            std::fs::set_permissions(self.tree.p(path), std::fs::Permissions::from_mode(mode))
                .unwrap();
        }

        /// /k/NAME holding TEXT, as private as --json wants a key file.
        fn key_file(&self, name: &str, text: &str) {
            let path = format!("/k/{name}");
            self.tree.file(&path, text);
            self.mode("/k", 0o700);
            self.mode(&path, 0o600);
        }
    }

    /// The sample's own partition table, as found on the source's disk.
    fn own_table() -> Vec<u8> {
        // autorewritten
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4c_u32.to_le_bytes());
        for (slot, start, sectors) in [
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ] {
            crate::parttable::build::mbr_entry(&mut table, slot, 0, 0x83, start, sectors);
        }
        table
    }

    // ---- the protocol ------------------------------------------------------

    #[test]
    fn what_turns_the_dry_run_lock_on() {
        // autorewritten
        let value = |v: &[u8]| no_commit_value(Some(OsStr::from_bytes(v)));
        assert_eq!(no_commit_value(None), None);
        for off in ["", "0"] {
            assert_eq!(value(off.as_bytes()), None, "{off:?}");
        }
        for on in ["1", "yes", "true", "00", " 0", "0 ", "no", "false"] {
            assert_eq!(value(on.as_bytes()).as_deref(), Some(on));
        }
        assert_eq!(value(b"a\xff").as_deref(), Some("a\u{fffd}"));
        // This process's own.
        let own = std::env::var_os("BKO_HOLT_NO_COMMIT");
        assert_eq!(no_commit(), no_commit_value(own.as_deref()));
        assert_eq!(dry_run(), no_commit().is_some());
    }

    #[test]
    fn what_the_lock_says() {
        // autorewritten
        assert_eq!(
            no_commit_refusal("yes"),
            "bko-holt load: BKO_HOLT_NO_COMMIT=yes is set (a dry run), so --commit is refused; nothing was written to any disk"
        );
        assert_eq!(
            helper_refusal("raw-write"),
            "bko-holt raw-write: BKO_HOLT_NO_COMMIT is set (a dry run), so nothing is written"
        );
        assert_eq!(
            exists_refusal("stick", "/tmp/out"),
            "bko-holt stick: /tmp/out: BKO_HOLT_NO_COMMIT is set (a dry run), so only a new file is written, and this one is there already"
        );
    }

    /// --json, a schema that isn't written and the help are found in a flag's
    /// place only: not as --snapshot's or --map's value, nor after `--`.
    #[test]
    fn flags_in_a_flags_place_only() {
        // autorewritten
        const BAD: Option<&str> = Some("--json=2");
        for (args, json, bad_schema, help) in [
            ("", None, None, false),
            ("l.json --json", Some("--json"), None, false),
            ("--json=1 l.json --json", Some("--json=1"), None, false),
            ("--jsonx --JSON json --helpx", None, None, false),
            ("l.json --snapshot --json", None, None, false),
            (
                "l.json --snapshot --json --json",
                Some("--json"),
                None,
                false,
            ),
            ("l.json --map --json --frob", None, None, false),
            ("l.json --snapshot", None, None, false),
            ("--mapped --json", Some("--json"), None, false),
            // --map is --snapshot's value here, so --json isn't its.
            ("--snapshot --map --json", Some("--json"), None, false),
            ("--snapshot --json=2 --json", Some("--json"), None, false),
            ("--json --json=2 --json=3", Some("--json"), BAD, false),
            ("--json=2 --help", BAD, BAD, true),
            ("-h --json", Some("--json"), None, true),
            ("--snapshot --help --json", Some("--json"), None, false),
            ("--snapshot -- -h", None, None, true),
            ("-- --json=2 -h", None, None, false),
            ("--json -- --help --json=2", Some("--json"), None, false),
        ] {
            let args = strings(&args.split_whitespace().collect::<Vec<_>>());
            let flags = &["--snapshot", "--map"];
            assert_eq!(find_json_flag(&args, flags), json, "{args:?}");
            let bad_schema = bad_schema.map(|flag| check_schema(flag).unwrap_err());
            assert_eq!(schema_error(&args, flags), bad_schema, "{args:?}");
            assert_eq!(asks_for_help(&args, flags), help, "{args:?}");
        }
    }

    #[test]
    fn schemas() {
        // autorewritten
        for flag in ["--json", "--json=1"] {
            assert!(is_json_flag(flag));
            assert_eq!(check_schema(flag), Ok(()));
        }
        for flag in ["--json=2", "--json=0", "--json=", "--json=one", "--json=1x"] {
            assert!(is_json_flag(flag));
            let why = "this bko-holt writes schema 1 of its JSON documents only";
            assert_eq!(check_schema(flag), Err(format!("{flag}: {why}")));
        }
        assert!(!is_json_flag("--jsonx") && !is_json_flag("json"));
    }

    /// V, a document or an event, with NOW for the time it was made at.
    #[track_caller]
    fn made_now(mut v: Value) -> Value {
        let made = v.get_str("generated").unwrap();
        let shape = made.replace(|c: char| c.is_ascii_digit(), "0");
        assert_eq!(shape, "0000-00-00T00:00:00Z", "{made}");
        v.put("generated", "NOW");
        v
    }

    /// LINE, a whole document, made NOW.
    #[track_caller]
    fn document(line: &str) -> Value {
        assert!(
            line.ends_with('\n') && line.matches('\n').count() == 1,
            "{line}"
        );
        made_now(parsed(line))
    }

    #[test]
    fn error_document() {
        // autorewritten
        let text = " bko-holt load: what is \"--frob\" \n\n";
        assert_json(
            document(&error_doc(2, ErrorCode::BadArgs, text)),
            &format!(
                r#"{{"format": "bko-holt-error", "schema": 1, "version": "{}", "generated": "NOW", "dry_run": {},
                    "exit": 2, "code": "bad_args", "text": " bko-holt load: what is \"--frob\" "}}"#,
                env!("CARGO_PKG_VERSION"),
                dry_run()
            ),
        );
        assert_eq!(
            ErrorCode::ALL.map(ErrorCode::as_str).join(" "),
            "bad_args no_commit layout_unreadable layout_not_json layout_refused arch_mismatch \
             schema_unknown json_not_here out_unsafe config_not_ok no_such_machine two_machines \
             machine_not_ok no_layout copy_failed header_fetch_failed header_mismatch \
             no_system_json system_fetch_failed system_refused not_root boot_write_failed \
             boot_env_unread"
        );
    }

    /// `documents` has only what this bko-holt writes: a reader that needs a
    /// plan stops before its first plan (J2).  `dump_schemas` are those load
    /// reads, which marker.py copies into the stick's marker (open question 11).
    #[test]
    fn api_document() {
        // autorewritten
        let (version, dry_run) = (env!("CARGO_PKG_VERSION"), dry_run());
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        let dump_schema = super::super::layout::SCHEMA;
        let features = Value::from(FEATURES.to_vec()).compact();
        let want = format!(
            r#"{{"format": "bko-holt-api", "schema": 1, "version": "{version}", "generated": "NOW", "dry_run": {dry_run},
                "documents": {{"plan": [1], "status": [1], "events": [1], "stick": [1], "recovery": [1], "stick_copy": [1],
                               "luks_headers": [1], "snapshot_layout": [1], "source": [1], "stick_boot": [1], "error": [1]}},
                "dump_schemas": [{dump_schema}], "features": {features}, "platform": {{"os": "{os}", "arch": "{arch}"}},
                "run_dir": "{RUN_DIR}", "no_commit": {dry_run}}}"#
        );
        assert_json(document(&api_doc()), &want);
    }

    /// What this bko-holt says that it has, whole.  Load takes each flag that
    /// bko-rescue passes and an older bko-holt refuses (open question 50): a
    /// value flag, so `--json`'s first pass skips its value.
    #[test]
    fn the_flag_features_are_listed_and_taken() {
        // autorewritten
        assert_eq!(
            FEATURES.join(" "),
            "no_commit_env stop progress candidates sizes stick recovery_words stick_copy luks_headers \
             snapshot_layout open_stage fit_per_disk fit_fill_lv layouts_since stick_boot_default \
             only_disk wipe_secret ssh_key repo_file loop_mounts snapshots_stage"
        );
        for flag in ["--only-disk", "--wipe-secret", "--ssh-key", "--repo-file"] {
            assert!(crate::load::VALUE_FLAGS.contains(&flag), "{flag}");
        }
    }

    /// In the environment of `child`'s process: what becomes of it.
    const CHILD: &str = "BKO_JSONOUT_TEST_CHILD";

    /// Not a test by itself: with CHILD set, what a process says of the lock,
    /// once its standard input ends.  Then it is KILLED, with nothing more
    /// written out; or it exits, with 7 if it knows that some of it was lost.
    #[test]
    fn child() {
        // autorewritten
        let Some(end) = std::env::var_os(CHILD) else {
            return;
        };
        println!("START");
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        let l = layout(&sample::bios_mbr());
        let start = start_event(&l, &options(&["--commit"]), &[], None);
        write_stdout(&format!("{:?}\n", no_commit()));
        write_stdout(&error_doc(1, ErrorCode::NoCommit, ""));
        write_stdout(&api_doc());
        write_stdout(&event_line(start));
        if end == "KILLED" {
            write_stdout("the end, without a newline");
            let kill = Command::new("sh").args(["-c", "kill -9 $PPID"]).status();
            panic!("still here: {kill:?}");
        }
        std::process::exit(if crate::print::lost().is_some() { 7 } else { 0 });
    }

    /// `child`'s process, under the lock, once it has begun; and its standard
    /// output from there on.
    fn child_until(end: &str) -> (Child, BufReader<ChildStdout>) {
        // autorewritten
        let (_, module) = module_path!().split_once("::").unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([&format!("{module}::child"), "--exact", "--nocapture"])
            .env(CHILD, end)
            .env(NO_COMMIT_VAR, OsStr::from_bytes(b"a\xff"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.ends_with("START\n") {
            line.clear();
            assert_ne!(said.read_line(&mut line).unwrap(), 0, "it never began");
        }
        (child, said)
    }

    /// The lock is on by the environment alone, and each document says so.
    /// All of it is written at once.
    #[test]
    fn what_a_process_under_the_lock_writes() {
        // autorewritten
        let (mut child, mut said) = child_until("KILLED");
        drop(child.stdin.take());
        let mut text = String::new();
        said.read_to_string(&mut text).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9), "{text}");
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let [value, error, api, start, end] = lines[..] else {
            panic!("{text}")
        };
        assert_eq!(value, "Some(\"a\u{fffd}\")\n");
        for (doc, key) in [(error, "dry_run"), (api, "dry_run"), (api, "no_commit")] {
            assert_eq!(document(doc).get_bool(key), Some(true), "{key}: {doc}");
        }
        // Whether the run was asked to write is another matter.
        for key in ["commit", "dry_run"] {
            assert_eq!(document(start).get_bool(key), Some(true), "{key}: {start}");
        }
        assert_eq!(end, "the end, without a newline");
    }

    /// Nobody reads standard output any more: the run goes on to its end,
    /// which knows it.
    #[test]
    fn an_error_on_standard_output_is_kept() {
        let (mut child, said) = child_until("EXIT");
        drop(said);
        drop(child.stdin.take());
        assert_eq!(child.wait().unwrap().code(), Some(7));
    }

    /// A --json line hides what load.log and a bug report hide (audit P-7),
    /// wherever it is in the document: a repository URL's password, a mount's
    /// options, a secret's value, a recovery key.  It is still JSON.
    #[test]
    fn a_line_holds_no_secret() {
        // autorewritten
        let key = ["12345"; 8].join("-");
        for (text, shown) in [
            (
                "x rest:https://u:s3cret@h/r y",
                "x rest:https://u:REDACTED@h/r y",
            ),
            (
                "\"sftp://a:s3cret\\\"c@h/\" said",
                "\"sftp://a:REDACTED@h/\" said",
            ),
            (
                "cat > /t/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs username=u,pass=s3cret'1,uid=1 0 0\nEOF\n",
                "cat > /t/etc/fstab <<'EOF'\n//nas/s /mnt/a cifs <mount-options> 0 0\nEOF\n",
            ),
            ("password=my s3cret phrase", "password=<password>"),
            (key.as_str(), "<recovery-key>"),
            // None in it: as it is.
            (
                "mkfs.ext4 -L \"root\"\t/dev/sdq2",
                "mkfs.ext4 -L \"root\"\t/dev/sdq2",
            ),
        ] {
            let doc = |text: &str| {
                Obj::new()
                    .set("a", vec![Obj::new().set("text", text)])
                    .build()
            };
            assert_eq!(line(&doc(text)), doc(shown).compact() + "\n");
        }
        let argv = Obj::new().set("argv", vec!["--secret", "s3cret"]).build();
        assert!(!line(&argv).contains("s3cret"), "{}", line(&argv));
        // A mount as the dump has it.
        let mount = |options| {
            let spec = Obj::new().set("spec", "//nas/s").set("file", "/mnt/a");
            spec.set("type", "cifs").set("options", options).build()
        };
        let shown = mount("<mount-options>").compact() + "\n";
        assert_eq!(line(&mount("credentials=/root/nas")), shown);
    }

    // ---- a step ------------------------------------------------------------

    /// A command as a stage has it, with all a step may say.
    fn full_step() -> Cmd {
        let mut c = Cmd::new(&["chroot", "/t", "sh", "-c", "cat"]).why("so");
        c.env = vec![("B".into(), "2".into()), ("A".into(), String::new())];
        c.stdin = Some("né".into());
        c.archiver = true;
        c
    }

    #[test]
    fn a_step_in_the_document() {
        // autorewritten
        let hash = sha256_hex("né".as_bytes());
        assert_json(
            cmd_json(&full_step()),
            &format!(
                r#"{{"kind": "run", "argv": ["chroot", "/t", "sh", "-c", "cat"], "env": [["LC_ALL", "C"], ["B", "2"], ["A", ""]],
                    "why": "so", "path": null, "dev": null, "stdin": "né", "stdin_bytes": 3, "stdin_sha256": "{hash}",
                    "private": false, "archiver": true}}"#
            ),
        );
        // Those load makes itself have no environment.
        let rest = r#""stdin": null, "stdin_bytes": null, "stdin_sha256": null, "private": false, "archiver": false}"#;
        let mut check = Cmd::read_back("/dev/vdb1", &Value::Null);
        check.env = vec![("B".into(), "2".into())];
        assert_json(
            cmd_json(&check),
            &format!(
                r#"{{"kind": "check", "argv": [], "env": [], "why": null, "path": null, "dev": "/dev/vdb1", {rest}"#
            ),
        );
        assert_json(
            cmd_json(&Cmd::note("look")),
            &format!(
                r#"{{"kind": "note", "argv": [], "env": [], "why": "look", "path": null, "dev": null, {rest}"#
            ),
        );
        // A check whatever else it has, and a note without a word.
        check.write = Some("/t/f".into());
        assert_eq!((kind(&check), kind(&Cmd::default())), ("check", "note"));
    }

    /// A private write's text is in neither the plan's stages nor its text.
    #[test]
    fn private_writes_are_not_shown() {
        // autorewritten
        const TEXT: &str = "password=hunter2\nimage=/vmlinuz\n";
        let open = Cmd::write_file("/t/lilo.conf", TEXT.to_string());
        let shown = cmd_json(&open);
        assert_eq!(
            (shown.get_str("kind"), shown.get_str("stdin")),
            (Some("write"), Some(TEXT))
        );
        let mut private = open.private();
        private.archiver = true;
        assert_json(
            cmd_json(&private),
            &format!(
                r#"{{"kind": "write", "argv": [], "env": [], "why": null, "path": "/t/lilo.conf", "dev": null, "stdin": null,
                    "stdin_bytes": 32, "stdin_sha256": "{}", "private": true, "archiver": true}}"#,
                sha256_hex(TEXT.as_bytes())
            ),
        );
        assert!(private.shell().contains("hunter2"));
        assert_eq!(
            private.shell_elided(),
            "cat > /t/lilo.conf <<'EOF'\n# (32 bytes, private: not shown)\nEOF\n"
        );
        // Any other step is shell()'s.
        let other = Cmd::new(&["mkdir", "-p", "/x"]);
        assert_eq!(other.shell_elided(), other.shell());
    }

    // ---- the plan's hash ---------------------------------------------------

    /// The hash is of this text, whatever wrote it: a bko-holt that hashes
    /// another takes every plan reviewed with this one for a changed one.
    #[test]
    fn what_the_plan_hash_is_over() {
        // autorewritten
        let on = Rescue::new("json-hash-text");
        on.tree
            .file("/sys/block/vdb/device/serial", " K1\n")
            .file("/sys/block/vdb/device/wwid", "naa.5\n")
            // The driver's come before the block device's own, the only ones
            // that virtio (a serial) and some NVMe (a WWID) have.
            .file("/sys/block/vdb/serial", "V1\n")
            .file("/sys/block/vdb/wwid", "eui.1\n")
            .file("/sys/block/vdc/serial", " V2\n")
            .file("/sys/block/vdc/wwid", "eui.2\n")
            // (udev's word for sda isn't the kernel's.)
            .file("/run/udev/data/b8:0", "E:ID_SERIAL_SHORT=SER3\n");
        let l = layout(&sample::bios_mbr());
        let (_, mut p) = on.check(&l, "--map vda=vdb");
        let mut kept = Cmd::new(&["header-back", "/here/vda3.hdr"]);
        kept.planned_argv = Some(strings(&["header-back", "SHA"]));
        kept.password_at = Some(1);
        let check = Cmd::read_back("/dev/vdb1", &Value::Null);
        let write = Cmd::write_file("/t/f", "x".into()).private().why("why");
        p.built.stages = vec![
            (Stage::Format, vec![full_step(), kept]),
            (Stage::Boot, vec![check, write]),
        ];
        p.mapping.pairs.push(("vdy".into(), "gone".into()));
        p.mapping.pairs.push(("vdz".into(), "vdc".into()));
        p.mapping.pairs.push(("vdx".into(), "sda".into()));
        let text = format!(
            r#"{{"stages": [
                {{"stage": "format", "commands": [
                    {{"kind": "run", "argv": ["chroot", "/t", "sh", "-c", "cat"], "env": [["LC_ALL", "C"], ["B", "2"], ["A", ""]],
                      "path": null, "dev": null, "stdin_sha256": "{}"}},
                    {{"kind": "run", "argv": ["header-back", "SHA"], "env": [["LC_ALL", "C"]], "path": null, "dev": null, "stdin_sha256": null}}]}},
                {{"stage": "boot", "commands": [
                    {{"kind": "check", "argv": [], "env": [], "path": null, "dev": "/dev/vdb1", "stdin_sha256": null}},
                    {{"kind": "write", "argv": [], "env": [], "path": "/t/f", "dev": null, "stdin_sha256": "{}"}}]}}],
              "targets": [
                {{"source": "vda", "node": "vdb", "by_id": "/dev/disk/by-id/virtio-SER1", "size_bytes": 17179869184, "serial": "K1", "wwid": "naa.5"}},
                {{"source": "vdz", "node": "vdc", "by_id": null, "size_bytes": 8589934592, "serial": "V2", "wwid": "eui.2"}},
                {{"source": "vdx", "node": "sda", "by_id": null, "size_bytes": 15360000000, "serial": "", "wwid": ""}}]}}"#,
            sha256_hex("né".as_bytes()),
            sha256_hex(b"x")
        );
        assert_eq!(
            plan_sha256(&p.built, &p.mapping, &p.system, &on.sys),
            sha256_hex(parsed(&text).compact().as_bytes())
        );
    }

    /// A disk swapped for one of the same size, under the same name and with
    /// no by-id link, that only the block device's own serial or WWID tells
    /// apart (a virtio disk's, an NVMe namespace's): `plan_changed`.
    #[test]
    fn plan_hash_of_a_swapped_disk_without_a_link() {
        let on = Rescue::new("json-hash-swapped");
        on.tree.file("/run/udev/data/b253:16", "");
        let dump = sample::bios_mbr();
        let args = "--map vda=vdb --repo /srv/r";
        for number in ["serial", "wwid"] {
            let number = format!("/sys/block/vdb/{number}");
            on.tree.file(&number, "ONE\n");
            let doc = on.doc(&dump, args);
            let reviewed = doc.get_str("plan_sha256").unwrap();
            let expecting = format!("{args} --expect-plan {reviewed}");
            let is_refused = || codes(&on.doc(&dump, &expecting)).contains(&"plan_changed");
            assert!(!is_refused(), "{number}");
            on.tree.file(&number, "OTHER\n");
            assert!(is_refused(), "{number}");
        }
    }

    /// The hash binds the run to what was reviewed (J20): the same for the
    /// same plan; another for another target size or serial, and then
    /// --expect-plan with the old one is `plan_changed`.
    #[test]
    fn plan_hash() {
        // autorewritten
        let on = Rescue::new("json-plan-hash");
        let dump = sample::bios_mbr();
        let args = "--map vda=vdb --repo /srv/r";
        let hash = || {
            on.doc(&dump, args)
                .get_str("plan_sha256")
                .unwrap()
                .to_string()
        };
        let first = hash();
        let expecting = format!("{args} --expect-plan {first}");
        assert!(!codes(&on.doc(&dump, &expecting)).contains(&"plan_changed"));
        // The disk swapped for one of another size.
        on.tree.file("/sys/block/vdb/size", "33554440\n");
        let doc = on.doc(&dump, &expecting);
        let changed = entry(&doc, "problems", "code", "plan_changed");
        assert_eq!(changed.get_str("expected"), Some(first.as_str()));
        assert_eq!(changed.get_str("got"), doc.get_str("plan_sha256"));
        // And for one with another kernel serial.
        on.tree.file("/sys/block/vdb/device/serial", "OTHER\n");
        assert_ne!(Some(hash().as_str()), changed.get_str("got"));
        // A malformed one, or one without --json, is a bad argument.
        let refusal = |args: &[&str]| parse_args(&strings(args)).unwrap_err();
        assert!(
            refusal(&["l", "--json", "--expect-plan", "abc"]).contains("64 lower-case hex digits")
        );
        assert!(refusal(&["l", "--expect-plan", &first]).contains("is for --json runs"));
    }

    // ---- this machine and the source ---------------------------------------

    #[test]
    fn how_this_machine_booted() {
        // autorewritten
        const EFI: &str = "/sys/firmware/efi";
        const VARIABLES: &str = "/sys/firmware/efi/efivars";
        const BOOT_ORDER: &str = "/sys/firmware/efi/efivars/BootOrder";
        let mounted = |fstype: &str, options: &str| {
            format!(
                "22 1 0:20 / /sys rw - sysfs sysfs rw\n30 22 0:27 / {VARIABLES} {options} shared:9 - {fstype} {fstype} rw\n"
            )
        };
        let efivarfs = |options: &str| mounted("efivarfs", options);
        let l = layout(&sample::bios_mbr());
        for (there, mountinfo, boot_mode, efivars) in [
            ("", String::new(), "bios", false),
            ("", efivarfs("rw"), "bios", true),
            (EFI, String::new(), "uefi", false),
            (VARIABLES, String::new(), "uefi", false),
            (BOOT_ORDER, String::new(), "uefi", true),
            (BOOT_ORDER, efivarfs("ro,nosuid"), "uefi", false),
            (BOOT_ORDER, efivarfs("nosuid,ro,rwx"), "uefi", false),
            (VARIABLES, efivarfs("nosuid,rw"), "uefi", true),
            (VARIABLES, mounted("efifs", "rw"), "uefi", false),
            // Mounted twice: the first counts.
            (VARIABLES, efivarfs("ro") + &efivarfs("rw"), "uefi", false),
        ] {
            let tree = Tree::new("json-here");
            if there == BOOT_ORDER {
                tree.file(there, "");
            } else if !there.is_empty() {
                tree.dir(there);
            }
            tree.file("/proc/self/mountinfo", &mountinfo);
            let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
            assert_eq!(
                (boot_mode_here(&sys), efivars_here(&sys)),
                (Some(boot_mode), Some(efivars)),
                "{there} {mountinfo}"
            );
            let here = here_json(&l, &sys);
            assert_eq!(here.get_str("boot_mode"), Some(boot_mode));
            assert_eq!(here.get_bool("efivars"), Some(efivars));
        }
    }

    /// Whether this is the source machine goes by the DMI UUID, case aside.
    #[test]
    fn this_machine() {
        // autorewritten
        let source = |uuid: &str| {
            let host = format!(r#""host": {{"dmi": {{"product_uuid": {uuid}}}, "#);
            layout(&sample::bios_mbr().replace(r#""host": {"#, &host))
        };
        for (theirs, ours, uuid, same) in [
            (r#""4C4C-aa""#, "4c4c-AA\n", r#""4c4c-AA""#, true),
            (r#""4C4C-aa""#, "4c4c-ab\n", r#""4c4c-ab""#, false),
            ("null", "4c4c\n", r#""4c4c""#, false),
            (r#""4c4c""#, "\n", "null", false),
            ("null", "", "null", false),
        ] {
            let tree = Tree::new("json-same");
            tree.file("/sys/class/dmi/id/product_uuid", ours);
            let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), same);
            assert_json(
                here_json(&source(theirs), &sys),
                &format!(
                    r#"{{"dmi_uuid": {uuid}, "boot_mode": "bios", "efivars": false, "arch": "{}", "privileged": {same}, "same_machine": {same}}}"#,
                    std::env::consts::ARCH
                ),
            );
        }
    }

    #[test]
    fn the_source() {
        // autorewritten
        assert_json(
            source_json(&layout(&sample::bios_mbr())),
            r#"{"hostname": "deb13", "os": {"id": "debian", "version_id": "13", "name": "debian 13"}, "family": "linux", "arch": null,
                "boot_mode": "bios", "loader": "grub", "generated": null, "dmi_uuid": null, "reformat_possible": true}"#,
        );
        assert_json(
            source_json(&Layout::from_json(corpus("freebsd15-mirror")).unwrap()),
            r#"{"hostname": "host-1", "os": {"id": "freebsd", "version_id": "15.1", "name": "FreeBSD 15.1-RELEASE"}, "family": "freebsd", "arch": "x86_64",
                "boot_mode": "bios", "loader": "freebsd", "generated": "2026-11-08T02:51:26Z", "dmi_uuid": null, "reformat_possible": false}"#,
        );
        // How it booted, by `firmware.mode`, else the loader's.
        for (mode, loader, boot_mode) in [
            (r#""uefi""#, r#""bios""#, "uefi"),
            (r#""bios""#, r#""uefi""#, "uefi"),
            (r#""bios""#, r#""unknown""#, "bios"),
            (r#""unknown""#, r#""uefi""#, "unknown"),
            ("null", r#""unknown""#, "unknown"),
            ("null", r#""uefi""#, "uefi"),
            ("null", "null", "bios"),
        ] {
            let text = format!(
                r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13", "architecture": "arm64"}}, "storage": {{}},
                    "firmware": {{"mode": {mode}}}, "boot": {{"loader": {{"firmware": {loader}}}}}}}"#
            );
            let source = source_json(&layout(&text));
            assert_eq!(
                source.get_str("boot_mode"),
                Some(boot_mode),
                "{mode} {loader}"
            );
            assert_eq!(source.get_str("arch"), Some("arm64"));
        }
        // The machine as uname has it goes before the system's own name for it.
        let mut v = parsed(&sample::bios_mbr());
        v.at_mut(&["os"]).unwrap().put("machine", "aarch64");
        v.at_mut(&["os"]).unwrap().put("architecture", "arm64");
        let dmi = Obj::new().set("product_uuid", "4C4C-aa");
        v.at_mut(&["host"]).unwrap().put("dmi", dmi.build());
        let source = source_json(&Layout::from_json(v).unwrap());
        assert_eq!(source.get_str("arch"), Some("aarch64"));
        assert_eq!(source.get_str("dmi_uuid"), Some("4C4C-aa"));
    }

    /// Not off Linux, nor where the system's own tools name its filesystems;
    /// but always for a layout --reformat has edited.  What it says of one
    /// mount is no matter.
    #[test]
    fn where_reformat_is_built() {
        // autorewritten
        for (name, possible) in [
            ("debian13", true),
            // (Its root can't be another type, for a reason of its own.)
            ("fedora44-raid", true),
            ("freebsd15", false),
            ("nixos2605", false),
            ("kinoite44", false),
        ] {
            let mut l = Layout::from_json(corpus(name)).unwrap();
            let says = |l: &Layout| source_json(l).get_bool("reformat_possible");
            assert_eq!(says(&l), Some(possible), "{name}");
            l.v.put("load_reformat", Value::Null);
            assert_eq!(says(&l), Some(true), "{name}");
        }
    }

    // ---- what a disk held --------------------------------------------------

    /// A mount is on every device under it: a mapping's slaves, an array's
    /// members, a softraid volume's chunks, and what a partition is on.
    #[test]
    fn the_mounts_on_a_device() {
        // autorewritten
        let l = debian(
            r#"{"disks": [{"name": "sda", "partitions": [{"name": "sda1"}, {"name": "sda2"}]}, {"name": "sdb"}],
                "md_arrays": [{"name": "md0", "slaves": ["sda1", "sdb"], "partitions": [{"name": "md0p1"}, {"name": "md0p2"}]}],
                "dm_devices": [{"name": "dm-0", "slaves": ["md0p1"]}],
                "softraid_volumes": [{"name": "sd1", "label_partitions": [{"name": "sd1a"}], "softraid": {"chunks": ["sda2", "sdc"]}}],
                "fstab": [
                    {"file": "/", "type": "ext4", "resolves_to": "dm-0"},
                    {"file": "/second", "type": "ext4", "resolves_to": "md0p2"},
                    {"file": "none", "type": "swap", "resolves_to": "sda2"},
                    {"file": "none", "type": "ext4", "resolves_to": "sda2"},
                    {"file": "/swapped", "type": "swap", "resolves_to": "sda2"},
                    {"file": "/unknown", "type": "ext4", "resolves_to": null},
                    {"type": "ext4", "resolves_to": "sda2"},
                    {"file": "/obsd", "type": "ffs", "resolves_to": "sd1a"},
                    {"file": "/b", "type": "ext4", "resolves_to": "sda2"},
                    {"file": "/a", "type": "ext4", "resolves_to": "sda2"},
                    {"file": "/b", "type": "ext4", "resolves_to": "sda2"},
                    {"file": "/other", "type": "ext4", "resolves_to": "sdz1"}]}"#,
        );
        for (devs, mounts) in [
            (&["sda1"][..], &["/", "/second"][..]),
            (&["sdb"], &["/", "/second"]),
            (&["md0"], &["/", "/second"]),
            (&["md0p1"], &["/"]),
            (&["dm-0"], &["/"]),
            (&["md0p2"], &["/second"]),
            (&["sd1"], &["/obsd"]),
            (&["sdc"], &["/obsd"]),
            (&["sda2"], &["/obsd", "/b", "/a"]),
            (&["sda2", "sdb"], &["/", "/second", "/obsd", "/b", "/a"]),
            (&["sda"], &[]),
            (&[], &[]),
        ] {
            assert_eq!(mounts_on(&l, &strings(devs)), mounts, "{devs:?}");
        }
    }

    /// A stack is looked under 64 devices deep, and one that is damaged, a
    /// device on itself, ends.
    #[test]
    fn a_stack_has_an_end() {
        // autorewritten
        let mapping = |n: u32, on: u32| format!(r#"{{"name": "dm-{n}", "slaves": ["dm-{on}"]}}"#);
        let on_first = |mappings: Vec<String>| {
            debian(&format!(
                r#"{{"disks": [], "dm_devices": [{}], "fstab": [{{"file": "/", "resolves_to": "dm-0"}}]}}"#,
                mappings.join(", ")
            ))
        };
        let deep = on_first((0..70).map(|n| mapping(n, n + 1)).collect());
        assert_eq!(mounts_on(&deep, &strings(&["dm-64"])), ["/"]);
        assert!(mounts_on(&deep, &strings(&["dm-65"])).is_empty());
        let round = on_first(vec![mapping(0, 1), mapping(1, 0)]);
        assert_eq!(stacked_on(&round, "dm-0"), ["dm-0", "dm-1"]);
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
        // autorewritten
        let all = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut dumps = 0;
        for at in std::fs::read_dir(all).unwrap().map(|e| e.unwrap().path()) {
            if !at.join("src.json").is_file() {
                continue;
            }
            dumps += 1;
            let name = at.file_name().unwrap().to_str().unwrap();
            let disks = held(corpus(name));
            assert!(
                disks.iter().any(|(_, _, system)| *system),
                "{name}: {disks:?}"
            );
            for (_, mounts, system) in &disks {
                assert!(*system || !mounts.is_empty(), "{name}: {disks:?}");
            }
        }
        assert!(dumps > 100, "{dumps}");
    }

    /// Where the root has no fstab line that leads to a partition of the disk: a
    /// ZFS mirror, the BSDs' labels, a system with no `/` on a disk.
    #[test]
    fn what_a_disk_held_without_an_fstab_line() {
        // autorewritten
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
            let all = held(corpus(name));
            assert_eq!(all.len(), disks, "{name}: {all:?}");
            for (disk, mounts, system) in all {
                let root = mounts.iter().any(|m| m == "/");
                assert!(system && root, "{name}: {disk} {mounts:?}");
            }
        }
        // No second views, and no `/`, which wasn't on the disk.
        let vda = (
            "vda".to_string(),
            strings(&["/persist", "/media/vda1"]),
            true,
        );
        assert_eq!(held(corpus("tinyhat64")), [vda]);
        let (_, mounts, system) = held(corpus("steamos3")).remove(0);
        assert!(system && mounts.iter().any(|m| m == "/home"), "{mounts:?}");
        assert!(!mounts.iter().any(|m| m == "/nix"), "{mounts:?}");
    }

    /// OpenBSD's encrypted root is on a softraid volume, whose chunk is on the
    /// disk.
    #[test]
    fn a_softraid_volumes_mounts_are_its_chunks_disks() {
        // autorewritten
        let mut v = corpus("openbsd8");
        let storage = v.at_mut(&["storage"]).unwrap();
        storage.put(
            "softraid_volumes",
            parsed(r#"[{"name": "sd1", "label_partitions": [{"name": "sd1a"}], "softraid": {"chunks": ["sd0a"]}}]"#),
        );
        storage.put("fstab", Value::Arr(vec![]));
        storage.put(
            "mounts",
            parsed(
                r#"[{"target": "/", "source": "/dev/sd1a", "device": "sd1a", "fstype": "ffs"}]"#,
            ),
        );
        assert_eq!(held(v), [("sd0".to_string(), strings(&["/"]), true)]);
    }

    /// Where the backup is the system's own tree, a data disk that it has only an
    /// image from, of a raw volume or of a raw partition, isn't the system's.
    #[test]
    fn a_raw_image_beside_an_own_tree_isnt_the_system() {
        // autorewritten
        let mut v = corpus("tinyhat64");
        for (list, new) in [
            (
                "disks",
                r#"{"name": "sdy", "size_bytes": 1000204886016, "content": {"type": "LVM2_member"}}"#,
            ),
            (
                "disks",
                r#"{"name": "sdz", "size_bytes": 1000204886016, "partition_table": {"type": "gpt"}, "partitions": [{"name": "sdz1"}]}"#,
            ),
            (
                "dm_devices",
                r#"{"name": "dm-9", "slaves": ["sdy"], "raw_volume": {"image": "/.bko-holt/raw/nas/blob.img"}}"#,
            ),
            (
                "backup_sources",
                r#"{"path": "/.bko-holt/raw/nas/blob.img", "device": "dm-9", "fstype": "raw"}"#,
            ),
            (
                "backup_sources",
                r#"{"path": "/.bko-holt/rawpart/x.img", "device": "sdz1", "fstype": "raw"}"#,
            ),
        ] {
            add(&mut v, &["storage", list], new);
        }
        let system: Vec<(String, bool)> = held(v).into_iter().map(|(d, _, s)| (d, s)).collect();
        let want = [("vda", true), ("sdy", false), ("sdz", false)];
        assert_eq!(system, want.map(|(d, s)| (d.to_string(), s)));
    }

    /// Elsewhere the system is where `/` was backed up from, though nothing
    /// says that it was mounted; not where an old copy of one is.
    #[test]
    fn the_system_is_where_the_root_was_backed_up_from() {
        // autorewritten
        let of = |path: &str| {
            let l = debian(&format!(
                r#"{{"disks": [{{"name": "sda", "content": {{"type": "ext4"}}}}, {{"name": "sdb", "content": {{"type": "zfs_member", "label": "old"}}}}],
                    "zfs": {{"pools_from_labels": [{{"name": "old", "pool_guid": "1", "state": 0, "member_devices": ["sdb"]}}],
                             "tools": {{"datasets": [{{"name": "old/ROOT", "mountpoint": "/", "canmount": "on"}}, {{"name": "old/srv", "mountpoint": "/srv"}}]}}}},
                    "backup_sources": [{{"path": "/"}}, {{"path": "{path}", "device": "sda", "fstype": "ext4"}}]}}"#
            ));
            [&l.disks[0], &l.disks[1]].map(|d| held_by(&l, d))
        };
        let old = (strings(&["/srv"]), false);
        assert_eq!(of("/"), [(vec![], true), old.clone()]);
        assert_eq!(of("/home"), [(vec![], false), old]);
    }

    /// A data disk is told from the system's: by what was mounted from it without
    /// an fstab line, and by its pool's datasets, but not by one that would be
    /// mounted where the system's own is (another machine's copy, received).
    /// Nor is a pool on a disk that is there only by its name, or as a spare.
    #[test]
    fn a_data_disk_isnt_the_system() {
        // autorewritten
        let mut v = corpus("proxmox9-mirror");
        for disk in ["sdw", "sdx", "sdy"] {
            let member = r#"{"type": "zfs_member", "label": "tank"}"#;
            let disk = format!(
                r#"{{"name": "{disk}", "size_bytes": 1000204886016, "content": {member}}}"#
            );
            add(&mut v, &["storage", "disks"], &disk);
        }
        let ext4 = r#"{"name": "sdz", "size_bytes": 1000204886016, "content": {"type": "ext4"}}"#;
        add(&mut v, &["storage", "disks"], ext4);
        for mount in [
            r#"{"target": "/media/photos", "source": "/dev/sdz", "device": "sdz", "fstype": "ext4"}"#,
            r#"{"target": "relative", "source": "/dev/sdz", "device": "sdz", "fstype": "ext4"}"#,
            r#"{"target": "/view", "source": "/dev/sdz", "device": "sdz", "fstype": "ext4", "alias_of": "/media/photos"}"#,
            r#"{"target": "/tank/seen", "source": "tank/seen", "device": null, "fstype": "zfs"}"#,
            r#"{"target": "/of-none", "source": null, "device": null, "fstype": "zfs"}"#,
        ] {
            add(&mut v, &["storage", "mounts"], mount);
        }
        for label in [
            r#"{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": ["sdy"]}"#,
            r#"{"name": "tank", "pool_guid": "78", "state": 1, "member_devices": ["sdx"]}"#,
            r#"{"name": null, "pool_guid": null, "state": 3, "member_devices": ["sdw"]}"#,
            r#"{"name": "pond", "pool_guid": "79", "state": 0, "member_devices": [null]}"#,
        ] {
            add(&mut v, &["storage", "zfs", "pools_from_labels"], label);
        }
        let pool = r#"{"name": "tank", "properties": {"guid": "77"}}"#;
        add(&mut v, &["storage", "zfs", "tools", "imported_pools"], pool);
        for (name, at, canmount) in [
            ("tank", "/tank", "on"),
            ("tank/again", "/tank", "on"),
            ("tank/copy/ROOT/pve-1", "/", "noauto"),
            ("tank/copy/data", "/var/lib/vz", "on"),
            ("tank/empty", "/tank/empty", "off"),
            ("tank/old", "legacy", "on"),
            ("tankard", "/tankard", "on"),
            ("pond", "/pond", "on"),
        ] {
            let dataset =
                format!(r#"{{"name": "{name}", "mountpoint": "{at}", "canmount": "{canmount}"}}"#);
            add(&mut v, &["storage", "zfs", "tools", "datasets"], &dataset);
        }
        let nameless = r#"{"name": null, "mountpoint": "/nameless", "canmount": "on"}"#;
        add(&mut v, &["storage", "zfs", "tools", "datasets"], nameless);
        let disks = held(v);
        assert!(disks[0].2 && disks[1].2, "{disks:?}");
        let data = [
            ("sdw", &[][..]),
            ("sdx", &[]),
            ("sdy", &["/tank/seen", "/tank"]),
            ("sdz", &["/media/photos"]),
        ];
        assert_eq!(
            disks[2..],
            data.map(|(d, at)| (d.to_string(), strings(at), false))
        );
    }

    // ---- the keys and the tokens -------------------------------------------

    /// One row of `keys` for each group and kind of key, in the order asked;
    /// what its containers say, once.
    #[test]
    fn keys_are_asked_in_groups() {
        // autorewritten
        let on = Rescue::new("json-groups");
        let l = layout(&sample::bios_mbr());
        let (opts, mut p) = on.check(&l, "--map vda=vdb");
        assert_json(keys_json(&l, &opts, &p), "[]");
        let ask = |kind, name: &str, on: &[&str], provides: &str, unlock| KeyAsk {
            kind,
            group: "g".to_string(),
            names: strings(&[name, "both"]),
            devices: strings(on),
            provides: strings(&[provides]),
            unlock,
            given: true,
            min_bytes: 1,
            max_bytes: 512,
        };
        p.built.keys = vec![
            ask("luks", "a", &["vda1", "vda2"], "vda3", "temporary"),
            ask("luks_kept_header", "k", &["vda9"], "vda9", "old_passphrase"),
            KeyAsk {
                given: false,
                min_bytes: 8,
                max_bytes: 64,
                ..ask("luks", "b", &["vda2", "vda4"], "vda1", "passphrase")
            },
            ask("geli", "c", &["vda5"], "vda5", "temporary"),
            ask("geli", "d", &["vda6"], "vda6", "key_file_elsewhere"),
        ];
        assert_json(
            keys_json(&l, &opts, &p),
            r#"[{"group": "g", "kind": "luks", "names": ["a", "both", "b"], "devices": ["vda1", "vda2", "vda4"], "holds": ["/", "/boot"],
                 "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 8, "max_bytes": 64, "shared_at_boot": true},
                {"group": "g", "kind": "luks_kept_header", "names": ["k", "both"], "devices": ["vda9"], "holds": [],
                 "unlock": "old_passphrase", "given": true, "new_ok": false, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false},
                {"group": "g", "kind": "geli", "names": ["c", "both", "d"], "devices": ["vda5", "vda6"], "holds": [],
                 "unlock": "temporary", "given": true, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": true}]"#,
        );
    }

    /// A ZFS encryption root that the plan makes, by its own name or the one
    /// its pool has while it is restored, is a key: which one, by its
    /// keyformat.
    #[test]
    fn the_keys_of_zfs() {
        // autorewritten
        let on = Rescue::new("json-zfs-keys");
        let dataset = |name: &str, root: &str, format: &str, at: &str, canmount: &str| {
            format!(
                r#"{{"name": "{name}", "encryptionroot": "{root}", "keyformat": "{format}", "mountpoint": "{at}", "canmount": "{canmount}"}}"#
            )
        };
        let datasets = [
            r#"{"name": null, "encryptionroot": null, "mountpoint": "/nameless"}"#.to_string(),
            dataset("tank", "tank", "passphrase", "/", "off"),
            dataset("tank/a", "tank", "passphrase", "/a", "on"),
            dataset("tank/a2", "tank", "passphrase", "/a", "on"),
            dataset("tank/old", "tank", "passphrase", "legacy", "on"),
            dataset("tank/raw", "tank/raw", "raw", "/raw", "on"),
            dataset("tank/raw/in", "tank/raw", "raw", "/raw/in", "noauto"),
            dataset("tank/rawest", "-", "none", "/rawest", "on"),
            dataset("tank/hex", "tank/hex", "hex", "none", "on"),
            r#"{"name": "tank/odd", "encryptionroot": "tank/odd"}"#.to_string(),
            dataset("tank/left", "tank/left", "raw", "/left", "on"),
            dataset("pond/x", "pond/x", "raw", "/x", "on"),
        ];
        let l = debian(&format!(
            r#"{{"disks": [
                   {{"name": "sda", "partition_table": {{"type": "gpt"}}, "partitions": [
                       {{"name": "sda1", "number": 1, "type": "x", "start_lba": 2048, "sectors": 8, "content": {{"type": "zfs_member", "label": "tank"}}}},
                       {{"name": "sda2", "number": 2, "type": "x", "start_lba": 4096, "sectors": 8, "content": {{"type": "zfs_member", "label": "pond"}}}},
                       {{"name": "sda3", "number": 3, "type": "x", "start_lba": 8192, "sectors": 8, "content": {{"type": "ext4", "label": "tank"}}}}]}},
                   {{"name": "sdb", "content": {{"type": "zfs_member", "label": "tank"}}}}],
                 "zfs": {{"tools": {{"datasets": [{}]}}}}}}"#,
            datasets.join(", ")
        ));
        let sample = layout(&sample::bios_mbr());
        let (_, mut p) = on.check(&sample, "--map vda=vdb");
        p.built.pools = strings(&["tank"]);
        p.built.datasets = strings(&["tank/raw", "tank/hex", "tank/odd", "tank/a", "pond_bko/x"]);
        p.problems.0.clear();
        let refusal = super::super::codes::Problem::new(ProblemCode::KeyNeeded, "no key");
        p.problems.push(refusal.with("name", "tank/hex"));
        let other = super::super::codes::Problem::new(ProblemCode::NoSuchDisk, "no disk");
        p.problems.push(other.with("name", "tank/raw"));
        let opts = options(&["--key-file", "tank=/k/0"]);

        let ask = |name: &str, on: &[&str], unlock, given, (min_bytes, max_bytes)| KeyAsk {
            kind: "zfs",
            group: name.to_string(),
            names: strings(&[name]),
            devices: strings(on),
            provides: vec![],
            unlock,
            given,
            min_bytes,
            max_bytes,
        };
        assert_eq!(
            zfs_key_asks(&l, &opts, &p.built, &p.problems),
            [
                ask("tank", &["sda1", "sdb"], "passphrase", true, (8, 512)),
                ask("tank/raw", &["sda1", "sdb"], "temporary", false, (32, 32)),
                ask(
                    "tank/hex",
                    &["sda1", "sdb"],
                    "key_file_elsewhere",
                    false,
                    (64, 64)
                ),
                ask("tank/odd", &["sda1", "sdb"], "temporary", false, (8, 512)),
                ask("pond/x", &["sda2"], "temporary", false, (32, 32)),
            ]
        );
        // After the builders' in `keys`; each holds the mount points of its
        // datasets that mount.
        p.built.keys = vec![ask("tank", &[], "temporary", true, (1, 1))];
        p.built.keys[0].kind = "geli";
        let keys = keys_json(&l, &opts, &p);
        let rows = keys.as_array().unwrap().iter();
        let rows: Vec<_> = rows
            .map(|k| {
                (
                    k.get_str("group").unwrap(),
                    k.get_str("kind").unwrap(),
                    list(k, &["holds"]),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("tank", "geli", vec![]),
                (
                    "tank",
                    "zfs",
                    vec!["/a", "/raw", "/raw/in", "/rawest", "/left"]
                ),
                ("tank/raw", "zfs", vec!["/raw", "/raw/in"]),
                ("tank/hex", "zfs", vec![]),
                ("tank/odd", "zfs", vec![]),
                ("pond/x", "zfs", vec!["/x"]),
            ]
        );
    }

    /// The tokens a new LUKS2 header doesn't have, by the container's mapping
    /// where the dump has one; a kept header brings its own.
    #[test]
    fn the_tokens_to_enrol_again() {
        // autorewritten
        let l = debian(
            r#"{"disks": [
                  {"name": "sda", "partition_table": {"type": "gpt"}, "partitions": [
                      {"name": "sda1", "content": {"type": "crypto_LUKS", "tokens": [{"type": "systemd-tpm2"}, {"type": "systemd-fido2"}, {}]}},
                      {"name": "sda2", "content": {"type": "crypto_LUKS", "tokens": [{"type": "kept"}]}},
                      {"name": "sda3", "content": {"type": "ext4", "tokens": [{"type": "ext4"}]}},
                      {"name": "sda4", "content": {"type": "crypto_LUKS"}}, {"name": "sda5"}]},
                  {"name": "sdb", "content": {"type": "crypto_LUKS", "tokens": [{"type": "closed"}]}}],
                "md_arrays": [{"name": "md0", "content": {"type": "crypto_LUKS", "tokens": [{"type": "on-md"}]}}],
                "dm_devices": [
                  {"name": "dm-0", "slaves": ["sda1"], "dm": {"target": "linear", "dm_name": "no"}},
                  {"name": "dm-1", "slaves": ["sdx", "sda1"], "dm": {"target": "crypt", "dm_name": "cryptroot"}},
                  {"name": "dm-2", "slaves": ["md0"], "dm": {"target": "crypt"}},
                  {"name": "dm-3", "slaves": ["md0"], "dm": {"target": "crypt", "dm_name": "second"}},
                  {"name": "dm-4", "slaves": [], "dm": {"target": "linear"}, "content": {"type": "crypto_LUKS", "tokens": [{"type": "on-lv"}]}}],
                "luks_headers": [{"device": "sda2"}]}"#,
        );
        assert_json(
            tokens_json(&l),
            r#"[{"container": "cryptroot", "kind": "systemd-tpm2"}, {"container": "cryptroot", "kind": "systemd-fido2"},
                {"container": "cryptroot", "kind": null}, {"container": "sdb", "kind": "closed"},
                {"container": "md0", "kind": "on-md"}, {"container": "dm-4", "kind": "on-lv"}]"#,
        );
    }

    /// Two LUKS2 containers on the sample's disk, cryptswap (vda2) and
    /// cryptroot (vda3, holding /): crypttab's OPTIONS for both.
    fn two_luks(options: &str) -> String {
        // autorewritten
        const SWAP: &str = r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;
        const BTRFS: &str = r#"{"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003""#;
        let luks = |uuid: &str| {
            format!(
                r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{uuid}-0000-4000-8000-000000000002", "label": null, "version": "2", "tokens": [{{"type": "systemd-tpm2"}}]}}"#
            )
        };
        let mapping = |dm: &str, size: u64, on: &str, name: &str, content: &str| {
            format!(
                r#"{{"name": "{dm}", "kind": "dm", "size_bytes": {size}, "slaves": ["{on}"], "holders": [], {content},
                    "dm": {{"dm_name": "{name}", "mapper_path": "/dev/mapper/{name}", "target": "crypt", "crypt_type": "LUKS2"}}}}"#
            )
        };
        let btrfs = format!(
            r#""content": {BTRFS}, "label": null, "node_size": 16384, "sector_size": 4096, "checksum": "crc32c", "devid": 1, "features": [], "compat_ro_features": []}}"#
        );
        let mappings = [
            mapping("dm-0", 1_980_000_000, "vda2", "cryptswap", SWAP),
            mapping("dm-1", 14_178_844_672, "vda3", "cryptroot", &btrfs),
        ];
        let line = |name: &str, uuid: &str, dev: &str| {
            format!(
                r#"{{"name": "{name}", "device": "UUID={uuid}-0000-4000-8000-000000000002", "key_file": "none", "options": {options}, "resolves_to": "{dev}"}}"#
            )
        };
        let crypttab = [
            line("cryptswap", "a1a1a1a1", "vda2"),
            line("cryptroot", "a3a3a3a3", "vda3"),
        ];
        sample::bios_mbr()
            .replace(SWAP, &luks("a1a1a1a1"))
            .replacen(
                &format!(r#""content": {BTRFS}"#),
                &format!(r#"{}, "x": {BTRFS}"#, luks("a3a3a3a3")),
                1,
            )
            .replace(
                r#""dm_devices": []"#,
                &format!(r#""dm_devices": [{}]"#, mappings.join(", ")),
            )
            .replace(r#""devices": ["vda3"]"#, r#""devices": ["dm-1"]"#)
            .replace(r#""resolves_to": "vda3""#, r#""resolves_to": "dm-1""#)
            .replace(r#""resolves_to": "vda2""#, r#""resolves_to": "dm-0""#)
            .replace(
                r#""crypttab": null"#,
                &format!(r#""crypttab": [{}]"#, crypttab.join(", ")),
            )
    }

    /// The fields FIELD of DOC's problems of code CODE.
    fn of_problems<'a>(doc: &'a Value, code: &str, field: &str) -> Vec<&'a str> {
        let problems = doc.arr_at(&["problems"]).iter();
        problems
            .filter(|p| p.get_str("code") == Some(code))
            .filter_map(|p| p.get_str(field))
            .collect()
    }

    /// The keys: one group per container, or one for the containers the
    /// source unlocked with one passphrase (`decrypt_keyctl`); `key_needed`
    /// under --json for each without --key-file; the key files' checks;
    /// the tokens not restored.
    #[test]
    fn keys_and_their_files() {
        // autorewritten
        let on = Rescue::new("json-plan-keys");
        // Each its own.
        let own = two_luks(r#"["luks"]"#);
        let doc = on.doc(&own, "--map vda=vdb");
        assert_json(
            doc.get("keys").unwrap().clone(),
            r#"[{"group": "cryptswap", "kind": "luks", "names": ["cryptswap"], "devices": ["vda2"], "holds": [], "unlock": "passphrase",
                 "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false},
                {"group": "cryptroot", "kind": "luks", "names": ["cryptroot"], "devices": ["vda3"], "holds": ["/"], "unlock": "passphrase",
                 "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": false}]"#,
        );
        assert_eq!(
            of_problems(&doc, "key_needed", "name"),
            ["cryptswap", "cryptroot"]
        );
        assert_eq!(
            of_problems(&doc, "key_needed", "group"),
            ["cryptswap", "cryptroot"]
        );
        assert_json(
            doc.get("tokens").unwrap().clone(),
            r#"[{"container": "cryptswap", "kind": "systemd-tpm2"}, {"container": "cryptroot", "kind": "systemd-tpm2"}]"#,
        );
        // Text mode asks on the terminal, as ever: no problem.
        let (code, text, _) = crate::load::run(&options(&["--map", "vda=vdb"]), &own, &on.sys);
        assert!(
            !text.contains("give its new passphrase with --key-file"),
            "{code}: {text}"
        );
        // One passphrase for both at boot: one group.
        let shared = on.doc(
            &two_luks(r#"["luks", "keyscript=decrypt_keyctl"]"#),
            "--map vda=vdb",
        );
        assert_json(
            shared.get("keys").unwrap().clone(),
            r#"[{"group": "cryptswap", "kind": "luks", "names": ["cryptswap", "cryptroot"], "devices": ["vda2", "vda3"], "holds": ["/"],
                 "unlock": "passphrase", "given": false, "new_ok": true, "min_bytes": 1, "max_bytes": 512, "shared_at_boot": true}]"#,
        );
        // The key files: private, of this user, no newline at the end of
        // a passphrase's.
        let with = |swap: &str, root: &str| {
            let files = format!("--key-file cryptswap={swap} --key-file cryptroot={root}");
            on.doc(&own, &format!("--map vda=vdb {files}"))
        };
        let refused = |doc: &Value| of_problems(doc, "key_file_unsafe", "check").join(" ");
        on.key_file("0", "secret");
        let good = with("/k/0", "/k/0");
        assert!(codes(&good).is_empty(), "{:?}", codes(&good));
        let mut keys = good.arr_at(&["keys"]).iter();
        assert!(keys.all(|k| k.get_bool("given") == Some(true)));
        on.key_file("line", "secret\n");
        on.key_file("open", "secret");
        on.mode("/k/open", 0o644);
        assert_eq!(refused(&with("/k/line", "/k/open")), "newline mode");
        on.mode("/k", 0o755);
        assert_eq!(refused(&with("/k/0", "/k/0")), "dir_mode dir_mode");
        on.mode("/k", 0o700);
        on.tree.symlink("/k/1", "0");
        assert_eq!(refused(&with("/k/1", "k/0")), "regular absolute");
    }

    /// The repository's own files are checked as key files are: an sftp
    /// one's key (`crate::sftp`), and --repo-file, which must also hold a
    /// rest-server's address; the plan names the file, never the address nor
    /// its login (`crate::repofile`).
    #[test]
    fn the_repositorys_files() {
        // autorewritten
        let on = Rescue::new("json-repo-files");
        let dump = two_luks(r#"["luks"]"#);
        let refused = |doc: &Value| of_problems(doc, "key_file_unsafe", "check").join(" ");
        on.key_file("pw", "secret");
        on.key_file("ssh", "-----BEGIN OPENSSH PRIVATE KEY-----\n");
        on.mode("/k/ssh", 0o644);
        let sftp = "--map vda=vdb --repo sftp://nas/bko --password-file /k/pw --ssh-key /k/ssh";
        let doc = on.doc(&dump, sftp);
        assert_eq!(refused(&doc), "mode");
        let text = of_problems(&doc, "key_file_unsafe", "text")[0];
        assert!(text.starts_with("--ssh-key /k/ssh: "), "{text}");

        let args = "--map vda=vdb --repo-file /k/url --password-file /k/pw";
        on.key_file("url", &format!("{}\n", crate::repofile::tests::ADDRESS));
        on.mode("/k/url", 0o644);
        assert_eq!(refused(&on.doc(&dump, args)), "mode");
        on.mode("/k/url", 0o600);
        let args_and_json: Vec<&str> = args.split(' ').chain(["--json"]).collect();
        let (_, doc, err) = on.run(&dump, &args_and_json);
        assert_eq!(refused(&doc), "");
        assert!(!codes(&doc).contains(&"repo_has_password"));
        let all = doc.compact() + &err;
        for secret in ["nas.local", "s3%40", "s3@"] {
            assert!(!all.contains(secret), "{secret}: {all}");
        }
        assert!(all.contains(r#"["BKO_REPO_FILE","/k/url"]"#), "{all}");
        let text = doc.get_str("text").unwrap();
        assert!(
            text.contains("export RUSTIC_REPOSITORY=\"$(cat /k/url)\""),
            "{text}"
        );
        // By hand, restic reads its own variable.
        let doc = on.doc(&dump, &format!("{args} --archiver /opt/restic-bko"));
        let text = doc.get_str("text").unwrap();
        assert!(
            text.contains("export RESTIC_REPOSITORY=\"$(cat /k/url)\""),
            "{text}"
        );
        assert!(!text.contains("RUSTIC_REPOSITORY"), "{text}");
        on.key_file("url", "sftp://nas/bko\n");
        assert_eq!(refused(&on.doc(&dump, args)), "address");
    }

    /// A password in the repository's URL: refused, and nowhere in the
    /// document (args, the commands, their reasons, text), nor on standard
    /// error.
    #[test]
    fn a_password_in_the_repositorys_url() {
        // autorewritten
        const SHOWN: &str = "rest:https://me:REDACTED@nas:8000/r";
        let on = Rescue::new("json-url-password");
        on.key_file("pw", "secret");
        let args =
            "--map vda=vdb --repo rest:https://me:hunter2@nas:8000/r --password-file /k/pw --json";
        let args: Vec<&str> = args.split(' ').collect();
        let (code, doc, err) = on.run(&sample::bios_mbr(), &args);
        assert_eq!((code, codes(&doc)), (4, vec!["repo_has_password"]));
        let all = doc.compact() + &err;
        assert!(!all.contains("hunter2"), "{all}");
        assert!(list(&doc, &["args"]).contains(&SHOWN), "{all}");
        assert!(doc.get_str("text").unwrap().contains(SHOWN), "{all}");
        assert!(
            all.contains(&format!(r#""--repository","{SHOWN}""#)),
            "{all}"
        );
        for (repo, has) in [
            ("sftp://u:p@h/x", true),
            ("rest:https://u@h/", false),
            ("/srv/r", false),
            ("sftp:u@h:/x", false),
            ("s3:https://h/b", false),
        ] {
            assert_eq!(plan::repo_has_password(repo), has, "{repo}");
        }
    }

    /// A password in --repo that isn't refused, as the address isn't a URL's,
    /// is nowhere in the document either (third review of QA 30).  Its hash
    /// is of what would run.
    #[test]
    fn a_password_that_is_not_refused_is_not_shown() {
        // autorewritten
        let on = Rescue::new("json-repo-password");
        let run = |repo: &str| {
            let args = [
                "--map",
                "vda=vdb",
                "--json",
                "--password-file",
                "/k/0",
                "--repo",
                repo,
            ];
            let (_, doc, err) = on.run(&sample::bios_mbr(), &args);
            assert!(!codes(&doc).contains(&"repo_has_password"));
            (
                doc.get_str("plan_sha256").unwrap().to_string(),
                doc.compact() + &err,
            )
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
            let (hash, all) = run(repo);
            for word in ["Tr1f", "0rce", "w1sdom"] {
                assert!(!all.contains(word), "{word}: {all}");
            }
            for part in [
                format!(r#""--repo","{shown}""#),
                format!(r#""--repository","{shown}""#),
                format!("snapshot latest of {shown}, with"),
            ] {
                assert!(all.contains(&part), "{part}: {all}");
            }
            assert_ne!(hash, run(shown).0);
            // Nor where a step has it, in its argv or in a file it writes.
            let shown = shown.replace("<password>", "REDACTED");
            let mut step = Cmd::write_file("/run/bko-holt/a.sh", format!("-r '{repo}'"));
            step.repo = Some(repo.into());
            step.argv = vec![repo.into()];
            let json = cmd_json(&step);
            assert_eq!(json.get_str("stdin"), Some(format!("-r {shown}").as_str()));
            assert_eq!(list(&json, &["argv"]), [shown.as_str()]);
            assert_eq!(json.get_u64("stdin_bytes"), Some(repo.len() as u64 + 5));
            let event = cmd_event("restore", 1, 1, &step, false, None);
            assert_eq!(list(&event, &["argv"]), [shown.as_str()]);
            assert_eq!(event.get("stdin_bytes"), json.get("stdin_bytes"));
        }
    }

    /// holt-json.md's open question 25: once boot's key steps ran in this
    /// `RUN_DIR` for this layout on these targets (keys.done holds the copy
    /// marks' text), a status or a run of boot or close asks for no key
    /// (boot skips its key steps), and so does a plan of a run that skips
    /// every stage before boot (the copy complete, no partition stage); a
    /// run that makes the containers again (anything before boot), a plan
    /// of one, or a marker another restore left still does.
    #[test]
    fn no_key_needed_once_boots_key_steps_ran() {
        // autorewritten
        const RUN: &str = "--map vda=vdb";
        const MOUNT: &str = "--map vda=vdb --only mount --json";
        let on = Rescue::new("json-plan-keys-done");
        let dump = two_luks(r#"["luks"]"#);
        let l = layout(&dump);
        // The keys a plan asks for, the document's and the checks'.
        let needed = |args: &str| {
            let doc = on.doc(&dump, args);
            of_problems(&doc, "key_needed", "name").len()
        };
        let asked = |args: &str| {
            let problems = on.check(&l, args).1.problems;
            let keys = problems.iter().filter(|p| p.code == ProblemCode::KeyNeeded);
            keys.count()
        };
        // Whether a run with ARGS on this machine as P has it asks for none.
        let late = |p: &Planned, args: &str| {
            let args = format!("--map vda=vdb --json {args}");
            let opts = options(&args.split(' ').collect::<Vec<_>>());
            plan::keys_done_late(&l, &opts, &on.sys, &p.system, &p.mapping)
        };
        assert_eq!(needed(RUN), 2);
        let keys_done = status::keys_done_marker();
        let restore_done = status::restore_done_marker();
        let (_, p) = on.check(&l, "--map vda=vdb --json");
        let mark = status::restore_mark_text(&l, &p.mapping);
        // Not this restore's marker: an older bko-holt's empty one, or
        // another layout's on other targets.
        for other in ["", "layout other 2026-01-01T00:00:00Z\ntarget vda vdc\n"] {
            on.tree.file(&keys_done, other);
            assert!(!late(&p, "--only boot"), "{other:?}");
        }
        on.tree.file(&keys_done, &mark);
        for (args, skips) in [
            ("--only boot", true),
            ("--only close", true),
            ("--only partition", false),
            ("--only assemble", false),
            ("--only restore --repo /r", false),
            // A mount stage only with this copy complete (below).
            ("--only mount", false),
            ("--through close --repo /r", false),
        ] {
            assert_eq!(late(&p, args), skips, "{args}");
        }
        // A plan: its run would make the disks again (no table there yet,
        // no copy complete), so the keys are asked for.
        assert_eq!(needed(RUN), 2);
        // The layout's table on the target and this copy complete: the
        // planned run skips every stage before boot.
        on.tree.file("/dev/vdb", own_table());
        on.tree.file(&restore_done, &mark);
        assert_eq!(needed(RUN), 0);
        // Go on's mount, boot, close once the tree was closed after a
        // failed boot stage (audit review P-1): its mount asks for none.
        assert_eq!(asked(MOUNT), 0);
        let (_, p) = on.check(&l, MOUNT);
        assert!(late(&p, "--only mount"));
        // Without this copy's restore.done, its mount asks for them.
        std::fs::remove_file(on.tree.p(&restore_done)).unwrap();
        assert_eq!(asked(MOUNT), 2);
        on.tree.file(&restore_done, &mark);
        // Begun again with --erase: the partition stage runs, so it does.
        assert_eq!(needed("--map vda=vdb --erase /dev/vdb"), 2);
        std::fs::remove_file(on.tree.p(&keys_done)).unwrap();
        assert_eq!(needed(RUN), 2);
        assert!(!late(&p, "--only boot"));
    }

    // ---- the plan document -------------------------------------------------

    /// Every field of the plan document, in the spec's order, and what text
    /// mode prints for the same arguments in its `text`.
    #[test]
    fn plan_document() {
        // autorewritten
        let on = Rescue::new("json-plan");
        let dump = sample::fittable() + "\n";
        let args = ["--map", "vda=vdb", "--repo", "/srv/r", "--json"];
        let (code, doc, err) = on.run(&dump, &args);
        assert_eq!(
            keys_of(&doc).join(" "),
            "format schema version generated dry_run ok exit plan_sha256 layout args source here \
             disks candidates erase keys tokens reformat fit problems notes stages open text"
        );
        assert_eq!(doc.get_str("format"), Some("bko-holt-plan"));
        // Under --json nothing asks: no --password-file is a problem.
        assert_eq!(codes(&doc), ["password_needed"]);
        assert_eq!(
            (code, doc.get_u64("exit"), doc.get_bool("ok")),
            (4, Some(4), Some(false))
        );
        // Text mode finds no problem here; standard error is as it has it.
        let (text_code, text, text_err) = crate::load::run(&options(&args[..4]), &dump, &on.sys);
        assert_eq!((text_code, text_err.as_str(), err.as_str()), (0, "", ""));
        assert_eq!(doc.get_str("text"), Some(text.as_str()));
        assert!(text.contains("--no-progress restore"), "{text}");
        assert_eq!(
            list(&doc, &["args"]),
            [&["load", "l.json"], &args[..]].concat()
        );
        assert_json(
            doc.get("layout").unwrap().clone(),
            &format!(
                r#"{{"path": "l.json", "sha256": "{}"}}"#,
                sha256_hex(dump.as_bytes())
            ),
        );
        let hash = doc.get_str("plan_sha256").unwrap();
        assert!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "{hash}"
        );
        let l = layout(&dump);
        assert_json(source_json(&l), &doc.get("source").unwrap().compact());
        assert_json(here_json(&l, &on.sys), &doc.get("here").unwrap().compact());
        let reformat = reformat_json(&l, &dump, &options(&args));
        assert_json(reformat, &doc.get("reformat").unwrap().compact());
        // No key here, no token, no fit, no --erase, nothing to open.
        for none in ["erase", "keys", "tokens", "fit", "open"] {
            assert_eq!(doc.get(none), Some(&Value::Arr(vec![])), "{none}");
        }
        // The stages: the --json run's argv, the archiver tagged.
        let stages = doc.arr_at(&["stages"]).iter();
        let names: Vec<&str> = stages.filter_map(|s| s.get_str("name")).collect();
        assert_eq!(
            names.join(" "),
            "partition assemble format mount restore boot close"
        );
        let mut steps = entry(&doc, "stages", "name", "restore")
            .arr_at(&["commands"])
            .iter();
        let restore = steps
            .find(|c| c.get_bool("archiver") == Some(true))
            .unwrap();
        assert_eq!(restore.get_str("kind"), Some("run"));
        assert_eq!(
            list(restore, &["argv"]).join(" "),
            format!(
                "rustic-bko -P {} --repository /srv/r --json-progress --progress-interval 1s restore \
                 --numeric-id --target-metadata --glob !/.bko-holt/luks-headers/** --glob !/.bko-holt/luks-headers \
                 --glob !/.bko-holt/system.json --glob !/.bko-holt/source-open.json --glob !/.bko-holt/** \
                 --glob !/.bko-holt latest /mnt/bko-target",
                super::super::archprofile::path()
            )
        );
        assert_json(
            restore.get("env").unwrap().clone(),
            r#"[["LC_ALL", "C"], ["RUSTIC_STRICT_EXIT", "true"]]"#,
        );
        // A password file that isn't there is unsafe; a private one is
        // what was missing: no problem, exit 0.
        let with = |file: &str| on.run(&dump, &[&args[..], &["--password-file", file]].concat());
        let (code, doc, _) = with("/srv/pw");
        assert_eq!((code, codes(&doc)), (4, vec!["key_file_unsafe"]));
        on.key_file("pw", "pw");
        let (code, doc, _) = with("/k/pw");
        assert_eq!(
            (code, doc.get_u64("exit"), doc.get_bool("ok")),
            (0, Some(0), Some(true))
        );
        assert!(codes(&doc).is_empty(), "{:?}", codes(&doc));
    }

    /// The sample with a second disk that holds nothing: no plan is about it.
    fn beside_an_empty_disk() -> String {
        let mut dump = parsed(&sample::fittable());
        add(
            &mut dump,
            &["storage", "disks"],
            r#"{"name": "vdy", "size_bytes": 1000204886016}"#,
        );
        dump.compact()
    }

    /// One of `disks`: the source's, with its largest partition, and its
    /// target.
    #[test]
    fn a_disk_and_its_target() {
        // autorewritten
        let on = Rescue::new("json-target");
        let doc = on.doc(&beside_an_empty_disk(), "--map vda=vdb");
        assert_json(
            doc.get("disks").unwrap().clone(),
            r#"[{"source": {"name": "vda", "size_bytes": 17179869184, "model": null, "serial": null, "wwid": null, "sector": 512, "table": "dos",
                   "mounts": ["/", "/boot"], "system": true,
                   "largest": {"partition": "vda3", "size_bytes": 14178844672, "holds": "btrfs", "mount": "/", "used_bytes": 2147483648}},
                 "target": {"node": "vdb", "path": "/dev/vdb", "by_id": "/dev/disk/by-id/virtio-SER1", "size_bytes": 17179869184,
                   "model": null, "serial": "SER1", "wwid": null, "sector": 512, "transport": "virtio", "removable": false,
                   "matched_by": "map", "same_identity": false, "blank": true, "contents": [], "ours": false, "recorded": false,
                   "erase": false, "will_erase": true, "writes": ["partition", "format"], "size": null}}]"#,
        );
        // One of another size, and with something on it.
        let doc = on.doc(&sample::fittable(), "--map vda=vdc");
        let target = doc.at(&["disks", "0", "target"]).unwrap();
        let candidate = entry(&doc, "candidates", "node", "vdc");
        assert_eq!(target.get("size"), candidate.at(&["sizes", "0"]));
        assert_eq!(target.get("contents"), candidate.get("contents"));
        // A GPT, and a disk without a table, which has no largest partition.
        let l = debian(
            r#"{"disks": [
                  {"name": "sda", "model": "M", "serial": "S", "wwid": "W", "logical_sector_size": 4096, "partition_table": {"type": "gpt"}, "partitions": []},
                  {"name": "sdb", "content": {"type": "ext4"}}]}"#,
        );
        let (opts, p) = on.check(&l, "");
        let doc = on.doc_of(&l, &opts, &p);
        let rest = r#""mounts": [], "system": false, "largest": null}, "target": null"#;
        assert_json(
            doc.get("disks").unwrap().clone(),
            &format!(
                r#"[{{"source": {{"name": "sda", "size_bytes": 0, "model": "M", "serial": "S", "wwid": "W", "sector": 4096, "table": "gpt", {rest}}},
                    {{"source": {{"name": "sdb", "size_bytes": 0, "model": null, "serial": null, "wwid": null, "sector": 512, "table": null, {rest}}}]"#
            ),
        );
    }

    /// Of three source disks, vdy holds nothing: no plan is about it.  A disk
    /// here that isn't a target is the source's if it's any's, a target only
    /// if it's that of its own source disk.
    #[test]
    fn two_source_disks_and_one_left_out() {
        // autorewritten
        let on = Rescue::new("json-two-disks");
        on.tree.file("/dev/vdb", own_table());
        let mut dump = parsed(&beside_an_empty_disk());
        let disks = dump.at_mut(&["storage", "disks"]).unwrap();
        let disks = disks.as_array_mut().unwrap();
        // vdz, like vda, by other identifiers, comes before it.
        let mut vdz = disks[0].compact();
        for (vda, other) in [
            ("vda", "vdz"),
            ("1f2e3d4c", "1f2e3d4d"),
            ("-8", "-9"),
            ("-4", "-5"),
        ] {
            vdz = vdz.replace(vda, other);
        }
        disks.insert(0, parsed(&vdz));
        disks.rotate_right(1);
        let dump = dump.compact();
        for (args, targets, target_of, ours) in [
            ("--map vda=vdc", [None, Some("vdc")], None, true),
            (
                "--map vda=vdc --map vdz=vdb",
                [Some("vdb"), Some("vdc")],
                Some("vdz"),
                false,
            ),
        ] {
            let doc = on.doc(&dump, args);
            let rows = doc.arr_at(&["disks"]).iter();
            let rows: Vec<_> = rows
                .map(|d| (d.str_at(&["source", "name"]), d.str_at(&["target", "node"])))
                .collect();
            assert_eq!(rows, [(Some("vdz"), targets[0]), (Some("vda"), targets[1])]);
            let vdb = entry(&doc, "candidates", "node", "vdb");
            let sizes = vdb.arr_at(&["sizes"]).iter();
            let sizes: Vec<_> = sizes.filter_map(|s| s.get_str("source")).collect();
            assert_eq!(sizes, ["vdz", "vda"]);
            assert_eq!(vdb.get_str("target_of"), target_of);
            assert_eq!(vdb.get_bool("ours"), Some(ours), "{args}");
        }
    }

    /// `candidates`: every disk here, the stick and the target among them.
    #[test]
    fn the_candidates() {
        // autorewritten
        let on = Rescue::new("json-candidates");
        let dump = beside_an_empty_disk();
        let doc = on.doc(&dump, "--map vda=vdb");
        let l = layout(&dump);
        let row = |disk: &str, size: u64, rest: &str| {
            let verdict = fit::verdict(&l.v, "vda", disk, size).to_json().compact();
            format!(
                r#"{{"node": "{disk}", "path": "/dev/{disk}", "size_bytes": {size}, "serial_shared": false, "ours": false, {rest}, "sizes": [{verdict}]}}"#
            )
        };
        let rows = [
            row(
                "sda",
                15_360_000_000,
                r#""target_of": null, "blank": false, "contents": [], "erase_needed": true,
                   "refused": {"code": "boot_disk", "text": "sda is the disk this system booted from; never a target"}"#,
            ),
            row(
                "vdb",
                17_179_869_184,
                r#""target_of": "vda", "blank": true, "contents": [], "erase_needed": false, "refused": null"#,
            ),
            row(
                "vdc",
                8 << 30,
                r#""target_of": null, "blank": false, "erase_needed": true, "refused": null,
                   "contents": [{"dev": "vdc", "type": "ext4", "label": "photos", "size_bytes": 8589934592, "used_bytes": 67108864}]"#,
            ),
        ];
        let candidates = doc.arr_at(&["candidates"]);
        assert_eq!(candidates.len(), rows.len());
        for (candidate, row) in candidates.iter().zip(&rows) {
            assert_eq!(
                keys_of(candidate).join(" "),
                "node path by_id size_bytes model serial wwid sector transport removable \
                 serial_shared target_of ours blank contents refused erase_needed sizes"
            );
            for (key, value) in parsed(row).as_object().unwrap() {
                assert_eq!(candidate.get(key), Some(value), "{key} of {row}");
            }
        }
        // Half the size: the 13 GiB root would have to give up 8 GiB of 13,
        // more than --fit-largest takes, and its 2 GiB fit: since `RT10n`
        // `--fit vda=61` takes it, so it's smaller, not beyond_limit.
        let size = &candidates[2].arr_at(&["sizes"])[0];
        assert_eq!(size.get_str("verdict"), Some("smaller"));
        assert_eq!(size.get_bool("data_fits"), Some(true));
        assert!(size.get_u64("fit_pct").is_some_and(|p| p > 50), "{size:?}");
    }

    /// What a disk here is: its sector size is 512 at least, and why it isn't
    /// known what is on it is there only where it is so.
    #[test]
    fn a_disk_here() {
        // autorewritten
        let on = Rescue::new("json-disk");
        on.tree
            .disk("vdd", "253:48", &[], 4096)
            .disk("vde", "253:64", &[], 0)
            .file("/sys/block/vdd/size", "2048\n")
            .file("/sys/block/vdd/removable", "1\n")
            .file("/sys/block/vdd/device/model", "M\n")
            .file("/sys/block/vdd/device/wwid", "naa.5\n")
            .file("/sys/block/vde/size", "2048\n");
        std::fs::remove_file(on.tree.p("/dev/vdd")).unwrap();
        let doc = on.doc(&sample::bios_mbr(), "--map vda=vdb");
        let told = |disk: &str| {
            let candidate = entry(&doc, "candidates", "node", disk);
            let fields = candidate.as_object().unwrap().iter();
            let of_disk = fields.take_while(|(key, _)| key != "serial_shared");
            Value::Obj(of_disk.cloned().collect())
        };
        let vdd = told("vdd");
        let unread = vdd.get_str("unread").unwrap();
        assert!(unread.starts_with("vdd "), "{unread}");
        assert_json(
            vdd.clone(),
            &format!(
                r#"{{"node": "vdd", "path": "/dev/vdd", "by_id": null, "size_bytes": 1048576, "model": "M", "serial": null,
                    "wwid": "naa.5", "sector": 4096, "transport": "virtio", "removable": true, "unread": "{unread}"}}"#
            ),
        );
        assert_json(
            told("vde"),
            r#"{"node": "vde", "path": "/dev/vde", "by_id": null, "size_bytes": 1048576, "model": null, "serial": null,
                "wwid": null, "sector": 512, "transport": "virtio", "removable": false}"#,
        );
    }

    /// How a target came to be a source disk's: by --map, by the WWID that
    /// both have, or else by the serial.
    #[test]
    fn what_matched_a_target() {
        // autorewritten
        let on = Rescue::new("json-matched");
        on.tree.file("/sys/block/vdb/device/model", "M\n");
        on.tree
            .file("/sys/block/vdb/device/wwid", "naa.5000c500a1b2c3d4\n");
        let source = |wwid: &str| {
            let ids = format!(r#""model": "M", "serial": "SER1", "wwid": {wwid}"#);
            sample::bios_mbr().replace(r#""model": null, "serial": null, "wwid": null"#, &ids)
        };
        for (wwid, args, matched_by, same) in [
            (r#""naa.5000c500a1b2c3d4""#, "", "wwid", true),
            (r#""naa.5000c500a1b2c3d4""#, "--map vda=vdb", "map", true),
            (r#""""#, "", "serial", true),
            ("null", "", "serial", true),
            (r#""naa.6""#, "--map vda=vdb", "map", false),
        ] {
            let doc = on.doc(&source(wwid), args);
            let target = doc.at(&["disks", "0", "target"]).unwrap();
            assert_eq!(target.get_str("node"), Some("vdb"), "{wwid} {args}");
            assert_eq!(
                target.get_str("matched_by"),
                Some(matched_by),
                "{wwid} {args}"
            );
            assert_eq!(
                target.get_bool("same_identity"),
                Some(same),
                "{wwid} {args}"
            );
        }
    }

    /// Another WWID than the source's, or an empty one on both sides, matched
    /// nothing.
    #[test]
    fn what_did_not_match_a_target() {
        // autorewritten
        let on = Rescue::new("json-unmatched");
        for (theirs, ours) in [("naa.6", "naa.5"), ("", "")] {
            let mut dump = parsed(&sample::bios_mbr());
            let vda = dump.at_mut(&["storage", "disks", "0"]).unwrap();
            vda.put("wwid", theirs);
            let l = Layout::from_json(dump).unwrap();
            let (opts, mut p) = on.check(&l, "");
            p.mapping.pairs = vec![("vda".into(), "vdb".into())];
            let mut disks = p.system.disks.iter_mut();
            let vdb = disks.find(|t| t.b.name == "vdb").unwrap();
            vdb.b.wwid = Some(ours.into());
            let doc = on.doc_of(&l, &opts, &p);
            let matched_by = doc.str_at(&["disks", "0", "target", "matched_by"]);
            assert_eq!(matched_by, Some("serial"), "{theirs:?} {ours:?}");
        }
    }

    /// Without a target: null, and no candidate is one.  Two disks of one serial
    /// are said to share it; one of none shares nothing.
    #[test]
    fn no_target_and_a_shared_serial() {
        // autorewritten
        let on = Rescue::new("json-serials");
        on.tree
            .file("/run/udev/data/b253:32", "E:ID_SERIAL_SHORT=SER1\n");
        let doc = on.doc(&sample::bios_mbr(), "");
        assert_eq!(doc.at(&["disks", "0", "target"]), Some(&Value::Null));
        for (node, shared) in [("vdb", true), ("vdc", true), ("sda", false)] {
            let candidate = entry(&doc, "candidates", "node", node);
            assert_eq!(candidate.get("target_of"), Some(&Value::Null), "{node}");
            assert_eq!(candidate.get_bool("serial_shared"), Some(shared), "{node}");
        }
        // Nor do two of an empty one.
        let l = layout(&sample::bios_mbr());
        let (opts, mut p) = on.check(&l, "");
        for disk in &mut p.system.disks {
            disk.b.serial = Some(String::new());
        }
        let doc = on.doc_of(&l, &opts, &p);
        for candidate in doc.arr_at(&["candidates"]) {
            assert_eq!(candidate.get_bool("serial_shared"), Some(false));
        }
    }

    /// The largest partition's mount and space in use are those of a place where
    /// it was seen.  Where another mount hid it, the dump has the size of that:
    /// hidden everywhere, how full it was isn't known.  Where it wasn't mounted
    /// itself, what is in it says how full it was: here a BSD's disklabel.
    #[test]
    fn the_largest_partition_isnt_as_full_as_what_hid_it() {
        // autorewritten
        const HIDDEN: &str = r#", "covered_by": {"target": "/a", "source": "/dev/x1", "fstype": "ext4", "device": null, "root": "/", "seen": "all"}"#;
        let on = Rescue::new("json-hidden");
        let mount = |at: &str, dev: &str, used: u64, covered_by: &str| {
            format!(
                r#"{{"target": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "btrfs", "root": "/",
                    "size_bytes": 14178844672, "used_bytes": {used}{covered_by}}}"#
            )
        };
        let hidden = mount("/a", "vda3", 7, HIDDEN);
        let seen = mount("/mnt/b", "vda3", 9, "");
        let inside = mount("/c", "vda3a", 5, "");
        for (mounts, at, used) in [
            (format!("{hidden}, {seen}"), Some("/mnt/b"), Some(9)),
            (format!("{seen}, {hidden}"), Some("/mnt/b"), Some(9)),
            (hidden, Some("/a"), None),
            (format!("{inside}, {seen}"), Some("/mnt/b"), Some(9)),
            (inside, None, Some(5)),
        ] {
            let mut dump = parsed(&sample::fittable());
            let storage = dump.at_mut(&["storage"]).unwrap();
            storage.put("backup_sources", Value::Arr(vec![]));
            storage.put("mounts", parsed(&format!("[{mounts}]")));
            let vda = storage.at_mut(&["disks", "0"]).unwrap();
            vda.put("label_partitions", parsed(r#"[{"name": "vda3a"}]"#));
            let doc = on.doc(&dump.compact(), "--map vda=vdb");
            let largest = doc.at(&["disks", "0", "source", "largest"]).unwrap();
            assert_eq!(largest.get_str("mount"), at, "{mounts}");
            assert_eq!(largest.get_u64("used_bytes"), used, "{mounts}");
        }
    }

    /// The erase gate (J19): the source's own disk as found (its table the
    /// layout's, so `is_ours`) needs --erase or this session's record, under
    /// --json and, since audit mut-1, in text mode too.
    #[test]
    fn erase_gate() {
        // autorewritten
        let on = Rescue::new("json-plan-gate");
        let dump = sample::bios_mbr();
        let args = "--map vda=vdb --repo /srv/r --password-file /k/pw";
        on.tree.file("/dev/vdb", own_table());
        on.key_file("pw", "pw");
        let flags = |target: &Value, keys: &[&str]| -> Vec<bool> {
            keys.iter().map(|k| target.get_bool(k).unwrap()).collect()
        };
        let doc = on.doc(&dump, args);
        assert_eq!(codes(&doc), ["erase_required"]);
        let problem = entry(&doc, "problems", "code", "erase_required");
        assert_eq!(problem.get_str("disk"), Some("vda"));
        assert_eq!(problem.get_str("target"), Some("vdb"));
        assert_eq!(flags(problem, &["ours", "same_identity"]), [true, false]);
        let text = problem.get_str("text").unwrap();
        assert!(text.contains("give --erase /dev/vdb to wipe it"), "{text}");
        let target = doc.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(
            flags(target, &["ours", "blank", "recorded", "erase"]),
            [true, false, false, false]
        );
        let candidate = entry(&doc, "candidates", "node", "vdb");
        assert_eq!(
            flags(candidate, &["ours", "blank", "erase_needed"]),
            [true, false, true]
        );
        // Text mode: the same gate (audit mut-1; it had none, and took the
        // source's own disk as found for load's own).
        let in_text = options(&args.split(' ').collect::<Vec<_>>());
        let (code, out, err) = crate::load::run(&in_text, &dump, &on.sys);
        let all = out + &err;
        assert!(
            code == 4 && all.contains("--erase /dev/vdb to wipe it"),
            "{code}: {all}"
        );
        // --erase of another disk isn't this one's.
        let doc = on.doc(&dump, &format!("{args} --erase /dev/vdc"));
        let target = doc.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(flags(target, &["erase"]), [false]);
        // --erase passes it, and the plan wipes.
        let erase = format!("{args} --erase /dev/vdb");
        let doc = on.doc(&dump, &erase);
        assert!(codes(&doc).is_empty(), "{:?}", codes(&doc));
        let target = doc.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(
            flags(target, &["erase", "will_erase", "recorded"]),
            [true, true, false]
        );
        assert_eq!(list(&doc, &["erase"]), ["/dev/vdb"]);
        // This session's record of the table: passes without --erase, and
        // the partition stage is done.
        let l = layout(&dump);
        let opts = options(&erase.split(' ').collect::<Vec<_>>());
        let records = target::prepare(&l, &opts, &on.sys).mapping.records;
        let (record, text) = &records[0];
        on.tree.file(record, text);
        let doc = on.doc(&dump, args);
        assert!(codes(&doc).is_empty(), "{:?}", codes(&doc));
        let target = doc.at(&["disks", "0", "target"]).unwrap();
        assert_eq!(flags(target, &["recorded", "will_erase"]), [true, false]);
        assert_eq!(list(target, &["writes"]), ["format"]);
        // It holds for the candidate too, be it the target or not; another
        // disk isn't ours.
        let elsewhere = on.doc(&dump, "--map vda=vdc");
        for (doc, node, want) in [
            (&doc, "vdb", [true, false, false]),
            (&elsewhere, "vdb", [true, false, false]),
            (&elsewhere, "vdc", [false, false, true]),
        ] {
            let candidate = entry(doc, "candidates", "node", node);
            assert_eq!(
                flags(candidate, &["ours", "blank", "erase_needed"]),
                want,
                "{node}"
            );
        }
        // Of a target, it is what the run found; text mode's checks give none.
        let (opts, p) = on.check(&l, args);
        let doc = on.doc_of(&l, &opts, &p);
        let candidate = entry(&doc, "candidates", "node", "vdb");
        assert_eq!(flags(candidate, &["erase_needed"]), [true]);
    }

    /// OG4 cnames-2: the dump's `ambiguous` fstab entry is a
    /// `duplicate_name` Note in the plan document, with its fields, and in
    /// its `text`; no Problem of it.  Only vda is restored, so only vda1
    /// keeps the name.
    #[test]
    fn duplicate_name_note_in_the_document() {
        // autorewritten
        const TEXT: &str = "fstab's /boot (PARTLABEL=a\"b): three partitions have that GPT name, vda1, sdb1 and sdc1; vda1 is taken as the one it names, the first found: nothing in the dump says which one udev's link /dev/disk/by-partlabel/a\\x22b pointed to; only vda1 of them is restored, so the restored system has the name once";
        let on = Rescue::new("json-dup-name");
        let mut dump = parsed(&sample::fittable());
        let boot = dump.at_mut(&["storage", "fstab", "1"]).unwrap();
        assert_eq!(boot.get_str("file"), Some("/boot"));
        boot.put("spec", "PARTLABEL=a\"b");
        boot.put(
            "ambiguous",
            parsed(r#"{"devices": ["vda1", "sdb1", "sdc1"], "picked_by": "first", "link": "/dev/disk/by-partlabel/a\\x22b"}"#),
        );
        let doc = on.doc(&dump.compact(), "--map vda=vdb --repo /srv/r");
        let notes = doc.arr_at(&["notes"]).iter();
        let codes_of_notes: Vec<&str> = notes.filter_map(|n| n.get_str("code")).collect();
        assert_eq!(
            codes_of_notes
                .iter()
                .filter(|c| **c == "duplicate_name")
                .count(),
            1
        );
        let note = entry(&doc, "notes", "code", "duplicate_name");
        for (key, value) in [
            ("text", TEXT),
            ("spec", "PARTLABEL=a\"b"),
            ("mount", "/boot"),
            ("picked", "vda1"),
            ("picked_by", "first"),
            ("link", "/dev/disk/by-partlabel/a\\x22b"),
        ] {
            assert_eq!(note.get_str(key), Some(value), "{key}");
        }
        assert_eq!(list(note, &["devices"]), ["vda1", "sdb1", "sdc1"]);
        assert_eq!(codes(&doc), ["password_needed"]);
        let text = doc.get_str("text").unwrap();
        assert!(text.contains(&format!("#   - {TEXT}\n")), "{text}");
    }

    /// `open` (open question 38): what `--only open` would run, a stage's
    /// commands, listed beside the stages and outside `plan_sha256`: the
    /// hash is the same with them as without.
    #[test]
    fn open_is_listed_not_hashed() {
        // autorewritten
        let on = Rescue::new("json-plan-open");
        let dump = sample::luks_keyfile();
        let doc = on.doc(&dump, "--map vda=vdb --repo /srv/r");
        let open = doc.arr_at(&["open"]);
        // The container read back, then opened with load's temporary key.
        assert_eq!(open.len(), 2, "{open:?}");
        assert_eq!(open[0].get_str("kind"), Some("check"));
        assert_eq!(open[0].get_str("dev"), Some("/dev/vdb3"));
        let argv = list(&open[1], &["argv"]);
        assert_eq!(argv[0], "sh");
        assert!(
            argv[2].contains("|| cryptsetup open --key-file="),
            "{argv:?}"
        );
        // As `--only open` plans them.
        let l = layout(&dump);
        let (_, p) = on.check(&l, "--map vda=vdb --repo /srv/r --only open");
        let planned = p.built.stage(Stage::Open).iter().map(cmd_json);
        assert_eq!(open, planned.collect::<Vec<_>>());
        // Not hashed: the same hash with open's commands gone.
        let (_, mut p) = on.check(&l, "--map vda=vdb --repo /srv/r --json");
        let hash = |p: &Planned| plan_sha256(&p.built, &p.mapping, &p.system, &on.sys);
        assert_eq!(doc.get_str("plan_sha256"), Some(hash(&p).as_str()));
        let with = hash(&p);
        assert!(!p.built.open.is_empty());
        p.built.open.clear();
        assert_eq!(hash(&p), with);
    }

    /// What the --json run found out itself is taken as it is; without it
    /// (text mode's checks) the document has what the layout says.
    #[test]
    fn the_facts_of_the_run() {
        // autorewritten
        let on = Rescue::new("json-facts");
        let dump = two_luks(r#"["luks"]"#);
        let l = layout(&dump);
        let (opts, mut p) = on.check(&l, "--map vda=vdb");
        let doc = |p: &Planned| parsed(&plan_doc(&l, &opts, &on.sys, &dump, p, 9, "T"));
        p.problems.0.clear();
        let without = doc(&p);
        // `ok` says that there is no problem, whatever the exit status.
        assert_eq!(without.get_bool("ok"), Some(true));
        assert_eq!(without.get("plan_sha256"), Some(&Value::Null));
        assert_eq!(without.arr_at(&["tokens"]).len(), 2);
        assert_eq!(
            (without.get_u64("exit"), without.get_str("text")),
            (Some(9), Some("T"))
        );
        p.json = Some(JsonFacts {
            plan_sha256: "abc".into(),
            recorded: strings(&["vdb", "vdc"]),
            partition_runs: false,
            writes: vec![
                ("vdc".into(), vec!["boot"]),
                ("vdb".into(), vec!["mount", "close"]),
            ],
            tokens: vec![Value::Null],
        });
        let with = doc(&p);
        assert_eq!(with.get_str("plan_sha256"), Some("abc"));
        assert_json(with.get("tokens").unwrap().clone(), "[null]");
        for (doc, recorded, writes) in [
            (&without, false, &[][..]),
            (&with, true, &["mount", "close"]),
        ] {
            let target = doc.at(&["disks", "0", "target"]).unwrap();
            assert_eq!(target.get_bool("recorded"), Some(recorded));
            assert_eq!(target.get_bool("will_erase"), Some(false));
            assert_eq!(list(target, &["writes"]), writes);
            // One recorded isn't the source's by that.
            let candidate = entry(doc, "candidates", "node", "vdb");
            assert_eq!(candidate.get_bool("ours"), Some(false));
        }
    }

    // ---- --reformat and --fit in the plan ----------------------------------

    /// What each mount point could become: every type but its own, null or the
    /// refusal it would get, which is never another mount point's.
    #[test]
    fn what_reformat_could_make() {
        // autorewritten
        let dump = sample::fittable();
        let choices = |l: &Layout, text: &str, args: &str| {
            let args: Vec<&str> = args.split_whitespace().collect();
            reformat_json(l, text, &options(&args))
        };
        let mut l = layout(&dump);
        let refusal = |to: &str| {
            let why = "GRUB reads /boot from it; under GRUB, --reformat makes ext4 only";
            format!(
                r#"{{"code": "reformat_refused", "reason": "grub_reads", "text": "--reformat /boot={to}: {why}"}}"#
            )
        };
        let of_dump = format!(
            r#"[{{"mount": "/", "type": "btrfs", "to": {{"ext4": null, "xfs": null}}}},
                {{"mount": "/boot", "type": "ext4", "to": {{"xfs": {}, "btrfs": {}}}}}]"#,
            refusal("xfs"),
            refusal("btrfs")
        );
        for args in ["", "--reformat /=ext4", "--reformat /boot=xfs"] {
            assert_json(choices(&l, &dump, args), &of_dump);
        }
        // In the plan, whose layout the run's own --reformat has edited.
        let on = Rescue::new("json-reformat");
        for args in ["--map vda=vdb", "--map vda=vdb --reformat /=ext4"] {
            let doc = on.doc(&dump, args);
            assert_json(doc.get("reformat").unwrap().clone(), &of_dump);
        }
        // The layout that --reformat has edited: still the dump's.
        l.v.put("load_reformat", Value::Arr(vec![]));
        assert_json(choices(&l, &dump, "--reformat /=ext4"), &of_dump);
        // Edited before it was given, a dump that can't be read again, and a
        // system whose own tools name its filesystems: none.
        let edited = l.v.compact();
        for (text, args) in [
            (dump.as_str(), ""),
            (edited.as_str(), "--reformat /=ext4"),
            ("{", "--reformat /=ext4"),
            ("{}", "--reformat /=ext4"),
        ] {
            assert_json(choices(&l, text, args), "[]");
        }
        let nixos = Layout::from_json(corpus("nixos2605")).unwrap();
        assert_json(choices(&nixos, "", ""), "[]");
    }

    /// Its mount points are fstab's, each once, on a filesystem --reformat
    /// knows.
    #[test]
    fn where_reformat_could_make_it() {
        // autorewritten
        let mut v = parsed(&sample::fittable());
        add(&mut v, &["storage", "fstab"], r#"{"file": "/nowhere"}"#);
        for (file, ty, dev) in [
            ("/", "xfs", "vda1"),
            ("relative", "ext4", "vda1"),
            ("/swap", "swap", "vda1"),
            ("/on-swap", "ext4", "vda2"),
            ("/on-none", "ext4", "sdz9"),
            ("/again", "auto", "vda1"),
        ] {
            let line = format!(
                r#"{{"file": "{file}", "type": "{ty}", "options": "defaults", "resolves_to": "{dev}"}}"#
            );
            add(&mut v, &["storage", "fstab"], &line);
        }
        let choices = reformat_json(&Layout::from_json(v).unwrap(), "", &options(&[]));
        let rows = choices.as_array().unwrap().iter();
        let rows: Vec<_> = rows
            .map(|r| (r.get_str("mount").unwrap(), r.get_str("type").unwrap()))
            .collect();
        assert_eq!(
            rows,
            [("/", "btrfs"), ("/boot", "ext4"), ("/again", "ext4")]
        );
    }

    /// `fit`'s figures, as the fit has them.
    #[test]
    fn a_fit_in_the_document() {
        // autorewritten
        let disk = DiskFit {
            disk: "vda".into(),
            target: "vdb".into(),
            by: By::FillLv,
            sector: 4096,
            old_size: 1,
            new_size: 2,
            old_last: 3,
            new_last: 4,
            part: Some(PartFit {
                number: 5,
                name: "vda5".into(),
                what: "LVM".into(),
                old_sectors: 7,
                new_sectors: 6,
            }),
            moved: vec![(8, -9), (10, 11)],
            fits: vec![DataFit {
                dev: "dm-1".into(),
                kind: "ext4".into(),
                size: 12,
                shrink: 13,
                used: 14,
                free: 15,
                need: 16,
            }],
            notes: strings(&["n"]),
            edits: vec![],
            unused_bytes: 17,
            stays: Some("s".into()),
            lv: Some(LvFit {
                name: "vg/root".into(),
                mount: None,
                what: "xfs".into(),
                old_bytes: 18,
                new_bytes: 19,
            }),
        };
        let bare = DiskFit {
            by: By::Pct(60),
            part: None,
            moved: vec![],
            fits: vec![],
            notes: vec![],
            lv: None,
            ..disk.clone()
        };
        let fit = Fit {
            disks: vec![disk, bare],
            ..Fit::default()
        };
        let sizes = r#""sector": 4096, "old_bytes": 1, "new_bytes": 2, "old_last_sector": 3, "new_last_sector": 4"#;
        let want = format!(
            r#"[{{"disk": "vda", "target": "vdb", "pct": "fill-lv", "flag": "--fit vda=fill-lv", {sizes},
                 "partition": {{"number": 5, "name": "vda5", "what": "LVM", "old_sectors": 7, "new_sectors": 6}},
                 "moved": [{{"number": 8, "sectors": -9}}, {{"number": 10, "sectors": 11}}],
                 "data": [{{"dev": "dm-1", "kind": "ext4", "size_bytes": 12, "shrink_bytes": 13, "used_bytes": 14, "free_bytes": 15, "need_bytes": 16}}],
                 "lv": {{"name": "vg/root", "mount": null, "what": "xfs", "old_bytes": 18, "new_bytes": 19}}, "notes": ["n"]}},
                {{"disk": "vda", "target": "vdb", "pct": 60, "flag": "--fit vda=60", {sizes},
                 "partition": null, "moved": [], "data": [], "lv": null, "notes": []}}]"#
        );
        for args in [["--fit", "vda=fill"], ["--fit-largest", "9"]] {
            assert_json(fit_json(&options(&args), &fit), &want);
        }
        assert_json(fit_json(&options(&[]), &fit), "[]");
    }

    /// On a disk of half the size the root gives way, and the swap behind it,
    /// which is where it was in the sample, moves with its end.
    #[test]
    fn a_fit_moves_what_is_behind() {
        // autorewritten
        let on = Rescue::new("json-fit");
        let dump = sample::fittable()
            .replace(r#""start_lba": 5861376"#, r#""start_lba": 1955840"#)
            .replace(
                r#""number": 2, "start_lba": 1955840"#,
                r#""number": 2, "start_lba": 29648896"#,
            );
        let doc = on.doc(&dump, "--map vda=vdc --erase vdc --fit vda=fill");
        assert_json(
            doc.get("fit").unwrap().clone(),
            r#"[{"disk": "vda", "target": "/dev/vdc", "pct": "fill", "flag": "--fit vda=fill", "sector": 512,
                 "old_bytes": 17179869184, "new_bytes": 8589934592, "old_last_sector": 33554431, "new_last_sector": 16777215,
                 "partition": {"number": 3, "name": "vda3", "what": "btrfs", "old_sectors": 27693056, "new_sectors": 10915840},
                 "moved": [{"number": 2, "sectors": -16777216}],
                 "data": [{"dev": "vda3", "kind": "btrfs", "size_bytes": 14178844672, "shrink_bytes": 8589934592,
                           "used_bytes": 2147483648, "free_bytes": 12031361024, "need_bytes": 9663676416}],
                 "lv": null, "notes": []}]"#,
        );
    }

    /// Where the list COMMANDS has the first step that MATCHES.
    #[track_caller]
    fn place(commands: &[Value], matches: impl Fn(&Value) -> bool) -> usize {
        let place = commands.iter().position(matches);
        place.unwrap_or_else(|| panic!("none in {commands:?}"))
    }

    /// The open stage's LV size gate SCRIPT run by sh, `lvs` a shell
    /// function that says THERE bytes: whether it passes, and what it says.
    fn lv_gate(script: &str, there: u64) -> (bool, String) {
        let out = Command::new("sh")
            .args(["-c", &format!("lvs() {{ echo '  {there}'; }}; {script}")])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), said)
    }

    /// `--fit SRC=fill-lv` (open question 37) in the plan document: `fit[].lv`
    /// (null for fill), `grow.lv` on the bigger candidate, the api's
    /// `fit_fill_lv`, and a `plan_sha256` of its own (the group's metadata
    /// and the mkfs size differ).  The open stage's LV size gate, before
    /// the group is activated, for both flags.
    #[test]
    fn fill_lv_in_the_plan() {
        // autorewritten
        const OLD: u64 = 3252 * 4_194_304;
        const NEW: u64 = 3508 * 4_194_304;
        assert!(FEATURES.contains(&"fit_fill_lv"));
        let on = Rescue::new("json-plan-fill-lv");
        on.tree.file(
            "/sys/block/vdb/size",
            format!("{}\n", 33_554_432 + 2_097_152),
        );
        let on_plain = sample::fittable_lvm(false);
        let run = |dump: &str, fit: &str| {
            on.doc(
                dump,
                &format!("--map vda=vdb --repo /srv/r --fit vda={fit}"),
            )
        };
        let (fill, fill_lv) = (run(&on_plain, "fill"), run(&on_plain, "fill-lv"));
        assert!(
            !codes(&fill_lv).contains(&"fit_refused"),
            "{:?}",
            codes(&fill_lv)
        );
        assert_ne!(fill.get_str("plan_sha256"), fill_lv.get_str("plan_sha256"));
        let fit = &fill.arr_at(&["fit"])[0];
        assert_eq!(
            (fit.get_str("pct"), fit.get("lv")),
            (Some("fill"), Some(&Value::Null))
        );
        let fit = &fill_lv.arr_at(&["fit"])[0];
        assert_eq!(fit.get_str("pct"), Some("fill-lv"));
        assert_eq!(fit.get_str("flag"), Some("--fit vda=fill-lv"));
        assert_json(
            fit.get("lv").unwrap().clone(),
            &format!(
                r#"{{"name": "vg0/root", "mount": "/", "what": "ext4", "old_bytes": {OLD}, "new_bytes": {NEW}}}"#
            ),
        );
        let grows = "vg0/root grows by 1 GiB (all 256 new extents), and its ext4 with it";
        assert!(list(fit, &["notes"]).contains(&grows), "{fit:?}");
        // The candidate's verdict: fill leaves / its size, fill-lv grows it.
        let vdb = entry(&fill, "candidates", "node", "vdb");
        let grow = entry(vdb, "sizes", "source", "vda").get("grow").unwrap();
        assert!(grow.get_str("mount_stays").is_some(), "{grow:?}");
        assert_json(
            grow.get("lv").unwrap().clone(),
            &format!(
                r#"{{"possible": true, "name": "vg0/root", "mount": "/", "old_bytes": {OLD}, "to_bytes": {NEW}, "why": null, "luks": false}}"#
            ),
        );
        // The open stage: the LV's size checked before vgchange, this
        // plan's for each flag.
        let gate = |c: &Value| c.compact().contains("-o lv_size vg0/root");
        let vgchange = |c: &Value| list(c, &["argv"]).first() == Some(&"vgchange");
        for (doc, bytes, others, made_by) in
            [(&fill, OLD, NEW, "fill-lv"), (&fill_lv, NEW, OLD, "fill")]
        {
            let open = doc.arr_at(&["open"]);
            let at = place(open, gate);
            assert!(at < place(open, vgchange), "{open:?}");
            let script = list(&open[at], &["argv"])[2];
            assert!(
                script.contains(&format!("[ \"$s\" = {bytes} ]")),
                "{script}"
            );
            // Run, with lvs saying the LV's size there: this plan's passes,
            // the other flag's is refused, named.
            assert_eq!(lv_gate(script, bytes), (true, String::new()));
            let (ok, said) = lv_gate(script, others);
            assert!(
                !ok && said.contains(&format!("--fit vda={made_by} made it")),
                "{said}"
            );
            assert!(said.contains("--erase /dev/vdb"), "{said}");
        }
        // Without fill or fill-lv: no gate.
        let open = run(&on_plain, "60").get("open").unwrap().compact();
        assert!(!open.contains("lv_size"), "{open}");
        // The PV inside LUKS on the partition, which status can't read
        // before the unlock: the gate comes after the open, before vgchange.
        let doc = run(&sample::fittable_lvm(true), "fill-lv");
        let open = doc.arr_at(&["open"]);
        let at = place(open, gate);
        let unlock = place(open, |c| c.compact().contains("cryptsetup open"));
        assert!(unlock < at && at < place(open, vgchange), "{open:?}");
        let script = list(&open[at], &["argv"])[2];
        assert!(script.contains("/dev/mapper/"), "{script}");
        let (ok, said) = lv_gate(script, OLD);
        assert!(!ok && said.contains("--fit vda=fill made it"), "{said}");
    }

    // ---- the stages that write a target (`RustAudit1` HD2-01) --------------

    /// An ext4 of UUID, as the sample's.
    fn ext4(uuid: &str) -> String {
        format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "{uuid}", "label": null, "block_size": 4096, "inode_size": 256, "inodes": 61056, "blocks_per_group": 32768,
               "features": ["has_journal", "ext_attr", "resize_inode", "dir_index", "filetype", "extent", "64bit", "flex_bg", "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize", "metadata_csum"],
               "hash_seed": "9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd", "flex_bg_size": 16, "reserved_blocks": 12211, "blocks": 244224}}"#
        )
    }

    const ROOT_UUID: &str = "0b0e2c6e-1111-4222-8333-444455556666";
    const SRV_UUID: &str = "0b0e2c6e-1111-4222-8333-444455556667";

    /// fstab's line for the ext4 of UUID on source device DEV, at FILE.
    fn fstab_line(uuid: &str, file: &str, dev: &str) -> String {
        format!(
            r#"{{"spec": "UUID={uuid}", "file": "{file}", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1, "resolves_to": "{dev}"}}"#
        )
    }

    /// The `writes` of the targets vdb and vdc in the plan of a BIOS dump of
    /// two 4 GiB disks restored to them: each DISKS a disk, its one partition
    /// and what that holds, and STORAGE the dump's other storage fields.
    fn writes(on: &Rescue, disks: [(&str, &str, &str); 2], storage: &str) -> [String; 2] {
        // autorewritten
        let disk = |(disk, part, content): (&str, &str, &str), signature: &str| {
            format!(
                r#"{{"name": "{disk}", "kind": "disk", "size_bytes": 4294967296, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null,
                  "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "{signature}"}},
                  "partitions": [{{"name": "{part}", "number": 1, "start_lba": 2048, "sectors": 8386560, "type": "0x83", "bootable": true, "content": {content}}}],
                  "content": null, "boot_code": {{"kind": "grub2"}}}}"#
            )
        };
        let dump = format!(
            r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "two"}}, "os": {{"id": "debian", "version_id": "13"}}, "firmware": {{"mode": "bios"}},
              "storage": {{"disks": [{}, {}], "lvm": {{"volume_groups": []}}, "zfs": {{"pools_from_labels": [], "tools": null}}, "btrfs": [], "xfs_external_logs": [], "mounts": [], "swaps": [], {storage}}},
              "boot": {{"loader": {{"name": "grub", "firmware": "bios", "via_shim": false}}, "efi": null, "grub": {{"debconf": {{"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}}},
                       "kernels": {{"installed": [{{"version": "6.12.48+deb13-amd64", "running": true}}]}}}}}}"#,
            disk(disks[0], "1f2e3d4c"),
            disk(disks[1], "1f2e3d4d")
        );
        let maps = format!("--map {}=vdb --map {}=vdc", disks[0].0, disks[1].0);
        let doc = on.doc(&dump, &maps);
        let targets = ["0", "1"].map(|i| doc.at(&["disks", i, "target"]).unwrap());
        assert_eq!(
            targets.map(|t| t.get_str("node")),
            [Some("vdb"), Some("vdc")]
        );
        targets.map(|t| list(t, &["writes"]).join(" "))
    }

    /// An md RAID1 over both disks, its ext4 made on /dev/md/0, which names
    /// neither target: both targets are written by assemble (mdadm --create)
    /// and by format (mke2fs on the array).
    #[test]
    fn writes_md_raid1_on_two_targets() {
        // autorewritten
        let member = |n: u32| {
            format!(
                r#"{{"type": "linux_raid_member", "usage": "raid", "uuid": "bc000000-0000-4000-8000-000000000003", "label": "two:0", "version": "1.2", "metadata": "1.2", "level": "raid1", "raid_disks": 2, "device_number": {n}}}"#
            )
        };
        let storage = format!(
            r#""md_arrays": [{{"name": "md0", "kind": "md", "size_bytes": 4291821568, "slaves": ["vda1", "vdb1"], "partitions": [], "content": {},
                "md": {{"level": "raid1", "raid_disks": 2, "metadata_version": "1.2", "chunk_size": 0, "layout": "0", "uuid": "bc000000:00004000:80000000:00000003", "name": "two:0", "devname": "0",
                        "members": [{{"device": "vda1", "slot": "0", "state": "in_sync"}}, {{"device": "vdb1", "slot": "1", "state": "in_sync"}}]}}}}],
              "dm_devices": [], "crypttab": null, "fstab": [{}]"#,
            ext4(ROOT_UUID),
            fstab_line(ROOT_UUID, "/", "md0")
        );
        let disks = [("vda", "vda1", &*member(0)), ("vdb", "vdb1", &*member(1))];
        let both = "partition assemble format";
        assert_eq!(
            writes(&Rescue::new("json-writes-md"), disks, &storage),
            [both, both]
        );
    }

    /// LUKS on vda1 (its ext4 made on /dev/mapper/NAME) beside a plain ext4 on
    /// vdb1: vda's target is written by assemble and format, vdb's by format
    /// alone.
    #[test]
    fn writes_luks_beside_plain() {
        // autorewritten
        const LUKS: &str = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "bc000000-0000-4000-8000-000000000011", "label": null, "version": "2"}"#;
        let storage = format!(
            r#""md_arrays": [],
              "dm_devices": [{{"name": "dm-0", "kind": "dm", "size_bytes": 4275044352, "slaves": ["vda1"], "partitions": [], "content": {},
                              "dm": {{"dm_name": "cryptroot", "mapper_path": "/dev/mapper/cryptroot", "target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "bc000000-0000-4000-8000-000000000011"}}}}],
              "crypttab": [{{"name": "cryptroot", "device": "UUID=bc000000-0000-4000-8000-000000000011", "key_file": null, "options": ["luks"], "resolves_to": "vda1"}}],
              "fstab": [{}, {}]"#,
            ext4(ROOT_UUID),
            fstab_line(ROOT_UUID, "/", "dm-0"),
            fstab_line(SRV_UUID, "/srv", "vdb1")
        );
        let disks = [("vda", "vda1", LUKS), ("vdb", "vdb1", &*ext4(SRV_UUID))];
        assert_eq!(
            writes(&Rescue::new("json-writes-luks"), disks, &storage),
            ["partition assemble format", "partition format"]
        );
    }

    /// A stage is a target's only where it makes something on that target's
    /// source disk: the disk that holds nothing to format gets no format.  Nor
    /// does one whose name only starts like that of the disk that does (sda
    /// and sdab, nvme0n1 and nvme0n10).
    #[test]
    fn writes_only_where_made() {
        // autorewritten
        let on = Rescue::new("json-writes-only");
        let fs = ext4(ROOT_UUID);
        let (made, bare) = ("partition format", "partition");
        for (a, b, root, want) in [
            (("vda", "vda1"), ("vdb", "vdb1"), "vda1", [made, bare]),
            (("sda", "sda1"), ("sdab", "sdab1"), "sdab1", [bare, made]),
            (
                ("nvme0n1", "nvme0n1p1"),
                ("nvme0n10", "nvme0n10p1"),
                "nvme0n10p1",
                [bare, made],
            ),
        ] {
            let disks =
                [a, b].map(|(disk, part)| (disk, part, if part == root { &*fs } else { "null" }));
            let line = fstab_line(ROOT_UUID, "/", root);
            let storage = format!(
                r#""md_arrays": [], "dm_devices": [], "crypttab": null, "fstab": [{line}]"#
            );
            assert_eq!(writes(&on, disks, &storage), want, "{root}");
        }
    }

    // ---- the events --------------------------------------------------------

    #[test]
    fn a_text_is_clipped_on_a_characters_boundary() {
        // autorewritten
        for (max, clip) in [
            (0, ""),
            (1, "a"),
            (2, "a"),
            (3, "aé"),
            (5, "aé"),
            (6, "aé€"),
            (7, "aé€b"),
            (99, "aé€b"),
        ] {
            assert_eq!(clipped("aé€b", max), clip, "{max}");
        }
    }

    /// An event line is as long as a reader takes, at most: its long strings go
    /// by their size and hash, those over 1024 bytes first, then 256, then 64.
    #[test]
    fn an_event_line_fits() {
        // autorewritten
        const MAX: usize = 64 * 1024;
        assert_eq!((EVENT_LINE_MAX, EVENT_TEXT_MAX), (MAX, 16 * 1024));
        // An event with N texts of each length, those over LEFT bytes by
        // their size and hash.
        let with = |texts: &[(usize, usize)], left: usize| {
            let mut all = Vec::new();
            for &(n, len) in texts {
                let text = "x".repeat(len);
                let value = if len <= left {
                    text.into()
                } else {
                    let hash = sha256_hex(text.as_bytes());
                    Obj::new()
                        .set("bytes", len as u64)
                        .set("sha256", hash)
                        .build()
                };
                all.extend(vec![value; n]);
            }
            event("e").set("in", Obj::new().set("texts", all)).build()
        };
        let short = [(1, 1025), (1, 1024), (1, 257)];
        // A line of the most bytes that fit, and MORE.
        let over = |more: usize| {
            let frame = with(&[&short[..], &[(1, 0)]].concat(), MAX).compact().len() + 1;
            [&short[..], &[(1, MAX - frame + more)]].concat()
        };
        for (texts, left, fits) in [
            (&over(0)[..], MAX, true),
            (&over(1), 1024, true),
            (&[(100, 257), (200, 256)], 256, true),
            (&[(200, 600), (1, 300)], 256, true),
            (&[(1, 257), (260, 256), (9, 64)], 64, true),
            (&[(560, 65), (460, 64)], 64, false),
        ] {
            let line = event_line(with(texts, MAX));
            let same = line == with(texts, left).compact() + "\n";
            assert!(same, "{texts:?}");
            assert_eq!(line.len() <= MAX, fits, "{texts:?}");
        }
    }

    #[test]
    fn the_start_event() {
        // autorewritten
        let l = layout(
            &sample::bios_mbr().replace(r#""schema": 1"#, r#""schema": 1, "generated": "THEN""#),
        );
        let start = |args: &[&str], stages: &[(&str, usize)], hash| {
            made_now(start_event(&l, &options(args), stages, hash))
        };
        let want = |commit: bool, rest: &str| {
            format!(
                r#"{{"event": "start", "format": "bko-holt-events", "schema": 1, "version": "{}", "generated": "NOW", "pid": {},
                    "commit": {commit}, "dry_run": {}, {rest}, "layout": {{"hostname": "deb13", "generated": "THEN"}}}}"#,
                env!("CARGO_PKG_VERSION"),
                std::process::id(),
                dry_run()
            )
        };
        let nothing = r#""stages": [], "stage_commands": {}, "plan_sha256": null, "log": null"#;
        assert_json(start(&[], &[], None), &want(false, nothing));
        let args = ["--commit", "--only", "mount"];
        let stages = [("mount", 3), ("boot", 0)];
        let two = format!(
            r#""stages": ["mount", "boot"], "stage_commands": {{"mount": 3, "boot": 0}}, "plan_sha256": "h", "log": "{RUN_DIR}/log/load.log""#
        );
        assert_json(start(&args, &stages, Some("h")), &want(true, &two));
    }

    #[test]
    fn a_steps_event() {
        // autorewritten
        const LONG: usize = 16 * 1024;
        let mut step = full_step();
        // (The last is long in bytes, not in characters.)
        step.argv = vec![
            "x".repeat(LONG),
            "x".repeat(LONG + 1),
            "é".repeat(LONG / 2 + 1),
        ];
        assert_json(
            cmd_event("boot", 2, 5, &step, true, Some((1, 3))),
            &format!(
                r#"{{"event": "cmd", "stage": "boot", "n": 2, "of": 5, "kind": "run", "argv": ["{}", {{"bytes": 16385, "sha256": "{}"}}, {{"bytes": 16386, "sha256": "{}"}}],
                    "env": [["LC_ALL", "C"], ["B", "2"], ["A", ""]], "why": "so", "path": null, "dev": null, "stdin_bytes": 3,
                    "private": false, "archiver": {{"part": 1, "parts": 3}}, "would": true}}"#,
                step.argv[0],
                sha256_hex(step.argv[1].as_bytes()),
                sha256_hex(step.argv[2].as_bytes())
            ),
        );
        let write = Cmd::write_file("/t/f", "ab".into()).private();
        assert_json(
            cmd_event("boot", 3, 5, &write, false, None),
            r#"{"event": "cmd", "stage": "boot", "n": 3, "of": 5, "kind": "write", "argv": [], "env": [], "why": null, "path": "/t/f",
                "dev": null, "stdin_bytes": 2, "private": true, "archiver": null, "would": false}"#,
        );
        let check = Cmd::read_back("/dev/vdb1", &Value::Null);
        let event = cmd_event("boot", 4, 5, &check, false, None);
        assert_eq!(event.get_str("dev"), Some("/dev/vdb1"));
    }

    #[test]
    fn the_failed_event() {
        // autorewritten
        let facts = FailFacts {
            status: Some(5),
            signal: Some(-9),
            tail: vec!["é".repeat(2049), "last".into()],
        };
        let step = Cmd::new(&["/sbin/mkfs", "-q"]);
        let text = "x".repeat(16 * 1024 + 1);
        assert_json(
            failed_event(
                Some("format"),
                Some(3),
                FailureCode::CmdFailed,
                Some(&step),
                &facts,
                &text,
                Some("/log"),
            ),
            &format!(
                r#"{{"event": "failed", "stage": "format", "n": 3, "code": "cmd_failed", "program": "mkfs", "argv": ["/sbin/mkfs", "-q"],
                    "status": 5, "signal": -9, "text": "{}", "tail": ["{}", "last"], "log": "/log"}}"#,
                &text[1..],
                "é".repeat(2048)
            ),
        );
        // The run's own failure: no step.
        assert_json(
            failed_event(
                None,
                None,
                FailureCode::LockHeld,
                None,
                &FailFacts::default(),
                "held",
                None,
            ),
            r#"{"event": "failed", "stage": null, "n": null, "code": "lock_held", "program": null, "argv": null,
                "status": null, "signal": null, "text": "held", "tail": [], "log": null}"#,
        );
    }

    #[test]
    fn the_program_a_step_runs() {
        // autorewritten
        for (argv, program) in [
            ("", None),
            ("/usr/sbin/mkfs.ext4 -L chroot", Some("mkfs.ext4")),
            ("chroot /t grub-install /dev/vda", Some("grub-install")),
            (
                "chroot /t env A=1 B=/x=y /sbin/update-grub C=2",
                Some("update-grub"),
            ),
            ("/usr/bin/env A=1 mke2fs", Some("mke2fs")),
            ("env -u=A mke2fs", Some("-u=A")),
            ("env chroot /t env sh -c true", Some("sh")),
            (
                "chroot /t sh -c KEEP sh grub-install --target=x",
                Some("grub-install"),
            ),
            (
                "sh -c KEEP sh env A=1 /sbin/grub2-install",
                Some("grub2-install"),
            ),
            ("sh -c true sh grub-install", Some("sh")),
            ("sh KEEP -c sh grub-install", Some("sh")),
            // Nothing behind them.
            ("/sbin/chroot /t", Some("chroot")),
            ("chroot", Some("chroot")),
            ("env A=1", Some("env")),
            ("/bin/sh -c KEEP", Some("sh")),
            ("vgcfgrestore -f x vg", Some("vgcfgrestore")),
        ] {
            let words = argv.split_whitespace();
            let words = words.map(|w| if w == "KEEP" { GRUB_KEEP_FALLBACK } else { w });
            let step = Cmd::new(&words.collect::<Vec<_>>());
            assert_eq!(program_of(&step).as_deref(), program, "{argv}");
        }
        // vgcfgrestore's, behind its look at the mappings.
        let opened = super::super::vgname::Opened {
            name: "vg".into(),
            uuid: None,
        };
        let step =
            super::super::vgname::restore_step(&[opened], "vg", Cmd::new(&["vgcfgrestore", "vg"]));
        assert_eq!(step.argv[0], "sh");
        assert_eq!(program_of(&step).as_deref(), Some("vgcfgrestore"));
    }

    #[test]
    fn the_end_event() {
        // autorewritten
        assert_json(
            end_event(0, false, 2.0, 0),
            r#"{"event": "end", "exit": 0, "stopped": false, "secs": 2.0}"#,
        );
        assert_json(
            end_event(5, true, 0.25, 1),
            r#"{"event": "end", "exit": 5, "stopped": true, "secs": 0.25, "snapshots_missing": 1}"#,
        );
        for (millis, seconds) in [(0, 0.0), (4, 0.0), (5, 0.01), (1234, 1.23), (61_996, 62.0)] {
            let took = secs(std::time::Duration::from_millis(millis));
            assert!((took - seconds).abs() < 1e-9, "{millis}: {took}");
        }
    }

    #[test]
    fn colour_codes_are_stripped() {
        // autorewritten
        for (line, plain) in [
            ("", ""),
            ("é [31m", "é [31m"),
            ("\u{1b}[1;31mred\u{1b}[0m é", "red é"),
            ("a\u{1b}[@b\u{1b}[5~c\u{1b}[?25hd", "abcd"),
            ("\u{1b}[\u{1b}[1mx", "1mx"),
            // Not a code of these, and one cut short.
            ("a\u{1b}(Bb\u{1b}", "a(Bb"),
            ("\u{1b}\u{1b}[mx", "x"),
            ("a\u{1b}[31", "a"),
        ] {
            assert_eq!(strip_ansi(line), plain, "{line:?}");
        }
    }

    #[test]
    fn what_the_archiver_says() {
        // autorewritten
        let all = r#" {"message_type": "status", "bytes_done": 3, "total_bytes": 9, "seconds_elapsed": 1}"#;
        for (line, status) in [
            (all, Some((Some(3), Some(9), Some(1)))),
            (
                r#"{"message_type": "status", "total_bytes": "9"}"#,
                Some((None, None, None)),
            ),
            (r#"{"message_type": "summary", "bytes_done": 3}"#, None),
            (r#"{"bytes_done": 3}"#, None),
            (r#"{"message_type": "status""#, None),
            (r#"["status"]"#, None),
            ("restoring", None),
            ("", None),
        ] {
            assert_eq!(archiver_status(line), status, "{line}");
        }
        for (line, warning) in [
            (
                "[WARN] restore /a b: no: such\n",
                Some(("restore /a b: no: such", Some("/a b"))),
            ),
            (
                "12:00 \u{1b}[33m[WARN]\u{1b}[0m restore /a",
                Some(("restore /a", None)),
            ),
            (
                "[WARN] restore /a:b: no",
                Some(("restore /a:b: no", Some("/a:b"))),
            ),
            (
                "[WARN] can't restore /a: no",
                Some(("can't restore /a: no", None)),
            ),
            ("[WARN] slow: [WARN] x  ", Some(("slow: [WARN] x", None))),
            ("[WARN]", None),
            ("[INFO] restore /a: b", None),
        ] {
            let got = archiver_warning(line);
            let got = got
                .as_ref()
                .map(|(text, item)| (text.as_str(), item.as_deref()));
            assert_eq!(got, warning, "{line:?}");
        }
    }
}
