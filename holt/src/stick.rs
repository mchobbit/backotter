//! `bko-holt stick --json`: the rescue stick's config partition, read for
//! bko-rescue (holt-json.md, "bko-holt-stick"; rescue-tui.md's D11).
//!
//! The partition is found the way stick-config.md's "Finding the config at
//! boot" says: on the disk this system booted from only (the disk casper
//! mounted at /cdrom on Linux, the root file system's on the BSDs, /boot's
//! on Haiku), never by a scan for the label; on illumos, whose root is a RAM
//! disk on no disk, the disk whose partition of the marker's number has the
//! marker's size, FAT label and volume serial, and two such disks are
//! `two_sticks`.  On Linux the disk found is held to bko-stick-lib's
//! two-stick guard (`two_sticks_linux`; ro-boot.md, "Two sticks"): another
//! stick that could be the one this system came from is `two_sticks` too.
//! It is read through that disk's own device (on Linux the partition's, as
//! it is now: `Sys::open_part`) by fatfs.rs,
//! mounted nowhere, and nothing on it is trusted: each file has its limit,
//! each machine's system.json its checksum.
//!
//! Linux, when the stick this system was started from isn't there to read
//! (pulled after a run from RAM, or another stick in its place), the copy
//! key-access made of the partition at boot (`RAM_COPY`,
//! docs/design/rescue-ram.md, R5) is read instead, the same way: each file
//! its limit, each system.json its checksum.  `config_from` says which was
//! read, `ram_copy` the copy's source.json.  A stick that is there is
//! always read: it is the fresher copy.
//!
//! The layout isn't in the document: only what the Machine screen shows of
//! each machine, its state, and whether its system.json carries a layout
//! (`layout`: present, left out and why, or none; holt-json.md's open
//! question 18), judged from the parsed file as `stick --copy` judges it,
//! without reading the layout itself.  `settings.json` (stick-config.md's
//! "settings.json, and editing by hand"; holt-json.md's open question 4) gives
//! the stick's name and each machine's `repository_url` override; one that
//! can't be read applies nothing, and a note says why.  An older stick's
//! `settings.toml` is never read, which a note says.
//!
//! `bko-holt stick --copy INSTALL_ID OUT --json` (holt-json.md's open
//! question 8, "bko-holt-stick-copy") reads the partition exactly so, and
//! writes the disk layout the chosen machine's system.json carries (its
//! `layout`, a `bko-holt dump` document) to OUT, a new private file: parsed
//! from the bytes whose checksum was checked, with no second read of the
//! stick between the check and the write, and printed as dump prints it.
//! So OUT is byte for byte the dump only when system.json holds it as dump
//! printed it; it is always the same JSON.  Only the asked machine's
//! system.json is read.
//!
//! `bko-holt stick --boot-default ID [--boot-timeout N]` and
//! `--boot-default none` write or remove the stick's `backotter/boot.env`,
//! its GRUB menu's own default (docs/design/boot-menu.md, step B4): the
//! one write here, in `boot`.

pub mod boot;

use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::fatfs::{Entry, Volume};
use crate::json::{Obj, Value};
use crate::load::jsonout;
use crate::other::{Family, RawDisk};
use crate::sys::Sys;

pub const USAGE: &str = "Usage: bko-holt stick --json
       bko-holt stick --copy INSTALL_ID OUT --json
       bko-holt stick --boot-default ID [--boot-timeout N] [--json]
       bko-holt stick --boot-default none [--json]

Reads the BackOtter rescue stick's config partition (backotter/ on its
BACKOTTER partition) off the disk this system was started from, without
mounting it (on Linux, once that stick is gone, the copy made of it at
boot in /run/backotter/config), and writes what it holds as one JSON document
(`bko-holt-stick`, docs/design/holt-json.md) on standard output: the
partition's state, and each machine's hostname, OS, backup time and
sequence, DMI UUID, repository, checksum state and whether its system.json
carries the disk layout.  For bko-rescue; run it as root, on the rescue
stick.

  --json          the document (the only form there is)
  --copy INSTALL_ID OUT
                  write the disk layout that machine's system.json carries
                  (the `bko-holt dump` in its `layout`), once the file's
                  checksum is checked, to OUT for `bko-holt load`: a new file
                  (mode 0600) in a directory of bko-holt's own user that no
                  one else may enter.  The document is then
                  `bko-holt-stick-copy`, or `bko-holt-error` saying why not
  --boot-default ID
                  Linux sticks: make the stick's boot menu boot entry ID by
                  itself once it has shown for --boot-timeout seconds, for a
                  computer reached only over the network.  ID is one of
                  other>bko-rescue, other>bko-rescue-nomodeset,
                  other>bko-rescue-serial, other>bko-rescue-toram and
                  other>bko-rescue-toram-serial: the BackOtter menu, which
                  writes nothing without a person.  Their paths in the older
                  menus are taken too: other>advanced>bko-rescue and so on,
                  and from before Other Options advanced>bko-rescue,
                  advanced>bko-rescue-nomodeset and
                  advanced>more>bko-rescue-serial, -toram and -toram-serial,
                  which boot on a stick of any menu; a stick whose menu is
                  older than a path refuses it.  Written as
                  backotter/boot.env on the config partition of the stick
                  this system was started from (mounted for the write).
                  `none` removes the file: the menu waits for a key again.
                  It prints one line, or with --json the document
                  `bko-holt-stick-boot`
  --boot-timeout N
                  with --boot-default ID: the seconds the menu shows first,
                  1 to 3600 (default 10)
  --sysroot DIR   read a Linux tree under DIR (its proc/, sys/, dev/ and
                  cdrom/) instead of this system, running no commands; for
                  tests
  -h, --help      show this help

Exit status: 0 when the config partition was read (with --copy: and OUT
written; with --boot-default: and boot.env written or removed), 1 when it
is missing, damaged or unreadable, or with --copy when the machine's layout
can't be had (the document says why), or with --boot-default when boot.env
couldn't be written or removed, or the stick's image is too old to read it
(nothing written), 2 for bad arguments, an OUT that isn't a new
file in a private directory, or --boot-default not as root or under
BKO_HOLT_NO_COMMIT.
";

/// The system.json schemas this bko-holt reads.
pub const SYSTEM_SCHEMAS: &[u64] = &[1];

/// The dump schemas an image's bko-holt reads when its marker names none:
/// images built before markers carried `dump_schemas` (2026-11-26), whose
/// bko-holt reads dump schema 1 only (holt-json.md's open question 11).
pub const DUMP_SCHEMAS_UNNAMED: &[u64] = &[1];

/// The most machine directories listed; a stick with more says so.
pub const MACHINES_MAX: usize = 64;

/// The biggest system.json read (every image's config partition is 256 MiB
/// since 2026-11-26; a dump with ESP images can be tens of MiB).  The
/// backup tool writes none bigger (`room_check`).
pub const SYSTEM_MAX: u64 = 64 << 20;

/// The biggest marker, stick.json and system.json.sha256 read.
const SMALL_MAX: u64 = 64 << 10;

/// The longest string field passed on from a system.json (a hostname, a
/// URL, the hint): one longer makes the machine `unreadable`.
pub const FIELD_MAX: usize = 4096;

/// The members of system.json's `backup.repository.drive` a row passes on
/// (bko-backup's local drive: docs/design/bko-backup.md, "Targets and
/// repository layout"), each a string or null.
pub const REPO_DRIVE_KEYS: [&str; 6] = ["uuid", "label", "serial", "fstype", "path", "luks_uuid"];

/// The biggest `keyboard` or `time` section passed on, as compact JSON:
/// a bigger one of system.json's own makes the machine `unreadable`, a
/// bigger one in its layout is passed as null.
pub const SECTION_MAX: usize = 16 << 10;

/// Whether a machine's `keyboard` and `time` come from its layout (the
/// dump's own sections, RT10l) when system.json has none of its own: a
/// default taken at RT10l, so the stick offers the machine's layout and
/// shows its zone before the backup tool writes them (holt-json.md,
/// "What RT10l built").
pub const SECTIONS_FROM_LAYOUT: bool = true;

/// Where system.json keeps the password hint (rescue-screens' open
/// question 2, a new field the backup tool isn't writing yet): top level.
pub const HINT_KEY: &str = "password_hint";

/// DMI system UUIDs firmware gives every machine of a kind, so naming no
/// one computer (as dmidecode and fwupd treat them): never "this computer".
/// All zeros and all Fs are told by `dmi_uuid_names_one`; these are the
/// rest, lower case.
pub const DMI_UUID_PLACEHOLDERS: &[&str] = &[
    // AMI's and many boards' "To be filled by O.E.M." UUID.
    "03000200-0400-0500-0006-000700080009",
    "12345678-1234-5678-90ab-cddeefaabbcc",
];

/// Where system.json carries the disk layout (holt-json.md, open question 8,
/// a default chosen where the backup tool's spec was open): the whole
/// `bko-holt dump` document, as this top-level member.
pub const LAYOUT_KEY: &str = "layout";

/// Where system.json says when the machine's backups began to hold their
/// own system.json (holt-json.md's open question 22): the time of the
/// first snapshot whose read-back passed, `YYYY-MM-DDTHH:MM:SSZ`; absent
/// until there is one (a null is read as absent).  The stick's copy
/// carries it; `stick --json` passes it on in the machine's row.
pub const LAYOUTS_SINCE_KEY: &str = "layouts_since";

/// The config partition's directory, and the machines' under it.
const DIR: &str = "backotter";
const MACHINES: &str = "backotter/machines";

/// `bko-holt stick ARGS`: the exit status.
pub fn main(args: &[String]) -> u8 {
    // --copy takes two values, and jsonout's flag places skip one.  The
    // help is looked for with both left out, so `--copy ID -h` is bad
    // arguments, not the help; --json with the first only, so a --copy
    // short of OUT (`--copy ID --json`) is still refused as JSON.
    const VALUE_FLAGS: &[&str] = &["--sysroot", "--copy", "--boot-default", "--boot-timeout"];
    if jsonout::asks_for_help(
        &without_copy_values(args),
        &["--sysroot", "--boot-default", "--boot-timeout"],
    ) {
        print!("{USAGE}");
        return 0;
    }
    let json = jsonout::find_json_flag(args, VALUE_FLAGS).is_some();
    let refuse = |code: jsonout::ErrorCode, line: String| -> u8 {
        if json {
            jsonout::write_stdout(&jsonout::error_doc(2, code, &line));
        }
        eprintln!("{line}\n\n{USAGE}");
        2
    };
    if let Some(e) = jsonout::schema_error(args, VALUE_FLAGS) {
        return refuse(
            jsonout::ErrorCode::SchemaUnknown,
            format!("bko-holt stick: {e}"),
        );
    }
    let mut sysroot: Option<String> = None;
    let mut copy: Option<(String, String)> = None;
    let mut boot_default: Option<String> = None;
    let mut boot_timeout: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            a if jsonout::is_json_flag(a) => {}
            "--sysroot" => match it.next() {
                Some(d) if std::path::Path::new(d).is_dir() => sysroot = Some(d.clone()),
                Some(d) => {
                    return refuse(
                        jsonout::ErrorCode::BadArgs,
                        format!("bko-holt stick: --sysroot {d}: not a directory"),
                    );
                }
                None => {
                    return refuse(
                        jsonout::ErrorCode::BadArgs,
                        "bko-holt stick: --sysroot needs a directory".into(),
                    );
                }
            },
            "--copy" if copy.is_some() => {
                return refuse(
                    jsonout::ErrorCode::BadArgs,
                    "bko-holt stick: --copy is given twice".into(),
                );
            }
            "--copy" => match (it.next(), it.next()) {
                (Some(id), Some(out)) if !out.starts_with('-') => {
                    copy = Some((id.clone(), out.clone()));
                }
                _ => {
                    return refuse(
                        jsonout::ErrorCode::BadArgs,
                        "bko-holt stick: --copy needs an install ID and the file to write".into(),
                    );
                }
            },
            "--boot-default" | "--boot-timeout" => {
                let slot = if a == "--boot-default" {
                    &mut boot_default
                } else {
                    &mut boot_timeout
                };
                if slot.is_some() {
                    return refuse(
                        jsonout::ErrorCode::BadArgs,
                        format!("bko-holt stick: {a} is given twice"),
                    );
                }
                match it.next() {
                    Some(v) => *slot = Some(v.clone()),
                    None => {
                        return refuse(
                            jsonout::ErrorCode::BadArgs,
                            format!("bko-holt stick: {a} needs a value"),
                        );
                    }
                }
            }
            other => {
                return refuse(
                    jsonout::ErrorCode::BadArgs,
                    format!("bko-holt stick: unknown argument {other:?}"),
                );
            }
        }
    }
    if boot_default.is_some() || boot_timeout.is_some() {
        return boot_main(
            boot_default.as_deref(),
            boot_timeout.as_deref(),
            copy.is_some(),
            sysroot,
            json,
            &refuse,
        );
    }
    if !json {
        eprint!(
            "bko-holt stick: say --json: it writes the stick's config as JSON, for bko-rescue\n\n{USAGE}"
        );
        return 2;
    }
    if let Some((id, out)) = &copy {
        // Both checked before the stick is read, as recovery-words checks
        // its OUT before a word.  An ID that isn't one isn't echoed.
        if !is_uuid(id) {
            return refuse(jsonout::ErrorCode::BadArgs, "bko-holt stick --copy: INSTALL_ID isn't an install ID (a UUID, the name of its directory under backotter/machines/)".into());
        }
        if !std::path::Path::new(out).is_absolute() {
            return refuse(
                jsonout::ErrorCode::OutUnsafe,
                "bko-holt stick --copy: OUT isn't an absolute path".into(),
            );
        }
        if let Some(why) = crate::recoverycmd::out_unsafe(out) {
            return refuse(
                jsonout::ErrorCode::OutUnsafe,
                format!("bko-holt stick --copy: {out}: {why}"),
            );
        }
    }
    let (sys, fam) = match sysroot {
        // A tree's files are images anyone may read: as root for the reads.
        Some(d) => (
            Sys::new(d, Box::new(crate::sys::FakeRunner::default()), true),
            None,
        ),
        None => (Sys::host(), Family::current()),
    };
    let Some((id, out)) = copy else {
        let (doc, code) = document(&sys, fam);
        jsonout::write_stdout(&jsonout::line(&doc));
        return code;
    };
    match copy_layout(&sys, fam, &id, std::path::Path::new(&out)) {
        Ok(doc) => {
            jsonout::write_stdout(&jsonout::line(&doc));
            0
        }
        Err((code, line)) => {
            jsonout::write_stdout(&jsonout::error_doc(1, code, &line));
            eprintln!("{line}");
            1
        }
    }
}

/// `stick --boot-default ID [--boot-timeout N]` (`boot`), its arguments
/// parsed: the exit status.  REFUSE says a refusal of exit 2.
fn boot_main(
    id: Option<&str>,
    timeout: Option<&str>,
    copy: bool,
    sysroot: Option<String>,
    json: bool,
    refuse: &dyn Fn(jsonout::ErrorCode, String) -> u8,
) -> u8 {
    use jsonout::ErrorCode;
    let Some(id) = id else {
        return refuse(
            ErrorCode::BadArgs,
            "bko-holt stick: --boot-timeout goes with --boot-default".into(),
        );
    };
    if copy {
        return refuse(
            ErrorCode::BadArgs,
            "bko-holt stick: --boot-default and --copy are two commands: give one".into(),
        );
    }
    let choice = match boot::parse_choice(id, timeout) {
        Ok(c) => c,
        Err(e) => return refuse(ErrorCode::BadArgs, e),
    };
    if let Some(v) = jsonout::no_commit() {
        return refuse(
            ErrorCode::NoCommit,
            format!(
                "bko-holt stick: {}={v} is set (a dry run), so --boot-default is refused; nothing was written to the stick",
                jsonout::NO_COMMIT_VAR
            ),
        );
    }
    let sys = match sysroot {
        Some(d) => Sys::new(d, Box::new(crate::sys::FakeRunner::default()), true),
        None => {
            if let Some(f) = Family::current() {
                return refuse(
                    ErrorCode::BadArgs,
                    format!("bko-holt stick: --boot-default is for the Linux image's boot menu; this is {f:?}, whose image has its own loader"),
                );
            }
            Sys::host()
        }
    };
    let r = boot::set(&sys, &choice);
    // A refusal's line comes first (it carries the warning it was for).
    let said = r.as_ref().err().map(|(_, _, line)| line.clone());
    if let Some(line) = &said {
        eprintln!("{line}");
    }
    for w in sys.warnings() {
        if !said.as_deref().is_some_and(|l| l.contains(w.as_str())) {
            eprintln!("bko-holt stick: {w}");
        }
    }
    match r {
        Ok(doc) => {
            if json {
                jsonout::write_stdout(&jsonout::line(&doc));
            } else {
                jsonout::write_stdout(&(boot::text(&doc) + "\n"));
            }
            0
        }
        Err((code, exit, line)) => {
            if json {
                jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
            }
            exit
        }
    }
}

/// ARGS without the two values of each `--copy` (up to `--`).
fn without_copy_values(args: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        v.push(a.clone());
        if a == "--" {
            v.extend(it.cloned());
            break;
        }
        if a == "--copy" {
            it.next();
            it.next();
        }
    }
    v
}

/// What the image's marker (`/.disk/backotter.json`) says of the config
/// partition, and which system.json and dump schemas the image reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub image_id: String,
    pub platform: Option<String>,
    pub built: Option<String>,
    pub number: u32,
    pub sectors: u64,
    pub label: String,
    pub fat_serial: String,
    pub system_schemas: Vec<u64>,
    /// The dump schemas the image's bko-holt load reads, as the image build
    /// took them from its `bko-holt --version --json`; None in a marker
    /// from before they were recorded (see `dump_schemas_read`).
    pub dump_schemas: Option<Vec<u64>>,
    /// The image's bko-holt's api `features`, as the image build took them
    /// from its `bko-holt --version --json`; None in a marker from before
    /// they were recorded (holt-json.md's open question 21), whose image
    /// predates them all as far as the write-time check is concerned.
    pub holt_features: Option<Vec<String>>,
}

impl Marker {
    /// The dump schemas the image's bko-holt load reads: the marker's, or
    /// `DUMP_SCHEMAS_UNNAMED` for a marker that names none.
    pub fn dump_schemas_read(&self) -> &[u64] {
        self.dump_schemas.as_deref().unwrap_or(DUMP_SCHEMAS_UNNAMED)
    }
}

/// Where the marker is: on the medium casper mounted (Linux), in /boot
/// (Haiku), else in the root file system.
pub fn marker_path(fam: Option<Family>) -> &'static str {
    match fam {
        None => "/cdrom/.disk/backotter.json",
        Some(Family::Haiku) => "/boot/.disk/backotter.json",
        Some(_) => "/.disk/backotter.json",
    }
}

/// The marker's fields, from its JSON TEXT.
pub fn parse_marker(text: &str) -> Result<Marker, String> {
    let v = crate::json::parse(text).map_err(|e| format!("not JSON ({e})"))?;
    if v.get_str("format") != Some("backotter-image") {
        return Err("its format isn't backotter-image".into());
    }
    let s = |k: &str| v.get_str(k).map(str::to_string);
    let c = v
        .get("config_partition")
        .ok_or("it has no config_partition")?;
    let number = c
        .get_u64("number")
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1..=128).contains(n))
        .ok_or("config_partition.number isn't a partition's number")?;
    let sectors = c
        .get_u64("sectors")
        .filter(|n| *n > 0)
        .ok_or("config_partition.sectors isn't a size")?;
    Ok(Marker {
        image_id: s("image_id").ok_or("it has no image_id")?,
        platform: s("platform"),
        built: s("built"),
        number,
        sectors,
        label: c
            .get_str("label")
            .ok_or("config_partition.label is missing")?
            .to_string(),
        fat_serial: c
            .get_str("fat_serial")
            .ok_or("config_partition.fat_serial is missing")?
            .to_string(),
        system_schemas: v
            .get_arr("system_schemas")
            .map(|a| a.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default(),
        dump_schemas: v
            .get_arr("dump_schemas")
            .map(|a| a.iter().filter_map(Value::as_u64).collect()),
        holt_features: v.get_arr("holt_features").map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        }),
    })
}

/// A state of the config partition other than `ok`, and why.
#[derive(Debug, Clone, PartialEq)]
struct NotOk {
    state: &'static str,
    why: String,
}

fn not_ok(state: &'static str, why: impl Into<String>) -> NotOk {
    NotOk {
        state,
        why: why.into(),
    }
}

/// The boot disk, and the config partition on it.
#[derive(Debug, Clone)]
struct Located {
    node: String,
    found_by: &'static str,
    disk: RawDisk,
    /// The partition's offset and size on the disk, in bytes.
    start: u64,
    size: u64,
    /// Its own device, when the system names one.
    dev: Option<String>,
}

impl Located {
    /// The partition, to read, and the byte it starts at in what was opened:
    /// its own device on Linux (`Sys::open_part`), elsewhere its disk's.
    fn open(&self, sys: &Sys, fam: Option<Family>) -> Option<(FileSource, u64)> {
        match &self.dev {
            Some(dev) if fam.is_none() => sys.open_part(dev, &self.disk.path, self.start),
            _ => Some((crate::other::open(sys, &self.disk)?, self.start)),
        }
    }
}

/// The `bko-holt-stick` document for this system (FAM: Linux when None),
/// and the exit status: 0 when the config partition was read, else 1.
pub fn document(sys: &Sys, fam: Option<Family>) -> (Value, u8) {
    let s = scan(sys, fam, None);
    (s.doc, s.code)
}

/// What `scan` found.
struct Scan {
    doc: Value,
    code: u8,
    /// The system.json bytes read of each machine directory named KEEP.
    kept: Vec<(String, Option<Vec<u8>>)>,
    /// With KEEP, the other machine directories, counted and not read.
    others: usize,
}

/// As `document`; with KEEP (--copy), only the machine directories named
/// KEEP (case aside) are read and judged, their system.json bytes kept
/// with the directory's name, and the rest are only counted: one machine's
/// copy doesn't read every machine's system.json.
fn scan(sys: &Sys, fam: Option<Family>, keep: Option<&str>) -> Scan {
    let mut d = Doc {
        boot_disk: Value::Null,
        partition: None,
        label: None,
        dev: None,
        image: Value::Null,
        stick: Value::Null,
        machines: Vec::new(),
        notes: Vec::new(),
        keep: keep.map(str::to_string),
        kept: Vec::new(),
        others: 0,
        from: None,
        ram_copy: Value::Null,
    };
    let r = read(sys, fam, &mut d);
    let (state, why) = match &r {
        Ok(()) => ("ok", None),
        Err(n) => (n.state, Some(n.why.clone())),
    };
    if r.is_err() {
        d.stick = Value::Null;
        d.machines.clear();
        d.kept.clear();
        d.others = 0;
        d.from = None;
    }
    let here_uuid = dmi_uuid_here(sys, fam);
    let mine = this_computer(&d.machines, here_uuid.as_deref());
    if mine.len() > 1 {
        // Cloned machines, or one reinstalled under a new install ID: the
        // UUID can't tell which, and the wrong one would be preselected.
        d.notes.push(note("this_computer_ambiguous", format!("{} machines on the stick were backed up from a computer with this one's DMI UUID: none is taken for this computer, choose by name", mine.len())));
    }
    for (k, m) in d.machines.iter_mut().enumerate() {
        m.put("this_computer", mine.len() == 1 && mine[0] == k);
    }
    let config = Obj::new()
        .set("state", state)
        .set("partition", d.partition)
        .set("label", d.label)
        .set("why", why)
        .set("dev", d.dev);
    let doc = jsonout::header("bko-holt-stick")
        .set("boot_disk", d.boot_disk)
        .set("config", config)
        .set("config_from", d.from)
        .set("ram_copy", d.ram_copy)
        .set("image", d.image)
        .set("stick", d.stick)
        .set("here", Obj::new().set("dmi_uuid", here_uuid))
        .set("machines", d.machines)
        .set("notes", d.notes)
        .build();
    Scan {
        doc,
        code: if state == "ok" { 0 } else { 1 },
        kept: d.kept,
        others: d.others,
    }
}

/// `stick --copy ID OUT`: the `bko-holt-stick-copy` document once machine
/// ID's layout is in OUT (checked by the caller to be a new file in a
/// private directory), else the refusal's code and line.  The layout is
/// the system.json bytes whose checksum `scan` checked, held since and
/// parsed, printed as dump prints it: the stick isn't read again.
pub fn copy_layout(
    sys: &Sys,
    fam: Option<Family>,
    id: &str,
    out: &std::path::Path,
) -> Result<Value, (jsonout::ErrorCode, String)> {
    use jsonout::ErrorCode as E;
    let say = |what: String| format!("bko-holt stick --copy: {what}");
    let Scan {
        doc,
        code,
        kept,
        others,
    } = scan(sys, fam, Some(id));
    if code != 0 {
        let state = doc.str_at(&["config", "state"]).unwrap_or("unreadable");
        let why = doc.str_at(&["config", "why"]).unwrap_or("");
        return Err((
            E::ConfigNotOk,
            say(format!("the config partition is {state}: {why}")),
        ));
    }
    let rows: Vec<&Value> = doc
        .arr_at(&["machines"])
        .iter()
        .filter(|m| {
            m.get_str("install_id")
                .is_some_and(|x| x.eq_ignore_ascii_case(id))
        })
        .collect();
    let row = match rows.as_slice() {
        [r] => *r,
        [] => {
            let n = doc.arr_at(&["machines"]).len() + others;
            let over = doc
                .arr_at(&["notes"])
                .iter()
                .any(|x| x.get_str("code") == Some("machines_over_limit"));
            let more = if over {
                format!(" (it lists the first {MACHINES_MAX} by name)")
            } else {
                String::new()
            };
            return Err((
                E::NoSuchMachine,
                say(format!("the stick has no machine {id}: it has {n}{more}")),
            ));
        }
        many => {
            return Err((
                E::TwoMachines,
                say(format!(
                    "{} directories of {MACHINES}/ are named {id}, case aside: it can't tell which is the machine's",
                    many.len()
                )),
            ));
        }
    };
    let path = row.get_str("path").unwrap_or_default().to_string();
    let host = row
        .get_str("hostname")
        .map(|h| format!(" ({h})"))
        .unwrap_or_default();
    match row.get_str("state") {
        Some("ok") => {}
        st => {
            return Err((
                E::MachineNotOk,
                say(format!(
                    "machine {id}{host} is {}: {}",
                    st.unwrap_or("unreadable"),
                    row.get_str("why").unwrap_or("")
                )),
            ));
        }
    }
    // Its row is ok: its bytes were kept, are JSON and passed the checksum.
    let body = kept
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(id))
        .and_then(|(_, b)| b)
        .ok_or_else(|| {
            (
                E::MachineNotOk,
                say(format!("{path} wasn't kept as it was read")),
            )
        })?;
    let v = std::str::from_utf8(&body)
        .ok()
        .and_then(|t| crate::json::parse(t).ok())
        .ok_or_else(|| (E::MachineNotOk, say(format!("{path} isn't JSON"))))?;
    let layout = match v.get(LAYOUT_KEY) {
        Some(l @ Value::Obj(_)) => l,
        Some(_) => {
            return Err((
                E::NoLayout,
                say(format!(
                    "{path}'s \"{LAYOUT_KEY}\" isn't a bko-holt dump document: it carries no disk layout"
                )),
            ));
        }
        None => {
            return Err((
                E::NoLayout,
                say(match left_out(&v) {
                    Some(why) => format!(
                        "{path} carries no disk layout: {why}. The backup holds the layout; this stick can't restore the machine's disks until it comes from the backup"
                    ),
                    None => format!(
                        "{path} carries no disk layout: it has no \"{LAYOUT_KEY}\", where the backup tool puts the bko-holt dump"
                    ),
                }),
            ));
        }
    };
    // Its own check: what load makes of a layout before it reads one.
    if let Err(e) = crate::load::layout::Layout::from_json(layout.clone()) {
        return Err((
            E::LayoutRefused,
            say(format!(
                "{path}'s {LAYOUT_KEY} isn't a layout bko-holt load takes: {e}"
            )),
        ));
    }
    // A dump that kept LUKS2 headers (an Ubuntu Core's encryption, or dump
    // --keep-luks-header) needs their files, which the backup holds and
    // `bko-holt luks-headers` fetches once the repository's password is in
    // (holt-json.md's open question 12): the document counts them, and a
    // list that couldn't be fetched is refused now, not by the first plan.
    let headers = match crate::luksfetch::entries(layout) {
        Ok(l) => l.len(),
        Err(e) => {
            return Err((
                E::LayoutRefused,
                say(format!(
                    "{path}'s {LAYOUT_KEY} kept LUKS2 headers bko-holt can't fetch from the backup: {e}"
                )),
            ));
        }
    };
    let text = layout.pretty();
    if let Err(e) = crate::recoverycmd::write_new(out, text.as_bytes()) {
        // O_EXCL: a file there now isn't this one's, and is left as it is.
        let left = if e.kind() == std::io::ErrorKind::AlreadyExists {
            "something is there now, left as it is"
        } else {
            "nothing left there"
        };
        return Err((
            E::CopyFailed,
            say(format!("{}: {e} ({left})", out.display())),
        ));
    }
    Ok(jsonout::header("bko-holt-stick-copy")
        .set("install_id", row.get_str("install_id"))
        .set("path", path.as_str())
        .set("out", out.display().to_string())
        .set("bytes", text.len())
        .set("sha256", crate::bytes::sha256_hex(text.as_bytes()))
        .set("system_sha256", crate::bytes::sha256_hex(&body))
        .set("luks_headers", headers)
        .build())
}

/// Why the backup tool left system.json V's layout out, in words, when
/// its `layout_left_out` says so (holt-json.md's open question 16).  Only
/// the two codes `stick_write` writes are named; the size only when given
/// (and, for `system_too_big`, over `SYSTEM_MAX`).
fn left_out(v: &Value) -> Option<String> {
    let (code, bytes) = left_out_checked(v)?;
    let size = bytes.map(|b| mib_tenths(b.into(), true));
    Some(match (code, size) {
        (Some("system_too_big"), Some(n)) => format!("the backup tool left it out, as with it the file was {n}, over the {} a stick's bko-holt reads", mib_tenths(SYSTEM_MAX.into(), false)),
        (Some("system_too_big"), None) => format!("the backup tool left it out, as with it the file was over the {} a stick's bko-holt reads", mib_tenths(SYSTEM_MAX.into(), false)),
        (Some("stick_full"), Some(n)) => format!("the backup tool left it out, as the stick had no room for it at this machine's last backup (with it, the file was {n})"),
        (Some("stick_full"), None) => "the backup tool left it out, as the stick had no room for it at this machine's last backup".to_string(),
        _ => "the backup tool left it out".to_string(),
    })
}

/// The codes `stick_write` writes in `layout_left_out`: the only ones named
/// in words or passed on in a machine's row.
pub const LAYOUT_LEFT_OUT_CODES: &[&str] = &["system_too_big", "stick_full"];

/// What system.json V's `layout_left_out` says, checked (holt-json.md's
/// open questions 16 and 18): its code when it is one of
/// `LAYOUT_LEFT_OUT_CODES`, and with it its `bytes` when that is a number
/// (for `system_too_big`, only over `SYSTEM_MAX`: a file "over" the limit
/// that isn't over it has no size to say).  None when V has none.
fn left_out_checked(v: &Value) -> Option<(Option<&'static str>, Option<u64>)> {
    let o = v.get(LAYOUT_LEFT_OUT_KEY)?;
    let code = o
        .get_str("code")
        .and_then(|c| LAYOUT_LEFT_OUT_CODES.iter().copied().find(|&k| k == c));
    let bytes = code
        .and(o.get_u64("bytes"))
        .filter(|&b| code != Some("system_too_big") || b > SYSTEM_MAX);
    Some((code, bytes))
}

/// A machine row's `layout` (holt-json.md's open question 18), from its
/// system.json V as `stick --copy` judges it, without reading the layout
/// itself: `present` when `layout` is an object (whether load takes it is
/// `stick --copy`'s check, `layout_refused`); else `left_out`, with the
/// checked code and bytes, when `layout_left_out` is there; else `none`.
fn layout_row(v: &Value) -> Value {
    let (state, code, bytes) = match (v.get(LAYOUT_KEY), left_out_checked(v)) {
        (Some(Value::Obj(_)), _) => ("present", None, None),
        // A `layout` that isn't a document is copy's no_layout without
        // the reason: none.
        (Some(_), _) | (None, None) => ("none", None, None),
        (None, Some((code, bytes))) => ("left_out", code, bytes),
    };
    Obj::new()
        .set("state", state)
        .set("code", code)
        .set("bytes", bytes)
        .build()
}

/// The rows of MACHINES backed up from this computer, whose DMI UUID is
/// HERE: by the UUID (case aside), when it names one computer.
fn this_computer(machines: &[Value], here: Option<&str>) -> Vec<usize> {
    let Some(here) = here.filter(|h| dmi_uuid_names_one(h)) else {
        return Vec::new();
    };
    machines
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.get_str("dmi_uuid")
                .is_some_and(|u| u.eq_ignore_ascii_case(here))
        })
        .map(|(k, _)| k)
        .collect()
}

/// Whether U is a DMI system UUID that tells one computer from another: a
/// UUID's shape, not all one digit (zeros, Fs), nor one of
/// `DMI_UUID_PLACEHOLDERS`.
pub fn dmi_uuid_names_one(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    let hex: Vec<u8> = l.bytes().filter(|&b| b != b'-').collect();
    is_uuid(&l) && !hex.iter().all(|&b| b == hex[0]) && !DMI_UUID_PLACEHOLDERS.contains(&l.as_str())
}

/// Whether S has a UUID's shape: 8-4-4-4-12 hex digits (either case).
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// What `read` fills in as it goes.
struct Doc {
    boot_disk: Value,
    partition: Option<u32>,
    label: Option<String>,
    dev: Option<String>,
    image: Value,
    stick: Value,
    machines: Vec<Value>,
    notes: Vec<Value>,
    /// The machine directory whose system.json bytes are kept (--copy).
    keep: Option<String>,
    kept: Vec<(String, Option<Vec<u8>>)>,
    /// With `keep`, the machine directories not read.
    others: usize,
    /// Where the config was read from when it was (`config_from`):
    /// `stick`, or `ram_copy` (docs/design/rescue-ram.md, R5b).
    from: Option<&'static str>,
    /// The RAM copy's source.json fields, when the config is read from it.
    ram_copy: Value,
}

fn note(code: &str, text: impl Into<String>) -> Value {
    Obj::new()
        .set("code", code)
        .set("text", text.into())
        .build()
}

/// The image's marker (`marker_path`), read and parsed: `missing` when
/// this system has none, `damaged` when it can't be taken.
fn read_marker(sys: &Sys, fam: Option<Family>) -> Result<Marker, NotOk> {
    let mpath = marker_path(fam);
    let text = match sys.read_bytes(mpath) {
        Some(b) if b.len() as u64 > SMALL_MAX => {
            return Err(not_ok(
                "damaged",
                format!("{mpath}, the image's marker, is over {SMALL_MAX} bytes"),
            ));
        }
        Some(b) => String::from_utf8(b).map_err(|_| {
            not_ok(
                "damaged",
                format!("{mpath}, the image's marker, isn't UTF-8"),
            )
        })?,
        None => {
            return Err(not_ok(
                "missing",
                format!(
                    "this system wasn't started from a BackOtter rescue stick: it has no {mpath}"
                ),
            ));
        }
    };
    parse_marker(&text).map_err(|e| not_ok("damaged", format!("{mpath}, the image's marker: {e}")))
}

fn read(sys: &Sys, fam: Option<Family>, d: &mut Doc) -> Result<(), NotOk> {
    let m = read_marker(sys, fam)?;
    d.partition = Some(m.number);
    d.label = Some(m.label.clone());
    d.image = Obj::new()
        .set("image_id", m.image_id.as_str())
        .set("platform", m.platform.clone())
        .set("built", m.built.clone())
        .set("system_schemas", m.system_schemas.clone())
        .set("dump_schemas", m.dump_schemas.clone())
        .set("holt_features", m.holt_features.clone())
        .build();
    if !sys.privileged {
        return Err(not_ok(
            "unreadable",
            "the config partition is read off the stick's device: run bko-holt stick as root",
        ));
    }
    let gone = match read_stick(sys, fam, &m, d) {
        Ok(()) => {
            d.from = Some("stick");
            return Ok(());
        }
        Err((n, false)) => return Err(n),
        Err((n, true)) => n,
    };
    // Linux only: the BSDs', Haiku's and illumos' images make no copy.
    if fam.is_some() {
        return Err(gone);
    }
    read_ram_copy(sys, &m, d, &gone).unwrap_or(Err(gone))
}

/// The config partition of the stick this system was started from, read
/// off its device.  Err's flag: the stick this system was started from
/// isn't the one read (Linux: none where /cdrom or live-media= says, or,
/// run from RAM, a partition there that isn't the marker's), so the copy
/// made at boot may stand in (`read_ram_copy`).
fn read_stick(
    sys: &Sys,
    fam: Option<Family>,
    m: &Marker,
    d: &mut Doc,
) -> Result<(), (NotOk, bool)> {
    let loc = match fam {
        None => {
            let loc = locate_linux(sys, m).map_err(|n| (n, true))?;
            if let Some(n) = two_sticks_linux(sys, &loc) {
                return Err((n, false));
            }
            loc
        }
        Some(Family::Illumos) => locate_by_marker(sys, m).map_err(|n| (n, false))?,
        Some(f) => locate_by_root(sys, f, m).map_err(|n| (n, false))?,
    };
    // Run from RAM, the stick is found by the partition the command line
    // names: another stick plugged in its place has a partition there too.
    let swapped = loc.found_by == "live_media";
    d.boot_disk = Obj::new()
        .set("node", loc.node.as_str())
        .set("found_by", loc.found_by)
        .build();
    d.dev = loc.dev.clone();
    let (src, start) = loc.open(sys, fam).ok_or_else(|| {
        (
            not_ok(
                "unreadable",
                format!("{} can't be opened for reading", loc.disk.path),
            ),
            false,
        )
    })?;
    let part = OffsetSource {
        inner: &src,
        start,
        len: loc.size,
    };
    let want = m.sectors.saturating_mul(512);
    if loc.size != want {
        return Err((
            not_ok(
                "damaged",
                format!(
                    "partition {} of {} is {} bytes, and the image made it {want}: the stick was repartitioned after it was written",
                    m.number, loc.node, loc.size
                ),
            ),
            swapped,
        ));
    }
    let vol = Volume::open(&part).map_err(|e| (not_ok("damaged", format!("partition {} of {} isn't a FAT file system this can read ({e}): reformatted, or damaged", m.number, loc.node)), swapped))?;
    check_identity(&vol, m).map_err(|e| {
        (
            not_ok(
                "damaged",
                format!(
                    "partition {} of {}: {e}: it was reformatted after the stick was written",
                    m.number, loc.node
                ),
            ),
            swapped,
        )
    })?;
    read_config(&vol, m, d).map_err(|n| {
        let s = swapped && n.state == "damaged";
        (n, s)
    })
}

/// Where the Linux image's key-access copies the config partition at boot
/// (docs/design/rescue-ram.md, R5a): `backotter/` as on the partition (only
/// stick.json, settings.json (settings.toml on an older stick) and each
/// machine's system.json, system.prev.json and their .sha256), and
/// source.json beside it.
pub const RAM_COPY: &str = "/run/backotter/config";

/// source.json's `format`.
pub const RAM_COPY_FORMAT: &str = "backotter-config-copy";

/// The config from the copy made at boot, the stick it was made from being
/// gone (GONE says why the stick wasn't read): None when there is no copy
/// (no source.json), else as `read_config` (rescue-ram.md, R5b).  The copy
/// is ours only in a directory of this user's that no one else may write,
/// made from a partition with the marker's image, serial and label.
fn read_ram_copy(sys: &Sys, m: &Marker, d: &mut Doc, gone: &NotOk) -> Option<Result<(), NotOk>> {
    use std::os::unix::fs::MetadataExt;
    let src = sys.read_user_file(&format!("{RAM_COPY}/source.json"), SMALL_MAX)?;
    d.boot_disk = Value::Null;
    d.dev = None;
    d.stick = Value::Null;
    d.machines.clear();
    d.notes.clear();
    d.kept.clear();
    d.others = 0;
    let damaged = |e: String| {
        Some(Err(not_ok(
            "damaged",
            format!(
                "the stick isn't read ({}), and the copy of its config made at boot ({RAM_COPY}) {e}",
                gone.why
            ),
        )))
    };
    match std::fs::symlink_metadata(sys.p(RAM_COPY)) {
        Ok(md) if md.is_dir() && md.uid() == crate::sys::euid() && md.mode() & 0o022 == 0 => {}
        _ => return damaged("isn't a directory of this user's that no one else may write".into()),
    }
    let Some(v) = std::str::from_utf8(&src)
        .ok()
        .and_then(|t| crate::json::parse(t).ok())
    else {
        return damaged("has a source.json that isn't JSON".into());
    };
    if v.get_str("format") != Some(RAM_COPY_FORMAT) {
        return damaged(format!(
            "has a source.json that isn't a {RAM_COPY_FORMAT} document"
        ));
    }
    let field = |k: &str| v.get_str(k).filter(|x| x.len() <= 64);
    if field("image_id") != Some(m.image_id.as_str())
        || !field("fat_serial").is_some_and(|x| x.eq_ignore_ascii_case(&m.fat_serial))
        || !field("label").is_some_and(|x| x.eq_ignore_ascii_case(&m.label))
    {
        return damaged(format!(
            "was made from another partition than the image's (image {}, serial {}, label {})",
            m.image_id, m.fat_serial, m.label
        ));
    }
    let copied = field("copied").filter(|t| is_utc_stamp(t));
    let partuuid = field("partuuid").filter(|u| is_uuid(u));
    // Only a `complete` that says true is complete (rescue-ram.md, L4):
    // missing or not a boolean, files may be missing.
    let complete = v.get_bool("complete") == Some(true);
    let (not_ids, over) = ram_copy_left_out(&v);
    if let Err(n) = read_config(&RamDir::new(sys, RAM_COPY), m, d) {
        return Some(Err(not_ok(
            n.state,
            format!(
                "the stick isn't read ({}), and the copy of its config made at boot: {}",
                gone.why, n.why
            ),
        )));
    }
    // The notes the stick itself gives for the folders the copy left out.
    if not_ids > 0 {
        d.notes.push(not_install_ids_note(not_ids));
    }
    if over > 0 {
        d.notes
            .push(over_limit_note(d.machines.len() + d.others + over));
    }
    d.from = Some("ram_copy");
    d.ram_copy = Obj::new()
        .set("partuuid", partuuid)
        .set("fat_serial", m.fat_serial.as_str())
        .set("label", m.label.as_str())
        .set("image_id", m.image_id.as_str())
        .set("copied", copied)
        .set("complete", complete)
        .build();
    d.notes.insert(0, note(
        "config_from_ram_copy",
        format!(
            "the stick isn't read ({}): this is the copy of its config made at boot{}; nothing is saved to the stick until it is plugged in again",
            gone.why,
            copied.map(|c| format!(", {c}")).unwrap_or_default()
        ),
    ));
    if !complete {
        d.notes.insert(1, note(
            "ram_copy_incomplete",
            "the copy made at boot left files out (too big for this computer's memory): a machine may be missing, or its previous system.json",
        ));
    }
    Some(Ok(()))
}

/// What `read_config` reads: the partition (fatfs.rs's `Volume`), or the
/// copy made at boot (`RamDir`).
trait Store {
    /// The entries of directory DIR (the top when None).
    fn read_dir(&self, dir: Option<&Entry>) -> Result<Vec<Entry>, String>;
    /// File E's bytes, an error when it is bigger than MAX.
    fn read_file(&self, e: &Entry, max: u64) -> Result<Vec<u8>, String>;
    /// The entry at PATH (slash-separated, from the top), its names
    /// compared without regard to ASCII case.
    fn find(&self, path: &str) -> Result<Option<Entry>, String> {
        let mut at: Option<Entry> = None;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if at.as_ref().is_some_and(|e| !e.dir) {
                return Ok(None);
            }
            match self
                .read_dir(at.as_ref())?
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(part))
            {
                Some(e) => at = Some(e),
                None => return Ok(None),
            }
        }
        Ok(at)
    }
}

impl Store for Volume<'_> {
    fn read_dir(&self, dir: Option<&Entry>) -> Result<Vec<Entry>, String> {
        Volume::read_dir(self, dir)
    }
    fn read_file(&self, e: &Entry, max: u64) -> Result<Vec<u8>, String> {
        Volume::read_file(self, e, max)
    }
    fn find(&self, path: &str) -> Result<Option<Entry>, String> {
        Volume::find(self, path)
    }
}

/// The copy made at boot, a directory tree under ROOT read as the
/// partition is: an entry's `cluster` is its path's index in `paths`, and
/// only directories and regular files are entries (never a link: each
/// file is opened without following one, `Sys::read_user_file`).
struct RamDir<'a> {
    sys: &'a Sys,
    root: String,
    paths: std::cell::RefCell<Vec<String>>,
}

impl<'a> RamDir<'a> {
    fn new(sys: &'a Sys, root: &str) -> Self {
        Self {
            sys,
            root: root.to_string(),
            paths: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn path(&self, e: &Entry) -> Option<String> {
        self.paths.borrow().get(e.cluster as usize).cloned()
    }
}

impl Store for RamDir<'_> {
    fn read_dir(&self, dir: Option<&Entry>) -> Result<Vec<Entry>, String> {
        let base = match dir {
            None => self.root.clone(),
            Some(e) if !e.dir => return Err(format!("{} isn't a directory", e.name)),
            Some(e) => self
                .path(e)
                .ok_or_else(|| format!("{}: not a directory of the copy", e.name))?,
        };
        match std::fs::symlink_metadata(self.sys.p(&base)) {
            Ok(md) if md.is_dir() => {}
            _ => return Err(format!("{base} isn't a directory")),
        }
        let names = self.sys.list(&base);
        if names.len() > crate::fatfs::DIR_ENTRIES_MAX {
            return Err(format!(
                "a directory has more than {} entries",
                crate::fatfs::DIR_ENTRIES_MAX
            ));
        }
        let mut out = Vec::new();
        for name in names {
            let path = format!("{base}/{name}");
            let Ok(md) = std::fs::symlink_metadata(self.sys.p(&path)) else {
                continue;
            };
            let (dir, size) = if md.is_dir() {
                (true, 0)
            } else if md.is_file() {
                (false, u32::try_from(md.len()).unwrap_or(u32::MAX))
            } else {
                continue;
            };
            let mut paths = self.paths.borrow_mut();
            let Ok(cluster) = u32::try_from(paths.len()) else {
                return Err("too many entries".into());
            };
            paths.push(path);
            out.push(Entry {
                name,
                dir,
                cluster,
                size,
            });
        }
        Ok(out)
    }

    fn read_file(&self, e: &Entry, max: u64) -> Result<Vec<u8>, String> {
        if e.dir {
            return Err(format!("{} is a directory", e.name));
        }
        let size = u64::from(e.size);
        if size > max {
            return Err(format!("{} is {size} bytes, more than {max}", e.name));
        }
        let path = self
            .path(e)
            .ok_or_else(|| format!("{}: not a file of the copy", e.name))?;
        self.sys
            .read_user_file(&path, max)
            .ok_or_else(|| format!("{} can't be read, or is more than {max} bytes", e.name))
    }
}

/// Whether VOL is the partition the image made: its volume serial and label.
fn check_identity(vol: &Volume<'_>, m: &Marker) -> Result<(), String> {
    let serial = vol.serial_text();
    if !serial
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case(&m.fat_serial))
    {
        return Err(format!(
            "its FAT serial is {}, not the image's {}",
            serial.as_deref().unwrap_or("missing"),
            m.fat_serial
        ));
    }
    let labels = [vol.boot_label.clone(), vol.dir_label()];
    if !labels
        .iter()
        .flatten()
        .any(|l| l.eq_ignore_ascii_case(&m.label))
    {
        return Err(format!(
            "its label is {}, not {}",
            labels
                .iter()
                .flatten()
                .next()
                .map_or("missing", String::as_str),
            m.label
        ));
    }
    Ok(())
}

/// stick.json, settings.json, and every machine.
fn read_config(vol: &dyn Store, m: &Marker, d: &mut Doc) -> Result<(), NotOk> {
    let damaged = |e: String| not_ok("damaged", e);
    let dir = vol
        .find(DIR)
        .map_err(|e| damaged(format!("{DIR}/ can't be read: {e}")))?
        .filter(|e| e.dir)
        .ok_or_else(|| damaged(format!("the config partition has no {DIR}/ directory")))?;
    let entries = vol
        .read_dir(Some(&dir))
        .map_err(|e| damaged(format!("{DIR}/ can't be read: {e}")))?;
    let find = |name: &str| entries.iter().find(|e| e.name.eq_ignore_ascii_case(name));
    let sj = find("stick.json")
        .filter(|e| !e.dir)
        .ok_or_else(|| damaged(format!("{DIR}/stick.json is missing")))?;
    let text = vol
        .read_file(sj, SMALL_MAX)
        .map_err(|e| damaged(format!("{DIR}/stick.json can't be read: {e}")))?;
    let v = std::str::from_utf8(&text)
        .ok()
        .and_then(|t| crate::json::parse(t).ok())
        .ok_or_else(|| damaged(format!("{DIR}/stick.json isn't JSON")))?;
    if v.get_str("format") != Some("backotter-stick") {
        return Err(damaged(format!(
            "{DIR}/stick.json isn't a backotter-stick document"
        )));
    }
    match v.get_str("image_id") {
        Some(id) if id == m.image_id => {}
        id => {
            return Err(damaged(format!(
                "{DIR}/stick.json is for image {}, and this image is {}",
                id.unwrap_or("(none)"),
                m.image_id
            )));
        }
    }
    let settings = read_settings(
        vol,
        find(SETTINGS),
        find("settings.toml").is_some(),
        &mut d.notes,
    );
    d.stick = Obj::new()
        .set("stick_id", v.get_str("stick_id"))
        .set("name", settings.name.clone())
        .build();
    let Some(mdir) = find("machines").filter(|e| e.dir) else {
        return Ok(());
    };
    let mut ids: Vec<&Entry> = Vec::new();
    let list = vol
        .read_dir(Some(mdir))
        .map_err(|e| damaged(format!("{MACHINES}/ can't be read: {e}")))?;
    // A machine's directory is its install ID, a UUID (stick-config.md's
    // system.json): any other name is no machine, and never goes into a
    // path or an install_id (`../../etc`).
    let (mut kids, others): (Vec<&Entry>, Vec<&Entry>) = list
        .iter()
        .filter(|e| e.dir)
        .partition(|e| is_uuid(&e.name));
    if !others.is_empty() {
        d.notes.push(not_install_ids_note(others.len()));
    }
    kids.sort_by(|a, b| a.name.cmp(&b.name));
    if kids.len() > MACHINES_MAX {
        d.notes.push(over_limit_note(kids.len()));
    }
    ids.extend(kids.into_iter().take(MACHINES_MAX));
    for e in ids {
        match d.keep.as_deref() {
            Some(k) if !k.eq_ignore_ascii_case(&e.name) => d.others += 1,
            Some(_) => {
                let (row, body) = machine(vol, e, m);
                d.kept.push((e.name.clone(), body));
                d.machines.push(row);
            }
            None => d.machines.push(machine(vol, e, m).0),
        }
    }
    apply_urls(&settings, &mut d.machines);
    Ok(())
}

/// The stick's settings file, under `backotter/` (stick-config.md's
/// "settings.json, and editing by hand").
pub const SETTINGS: &str = "settings.json";

/// settings.json's `format`, and the schemas this bko-holt reads.
pub const SETTINGS_FORMAT: &str = "backotter-settings";
pub const SETTINGS_SCHEMAS: &[u64] = &[1];

/// The longest stick name taken from settings.json, in bytes.
pub const NAME_MAX: usize = 128;

/// What settings.json gives: the stick's name, and each machine's
/// `repository_url` override (install ID, URL) that passed its check.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    name: Option<String>,
    urls: Vec<(String, String)>,
}

/// The stick's settings from settings.json (JSON, when there is one; TOML
/// says whether an older stick's settings.toml is there), with NOTES told
/// what wasn't taken and why.  One that can't be read, or isn't a
/// settings document this bko-holt reads, gives nothing (no name, no
/// override: fail closed) and the note `settings_unreadable`; the stick
/// stays usable.  settings.toml is never read: alone, it is the note
/// `settings_ignored`.
fn read_settings(
    vol: &dyn Store,
    json: Option<&Entry>,
    toml: bool,
    notes: &mut Vec<Value>,
) -> Settings {
    let path = format!("{DIR}/{SETTINGS}");
    let Some(e) = json else {
        if toml {
            notes.push(note(
                "settings_ignored",
                format!("{DIR}/settings.toml, an older stick's settings, isn't read: this image reads {path}, which this stick doesn't have, so no name and no repository_url override are applied"),
            ));
        }
        return Settings::default();
    };
    let got = if e.dir {
        Err("is a directory".to_string())
    } else {
        vol.read_file(e, SMALL_MAX)
            .map_err(|err| format!("can't be read: {err}"))
            .and_then(|b| parse_settings(&b))
    };
    match got {
        Ok((s, mut n)) => {
            notes.append(&mut n);
            s
        }
        Err(why) => {
            notes.push(note(
                "settings_unreadable",
                format!("{path} {why}: no name and no repository_url override are applied"),
            ));
            Settings::default()
        }
    }
}

/// KEY as a note or an error names it: at most 64 characters.
fn key_text(key: &str) -> String {
    match key.char_indices().nth(64) {
        Some((i, _)) => format!("{}…", &key[..i]),
        None => key.to_string(),
    }
}

/// The members of object V whose keys don't start with `_` (a note for
/// the reader, ignored), or why not: V isn't an object, or has a key twice
/// (compared without regard to ASCII case when FOLD).  WHAT names V.
fn members<'a>(v: &'a Value, what: &str, fold: bool) -> Result<Vec<(&'a str, &'a Value)>, String> {
    let Value::Obj(kv) = v else {
        return Err(format!("{what} isn't a JSON object"));
    };
    let mut out: Vec<(&str, &Value)> = Vec::new();
    for (k, x) in kv {
        if k.starts_with('_') {
            continue;
        }
        if out
            .iter()
            .any(|(o, _)| *o == k || (fold && o.eq_ignore_ascii_case(k)))
        {
            return Err(format!("has \"{}\" twice in {what}", key_text(k)));
        }
        out.push((k, x));
    }
    Ok(out)
}

/// settings.json's BYTES read: the settings and the notes on what was left
/// out (unknown keys, refused URLs), or why the file gives nothing.  A
/// UTF-8 byte-order mark is skipped (some Windows editors write one);
/// bytes and lines are counted in the file as it is.
fn parse_settings(bytes: &[u8]) -> Result<(Settings, Vec<Value>), String> {
    let path = format!("{DIR}/{SETTINGS}");
    let (body, skip) = match bytes.strip_prefix(b"\xef\xbb\xbf") {
        Some(b) => (b, 3),
        None => (bytes, 0),
    };
    let text = std::str::from_utf8(body)
        .map_err(|e| format!("isn't UTF-8 text (at byte {})", e.valid_up_to() + skip))?;
    let v = crate::json::parse(text).map_err(|e| {
        let at = e.offset.min(text.len());
        let line = text.as_bytes()[..at].split(|&c| c == b'\n').count();
        format!(
            "isn't JSON: {} at line {line} (byte {})",
            e.message,
            e.offset + skip
        )
    })?;
    let top = members(&v, "the file", false)?;
    if v.get_str("format") != Some(SETTINGS_FORMAT) {
        return Err(format!("isn't a {SETTINGS_FORMAT} document (its format)"));
    }
    match v.get("schema") {
        Some(x) if x.as_u64().is_some_and(|n| SETTINGS_SCHEMAS.contains(&n)) => {}
        Some(x) if x.as_u64().is_some() => {
            return Err(format!(
                "is schema {}; this bko-holt reads schema 1",
                x.compact()
            ));
        }
        _ => return Err("gives no schema (a whole number)".into()),
    }
    let mut unknown: Vec<String> = Vec::new();
    let mut s = Settings::default();
    let mut notes = Vec::new();
    for (k, x) in top {
        match k {
            "format" | "schema" => {}
            "name" => s.name = settings_name(x)?,
            "machines" => settings_machines(x, &mut s, &mut notes, &mut unknown)?,
            _ => unknown.push(key_text(k)),
        }
    }
    if !unknown.is_empty() {
        let n = unknown.len();
        let list = unknown.into_iter().take(8).collect::<Vec<_>>().join(", ");
        let more = if n > 8 {
            format!(" and {} more", n - 8)
        } else {
            String::new()
        };
        notes.insert(
            0,
            note(
                "settings_unknown_keys",
                format!("{path} has keys this bko-holt doesn't read, ignored: {list}{more}"),
            ),
        );
    }
    Ok((s, notes))
}

/// settings.json's `name` X: None for null or "", or why it can't be one.
fn settings_name(x: &Value) -> Result<Option<String>, String> {
    match x {
        Value::Null => Ok(None),
        Value::Str(n) if n.is_empty() => Ok(None),
        Value::Str(n) if n.len() > NAME_MAX => {
            Err(format!("has a name longer than {NAME_MAX} bytes"))
        }
        Value::Str(n) if n.chars().any(char::is_control) => {
            Err("has a name with a control character in it".into())
        }
        Value::Str(n) => Ok(Some(n.clone())),
        _ => Err("has a name that is neither null nor a string".into()),
    }
}

/// settings.json's `machines` X into S's `urls`, a URL refused into NOTES,
/// a key this bko-holt doesn't read into UNKNOWN; or why it can't be read:
/// not an object, a key that isn't an install ID (or is one twice), an
/// entry that isn't an object, a `repository_url` that isn't a string.
fn settings_machines(
    x: &Value,
    s: &mut Settings,
    notes: &mut Vec<Value>,
    unknown: &mut Vec<String>,
) -> Result<(), String> {
    if x.is_null() {
        return Ok(());
    }
    let path = format!("{DIR}/{SETTINGS}");
    for (id, o) in members(x, "machines", true)? {
        if !is_uuid(id) {
            return Err(format!(
                "has \"{}\" in machines, which isn't an install ID (a UUID)",
                key_text(id)
            ));
        }
        if o.is_null() {
            continue;
        }
        for (k, url) in members(o, &format!("machines.{id}"), false)? {
            if k != "repository_url" {
                unknown.push(format!("machines.{id}.{}", key_text(k)));
                continue;
            }
            let url = match url {
                Value::Null => continue,
                Value::Str(u) => u,
                _ => {
                    return Err(format!(
                        "has a machines.{id}.repository_url that is neither null nor a string"
                    ));
                }
            };
            match url_refused(url) {
                None => s.urls.push((id.to_string(), url.clone())),
                Some(why) => notes.push(note(
                    "settings_url_refused",
                    format!("{path}'s repository_url for machine {id} {why}: it isn't applied, and the URL in the machine's system.json stands"),
                )),
            }
        }
    }
    Ok(())
}

/// Why `repository_url` URL isn't applied, or None: a plain URL, as a
/// system.json's is passed on (no longer than `FIELD_MAX`), with no blank or
/// control character, and no password in it (`repo_has_password`: never in
/// a URL; the stick asks for it).  The URL itself is never quoted.
fn url_refused(url: &str) -> Option<String> {
    if url.is_empty() {
        Some("is empty".into())
    } else if url.len() > FIELD_MAX {
        Some(format!("is longer than {FIELD_MAX} bytes"))
    } else if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        Some("has a blank or a control character in it".into())
    } else if url.starts_with('-') {
        Some("starts with a hyphen, as an option does".into())
    } else if crate::load::plan::repo_has_password(url) {
        Some("holds a password, which never goes in a URL (the stick asks for it)".into())
    } else {
        None
    }
}

/// Each row of ROWS whose install ID has a `repository_url` override in S
/// takes it as its `repository.url`; its `kind` is kept when the URL starts
/// with it and a colon (`sftp:`), else null (the override may name another
/// kind of repository).  A row with no `repository` gets one.
fn apply_urls(s: &Settings, rows: &mut [Value]) {
    for row in rows.iter_mut() {
        let Some(id) = row.get_str("install_id").map(str::to_string) else {
            continue;
        };
        let Some((_, url)) = s.urls.iter().find(|(k, _)| k.eq_ignore_ascii_case(&id)) else {
            continue;
        };
        let kind = row
            .str_at(&["repository", "kind"])
            .filter(|k| {
                url.len() > k.len()
                    && url.as_bytes()[k.len()] == b':'
                    && url[..k.len()].eq_ignore_ascii_case(k)
            })
            .map(str::to_string);
        row.put(
            "repository",
            Obj::new().set("kind", kind).set("url", url.as_str()).build(),
        );
    }
}

/// The note for N directories of `backotter/machines/` that aren't named
/// by an install ID, left out (read_config's, and the copy's `left_out`).
fn not_install_ids_note(n: usize) -> Value {
    note(
        "machines_not_install_ids",
        format!(
            "{n} directories in {MACHINES}/ aren't named by an install ID (a UUID) and are left out"
        ),
    )
}

/// The note for `backotter/machines/` holding N install IDs, more than
/// MACHINES_MAX (read_config's, and the copy's `left_out`).
fn over_limit_note(n: usize) -> Value {
    note(
        "machines_over_limit",
        format!("{MACHINES}/ has {n} machines: the first {MACHINES_MAX} by name are listed"),
    )
}

/// The machine folders the copy made at boot left out, by source.json's
/// `left_out` (rescue-ram.md, L4): how many weren't named by an install ID
/// (`not_install_id`) and how many were past the first MACHINES_MAX
/// (`over_limit`).  Entries that aren't one of these are not counted; no
/// `left_out` (a key-access before L4) counts none.
fn ram_copy_left_out(v: &Value) -> (usize, usize) {
    let Some(Value::Arr(list)) = v.get("left_out") else {
        return (0, 0);
    };
    let why = |code: &str| {
        list.iter()
            .filter(|x| x.get_str("name").is_some() && x.get_str("why") == Some(code))
            .count()
    };
    (why("not_install_id"), why("over_limit"))
}

/// One machine's entry, from its directory E, and the system.json bytes it
/// was judged by, when they could be read.
fn machine(vol: &dyn Store, e: &Entry, m: &Marker) -> (Value, Option<Vec<u8>>) {
    let id = e.name.as_str();
    let path = format!("{MACHINES}/{id}/system.json");
    let o = Obj::new().set("install_id", id).set("path", path.as_str());
    let files = vol.read_dir(Some(e));
    let find = |name: &str| {
        files.as_ref().ok().and_then(|f| {
            f.iter()
                .find(|x| !x.dir && x.name.eq_ignore_ascii_case(name))
                .cloned()
        })
    };
    let body = match (&files, find("system.json")) {
        (Err(err), _) => Err(format!("{MACHINES}/{id}/ can't be read: {err}")),
        (Ok(_), None) => Err(format!("{path} is missing")),
        (Ok(_), Some(f)) => vol
            .read_file(&f, SYSTEM_MAX)
            .map_err(|err| format!("{path} can't be read: {err}")),
    };
    let body = match body {
        Ok(b) => b,
        Err(why) => return (fields(o, "unreadable", Some(why), None, m), None),
    };
    let row = judge(vol, o, id, &path, &body, find("system.json.sha256"), m);
    (row, Some(body))
}

/// The row of machine ID, whose system.json at PATH is BODY and whose
/// .sha256 is SUM.
fn judge(
    vol: &dyn Store,
    o: Obj,
    id: &str,
    path: &str,
    body: &[u8],
    sum: Option<Entry>,
    m: &Marker,
) -> Value {
    let (state, why) = match sum.map(|f| vol.read_file(&f, SMALL_MAX)) {
        None => (
            "checksum_missing",
            Some(format!("{path}.sha256 is missing")),
        ),
        Some(Err(err)) => (
            "checksum_missing",
            Some(format!("{path}.sha256 can't be read: {err}")),
        ),
        Some(Ok(sum)) => match checksum_ok(&sum, body) {
            Ok(true) => ("ok", None),
            Ok(false) => (
                "checksum_bad",
                Some(format!(
                    "{path} doesn't match its .sha256: damaged, or edited by hand"
                )),
            ),
            Err(err) => ("checksum_bad", Some(format!("{path}.sha256 {err}"))),
        },
    };
    let v = match std::str::from_utf8(body).ok().map(crate::json::parse) {
        Some(Ok(v)) => v,
        _ if state != "ok" => return fields(o, state, why, None, m),
        _ => return fields(o, "unreadable", Some(format!("{path} isn't JSON")), None, m),
    };
    if v.get_str("format") != Some("backotter-system") {
        return fields(
            o,
            if state == "ok" { "unreadable" } else { state },
            why.or(Some(format!("{path} isn't a backotter-system document"))),
            None,
            m,
        );
    }
    match v.str_at(&["machine", "install_id"]) {
        Some(x) if x == id => {}
        // Named only when it is one: a long or odd string stays out.
        Some(x) if is_uuid(x) => {
            return fields(
                o,
                "unreadable",
                Some(format!("{path} names install ID {x}, not its directory's")),
                None,
                m,
            );
        }
        Some(_) => {
            return fields(
                o,
                "unreadable",
                Some(format!(
                    "{path} names an install ID that isn't a UUID, not its directory's"
                )),
                None,
                m,
            );
        }
        None => {
            return fields(
                o,
                "unreadable",
                Some(format!("{path} names no install ID (machine.install_id)")),
                None,
                m,
            );
        }
    }
    fields(o, state, why, Some(&v), m)
}

/// A row's `repository`: system.json's `kind` and `url`, and a local
/// repository's `drive`, by its file system (bko-backup writes it in place
/// of a path, which only its own run's mount namespace had), passed on for
/// bko-rescue to find the drive by, each member a string or null.  READ is
/// `fields`' reader (a member over `FIELD_MAX` makes the row unreadable).
fn repository(sys: Option<&Value>, read: &mut dyn FnMut(&str, &[&str]) -> Value) -> Value {
    let row = Obj::new()
        .set(
            "kind",
            read("repository.kind", &["backup", "repository", "kind"]),
        )
        .set(
            "url",
            read("repository.url", &["backup", "repository", "url"]),
        );
    let drive = sys.and_then(|doc| doc.at(&["backup", "repository", "drive"]));
    if drive.and_then(Value::as_object).is_none() {
        return row.build();
    }
    let mut members = Obj::new();
    for key in REPO_DRIVE_KEYS {
        members = members.set(
            key,
            read(
                &format!("repository.drive.{key}"),
                &["backup", "repository", "drive", key],
            ),
        );
    }
    row.set("drive", members).build()
}

/// The machine's fields after `path`: STATE (made `schema_unknown` for a
/// schema this stick or bko-holt can't read), and what system.json V says.
fn fields(o: Obj, state: &str, why: Option<String>, v: Option<&Value>, m: &Marker) -> Value {
    let schema = v.and_then(|v| v.get_u64("schema"));
    let known =
        schema.is_some_and(|s| SYSTEM_SCHEMAS.contains(&s) && m.system_schemas.contains(&s));
    let (mut state, mut why) = (state.to_string(), why);
    if state == "ok" && !known {
        state = "schema_unknown".into();
        why = Some(match schema {
            Some(s) => format!("its schema is {s}; this stick reads {}", schemas_text(m)),
            None => "it gives no schema".into(),
        });
    }
    let text = |p: &[&str]| v.and_then(|v| v.str_at(p)).map(str::to_string);
    let mut long: Option<String> = None;
    let mut s = |name: &str, p: &[&str]| -> Value {
        match text(p) {
            Some(t) if t.len() > FIELD_MAX => {
                long.get_or_insert_with(|| name.to_string());
                Value::Null
            }
            Some(t) => Value::from(t),
            None => Value::Null,
        }
    };
    let hostname = s("hostname", &["machine", "hostname"]);
    let os = Obj::new()
        .set("id", s("os.id", &["os", "id"]))
        .set("version_id", s("os.version_id", &["os", "version_id"]))
        .build();
    let written = s("written", &["written"]);
    let dmi = s("dmi_uuid", &["machine", "dmi", "system_uuid"]);
    let repo = v
        .and_then(|v| v.at(&["backup", "repository"]))
        .map(|_| repository(v, &mut s));
    let repo_id = s("repository_id", &["backup", "repository_id"]);
    let hint = s(HINT_KEY, &[HINT_KEY]);
    let mut big: Option<&str> = None;
    // system.json's own `keyboard` and `time`, which the backup tool
    // writes (stick-config.md, "system.json"); until it does, or where it
    // left one out, the dump's own in `layout` (RT10l), with `at_setup`
    // null there: `SECTIONS_FROM_LAYOUT`.  An oversized one of its own
    // makes the row unreadable; an oversized one from the layout, only a
    // stand-in, is passed as null (review of RT10l: it once took the
    // machine off the stick).
    let section = |k: &'static str, big: &mut Option<&str>| -> Value {
        let fits = |x: &Value| x.compact().len() <= SECTION_MAX;
        if let Some(own) = v.and_then(|v| v.get(k)).filter(|x| !x.is_null()) {
            return match own {
                Value::Obj(_) if fits(own) => own.clone(),
                Value::Obj(_) => {
                    big.get_or_insert(k);
                    Value::Null
                }
                _ => Value::Null,
            };
        }
        match v.and_then(|v| v.at(&["layout", k])).filter(|_| SECTIONS_FROM_LAYOUT) {
            Some(x @ Value::Obj(_)) if fits(x) => x.clone(),
            _ => Value::Null,
        }
    };
    let keyboard = section("keyboard", &mut big);
    let time = section("time", &mut big);
    // When this machine's backups began to hold their own system.json
    // (open question 22): bko-rescue takes a backup at or after it that
    // holds none for a failed one.  Passed on only as a time it can
    // compare; any other value fails closed, as the machine's.  A null is
    // read as absent (the writer leaves the key out; review of open
    // question 22): it says no more than no key would.
    let since = v
        .and_then(|v| v.get(LAYOUTS_SINCE_KEY))
        .filter(|x| !x.is_null());
    let since_bad = since.is_some_and(|x| !x.as_str().is_some_and(is_utc_stamp));
    if state == "ok" || state == "schema_unknown" {
        if let Some(f) = long {
            state = "unreadable".into();
            why = Some(format!("its {f} is longer than {FIELD_MAX} bytes"));
        } else if let Some(k) = big {
            state = "unreadable".into();
            why = Some(format!(
                "its {k} section is bigger than {SECTION_MAX} bytes"
            ));
        } else if since_bad {
            state = "unreadable".into();
            why = Some(format!(
                "its {LAYOUTS_SINCE_KEY} isn't a time in UTC (YYYY-MM-DDTHH:MM:SSZ)"
            ));
        }
    }
    let since = since
        .and_then(Value::as_str)
        .filter(|t| is_utc_stamp(t))
        .map(str::to_string);
    o.set("state", state)
        .set("why", why)
        .set("schema", schema)
        .set("known_schema", known)
        .set("hostname", hostname)
        .set("os", os)
        .set("written", written)
        .set("sequence", v.and_then(|v| v.get_u64("sequence")))
        .set("dmi_uuid", dmi)
        .set("this_computer", false)
        .set("repository", repo.unwrap_or(Value::Null))
        .set("repository_id", repo_id)
        .set("keyboard", keyboard)
        .set("time", time)
        .set(HINT_KEY, hint)
        .set("layout", v.map_or(Value::Null, layout_row))
        .set(LAYOUTS_SINCE_KEY, since)
        .build()
}

/// Whether T is a time as the backup tool writes `layouts_since`:
/// `YYYY-MM-DDTHH:MM:SSZ`, in UTC, whole seconds, a real day of a year
/// from 1970.
pub fn is_utc_stamp(t: &str) -> bool {
    let b = t.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 20
        || !(digits(0..4) && digits(5..7) && digits(8..10))
        || !(digits(11..13) && digits(14..16) && digits(17..19))
        || (b[4], b[7], b[10], b[13], b[16], b[19]) != (b'-', b'-', b'T', b':', b':', b'Z')
    {
        return false;
    }
    let n = |r: std::ops::Range<usize>| t[r].parse::<u32>().unwrap_or(u32::MAX);
    let (y, mo, d) = (n(0..4), n(5..7), n(8..10));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match mo {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    y >= 1970 && (1..=days).contains(&d) && n(11..13) < 24 && n(14..16) < 60 && n(17..19) < 60
}

/// The api feature a stick's bko-holt must have for the backups the backup
/// tool makes (holt-json.md's open question 21): `snapshot_layout`
/// (134286f), with which load leaves the snapshot's own
/// `/.bko-holt/system.json` out of the restored disks and bko-rescue
/// restores each backup from its own layout.  An image whose marker names
/// no `holt_features` predates the marker's list, so its bko-holt is
/// taken to lack it (images built before it may have it: the warning says
/// it can't tell).
pub const STICK_FEATURE: &str = "snapshot_layout";

/// The api feature that says a stick's bko-holt passes each machine's
/// `layouts_since` on in `stick --json` (holt-json.md's open question 32;
/// the passing on is open question 22's, 26a79e4a).  Without it, a backup
/// whose read-back failed and that holds no system.json looks like one
/// from before the backup tool kept one, and is planned from the stick's
/// copy.  bko-rescue's knowledge of the `bko-unchecked` tag isn't in the
/// marker: an image whose bko-holt lists this has a bko-rescue built with
/// it (rescue-tui.md, RT9), so this one name stands for both.  A bko-holt
/// from 26a79e4a until this feature passes the time on but doesn't list
/// it: such a stick is warned too.
pub const SINCE_FEATURE: &str = "layouts_since";

/// The api feature a stick's bko-holt must have for a repository on a
/// rest-server that wants a login (bko-backup.md, BB12): `--repo-file`, the
/// one way the login reaches the archiver.  bko-rescue's "Log in to" came
/// with it, and stops such a restore at Repository without it
/// (`holt_no_login`).
pub const LOGIN_FEATURE: &str = "repo_file";

/// Whether system.json's repository is on a rest-server that wants a login:
/// its address has a user's name (`rest:https://USER@HOST/PATH`).
fn wants_login(system: &Value) -> bool {
    system
        .str_at(&["backup", "repository", "url"])
        .filter(|u| u.starts_with("rest:"))
        .and_then(|u| u.split_once("://"))
        .and_then(|(_, r)| r.split('/').next())
        .is_some_and(|server| server.contains('@'))
}

/// A warning of the write-time check, stick-config.md's "Is this stick good
/// enough?": the backup tool still writes system.json, and says TEXT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickWarning {
    /// `system_schema_unread`, `dump_schema_unread`,
    /// `snapshot_layout_missing`, `layouts_since_missing`,
    /// `rest_login_unsupported` or `stick_room_short`.
    pub code: &'static str,
    pub text: String,
}

/// The schema half of the write-time check, for the backup tool before it
/// writes SYSTEM (a `backotter-system` document) to the stick whose marker
/// is M: SYSTEM's schema must be in the marker's `system_schemas`, and its
/// `layout`'s (the dump's) schema in the marker's `dump_schemas`
/// (holt-json.md's open question 11), or that stick's restore refuses them.
/// A SYSTEM with no `layout`, or one that isn't an object, has no dump to
/// check.  Only the schema is checked, not the dump's `format`.  And the
/// marker's `holt_features` must list `STICK_FEATURE` (open question 21):
/// every snapshot the backup tool makes holds `/.bko-holt/system.json`, and
/// an older bko-holt restores it onto the disks.  And `SINCE_FEATURE`
/// (open question 32): without it, a backup whose read-back failed is
/// planned from the stick's copy.  Neither warning depends on SYSTEM.  And
/// `LOGIN_FEATURE`, when SYSTEM's repository is on a rest-server that wants
/// a login: without it the stick can't log in.
pub fn schema_warnings(m: &Marker, system: &Value) -> Vec<StickWarning> {
    let list = |l: &[u64]| {
        if l.is_empty() {
            "none".to_string()
        } else {
            l.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")
        }
    };
    let mut w = Vec::new();
    let schema = system.get_u64("schema");
    if !schema.is_some_and(|s| m.system_schemas.contains(&s)) {
        let is = schema.map_or("has no schema".to_string(), |s| format!("is schema {s}"));
        w.push(StickWarning { code: "system_schema_unread", text: format!("this stick's image reads system.json schema {}, and this machine's system.json {is}: the stick can't restore it; write a newer image to the stick", list(&m.system_schemas)) });
    }
    // Only an object is a dump, as for stick --copy: a `layout` that isn't
    // one is copy's no_layout, not a schema this check can name.
    if let Some(layout @ Value::Obj(_)) = system.get(LAYOUT_KEY) {
        let read = m.dump_schemas_read();
        let is = layout.get_u64("schema");
        if !is.is_some_and(|s| read.contains(&s)) {
            let is = is.map_or("has no schema".to_string(), |s| {
                format!("is dump schema {s}")
            });
            let from = if m.dump_schemas.is_none() {
                " (its marker is from before images named them)"
            } else {
                ""
            };
            w.push(StickWarning { code: "dump_schema_unread", text: format!("this stick's image reads dump schema {}{from}, and this machine's layout {is}: the stick's restore would refuse it (layout_refused); write a newer image to the stick", list(read)) });
        }
    }
    let has = m
        .holt_features
        .as_ref()
        .map(|f| f.iter().any(|x| x == STICK_FEATURE));
    if has != Some(true) {
        let why = if has.is_none() {
            "this stick's image is from before images named their bko-holt's features, so it may"
        } else {
            "this stick's bko-holt doesn't list snapshot_layout among its features, so it would"
        };
        w.push(StickWarning { code: "snapshot_layout_missing", text: format!("{why} restore every backup from the stick's copy of the disk layout, not the backup's own, and bring the backup's /.bko-holt/system.json back onto the restored disks; write a newer image to the stick") });
    }
    let since = m
        .holt_features
        .as_ref()
        .map(|f| f.iter().any(|x| x == SINCE_FEATURE));
    if since != Some(true) {
        let why = if since.is_none() {
            "this stick's image is from before images named their bko-holt's features, so it"
        } else {
            "this stick's bko-holt doesn't list layouts_since among its features, so it"
        };
        w.push(StickWarning { code: "layouts_since_missing", text: format!("{why} may not tell a backup whose check failed (bko-unchecked, or made since this machine's backups began to hold their own layout) from an older one: if such a backup holds no layout of its own, the stick may restore it from the stick's copy, another backup's layout, and not say so; write a newer image to the stick") });
    }
    let login = m
        .holt_features
        .as_ref()
        .map(|f| f.iter().any(|x| x == LOGIN_FEATURE));
    if login != Some(true) && wants_login(system) {
        let why = if login.is_none() {
            "this stick's image is from before images named their bko-holt's features, so it"
        } else {
            "this stick's bko-holt doesn't list repo_file among its features, so it"
        };
        w.push(StickWarning { code: "rest_login_unsupported", text: format!("{why} can't log in to the server this machine's backups are on, and a restore from the stick stops there; write a newer image to the stick") });
    }
    w
}

/// Every image's config partition since 2026-11-26, in bytes: marker.py's
/// `CONFIG_MIB` (holt-json.md's open question 13).  A smaller one is an
/// older image's (the BSDs', illumos' and Haiku's were 32 MiB).
pub const CONFIG_BYTES: u64 = 256 << 20;

/// A restore log on the stick, at most, and how many a machine keeps:
/// bko-rescue's `LOG_GZ_MAX` and `LOGS_KEPT` (rescue/src/app/restore.rs;
/// stick-config.md, "Restore logs").  bko-rescue writes the new log before
/// it removes the oldest, so a machine's logs need room for one more.  A
/// log whose stamp isn't later than every other there removes none (a
/// wrong clock: holt-json.md's open question 26), so there may be more
/// than LOGS_KEPT; the next still needs room for itself.
pub const LOG_MAX: u64 = 2 << 20;
pub const LOGS_KEPT: u64 = 10;

/// bko-rescue's bug reports on the stick (rescue/src/app/report.rs;
/// holt-json.md's open question 17): it keeps the REPORTS_KEPT newest in
/// `backotter/reports`, each with its `-UNREDACTED` twin as one pair, each
/// file at most REPORT_MAX, and refuses a save that would leave the
/// partition under (LOGS_KEPT + 1) x LOG_MAX free.  So reports never
/// take the room a machine's logs need.  A save whose stamp isn't later
/// than every other pair's removes none (a wrong clock: open question
/// 20), so there may be more pairs than REPORTS_KEPT.  room_check keeps
/// no room for reports to come: those it finds are in `free` already, and
/// its words say how much copying them off would give back.
pub const REPORTS_KEPT: u64 = 5;
pub const REPORT_MAX: u64 = 64 << 20;

/// The config partition as the backup tool finds it before it writes one
/// machine's system.json (stick-config.md, "How it writes"): mounted, with
/// no `system.json.new` left in that machine's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// Bytes free: statvfs's `f_bavail` times `f_frsize`.
    pub free: u64,
    /// The cluster, statvfs's `f_frsize`: each file takes whole clusters.
    pub cluster: u64,
    /// Whether `backotter/machines/<install-id>/` is there.  The first
    /// write makes it, and a folder takes a cluster.
    pub folder: bool,
    /// The machine's system.json and system.prev.json now, each its size in
    /// bytes, or None when it isn't there.
    pub current: Option<u64>,
    pub prev: Option<u64>,
    /// Whether `system.prev.json.sha256` is there: it goes with the old
    /// prev.
    pub prev_sum: bool,
    /// The machine's `restore-logs/`: None when the folder isn't there
    /// (bko-rescue's first log makes it), else the size of each file in it.
    pub logs: Option<Vec<u64>>,
    /// Whether other machines have folders on the stick: the words say to
    /// remove them only then.
    pub others: bool,
    /// The size of each of bko-rescue's bug reports in `backotter/reports`
    /// (`bko-report-*.txt`, REPORTS_KEPT pairs, or more under a wrong
    /// clock): the words say to copy them off only when there are some,
    /// and how much room they take.
    pub reports: Vec<u64>,
}

/// Why the backup tool can't write a system.json to the stick (`stick_write`
/// says what it writes instead).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickRefusal {
    /// `system_too_big` or `stick_full`.
    pub code: &'static str,
    /// Why, in words: no outcome, no remedy.
    pub text: String,
    /// What the user can do about it, a phrase starting in lower case
    /// ("remove other machines' folders from the stick"): empty for
    /// `system_too_big`, which no stick can take.
    pub remedy: String,
}

/// S with its first letter in upper case.
fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// N bytes in MiB to a tenth, rounded down (UP false) or up: a need is
/// rounded up and room down, so the two never print equal.
fn mib_tenths(n: u128, up: bool) -> String {
    let t = n * 10;
    let d = 1u128 << 20;
    let t = if up { t.div_ceil(d) } else { t / d };
    format!("{}.{} MiB", t / 10, t % 10)
}

/// The room half of the write-time check (holt-json.md's open question
/// 13), for the backup tool before it writes a system.json of `SYSTEM_LEN`
/// bytes to the stick whose marker is M, its config partition as R says.
/// It refuses (`system_too_big`) a system.json over `SYSTEM_MAX`, which a
/// stick's bko-holt won't read, and (`stick_full`) one the partition can't
/// take: the write itself would fail.  It warns (`stick_room_short`) when,
/// once it is written, the partition can't also hold the machine's restore
/// logs: `LOGS_KEPT` of `LOG_MAX`, plus the one being written, less what its
/// logs take now, and never less than the one being written (more than
/// `LOGS_KEPT` are there under a wrong clock: open question 26).  The
/// write follows the steps of "How it writes": the machine's folder is
/// made if it isn't there, the new file is written while the old two
/// stand, then system.json becomes system.prev.json (freeing the old one
/// and its `.sha256`), then the new `.sha256` is written.  Each file and
/// folder takes whole clusters, each `.sha256` one.  The words say what
/// makes room: other machines' folders and bko-rescue's bug reports (with
/// the room they take), when there are some; else free room on the
/// partition; and a newer image, on an older image's smaller partition.
/// The backup tool isn't built: `stick_write` is what it calls, which
/// calls this for the whole file and, on a refusal, for the file without
/// its layout (holt-json.md's open question 16).
pub fn room_check(
    m: &Marker,
    system_len: u64,
    r: &Room,
) -> Result<Vec<StickWarning>, StickRefusal> {
    let image = if u128::from(m.sectors) * 512 < u128::from(CONFIG_BYTES) {
        format!(
            ", or write a newer image to it (this one's config partition is {}, a newer one's 256 MiB)",
            mib_tenths(u128::from(m.sectors) * 512, false)
        )
    } else {
        String::new()
    };
    let cl = u128::from(r.cluster.max(1));
    let up = |n: u64| u128::from(n).div_ceil(cl) * cl;
    let reports: u128 = r.reports.iter().map(|&n| up(n)).sum();
    let mut ways = Vec::new();
    if r.others {
        ways.push("remove other machines' folders from the stick".to_string());
    }
    if !r.reports.is_empty() {
        ways.push(format!(
            "copy the bug reports in backotter/reports off the stick, then remove them (they take {})",
            mib_tenths(reports, true)
        ));
    }
    let base = if ways.is_empty() {
        "free room on the stick's config partition".to_string()
    } else {
        ways.join(", or ")
    };
    let remedy = format!("{base}{image}");
    if system_len > SYSTEM_MAX {
        return Err(StickRefusal {
            code: "system_too_big",
            text: format!(
                "this machine's system.json is {}, over the {} a stick's bko-holt reads",
                mib_tenths(system_len.into(), true),
                mib_tenths(SYSTEM_MAX.into(), false)
            ),
            remedy: String::new(),
        });
    }
    let free = u128::from(r.free);
    let dir = if r.folder { 0 } else { cl };
    let new = dir + up(system_len);
    let sum = cl;
    // system.json becomes system.prev.json: the old one and its .sha256 go.
    let freed = match (r.current, r.prev) {
        (Some(_), Some(p)) => up(p) + if r.prev_sum { sum } else { 0 },
        _ => 0,
    };
    let full = |text: String| {
        Err(StickRefusal {
            code: "stick_full",
            text,
            remedy: remedy.clone(),
        })
    };
    // The words name the older copies the stick really holds.
    let held = match (r.current.is_some(), r.prev.is_some()) {
        (true, true) => " while the stick still holds its two older copies",
        (false, false) => "",
        _ => " while the stick still holds its older copy",
    };
    if free < new {
        return full(format!(
            "this machine's system.json needs {}{held}, and the stick's config partition has {} free",
            mib_tenths(new, true),
            mib_tenths(free, false)
        ));
    }
    // Only reached when nothing is freed: freed room comes in whole
    // clusters, and the .sha256 needs one.
    if free + freed < new + sum {
        return full(format!(
            "this machine's system.json and its checksum need {}, and the stick's config partition has {} free",
            mib_tenths(new + sum, true),
            mib_tenths(free + freed, false)
        ));
    }
    let after = free + freed - new - sum;
    let (logs, logs_dir) = match &r.logs {
        Some(l) => (l.iter().map(|&n| up(n)).sum::<u128>(), 0),
        None => (0, cl),
    };
    let need = (u128::from(LOGS_KEPT) + 1) * up(LOG_MAX) + logs_dir;
    // More than LOGS_KEPT under a wrong clock: none goes, and the next log
    // still needs its own room.
    let short = need.saturating_sub(logs).max(up(LOG_MAX) + logs_dir);
    let mut w = Vec::new();
    if after < short {
        w.push(StickWarning { code: "stick_room_short", text: format!("once this machine's system.json is written, the stick's config partition has {} free, and its restore logs may need {}: a restore may not keep its log on the stick. {}", mib_tenths(after, false), mib_tenths(short, true), cap_first(&remedy)) });
    }
    Ok(w)
}

/// Where a system.json the backup tool wrote to the stick without its
/// layout says why (holt-json.md's open question 16, a default chosen
/// where the spec was open): `{"code": CODE, "bytes": N}`, CODE the whole
/// file's refusal (`system_too_big` or `stick_full`), N its size.
pub const LAYOUT_LEFT_OUT_KEY: &str = "layout_left_out";

/// What the backup tool writes to the stick for one machine (holt-json.md's
/// open questions 16, 19, 24 and 44), in `stick_write`'s order: the whole
/// system.json beside the machine's older copies; the whole file once only
/// its `system.prev.json` is gone; the whole file once both are gone; else
/// one without its layout (beside them, else once they are gone), so the
/// stick still finds the backup and never plans onto an older layout; else
/// nothing, the older copies removed.  `write_steps` gives each answer's
/// steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StickWrite {
    /// The whole system.json, as "How it writes" does it.  WARNINGS
    /// (`stick_room_short`) are said, as the schema warnings are.  With
    /// `REMOVE_PREV` (holt-json.md's open question 44), it fits only once
    /// the machine's `system.prev.json` is gone: the tool removes it and
    /// its `.sha256` first, then writes the whole file while the old
    /// system.json stands, which becomes system.prev.json as usual.  With
    /// `REMOVE_OLD` (open questions 19 and 24), it fits only once both
    /// older copies are gone (BODY may fit beside them): the tool removes
    /// them first, as for `WithoutLayout`'s `remove_old`, then writes the
    /// whole file (nothing becomes system.prev.json).  Never both.  With
    /// either, the tool says TEXT; TEXT is empty without them.
    Whole {
        warnings: Vec<StickWarning>,
        remove_old: bool,
        remove_prev: bool,
        text: String,
    },
    /// BODY, written in its place as "How it writes" does it (and its
    /// `.sha256` of BODY's bytes): system.json without `layout`, its
    /// `layout_left_out` naming why.  REFUSED is why the whole one wasn't
    /// written; TEXT the words to say; WARNINGS BODY's own write's.  The
    /// whole file doesn't fit even once the machine's older copies are
    /// gone.  With `REMOVE_OLD`, BODY fits only once they are gone:
    /// the tool removes them first, as for `RemoveOld` but keeping the
    /// folder, then writes BODY (with no system.json there, nothing
    /// becomes system.prev.json).
    WithoutLayout {
        body: String,
        refused: StickRefusal,
        warnings: Vec<StickWarning>,
        text: String,
        remove_old: bool,
    },
    /// Nothing is written.  BARE is why even BODY didn't fit, even once
    /// the older copies are gone.  The tool removes the machine's
    /// `system.json`, `system.prev.json`, their `.sha256` files and a
    /// `system.json.new`, then its folder when nothing else is in it (its
    /// `restore-logs/` stay); TEXT the words.
    RemoveOld {
        refused: StickRefusal,
        bare: StickRefusal,
        text: String,
    },
}

/// SYSTEM without its `layout`, its `layout_left_out` saying CODE and
/// BYTES (the whole file's size): what the stick gets when the whole one
/// is refused.  Everything else is as it was.
pub fn without_layout(system: &Value, code: &str, bytes: u64) -> Value {
    let mut v = system.clone();
    if let Value::Obj(kv) = &mut v {
        kv.retain(|(k, _)| k != LAYOUT_KEY && k != LAYOUT_LEFT_OUT_KEY);
    }
    v.put(
        LAYOUT_LEFT_OUT_KEY,
        Obj::new().set("code", code).set("bytes", bytes).build(),
    );
    v
}

/// The whole write-time decision for one machine (holt-json.md's open
/// questions 13, 16, 19, 24 and 44), for the backup tool before step 2 of
/// "How it writes": SYSTEM is the machine's system.json (the one it wrote
/// into the backup), LEN the size of its bytes as the tool prints them, M
/// the stick's marker, R its config partition.  It tries, in order: the
/// whole file beside the machine's older copies; the whole file once only
/// its `system.prev.json` is gone (`remove_prev`, when it has both); the
/// whole file once both are gone (`remove_old`), which keeps the layout on
/// the stick; SYSTEM `without_layout` (BODY, printed as `Value::pretty`
/// prints it) beside them; BODY once they are gone; else nothing, and the
/// older copies go.  Only the first, second and fourth leave the old
/// system.json in place until the new file is written (`write_steps`): the
/// third takes that risk to keep the layout (restore fidelity first).  A
/// refusal is never a failed backup.  The schema warnings are the tool's to add: `schema_warnings`
/// of SYSTEM for `Whole`, of BODY for `WithoutLayout` (it has no dump to
/// check), none for `RemoveOld`.
pub fn stick_write(m: &Marker, system: &Value, len: u64, r: &Room) -> StickWrite {
    let refused = match room_check(m, len, r) {
        Ok(warnings) => {
            return StickWrite::Whole {
                warnings,
                remove_old: false,
                remove_prev: false,
                text: String::new(),
            };
        }
        Err(e) => e,
    };
    if let Some(w) = whole_without_prev(m, len, r, &refused) {
        return w;
    }
    let copies = old_copies(r);
    let after = without_old(r);
    // Open question 24: the whole file once the older copies are gone
    // keeps the layout on the stick, so it comes before BODY beside them.
    let mut gone_too = None;
    if let (Some(copies), Some(after)) = (copies, &after) {
        if let Ok(warnings) = room_check(m, len, after) {
            let text = format!(
                "{}. So {copies} removed from the stick first, then the whole system.json is written: the stick keeps this machine's disk layout.",
                refused.text
            );
            return StickWrite::Whole {
                warnings,
                remove_old: true,
                remove_prev: false,
                text,
            };
        }
        if refused.code == "stick_full" {
            gone_too = Some(copies);
        }
    }
    let body = without_layout(system, refused.code, len).pretty();
    let todo = |remedy: &str| {
        if remedy.is_empty() {
            String::new()
        } else {
            format!(" To keep the layout on the stick: {remedy}, then back the machine up again.")
        }
    };
    let gets = "the stick gets this machine's system.json without its disk layout. The backup keeps the whole file: the stick still finds the backup, and bko-rescue reads the layout from it at restore time.";
    let bare = match room_check(m, body.len() as u64, r) {
        Ok(warnings) => {
            let stay = gone_too.map_or(String::new(), |c| {
                format!(" It doesn't fit even once {c} gone, so nothing is removed first.")
            });
            let text = format!("{}.{stay} So {gets}{}", refused.text, todo(&refused.remedy));
            return StickWrite::WithoutLayout {
                body,
                refused,
                warnings,
                text,
                remove_old: false,
            };
        }
        Err(bare) => bare,
    };
    if let (Some(copies), Some(after)) = (copies, &after) {
        if let Ok(warnings) = room_check(m, body.len() as u64, after) {
            let text = format!(
                "{}. Even without its disk layout, {}. So {copies} removed from the stick first, then {gets}{}",
                refused.text,
                bare.text,
                todo(&refused.remedy)
            );
            return StickWrite::WithoutLayout {
                body,
                refused,
                warnings,
                text,
                remove_old: true,
            };
        }
    }
    let what = match copies {
        Some(c) => format!("{c} removed from the stick, so no restore plans onto an older layout: this stick can no longer find this machine's backup or restore it"),
        None => "nothing is written to the stick for this machine: this stick can't find its backup or restore it".to_string(),
    };
    let then = if bare.remedy.is_empty() {
        String::new()
    } else {
        format!(
            " {}, then back the machine up again.",
            cap_first(&bare.remedy)
        )
    };
    let text = format!(
        "{}. Even without its disk layout, {}. So {what}.{then}",
        refused.text, bare.text
    );
    StickWrite::RemoveOld {
        refused,
        bare,
        text,
    }
}

/// `stick_write`'s second answer (holt-json.md's open question 44): the
/// whole file of LEN once only the machine's `system.prev.json` is gone,
/// when R has both copies and that makes room.  The old system.json
/// stands while the new one is written.  REFUSED is why it didn't fit
/// beside both.
fn whole_without_prev(
    m: &Marker,
    len: u64,
    r: &Room,
    refused: &StickRefusal,
) -> Option<StickWrite> {
    let warnings = room_check(m, len, &without_prev(r)?).ok()?;
    let text = format!(
        "{}. So this machine's oldest copy (system.prev.json) is removed from the stick first. Then the whole system.json is written, and the old one becomes system.prev.json: the stick keeps this machine's disk layout.",
        refused.text
    );
    Some(StickWrite::Whole {
        warnings,
        remove_old: false,
        remove_prev: true,
        text,
    })
}

/// One step of the backup tool's write of one machine's files to the
/// stick's config partition (stick-config.md's "How it writes";
/// holt-json.md's open question 24), in `write_steps`' order.  Each step
/// is done before the next begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStep {
    /// Remove the machine's `system.prev.json` and its `.sha256`
    /// (holt-json.md's open question 44).  Its `system.json` and that
    /// file's `.sha256` stay.
    RemovePrev,
    /// Remove the machine's `system.json`, `system.prev.json`, their
    /// `.sha256` files and a `system.json.new`.  The folder stays.
    RemoveOld,
    /// Remove the machine's folder when nothing else is in it (when its
    /// `restore-logs/` is there, the folder stays).
    RemoveFolder,
    /// Make the machine's folder if it isn't there, write
    /// `system.json.new` (the whole file, or BODY), and fsync it.
    WriteNew,
    /// When there is a `system.json`, rename it to `system.prev.json`, and
    /// its `.sha256` to `system.prev.json.sha256`, over the old ones (an
    /// old `system.prev.json.sha256` is removed when `system.json` has no
    /// `.sha256`).
    PrevAside,
    /// Rename `system.json.new` to `system.json`.
    NewInPlace,
    /// Write `system.json.sha256`, `sha256sum`'s line for the new file.
    WriteSum,
    /// fsync the machine's folder.  When `RemoveFolder` came before and
    /// removed it, fsync the folder above it (`machines/`) instead; when it
    /// kept it (its `restore-logs/` are there), the machine's folder.
    SyncDir,
}

/// The steps the backup tool takes for W, in order (holt-json.md's open
/// questions 24 and 44).  Without `remove_old`, the old `system.json`
/// stands until the new file is written and fsynced: a write cut off
/// before that leaves the stick choosing it, and only the two renames and
/// the small `.sha256` come between.  With `remove_prev`, only
/// `system.prev.json` and its `.sha256` go first (and the folder is
/// fsynced), then the same.  With `remove_old`, the older copies go first:
/// a write cut off any time before `WriteSum` leaves no `system.json` the
/// stick can choose, until the next backup writes one.
pub fn write_steps(w: &StickWrite) -> &'static [WriteStep] {
    use WriteStep::{
        NewInPlace, PrevAside, RemoveFolder, RemoveOld, RemovePrev, SyncDir, WriteNew, WriteSum,
    };
    match w {
        StickWrite::Whole {
            remove_old: false,
            remove_prev: true,
            ..
        } => &[
            RemovePrev, SyncDir, WriteNew, PrevAside, NewInPlace, WriteSum, SyncDir,
        ],
        StickWrite::Whole {
            remove_old: false, ..
        }
        | StickWrite::WithoutLayout {
            remove_old: false, ..
        } => &[WriteNew, PrevAside, NewInPlace, WriteSum, SyncDir],
        StickWrite::Whole {
            remove_old: true, ..
        }
        | StickWrite::WithoutLayout {
            remove_old: true, ..
        } => &[RemoveOld, SyncDir, WriteNew, NewInPlace, WriteSum, SyncDir],
        StickWrite::RemoveOld { .. } => &[RemoveOld, RemoveFolder, SyncDir],
    }
}

/// The machine's older copies on the stick R describes, in words with
/// their verb ("... is" or "... are"): None when it has none.
fn old_copies(r: &Room) -> Option<&'static str> {
    match (r.current.is_some(), r.prev.is_some()) {
        (true, true) => Some("this machine's older copies (system.json and system.prev.json) are"),
        (true, false) => Some("this machine's older copy (system.json) is"),
        (false, true) => Some("this machine's older copy (system.prev.json) is"),
        (false, false) => None,
    }
}

/// The partition R once only the machine's `system.prev.json` and its
/// `.sha256` are removed: their clusters free, `system.json` kept.  None
/// unless it has both copies (with one, removing it is `without_old`).
fn without_prev(r: &Room) -> Option<Room> {
    let (Some(_), Some(p)) = (r.current, r.prev) else {
        return None;
    };
    let cl = u128::from(r.cluster.max(1));
    let freed = u128::from(p).div_ceil(cl) * cl + if r.prev_sum { cl } else { 0 };
    let free = u64::try_from(u128::from(r.free) + freed).unwrap_or(u64::MAX);
    Some(Room {
        free,
        prev: None,
        prev_sum: false,
        ..r.clone()
    })
}

/// The partition R once the machine's older copies are removed: their
/// clusters free, the folder kept.  Only what R knows is counted: the
/// old system.json's `.sha256` isn't in R, so its cluster isn't, and the
/// room is never more than there will be.  None when there are no copies.
fn without_old(r: &Room) -> Option<Room> {
    if r.current.is_none() && r.prev.is_none() {
        return None;
    }
    let cl = u128::from(r.cluster.max(1));
    let up = |n: Option<u64>| n.map_or(0, |n| u128::from(n).div_ceil(cl) * cl);
    let freed = up(r.current)
        + up(r.prev)
        + if r.prev.is_some() && r.prev_sum {
            cl
        } else {
            0
        };
    let free = u64::try_from(u128::from(r.free) + freed).unwrap_or(u64::MAX);
    Some(Room {
        free,
        folder: true,
        current: None,
        prev: None,
        prev_sum: false,
        ..r.clone()
    })
}

fn schemas_text(m: &Marker) -> String {
    let both: Vec<String> = SYSTEM_SCHEMAS
        .iter()
        .filter(|s| m.system_schemas.contains(s))
        .map(u64::to_string)
        .collect();
    if both.is_empty() {
        "none".into()
    } else {
        both.join(", ")
    }
}

/// Whether BODY's SHA-256 is the one SUM (`sha256sum`'s line:
/// `HEX  system.json`, or `HEX *system.json`) gives.  An error says why SUM
/// isn't such a line.
pub fn checksum_ok(sum: &[u8], body: &[u8]) -> Result<bool, String> {
    let t = std::str::from_utf8(sum).map_err(|_| "isn't text".to_string())?;
    let line = t
        .trim_start_matches('\u{feff}')
        .lines()
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    let mut w = line.splitn(2, char::is_whitespace);
    let hex = w.next().unwrap_or("");
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("isn't sha256sum's line (64 hex digits, then the file's name)".into());
    }
    let name = w
        .next()
        .map_or("", |n| n.trim_start().trim_start_matches('*').trim());
    if !name.is_empty() && name != "system.json" {
        return Err(format!("names {name}, not system.json"));
    }
    Ok(hex.eq_ignore_ascii_case(&crate::bytes::sha256_hex(body)))
}

/// This computer's DMI system UUID: Linux's, from sysfs; none elsewhere
/// yet (as the plan document's `here.dmi_uuid`).
fn dmi_uuid_here(sys: &Sys, fam: Option<Family>) -> Option<String> {
    if fam.is_some() {
        return None;
    }
    sys.read_trim("/sys/class/dmi/id/product_uuid")
        .filter(|u| !u.is_empty())
}

/// The disk SRC (a /dev path, or a kernel name) is, or is a partition of,
/// as /sys/block lists them.
fn disk_of_linux(sys: &Sys, src: &str) -> Option<String> {
    let name = src.strip_prefix("/dev/").unwrap_or(src);
    if name.is_empty() || name.contains('/') {
        return None;
    }
    if sys.is_dir(&format!("/sys/block/{name}")) {
        return Some(name.to_string());
    }
    sys.list("/sys/block")
        .into_iter()
        .find(|d| sys.is_dir(&format!("/sys/block/{d}/{name}")))
}

/// The partition the command line's live-media=/dev/disk/by-partuuid/UUID
/// names, by the kernel's name for it (/dev/NAME), when this system has it.
/// make-img.sh's menu passes it on every stick boot: the stick's partition 1.
/// Once bko-stick-backup gave the stick new GUIDs (sgdisk -G), the UUID is
/// the new one its /run/backotter/moved-partuuids maps it to ("OLD NEW" a line).
fn live_media_linux(sys: &Sys) -> Option<String> {
    let uuid = pinned_partuuid(sys)?;
    let target = sys.readlink(&format!("/dev/disk/by-partuuid/{uuid}"))?;
    let name = target.rsplit('/').next().unwrap_or("");
    (!name.is_empty()).then(|| format!("/dev/{name}"))
}

/// The PARTUUID the command line's live-media=/dev/disk/by-partuuid/UUID
/// names (lower case), through /run/backotter/moved-partuuids, as
/// `live_media_linux` takes it; None without one, or a UUID that isn't
/// hex digits and dashes.
fn pinned_partuuid(sys: &Sys) -> Option<String> {
    pinned_partuuids(sys).map(|(_, mapped)| mapped)
}

/// The command line's pin as it is (lower case) and through
/// /run/backotter/moved-partuuids, as `one_stick` takes it: the raw pin
/// first, so a partition whose PARTUUID udev hasn't seen change yet still
/// matches it.  None as `pinned_partuuid`.
fn pinned_partuuids(sys: &Sys) -> Option<(String, String)> {
    let cmdline = sys.read("/proc/cmdline")?;
    let raw = cmdline
        .split_whitespace()
        .find_map(|w| w.strip_prefix("live-media=/dev/disk/by-partuuid/"))?
        .to_ascii_lowercase();
    let mut uuid = raw.clone();
    for line in sys
        .read("/run/backotter/moved-partuuids")
        .unwrap_or_default()
        .lines()
    {
        let mut w = line.split_whitespace();
        if let (Some(old), Some(new)) = (w.next(), w.next()) {
            if old == uuid {
                uuid = new.to_string();
            }
        }
    }
    let good = |u: &str| !u.is_empty() && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if !good(&raw) || !good(&uuid) {
        return None;
    }
    Some((raw, uuid))
}

/// Linux: the disk casper mounted at /cdrom, and its partition N, as the
/// kernel numbers them (stick/linux/config-checks.sh does the same).  After
/// `toram` /cdrom is a tmpfs, a copy in RAM (docs/design/rescue-ram.md, R3c):
/// then the disk of the partition the command line's live-media= names, as
/// bko-stick-lib's `live_medium`.  A stick of another image swapped in since
/// the boot is `damaged`: its config partition's FAT serial and stick.json
/// aren't the marker's, the RAM copy's (`check_identity`, `read_config`).
fn locate_linux(sys: &Sys, m: &Marker) -> Result<Located, NotOk> {
    let missing = |why: String| not_ok("missing", why);
    let mounts =
        crate::mounts::parse_mountinfo(&sys.read("/proc/self/mountinfo").unwrap_or_default());
    let src = mounts.iter().find(|x| x.target == "/cdrom").map(|x| x.source.clone()).ok_or_else(|| missing("nothing is mounted on /cdrom: this system wasn't started from a BackOtter rescue stick".into()))?;
    let (disk, found_by, whence) = if let Some(d) = disk_of_linux(sys, &src) {
        (d, "cdrom_mount", "/cdrom".to_string())
    } else if let Some((p, d)) =
        live_media_linux(sys).and_then(|p| disk_of_linux(sys, &p).map(|d| (p, d)))
    {
        (d, "live_media", format!("live-media= ({p})"))
    } else {
        return Err(missing(format!(
            "/cdrom is {src}, which is on no disk this system lists, and the command line names no partition (live-media=) that is: run from RAM (toram) off a CD, or the stick was unplugged"
        )));
    };
    let base = format!("/sys/block/{disk}");
    let part = sys
        .list(&base)
        .into_iter()
        .find(|c| sys.read_u64(&format!("{base}/{c}/partition")) == Some(u64::from(m.number)))
        .ok_or_else(|| missing(format!("{disk} (where {whence} is) has no partition {}: the image was copied by a tool that copies files (Rufus in ISO mode, Ventoy), not written raw, or it was started from a CD", m.number)))?;
    let sectors = |p: &str| sys.read_u64(&format!("{p}/size"));
    let (start, size) = match (
        sys.read_u64(&format!("{base}/{part}/start")),
        sectors(&format!("{base}/{part}")),
    ) {
        (Some(a), Some(b)) => (a * 512, b * 512),
        _ => {
            return Err(not_ok(
                "unreadable",
                format!(
                    "{disk}'s partition {} has no start or size in sysfs",
                    m.number
                ),
            ));
        }
    };
    let disk_size = sectors(&base).unwrap_or(0) * 512;
    let sector = sys
        .read_u64(&format!("{base}/queue/logical_block_size"))
        .unwrap_or(512);
    Ok(Located {
        node: disk.clone(),
        found_by,
        disk: RawDisk {
            name: disk.clone(),
            path: format!("/dev/{disk}"),
            size: disk_size,
            sector,
            model: None,
            serial: None,
        },
        start,
        size,
        dev: Some(format!("/dev/{part}")),
    })
}

/// Where bko-stick-lib's `one_stick` notes a refusal for the rest of the
/// boot (ro-boot.md, "The guard").
const REFUSED_TWO_STICKS: &str = "/run/backotter/refused-two-sticks";

/// Linux: the two-stick guard of bko-stick-lib's `one_stick` (ro-boot.md,
/// "Two sticks"), read-only, for the stick LOC found: `two_sticks` when this
/// system can't be sure it came up from the stick the computer started.
/// What udev recorded is read (`/run/udev/data`, as lsblk reads it), never
/// a disk, and nothing is written.  In its order:
///   - a stick tool refused in this boot already (`REFUSED_TWO_STICKS`):
///     unplugging a stick doesn't change which one the system came up from;
///   - another disk has a partition with the PARTUUID of the one this system
///     runs from (/cdrom's; run from RAM, the one live-media= names): an
///     identical copy, and which of the two this is can't be told;
///   - live-media= names a partition, and /cdrom's isn't it (nor its new
///     name since `sgdisk -G`): the system came up from another stick;
///   - there's no live-media= (an older image, or its menu couldn't tell),
///     and another disk carries a `BackOtter` image (an ISO 9660 and a
///     partition labelled BACKOTTER; the shell's look inside an ISO 9660
///     for `.disk/backotter.json` needs a mount, so isn't made here).
///
/// Only disks with hardware behind them count (`/sys/block/NAME/device`,
/// as bko-stick-lib's `real_disk`).
fn two_sticks_linux(sys: &Sys, loc: &Located) -> Option<NotOk> {
    let two = |why: String| Some(not_ok("two_sticks", why));
    if let Some(t) = sys
        .read(REFUSED_TWO_STICKS)
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
    {
        let t: String = t.chars().take(400).collect();
        return two(format!(
            "a stick tool's earlier run in this boot stopped because of another BackOtter stick, and unplugging one doesn't change which stick this system came up from; start the computer again from the stick to use, with no other BackOtter stick plugged in (it said: {t})"
        ));
    }
    let pins = pinned_partuuids(sys);
    // The partition this system runs from, by its kernel name.
    let live = if loc.found_by == "live_media" {
        live_media_linux(sys).map(|p| p.trim_start_matches("/dev/").to_string())
    } else {
        let mounts = crate::mounts::parse_mountinfo(
            &sys.read("/proc/self/mountinfo").unwrap_or_default(),
        );
        mounts
            .iter()
            .find(|x| x.target == "/cdrom")
            .map(|x| x.source.trim_start_matches("/dev/").to_string())
            .filter(|p| sys.is_dir(&format!("/sys/block/{}/{p}", loc.node)))
    };
    let mine = live
        .as_deref()
        .and_then(|p| udev_prop(sys, &format!("/sys/block/{}/{p}", loc.node), "ID_PART_ENTRY_UUID"))
        .map(|u| u.to_ascii_lowercase());
    let others: Vec<String> = sys
        .list("/sys/block")
        .into_iter()
        .filter(|d| *d != loc.node && sys.exists(&format!("/sys/block/{d}/device")))
        .collect();
    let parts_of = |d: &str| -> Vec<String> {
        let b = format!("/sys/block/{d}");
        sys.list(&b)
            .into_iter()
            .filter(|c| sys.exists(&format!("{b}/{c}/partition")))
            .map(|c| format!("{b}/{c}"))
            .collect()
    };
    let words = |d: &str| disk_words_linux(sys, d);
    if let Some(mine) = &mine {
        let copies: Vec<&String> = others
            .iter()
            .filter(|d| {
                parts_of(d).iter().any(|p| {
                    udev_prop(sys, p, "ID_PART_ENTRY_UUID")
                        .is_some_and(|u| u.eq_ignore_ascii_case(mine))
                })
            })
            .collect();
        if !copies.is_empty() {
            let list: Vec<String> = copies.iter().map(|d| words(d)).collect();
            return two(format!(
                "an identical copy of this stick is plugged in: {}, beside {}; which of them this system came from can't be told: unplug all but the one to use, and start the computer from it again",
                list.join(", "),
                words(&loc.node)
            ));
        }
    }
    if loc.found_by == "cdrom_mount" {
        if let Some((raw, pin)) = &pins {
            // As one_stick: the raw pin, or the pin through
            // moved-partuuids (udev may hold either PARTUUID until its
            // change trigger lands), or a link of either to /cdrom's
            // partition.
            let linked = |u: &str| {
                sys.readlink(&format!("/dev/disk/by-partuuid/{u}"))
                    .and_then(|t| t.rsplit('/').next().map(str::to_string))
            };
            let ok = mine.as_deref() == Some(raw.as_str())
                || mine.as_deref() == Some(pin.as_str())
                || (live.is_some() && [raw, pin].iter().any(|u| linked(u.as_str()) == live));
            if !ok {
                return two(format!(
                    "this system came up from another stick than the one the computer started (it started partition {pin}; /cdrom is {} on {}): unplug every BackOtter stick but the one to use, and start the computer from it again",
                    live.as_deref().map_or_else(|| "not a partition".to_string(), |p| format!("/dev/{p}")),
                    words(&loc.node)
                ));
            }
        } else {
            let images: Vec<&String> = others
                .iter()
                .filter(|d| {
                    let mut nodes = parts_of(d);
                    nodes.push(format!("/sys/block/{d}"));
                    nodes.iter().any(|n| udev_prop(sys, n, "ID_FS_TYPE").as_deref() == Some("iso9660"))
                        && nodes.iter().any(|n| udev_prop(sys, n, "ID_FS_LABEL").as_deref() == Some("BACKOTTER"))
                })
                .collect();
            if !images.is_empty() {
                let list: Vec<String> = images.iter().map(|d| words(d)).collect();
                return two(format!(
                    "another BackOtter stick is plugged in: {}; this stick's start didn't say which stick it came from (an older image, or its boot menu couldn't tell), so this system may be running from either: unplug the other one, and start the computer from this stick, {}, again",
                    list.join(", "),
                    words(&loc.node)
                ));
            }
        }
    }
    None
}

/// KEY's value in udev's record of the block device whose sysfs directory
/// is NODE (`/run/udev/data/bMAJOR:MINOR`, its `E:KEY=VALUE` lines).
fn udev_prop(sys: &Sys, node: &str, key: &str) -> Option<String> {
    let devno = sys.read_trim(&format!("{node}/dev"))?;
    if devno.is_empty() || !devno.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return None;
    }
    let data = sys.read(&format!("/run/udev/data/b{devno}"))?;
    let want = format!("E:{key}=");
    data.lines()
        .find_map(|l| l.strip_prefix(&want))
        .map(str::to_string)
        .filter(|v| !v.is_empty())
}

/// "/dev/sdd (29 GiB, Ultra Fit, serial 4C530001)": the disk D for a
/// person, from sysfs (its size and model) and udev (its serial).
fn disk_words_linux(sys: &Sys, d: &str) -> String {
    let b = format!("/sys/block/{d}");
    let model = sys
        .read_trim(&format!("{b}/device/model"))
        .filter(|m| !m.is_empty());
    let serial = udev_prop(sys, &b, "ID_SERIAL_SHORT");
    let size = sys.read_u64(&format!("{b}/size")).map(|s| s.saturating_mul(512));
    let mut about = Vec::new();
    if let Some(s) = size {
        about.push(crate::report::human(s));
    }
    if let Some(m) = model {
        about.push(m);
    }
    if let Some(s) = serial {
        about.push(format!("serial {s}"));
    }
    if about.is_empty() {
        format!("/dev/{d}")
    } else {
        format!("/dev/{d} ({})", about.join(", "))
    }
}

/// Partition N of disk D through its table: offset and size in bytes.
fn table_extent(
    src: &dyn ByteSource,
    d: &RawDisk,
    n: u32,
) -> Option<(u64, u64, crate::parttable::Table)> {
    let t = crate::parttable::read_table(src, d.sector)?;
    let (_, start, sectors) = t.extents().into_iter().find(|(k, _, _)| *k == n)?;
    Some((
        start.checked_mul(d.sector)?,
        sectors.checked_mul(d.sector)?,
        t,
    ))
}

/// illumos: the disks whose partition N has the marker's size, label and
/// serial in its first sector, reading only that sector of each.
fn locate_by_marker(sys: &Sys, m: &Marker) -> Result<Located, NotOk> {
    let mut hits = Vec::new();
    for d in crate::other::load::raw_disks(sys, Family::Illumos) {
        let Some(src) = crate::other::open(sys, &d) else {
            continue;
        };
        let Some((start, size, _)) = table_extent(&src, &d, m.number) else {
            continue;
        };
        if size != m.sectors.saturating_mul(512) {
            continue;
        }
        let Some(b) = src.read_exact_at(start, 512) else {
            continue;
        };
        // As check_identity: FAT12/16's or FAT32's record, case aside.
        let (serial, label) = crate::fatfs::boot_ids(&b);
        let serial = serial.map(|s| format!("{:04X}-{:04X}", s >> 16, s & 0xffff));
        if serial.is_some_and(|s| s.eq_ignore_ascii_case(&m.fat_serial))
            && label.is_some_and(|l| l.eq_ignore_ascii_case(&m.label))
        {
            let dev = format!(
                "/dev/dsk/{}",
                crate::other::illumos::slice_name(&d.name, m.number)
            );
            hits.push(Located {
                node: d.name.clone(),
                found_by: "marker_scan",
                disk: d,
                start,
                size,
                dev: Some(dev),
            });
        }
    }
    match hits.len() {
        0 => Err(not_ok(
            "missing",
            format!(
                "no disk has a partition {} of {} sectors labelled {}, serial {}: the stick's config partition is missing or was reformatted",
                m.number, m.sectors, m.label, m.fat_serial
            ),
        )),
        1 => Ok(hits.remove(0)),
        _ => Err(not_ok(
            "two_sticks",
            format!(
                "{} disks are sticks written from this image ({}): remove all but the one this system was started from",
                hits.len(),
                hits.iter()
                    .map(|h| h.node.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

/// The BSDs and Haiku: the disk the root file system (Haiku: /boot) is on,
/// and its partition N through its table.
fn locate_by_root(sys: &Sys, fam: Family, m: &Marker) -> Result<Located, NotOk> {
    let missing = |why: String| not_ok("missing", why);
    let disks = crate::other::load::raw_disks(sys, fam);
    let (mp, spec) = root_spec(sys, fam)
        .ok_or_else(|| missing("can't tell which device the root file system is on".into()))?;
    let name = disk_of(sys, fam, &spec, &disks).ok_or_else(|| {
        missing(format!(
            "{mp} is on {spec}, which is on no disk this system lists"
        ))
    })?;
    let d = disks
        .iter()
        .find(|d| d.name == name)
        .cloned()
        .ok_or_else(|| missing(format!("{mp} is on {name}, which this system doesn't list")))?;
    let src = crate::other::open(sys, &d).ok_or_else(|| {
        not_ok(
            "unreadable",
            format!("{} can't be opened for reading", d.path),
        )
    })?;
    let (start, size, t) = table_extent(&src, &d, m.number).ok_or_else(|| missing(format!("{name} (where {mp} is) has no partition {}: the image was copied by a tool that copies files, not written raw", m.number)))?;
    let dev = part_dev(sys, fam, &d, m.number, start, &t);
    Ok(Located {
        node: name,
        found_by: if fam == Family::Haiku {
            "boot_mount"
        } else {
            "root_mount"
        },
        disk: d,
        start,
        size,
        dev,
    })
}

/// The mount point the boot disk is told by, and the device mounted there.
fn root_spec(sys: &Sys, fam: Family) -> Option<(&'static str, String)> {
    match fam {
        Family::Haiku => crate::other::haiku::parse_df(&sys.run("df", &[])?)
            .into_iter()
            .find(|x| x.0 == "/boot")
            .map(|x| ("/boot", x.2)),
        Family::NetBsd => sys
            .run("sysctl", &["-n", "kern.root_device"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| ("/", format!("/dev/{s}"))),
        Family::OpenBsd => sys
            .run("mount", &[])?
            .lines()
            .filter_map(crate::other::bsdlabel::parse_mount_line)
            .find(|x| x.1 == "/")
            .map(|x| ("/", x.0)),
        _ => crate::mounts::parse_mount_p(&sys.run("mount", &["-p"])?)
            .into_iter()
            .find(|x| x.file == "/")
            .map(|x| ("/", x.spec)),
    }
}

/// The whole disk (by DISKS' names) the device SPEC is on.
fn disk_of(sys: &Sys, fam: Family, spec: &str, disks: &[RawDisk]) -> Option<String> {
    let by_name = |n: &str| -> Option<String> {
        let n = n.trim_start_matches("/dev/");
        let n = n
            .strip_prefix('r')
            .filter(|x| disks.iter().any(|d| x.starts_with(d.name.as_str())))
            .unwrap_or(n);
        disks
            .iter()
            .filter(|d| inside(fam, n, &d.name))
            .max_by_key(|d| d.name.len())
            .map(|d| d.name.clone())
    };
    match fam {
        // /dev/disk/usb/0/0/2: the directory above it is the disk's.
        Family::Haiku => {
            let dir = spec.rsplit_once('/')?.0;
            let n = crate::other::haiku::name_of(dir);
            disks.iter().any(|d| d.name == n).then_some(n)
        }
        // A wedge (dk1): the disk dkctl says it's on.
        Family::NetBsd if spec.trim_start_matches("/dev/").starts_with("dk") => {
            let dk = spec.trim_start_matches("/dev/");
            disks
                .iter()
                .find(|d| {
                    crate::other::labelled::parse_wedges(
                        &sys.run("dkctl", &[&d.name, "listwedges"])
                            .unwrap_or_default(),
                    )
                    .iter()
                    .any(|w| w.0 == dk)
                })
                .map(|d| d.name.clone())
        }
        // A DUID (0123456789abcdef.a): the disk with it.
        Family::OpenBsd if !spec.starts_with('/') => {
            let duid = spec.split('.').next()?;
            disks
                .iter()
                .find(|d| d.serial.as_deref() == Some(duid))
                .map(|d| d.name.clone())
        }
        // A GEOM label (/dev/ufs/BKOROOT): glabel's provider.
        Family::FreeBsd if by_name(spec).is_none() => {
            let l = spec.trim_start_matches("/dev/");
            let text = sys.run("glabel", &["status", "-s"])?;
            let prov = text.lines().find_map(|x| {
                let w: Vec<&str> = x.split_whitespace().collect();
                (w.len() >= 3 && w[0] == l).then(|| w[2].to_string())
            })?;
            by_name(&prov)
        }
        // A devfs alias (part-by-label, serno): its link, else the same
        // device number as one of the disks' slices.
        Family::DragonFly if by_name(spec).is_none() => {
            if let Some(t) = sys.readlink(spec) {
                let t = t.rsplit('/').next().unwrap_or(&t).to_string();
                if let Some(n) = by_name(&t) {
                    return Some(n);
                }
            }
            same_device(sys, spec, disks)
        }
        _ => by_name(spec),
    }
}

/// Whether device name N (no /dev/) is DISK or one of its partitions:
/// DISK then a slice or partition (s2, p3, s2a) or a disklabel letter.
fn inside(fam: Family, n: &str, disk: &str) -> bool {
    let Some(rest) = n.strip_prefix(disk) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let b = rest.as_bytes();
    match fam {
        Family::OpenBsd | Family::NetBsd => rest.len() == 1 && b[0].is_ascii_lowercase(),
        _ => (b[0] == b's' || b[0] == b'p') && b.len() > 1 && b[1].is_ascii_digit(),
    }
}

/// The disk one of whose /dev nodes has SPEC's device number.
fn same_device(sys: &Sys, spec: &str, disks: &[RawDisk]) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let want = std::fs::metadata(sys.p(spec)).ok()?.rdev();
    if want == 0 {
        return None;
    }
    for d in disks {
        for e in sys.list("/dev") {
            if e.starts_with(&d.name)
                && std::fs::metadata(sys.p(&format!("/dev/{e}"))).is_ok_and(|m| m.rdev() == want)
            {
                return Some(d.name.clone());
            }
        }
    }
    None
}

/// Partition N's own device, as FAM names it, when it names one.
fn part_dev(
    sys: &Sys,
    fam: Family,
    d: &RawDisk,
    n: u32,
    start: u64,
    t: &crate::parttable::Table,
) -> Option<String> {
    let sector = d.sector.max(1);
    match fam {
        Family::FreeBsd => Some(format!(
            "/dev/{}",
            crate::other::freebsd::part_name(&d.name, n, t)
        )),
        Family::DragonFly => Some(format!(
            "/dev/{}",
            crate::other::dfly::slice_name(&d.name, n, crate::other::dfly::is_gpt(t))
        )),
        Family::Haiku => crate::other::haiku::part_path(d, n, t),
        Family::Illumos => Some(format!(
            "/dev/dsk/{}",
            crate::other::illumos::slice_name(&d.name, n)
        )),
        Family::NetBsd => crate::other::labelled::parse_wedges(
            &sys.run("dkctl", &[&d.name, "listwedges"])
                .unwrap_or_default(),
        )
        .into_iter()
        .find(|w| w.2 * sector == start)
        .map(|w| format!("/dev/{}", w.0)),
        // The disklabel's partition at the MBR slot's place.
        Family::OpenBsd => {
            let l = crate::other::bsdlabel::parse(&sys.run_any("disklabel", &[&d.name])?);
            let bps = l.bytes_per_sector.max(512);
            l.parts
                .iter()
                .find(|p| p.offset * bps == start && p.fstype.eq_ignore_ascii_case("msdos"))
                .map(|p| format!("/dev/{}{}", d.name, p.letter))
        }
        Family::Redox | Family::Genode => None,
    }
}

/// Sticks for tests: config partitions and Linux trees booted from them.
/// Not cfg(test): tests/json_cli.rs runs `bko-holt stick` on them too.
#[doc(hidden)]
pub mod sample {
    use crate::fatfs::testimg::{Node, dir, fat16, file};
    use crate::testutil::Tree;

    pub const IMAGE_ID: &str = "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10";
    pub const LOVELACE: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    pub const BABBAGE: &str = "1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5";

    /// The marker as marker.py writes it, for a config partition N of
    /// 32768 sectors (16 MiB) with serial 3F2A-9C71.
    pub fn marker(n: u32) -> String {
        format!(
            "{{\n  \"format\": \"backotter-image\",\n  \"schema\": 1,\n  \"image_id\": \"{IMAGE_ID}\",\n  \"built\": \"2026-11-20T10:00:00Z\",\n  \"platform\": \"linux\",\n  \"system_schemas\": [1],\n  \"dump_schemas\": [1],\n  \"holt_features\": [\"no_commit_env\", \"stop\", \"progress\", \"candidates\", \"sizes\", \"stick\", \"recovery_words\", \"stick_copy\", \"luks_headers\", \"snapshot_layout\", \"open_stage\", \"fit_per_disk\", \"fit_fill_lv\", \"layouts_since\", \"stick_boot_default\", \"only_disk\", \"wipe_secret\", \"ssh_key\", \"repo_file\", \"loop_mounts\", \"snapshots_stage\"],\n  \"config_partition\": {{\"number\": {n}, \"sectors\": 32768, \"label\": \"BACKOTTER\", \"fat_serial\": \"3F2A-9C71\"}}\n}}\n"
        )
    }

    pub fn system(install_id: &str, hostname: &str, dmi: &str, extra: &str) -> String {
        format!(
            "{{\"format\": \"backotter-system\", \"schema\": 1, \"sequence\": 42, \"written\": \"2026-11-22T01:00:11Z\", \"written_by\": \"backotter 0.1.0\", \"machine\": {{\"install_id\": \"{install_id}\", \"hostname\": \"{hostname}\", \"dmi\": {{\"system_uuid\": \"{dmi}\"}}}}, \"os\": {{\"id\": \"debian\", \"version_id\": \"13\"}}, \"backup\": {{\"engine\": \"restic\", \"repository\": {{\"kind\": \"sftp\", \"url\": \"sftp://nas.local/backotter/{hostname}\"}}, \"repository_id\": \"a3f9\", \"credential\": {{\"kind\": \"prompt\"}}}}{extra}}}"
        )
    }

    pub fn sum(body: &str) -> String {
        format!(
            "{}  system.json\n",
            crate::bytes::sha256_hex(body.as_bytes())
        )
    }

    pub fn machine_dir(id: &str, body: &str, sha: Option<&str>) -> Node {
        let mut v = vec![file("system.json", body)];
        if let Some(s) = sha {
            v.push(file("system.json.sha256", s));
        }
        dir(id, v)
    }

    /// settings.json as the image ships it (stick/config-partition/).
    pub const SETTINGS_SHIPPED: &str = "{\n  \"_help\": \"Settings you may edit: README.txt, at the top of this partition, says how. BackOtter ignores keys starting with _, such as this one.\",\n  \"format\": \"backotter-settings\",\n  \"schema\": 1,\n  \"name\": null,\n  \"machines\": {}\n}\n";

    pub fn stick_json() -> String {
        format!(
            "{{\n  \"format\": \"backotter-stick\",\n  \"schema\": 1,\n  \"image_id\": \"{IMAGE_ID}\",\n  \"stick_id\": \"9d8c7b6a-0000-4000-8000-000000000001\"\n}}\n"
        )
    }

    /// A config partition image holding MACHINES.
    pub fn config(machines: Vec<Node>) -> Vec<u8> {
        fat16(
            32768,
            0x3f2a_9c71,
            "BACKOTTER",
            &[
                dir(
                    "backotter",
                    vec![
                        file("stick.json", stick_json()),
                        file("settings.json", SETTINGS_SHIPPED),
                        dir("machines", machines),
                    ],
                ),
                file("README.txt", "BackOtter\n"),
            ],
        )
    }

    /// A stick disk sdc with a GPT whose partition 3 is CONFIG, in a tree
    /// where casper mounted sdc1 at /cdrom; this computer's DMI UUID HERE.
    pub fn linux_tree(config: &[u8], here: Option<&str>) -> Tree {
        let t = Tree::new("stick");
        let start = 4096u64;
        let n = (config.len() / 512) as u64;
        let total = start + n + 2048;
        let mut img = vec![0u8; (total * 512) as usize];
        let off = (start * 512) as usize;
        img[off..off + config.len()].copy_from_slice(config);
        t.disk("sdc", "8:32", &img, 512)
            .partition("sdc", "sdc1", "8:33", 1, 64, 2048, &img)
            .partition("sdc", "sdc2", "8:34", 2, 2112, 1024, &img)
            .partition("sdc", "sdc3", "8:35", 3, start, n, &img)
            .disk("nvme0n1", "259:0", &vec![0u8; 1 << 20], 512)
            .file("/proc/self/mountinfo", "29 1 7:0 / / ro - squashfs /dev/loop0 ro\n30 29 8:33 / /cdrom ro,noatime - iso9660 /dev/sdc1 ro\n")
            .file("/cdrom/.disk/backotter.json", marker(3));
        if let Some(h) = here {
            t.file("/sys/class/dmi/id/product_uuid", format!("{h}\n"));
        }
        t
    }

    /// A dump of one Debian 13 machine (one BIOS + MBR disk, one ext4), as
    /// system.json carries it in `layout` (holt-json.md, open question 8).
    pub const DUMP: &str = r#"{
  "format": "bko-holt", "schema": 1, "privileged": true,
  "host": {"hostname": "t"}, "os": {"id": "debian", "version_id": "13"},
  "storage": {
    "disks": [{"name": "vda", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512,
      "partition_table": {"type": "dos", "disk_signature": "0x00c0ffee"},
      "partitions": [{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 2095104, "type": "0x83", "bootable": true,
        "content": {"type": "ext4", "uuid": "11111111-2222-4333-8444-555555555555", "features": ["has_journal", "extent"]}}],
      "content": null, "boot_code": {"kind": "grub2"}}],
    "fstab": [{"spec": "UUID=11111111-2222-4333-8444-555555555555", "file": "/", "type": "ext4", "options": "errors=remount-ro", "resolves_to": "vda1"}]
  },
  "boot": {"loader": {"name": "grub", "firmware": "bios"}}
}"#;

    /// system.json's tail carrying LAYOUT as its `layout`.
    pub fn with_layout(layout: &str) -> String {
        format!(", \"layout\": {layout}")
    }

    /// A stick whose lovelace and babbage each carry a layout (babbage's
    /// host named babbage-host), with good checksums.
    pub fn two_with_layouts() -> Vec<Node> {
        let a = system(LOVELACE, "lovelace", "", &with_layout(DUMP));
        let b = system(
            BABBAGE,
            "babbage",
            "",
            &with_layout(&DUMP.replace("\"hostname\": \"t\"", "\"hostname\": \"babbage-host\"")),
        );
        vec![
            machine_dir(LOVELACE, &a, Some(&sum(&a))),
            machine_dir(BABBAGE, &b, Some(&sum(&b))),
        ]
    }

    pub fn three() -> Vec<Node> {
        let a = system(
            LOVELACE,
            "lovelace",
            "4C4C4544-0000-1111-2222-333344445555",
            ", \"password_hint\": \"the boat's name\"",
        );
        let b = system(
            BABBAGE,
            "babbage",
            "11111111-2222-3333-4444-555555555555",
            "",
        );
        let c = system("2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6", "hopper", "", "");
        vec![
            machine_dir(LOVELACE, &a, Some(&sum(&a))),
            machine_dir(BABBAGE, &b, Some(&sum(&b))),
            machine_dir("2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6", &c, Some(&sum(&c))),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::sample::*;
    use super::*;
    use crate::fatfs::testimg::{dir, fat16, file};
    use crate::testutil::Tree;

    fn doc(t: &Tree) -> (Value, u8) {
        document(
            &Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true),
            None,
        )
    }

    /// A local drive by its file system (bko-backup's `repository.drive`):
    /// passed on member by member, each a string or null; a row without
    /// one has none; a member too long makes the row unreadable.
    #[test]
    fn a_local_repositorys_drive_is_passed_on() {
        let one = |repo: &str| {
            let body = system(LOVELACE, "lovelace", "", "").replace(
                "{\"kind\": \"sftp\", \"url\": \"sftp://nas.local/backotter/lovelace\"}",
                repo,
            );
            assert!(body.contains(repo), "{body}");
            let t = linux_tree(
                &config(vec![machine_dir(LOVELACE, &body, Some(&sum(&body)))]),
                None,
            );
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{}", v.pretty());
            v.arr_at(&["machines"])[0].clone()
        };
        let m = one(
            "{\"kind\": \"local\", \"url\": null, \"drive\": {\"uuid\": \"1b2c3d4e-0000-4000-8000-000000000001\", \"label\": \"BKO\", \"serial\": null, \"fstype\": \"ext4\", \"path\": \"backotter/machines/x/repo\", \"luks_uuid\": \"5a5a5a5a-0000-4000-8000-000000000005\", \"other\": 1}}",
        );
        assert_eq!(m.get_str("state"), Some("ok"), "{}", m.compact());
        assert_eq!(
            m.get("repository").unwrap().compact(),
            r#"{"kind":"local","url":null,"drive":{"uuid":"1b2c3d4e-0000-4000-8000-000000000001","label":"BKO","serial":null,"fstype":"ext4","path":"backotter/machines/x/repo","luks_uuid":"5a5a5a5a-0000-4000-8000-000000000005"}}"#
        );
        // Not a string, or not there (a drive that isn't encrypted has no
        // `luks_uuid`): null.  Not an object, or none: no drive.
        let m = one("{\"kind\": \"local\", \"url\": null, \"drive\": {\"uuid\": 7}}");
        for key in ["uuid", "luks_uuid"] {
            assert!(
                m.at(&["repository", "drive", key])
                    .is_some_and(Value::is_null),
                "{key}"
            );
        }
        let m = one("{\"kind\": \"local\", \"url\": \"/r\", \"drive\": \"sdb1\"}");
        assert_eq!(
            m.get("repository").unwrap().compact(),
            r#"{"kind":"local","url":"/r"}"#
        );
        let m = one("{\"kind\": \"local\", \"url\": \"/r\"}");
        assert!(m.at(&["repository", "drive"]).is_none());
        let long = "x".repeat(FIELD_MAX + 1);
        let m = one(&format!(
            "{{\"kind\": \"local\", \"url\": null, \"drive\": {{\"uuid\": \"u\", \"label\": \"{long}\", \"path\": \"p\"}}}}"
        ));
        assert_eq!(m.get_str("state"), Some("unreadable"));
        assert!(
            m.get_str("why")
                .is_some_and(|w| w.contains("repository.drive.label")),
            "{}",
            m.compact()
        );
    }

    #[test]
    fn reads_the_machines_off_the_boot_disk() {
        let t = linux_tree(
            &config(three()),
            Some("4c4c4544-0000-1111-2222-333344445555"),
        );
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["config", "state"]), Some("ok"));
        assert_eq!(v.u64_at(&["config", "partition"]), Some(3));
        assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/sdc3"));
        assert_eq!(v.str_at(&["boot_disk", "node"]), Some("sdc"));
        assert_eq!(v.str_at(&["boot_disk", "found_by"]), Some("cdrom_mount"));
        assert_eq!(
            v.str_at(&["stick", "stick_id"]),
            Some("9d8c7b6a-0000-4000-8000-000000000001")
        );
        assert_eq!(v.str_at(&["image", "image_id"]), Some(IMAGE_ID));
        let ms = v.arr_at(&["machines"]);
        let names: Vec<&str> = ms.iter().filter_map(|m| m.get_str("hostname")).collect();
        assert_eq!(names, ["lovelace", "babbage", "hopper"]);
        assert!(
            ms.iter()
                .all(|m| m.get_str("state") == Some("ok")
                    && m.get_bool("known_schema") == Some(true))
        );
        assert_eq!(ms[0].get_bool("this_computer"), Some(true));
        assert_eq!(ms[1].get_bool("this_computer"), Some(false));
        assert_eq!(ms[0].get_str("password_hint"), Some("the boat's name"));
        assert!(ms[1].get("password_hint").is_some_and(Value::is_null));
        assert_eq!(
            ms[0].str_at(&["repository", "url"]),
            Some("sftp://nas.local/backotter/lovelace")
        );
        assert_eq!(ms[0].get_u64("sequence"), Some(42));
        assert_eq!(
            ms[0].get_str("path"),
            Some(format!("backotter/machines/{LOVELACE}/system.json").as_str())
        );
        // Not yet in system.json: null, never made up.
        assert!(
            ms[0].get("keyboard").is_some_and(Value::is_null)
                && ms[0].get("time").is_some_and(Value::is_null)
        );
        let notes: Vec<&str> = v
            .arr_at(&["notes"])
            .iter()
            .filter_map(|n| n.get_str("code"))
            .collect();
        // The shipped settings.json: no name, no override, nothing to say.
        assert!(notes.is_empty(), "{notes:?}");
        assert!(v.at(&["stick", "name"]).is_some_and(Value::is_null));
        assert_eq!(
            v.str_at(&["here", "dmi_uuid"]),
            Some("4c4c4544-0000-1111-2222-333344445555")
        );
        crate::testutil::golden_json("stick-json", "three", &v);
    }

    /// Machines backed up to the stick since an earlier look in this boot:
    /// the partition is read through its own node, as it is now, not through
    /// the whole disk's, whose cache (sdc here) /cdrom has kept.
    #[test]
    fn reads_the_partition_as_it_is_now() {
        let t = linux_tree(&config(vec![]), None);
        t.file("/dev/sdc3", config(three()));
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.arr_at(&["machines"]).len(), 3);
    }

    /// `config(three())` with FILES in backotter/ in place of the shipped
    /// settings.json.
    fn config_settings(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut top = vec![file("stick.json", stick_json())];
        for (n, t) in files {
            top.push(file(n, t));
        }
        top.push(dir("machines", three()));
        fat16(
            32768,
            0x3f2a_9c71,
            "BACKOTTER",
            &[dir("backotter", top), file("README.txt", "BackOtter\n")],
        )
    }

    fn settings_doc(files: &[(&str, &[u8])]) -> Value {
        let (v, code) = doc(&linux_tree(&config_settings(files), None));
        assert_eq!(code, 0, "{}", v.pretty());
        v
    }

    fn note_codes(v: &Value) -> Vec<String> {
        v.arr_at(&["notes"])
            .iter()
            .filter_map(|n| n.get_str("code").map(str::to_string))
            .collect()
    }

    fn urls(v: &Value) -> Vec<String> {
        v.arr_at(&["machines"])
            .iter()
            .map(|m| m.str_at(&["repository", "url"]).unwrap_or("").to_string())
            .collect()
    }

    /// Each row's URL as its system.json has it: no override applied.
    const OWN_URLS: [&str; 3] = [
        "sftp://nas.local/backotter/lovelace",
        "sftp://nas.local/backotter/babbage",
        "sftp://nas.local/backotter/hopper",
    ];

    #[test]
    fn settings_json_names_the_stick_and_moves_a_machines_repository() {
        // As README.txt says to edit it, saved with a byte-order mark; an
        // install ID in either case; `_` keys ignored without a word.
        let text = format!(
            "\u{feff}{{\n  \"_help\": \"x\",\n  \"format\": \"backotter-settings\",\n  \"schema\": 1,\n  \"name\": \"drawer stick\",\n  \"machines\": {{\n    \"{}\": {{\"repository_url\": \"sftp://nas2.local/backotter/lovelace\"}},\n    \"{BABBAGE}\": {{\"repository_url\": \"rest:https://nas2.local/babbage\", \"_why\": \"moved\"}},\n    \"2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6\": {{\"repository_url\": null}},\n    \"ffffffff-0000-4000-8000-000000000001\": {{\"repository_url\": \"/srv/restic\"}},\n    \"_old\": {{\"repository_url\": \"sftp://old/x\"}}\n  }}\n}}\n",
            LOVELACE.to_uppercase()
        );
        // As `three`'s golden, this computer and all, but for the settings.
        let (v, code) = doc(&linux_tree(
            &config_settings(&[("settings.json", text.as_bytes())]),
            Some("4c4c4544-0000-1111-2222-333344445555"),
        ));
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["stick", "name"]), Some("drawer stick"));
        assert!(note_codes(&v).is_empty(), "{}", v.pretty());
        let ms = v.arr_at(&["machines"]);
        assert_eq!(
            urls(&v),
            [
                "sftp://nas2.local/backotter/lovelace",
                "rest:https://nas2.local/babbage",
                OWN_URLS[2]
            ]
        );
        // The kind stays when the URL is still of it, else it isn't known.
        assert_eq!(ms[0].str_at(&["repository", "kind"]), Some("sftp"));
        assert!(ms[1].at(&["repository", "kind"]).is_some_and(Value::is_null));
        assert_eq!(ms[2].str_at(&["repository", "kind"]), Some("sftp"));
        // Nothing else of the row changes.
        assert_eq!(ms[0].get_str("repository_id"), Some("a3f9"));
        assert_eq!(ms[0].get_str("state"), Some("ok"));
        crate::testutil::golden_json("stick-json", "settings", &v);
        // A user name in the URL is no password: applied.
        let v = settings_doc(&[(
            "settings.json",
            format!("{{\"format\": \"backotter-settings\", \"schema\": 1, \"machines\": {{\"{LOVELACE}\": {{\"repository_url\": \"sftp://backup@nas2/l\"}}}}}}").as_bytes(),
        )]);
        assert_eq!(urls(&v)[0], "sftp://backup@nas2/l");
        assert!(v.at(&["stick", "name"]).is_some_and(Value::is_null));
        // A row with no repository of its own gets one.
        let mut s = Settings::default();
        s.urls.push((LOVELACE.into(), "sftp://n/l".into()));
        let mut rows = vec![Obj::new()
            .set("install_id", LOVELACE)
            .set("repository", Value::Null)
            .build()];
        apply_urls(&s, &mut rows);
        assert_eq!(rows[0].str_at(&["repository", "url"]), Some("sftp://n/l"));
        assert!(rows[0].at(&["repository", "kind"]).is_some_and(Value::is_null));
    }

    #[test]
    fn settings_json_that_cant_be_read_applies_nothing() {
        // Each fails closed: no name, no override (lovelace's is in most),
        // one note that says why; the stick stays usable.
        let o = format!("\"machines\": {{\"{LOVELACE}\": {{\"repository_url\": \"sftp://moved/l\"}}}}");
        let head = "\"format\": \"backotter-settings\", \"schema\": 1";
        let doc_of = |rest: &str| format!("{{{head}, \"name\": \"n\", {o}{rest}}}").into_bytes();
        let long = format!("{{{head}, \"name\": \"{}\"}}", "x".repeat(NAME_MAX + 1)).into_bytes();
        let big = format!("{{{head}, \"_pad\": \"{}\"}}", "x".repeat(SMALL_MAX as usize)).into_bytes();
        let missing_comma = format!("{{\n  {head}\n  \"name\": \"n\",\n  {o}\n}}\n").into_bytes();
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (missing_comma.clone(), "isn't JSON: "),
            ([b"\xef\xbb\xbf".as_slice(), &missing_comma].concat(), "isn't JSON: "),
            (b"\xff\xfe{}".to_vec(), "isn't UTF-8 text (at byte 0)"),
            (b"[]".to_vec(), "the file isn't a JSON object"),
            (format!("{{\"format\": \"backotter-stick\", \"schema\": 1, {o}}}").into_bytes(), "isn't a backotter-settings document"),
            (format!("{{\"format\": \"backotter-settings\", \"schema\": 2, {o}}}").into_bytes(), "is schema 2; this bko-holt reads schema 1"),
            (format!("{{\"format\": \"backotter-settings\", \"schema\": \"1\", {o}}}").into_bytes(), "gives no schema"),
            (format!("{{\"format\": \"backotter-settings\", {o}}}").into_bytes(), "gives no schema"),
            (format!("{{{head}, \"name\": 3, {o}}}").into_bytes(), "name that is neither null nor a string"),
            (long, "a name longer than 128 bytes"),
            (format!("{{{head}, \"name\": \"a\\u0007b\", {o}}}").into_bytes(), "a control character"),
            (doc_of(", \"name\": \"m\""), "has \"name\" twice in the file"),
            (format!("{{{head}, \"machines\": []}}").into_bytes(), "machines isn't a JSON object"),
            (format!("{{{head}, \"machines\": {{\"lovelace\": {{}}}}}}").into_bytes(), "has \"lovelace\" in machines, which isn't an install ID"),
            (format!("{{{head}, \"machines\": {{\"{LOVELACE}\": {{}}, \"{}\": {{}}}}}}", LOVELACE.to_uppercase()).into_bytes(), "twice in machines"),
            (format!("{{{head}, \"machines\": {{\"{LOVELACE}\": 7}}}}").into_bytes(), "isn't a JSON object"),
            (format!("{{{head}, \"machines\": {{\"{LOVELACE}\": {{\"repository_url\": 7}}}}}}").into_bytes(), "repository_url that is neither null nor a string"),
            (big, "can't be read"),
        ];
        for (text, want) in cases {
            let v = settings_doc(&[("settings.json", &text)]);
            let shown = String::from_utf8_lossy(&text[..text.len().min(80)]).to_string();
            assert_eq!(note_codes(&v), ["settings_unreadable"], "{shown}");
            let why = v.arr_at(&["notes"])[0].get_str("text").unwrap().to_string();
            assert!(why.starts_with("backotter/settings.json ") && why.contains(want), "{shown}: {why}");
            assert!(why.ends_with(": no name and no repository_url override are applied"), "{why}");
            assert!(v.at(&["stick", "name"]).is_some_and(Value::is_null), "{shown}");
            assert_eq!(urls(&v), OWN_URLS, "{shown}");
            assert_eq!(v.str_at(&["config", "state"]), Some("ok"));
        }
        // Where json.rs stopped, as a line and a byte of the file as it is
        // (a byte-order mark counted).
        let why = |text: &[u8]| {
            let (s, n) = parse_settings(text).map_or_else(|e| (e, 0), |(_, n)| (String::new(), n.len()));
            assert_eq!(n, 0);
            s
        };
        let plain = why(&missing_comma);
        assert!(plain.contains("at line 3 (byte "), "{plain}");
        let byte = |s: &str| s.rsplit("(byte ").next().unwrap().trim_end_matches(')').parse::<usize>().unwrap();
        let bom = why(&[b"\xef\xbb\xbf".as_slice(), &missing_comma].concat());
        assert!(bom.contains("at line 3 (byte "), "{bom}");
        assert_eq!(byte(&bom), byte(&plain) + 3);
        // A directory of that name is no file.
        let c = fat16(
            32768,
            0x3f2a_9c71,
            "BACKOTTER",
            &[dir("backotter", vec![file("stick.json", stick_json()), dir("settings.json", vec![]), dir("machines", three())])],
        );
        let (v, code) = doc(&linux_tree(&c, None));
        assert_eq!((code, note_codes(&v)), (0, vec!["settings_unreadable".to_string()]));
        assert!(v.arr_at(&["notes"])[0].get_str("text").unwrap().contains("is a directory"));
    }

    #[test]
    fn settings_json_notes_unknown_keys_and_refuses_a_password_in_a_url() {
        let text = format!(
            "{{\"format\": \"backotter-settings\", \"schema\": 1, \"name\": \"n\", \"colour\": \"red\", \"_note\": 1, \"machines\": {{\"{LOVELACE}\": {{\"repository_url\": \"sftp://me:hunter2@nas2/l\", \"keyboard\": \"de\"}}, \"{BABBAGE}\": {{\"repository_url\": \"sftp://nas2/b ab\"}}, \"2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6\": {{\"repository_url\": \"\"}}}}}}"
        );
        let v = settings_doc(&[("settings.json", text.as_bytes())]);
        assert_eq!(
            note_codes(&v),
            [
                "settings_unknown_keys",
                "settings_url_refused",
                "settings_url_refused",
                "settings_url_refused"
            ]
        );
        let texts: Vec<&str> = v.arr_at(&["notes"]).iter().filter_map(|n| n.get_str("text")).collect();
        assert_eq!(
            texts[0],
            format!("backotter/settings.json has keys this bko-holt doesn't read, ignored: colour, machines.{LOVELACE}.keyboard")
        );
        assert!(texts[1].contains(LOVELACE) && texts[1].contains("holds a password"), "{}", texts[1]);
        assert!(texts[2].contains(BABBAGE) && texts[2].contains("a blank or a control character"), "{}", texts[2]);
        assert!(texts[3].contains("is empty"), "{}", texts[3]);
        // One that would read as an option: refused (bko-rescue passes it
        // as a word of its own after --repository).
        assert!(url_refused("-Pevil").is_some_and(|w| w.contains("hyphen")));
        assert!(url_refused("sftp://nas2/-x").is_none());
        // The rest stands: the name is taken, the refused URLs aren't, and
        // the password is nowhere in the document.
        assert_eq!(v.str_at(&["stick", "name"]), Some("n"));
        assert_eq!(urls(&v), OWN_URLS);
        assert!(!v.compact().contains("hunter2"));
        // Many unknown keys: the first 8 named, and how many more.
        let keys: String = (0..11).map(|k| format!(", \"k{k}\": 1")).collect();
        let (_, n) = parse_settings(format!("{{\"format\": \"backotter-settings\", \"schema\": 1{keys}}}").as_bytes()).unwrap();
        assert!(n[0].get_str("text").unwrap().ends_with("k0, k1, k2, k3, k4, k5, k6, k7 and 3 more"));
        // A key too long to name in full is cut.
        let (_, n) = parse_settings(format!("{{\"format\": \"backotter-settings\", \"schema\": 1, \"{}\": 1}}", "é".repeat(100)).as_bytes()).unwrap();
        assert!(n[0].get_str("text").unwrap().ends_with(&format!("{}…", "é".repeat(64))));
    }

    #[test]
    fn an_older_sticks_settings_toml_is_never_read() {
        let toml: &[u8] = b"format = \"backotter-settings\"\nschema = 1\nname = \"drawer stick\"\n";
        // Only settings.toml: said so, nothing applied.
        let v = settings_doc(&[("settings.toml", toml)]);
        assert_eq!(note_codes(&v), ["settings_ignored"]);
        let text = v.arr_at(&["notes"])[0].get_str("text").unwrap().to_string();
        assert_eq!(text, "backotter/settings.toml, an older stick's settings, isn't read: this image reads backotter/settings.json, which this stick doesn't have, so no name and no repository_url override are applied");
        assert!(v.at(&["stick", "name"]).is_some_and(Value::is_null));
        assert_eq!(urls(&v), OWN_URLS);
        // Neither: nothing to say.
        let v = settings_doc(&[]);
        assert!(note_codes(&v).is_empty());
        // Both: settings.json is read, and settings.toml isn't mentioned.
        let v = settings_doc(&[
            ("settings.toml", toml),
            ("settings.json", b"{\"format\": \"backotter-settings\", \"schema\": 1, \"name\": \"json\"}"),
        ]);
        assert!(note_codes(&v).is_empty());
        assert_eq!(v.str_at(&["stick", "name"]), Some("json"));
        // The copy made at boot reads the same files the same way: its
        // settings.toml alone gives the same note, its settings.json the name.
        let c = "/run/backotter/config/backotter";
        for (json, name, codes) in [
            (false, None, vec!["config_from_ram_copy", "settings_ignored"]),
            (true, Some("in ram"), vec!["config_from_ram_copy"]),
        ] {
            let t = linux_tree(&config(three()), None);
            toram(&t, false);
            ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
            std::fs::remove_file(t.p(&format!("{c}/settings.json"))).unwrap();
            t.file(&format!("{c}/settings.toml"), toml);
            if json {
                t.file(
                    &format!("{c}/settings.json"),
                    format!("{{\"format\": \"backotter-settings\", \"schema\": 1, \"name\": \"in ram\", \"machines\": {{\"{LOVELACE}\": {{\"repository_url\": \"sftp://moved/l\"}}}}}}"),
                );
            }
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{}", v.pretty());
            assert_eq!(v.get_str("config_from"), Some("ram_copy"));
            assert_eq!(note_codes(&v), codes);
            assert_eq!(v.str_at(&["stick", "name"]), name);
            assert_eq!(urls(&v)[0], if json { "sftp://moved/l" } else { OWN_URLS[0] });
        }
    }

    /// `linux_tree` after `toram` (docs/design/rescue-ram.md, R3c): /cdrom a
    /// tmpfs, as casper's `copy_live_to` mounts it, and the command line's
    /// live-media= naming sdc1 by PARTUUID; LINK false: no such partition
    /// (the stick unplugged).
    fn toram(t: &Tree, link: bool) {
        t.file("/proc/self/mountinfo", "29 1 7:0 / / ro - squashfs /dev/loop0 ro\n30 29 0:40 / /cdrom ro,relatime - tmpfs /dev/shm rw,size=930000k\n")
            .file("/proc/cmdline", "BOOT_IMAGE=/casper/vmlinuz layerfs-path=ubuntu-server-minimal.backotter.squashfs hostname=backotter nopersistent live-media=/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000001 live-media-timeout=30 toram console=ttyS0,115200n8 ---\n");
        if link {
            t.symlink(
                "/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000001",
                "../../sdc1",
            );
        }
    }

    #[test]
    fn run_from_ram_finds_the_stick_by_live_media() {
        let t = linux_tree(&config(three()), None);
        toram(&t, true);
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["config", "state"]), Some("ok"));
        assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/sdc3"));
        assert_eq!(v.str_at(&["boot_disk", "node"]), Some("sdc"));
        assert_eq!(v.str_at(&["boot_disk", "found_by"]), Some("live_media"));
        assert_eq!(v.arr_at(&["machines"]).len(), 3);
        // bko-stick-backup's first run gave the stick new GUIDs since the
        // boot: live-media='s UUID through its map.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        t.file("/run/backotter/moved-partuuids", "0a1b2c3d-0000-4000-8000-000000000002 0a1b2c3d-0000-4000-8000-000000000003\n0a1b2c3d-0000-4000-8000-000000000001 0a1b2c3d-0000-4000-8000-0000000000ff\n")
            .symlink("/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-0000000000ff", "../../sdc1");
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["boot_disk", "found_by"]), Some("live_media"));
        // A /cdrom on a disk is taken as before: live-media= only has to
        // name it (the two-stick guard, `two_sticks_linux`).
        let t = linux_tree(&config(three()), None);
        t.file(
            "/proc/cmdline",
            "live-media=/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000001\n",
        )
        .symlink(
            "/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000001",
            "../../sdc1",
        );
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["boot_disk", "found_by"]), Some("cdrom_mount"));
        assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/sdc3"));
    }

    #[test]
    fn run_from_ram_without_the_stick() {
        // The stick unplugged since the boot: live-media='s partition is gone.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("missing")));
        let why = v.str_at(&["config", "why"]).unwrap();
        assert!(
            why.contains("/cdrom is /dev/shm") && why.contains("live-media="),
            "{why}"
        );
        // Off a CD: no live-media= at all.
        let t = linux_tree(&config(three()), None);
        toram(&t, true);
        t.file(
            "/proc/cmdline",
            "BOOT_IMAGE=/casper/vmlinuz hostname=backotter toram ---\n",
        );
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("missing")));
        // live-media= names something other than a partition by PARTUUID.
        let t = linux_tree(&config(three()), None);
        toram(&t, true);
        t.file("/proc/cmdline", "live-media=/dev/sdc1 toram\n");
        let (_, code) = doc(&t);
        assert_eq!(code, 1);
    }

    #[test]
    fn run_from_ram_with_another_stick_swapped_in() {
        // Another image's stick in the booted one's place: its config
        // partition isn't the RAM copy's marker's.
        let mut c = config(three());
        c[39] ^= 1;
        let t = linux_tree(&c, None);
        toram(&t, true);
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
        assert_eq!(v.str_at(&["boot_disk", "found_by"]), Some("live_media"));
    }

    /// The partition udev recorded at DEVNO has PARTUUID U (and more E:
    /// lines, MORE).
    fn udev(t: &Tree, devno: &str, more: &str) {
        t.file(&format!("/run/udev/data/b{devno}"), format!("S:disk/by-x\n{more}"));
    }

    const PIN: &str = "0a1b2c3d-0000-4000-8000-000000000001";

    /// linux_tree with another disk, sdd (8:48), hardware behind it when
    /// REAL, and its partition sdd1 (8:49).
    fn with_sdd(t: &Tree, real: bool) {
        let img = vec![0u8; 1 << 20];
        t.disk("sdd", "8:48", &img, 512)
            .partition("sdd", "sdd1", "8:49", 1, 64, 1024, &img);
        if real {
            t.dir("/sys/block/sdd/device")
                .file("/sys/block/sdd/device/model", "Ultra Fit       \n");
            udev(t, "8:48", "E:ID_SERIAL_SHORT=4C530001\n");
        }
    }

    #[test]
    fn two_sticks_on_linux() {
        let state = |v: &Value| v.str_at(&["config", "state"]).map(str::to_string);
        let why = |v: &Value| v.str_at(&["config", "why"]).unwrap_or("").to_string();
        // The pin names /cdrom's partition by udev's record alone (no link).
        let t = linux_tree(&config(three()), None);
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"));
        udev(&t, "8:33", &format!("E:ID_PART_ENTRY_UUID={}\n", PIN.to_uppercase()));
        let (v, code) = doc(&t);
        assert_eq!((code, state(&v).as_deref()), (0, Some("ok")), "{}", v.pretty());
        // The pin names another disk's partition: another stick came up.
        let t = linux_tree(&config(three()), None);
        with_sdd(&t, true);
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"))
            .symlink(&format!("/dev/disk/by-partuuid/{PIN}"), "../../sdd1");
        let (v, code) = doc(&t);
        assert_eq!((code, state(&v).as_deref()), (1, Some("two_sticks")), "{}", v.pretty());
        assert!(why(&v).contains("came up from another stick") && why(&v).contains(PIN) && why(&v).contains("/cdrom is /dev/sdc1"), "{}", why(&v));
        assert!(v.get("boot_disk").is_some_and(Value::is_null) && v.arr_at(&["machines"]).is_empty());
        // Nothing has the pin's PARTUUID: the started stick isn't here.
        let t = linux_tree(&config(three()), None);
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"));
        assert_eq!(state(&doc(&t).0).as_deref(), Some("two_sticks"));
        // The pin through moved-partuuids, as one_stick takes it.
        let t = linux_tree(&config(three()), None);
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"))
            .file("/run/backotter/moved-partuuids", format!("{PIN} 0a1b2c3d-0000-4000-8000-0000000000ff\n"));
        udev(&t, "8:33", "E:ID_PART_ENTRY_UUID=0a1b2c3d-0000-4000-8000-0000000000ff\n");
        assert_eq!(doc(&t).1, 0);
        // udev still holds the old PARTUUID (its change trigger hasn't
        // landed), and no by-partuuid link of either: the raw pin matches.
        let t = linux_tree(&config(three()), None);
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"))
            .file("/run/backotter/moved-partuuids", format!("{PIN} 0a1b2c3d-0000-4000-8000-0000000000ff\n"));
        udev(&t, "8:33", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
        assert_eq!(doc(&t).1, 0);
        // An identical copy: another disk's partition has /cdrom's PARTUUID,
        // pinned or not, read from the stick or run from RAM.
        for pinned in [false, true] {
            let t = linux_tree(&config(three()), None);
            with_sdd(&t, true);
            udev(&t, "8:33", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
            udev(&t, "8:49", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
            if pinned {
                t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"))
                    .symlink(&format!("/dev/disk/by-partuuid/{PIN}"), "../../sdc1");
            }
            let (v, code) = doc(&t);
            assert_eq!((code, state(&v).as_deref()), (1, Some("two_sticks")), "{}", v.pretty());
            assert!(why(&v).contains("identical copy") && why(&v).contains("/dev/sdd (1 MiB, Ultra Fit, serial 4C530001)"), "{}", why(&v));
        }
        let t = linux_tree(&config(three()), None);
        with_sdd(&t, true);
        toram(&t, true);
        udev(&t, "8:33", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
        udev(&t, "8:49", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        let (v, code) = doc(&t);
        assert_eq!((code, state(&v).as_deref()), (1, Some("two_sticks")), "{}", v.pretty());
        assert!(v.get("config_from").is_none_or(Value::is_null), "never the copy: {}", v.pretty());
        // A copy on a made-up block device (no hardware: zram, a loop) isn't
        // a stick.
        let t = linux_tree(&config(three()), None);
        with_sdd(&t, false);
        udev(&t, "8:33", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
        udev(&t, "8:49", &format!("E:ID_PART_ENTRY_UUID={PIN}\n"));
        assert_eq!(doc(&t).1, 0);
        // No pin, and another disk carries a BackOtter image.
        let image = |t: &Tree| {
            udev(t, "8:48", "E:ID_SERIAL_SHORT=4C530001\nE:ID_FS_TYPE=iso9660\n");
            udev(t, "8:49", "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=BACKOTTER\n");
        };
        let t = linux_tree(&config(three()), None);
        with_sdd(&t, true);
        image(&t);
        let (v, code) = doc(&t);
        assert_eq!((code, state(&v).as_deref()), (1, Some("two_sticks")), "{}", v.pretty());
        assert!(why(&v).contains("another BackOtter stick is plugged in: /dev/sdd"), "{}", why(&v));
        // ... but with the pin on /cdrom, a stick of another build is fine.
        t.file("/proc/cmdline", format!("live-media=/dev/disk/by-partuuid/{PIN}\n"))
            .symlink(&format!("/dev/disk/by-partuuid/{PIN}"), "../../sdc1");
        assert_eq!(doc(&t).1, 0);
        // An ISO 9660 with no BACKOTTER partition (a stock installer) is not.
        let t = linux_tree(&config(three()), None);
        with_sdd(&t, true);
        udev(&t, "8:48", "E:ID_FS_TYPE=iso9660\n");
        assert_eq!(doc(&t).1, 0);
        // A stick tool refused in this boot: that stands.
        let t = linux_tree(&config(three()), None);
        t.file(REFUSED_TWO_STICKS, "an identical copy of this stick is plugged in: /dev/sdd\n");
        let (v, code) = doc(&t);
        assert_eq!((code, state(&v).as_deref()), (1, Some("two_sticks")), "{}", v.pretty());
        assert!(why(&v).contains("it said: an identical copy of this stick is plugged in: /dev/sdd)"), "{}", why(&v));
    }

    /// The copy key-access makes at boot (docs/design/rescue-ram.md, R5a)
    /// of `config(three())`, under /run/backotter/config: SOURCE is its
    /// source.json.
    fn ram_copy(t: &Tree, source: &str) {
        let c = "/run/backotter/config";
        t.file(&format!("{c}/source.json"), source)
            .file(&format!("{c}/backotter/stick.json"), stick_json())
            .file(&format!("{c}/backotter/settings.json"), SETTINGS_SHIPPED);
        let rows = [
            (
                LOVELACE,
                system(
                    LOVELACE,
                    "lovelace",
                    "4C4C4544-0000-1111-2222-333344445555",
                    ", \"password_hint\": \"the boat's name\"",
                ),
            ),
            (
                BABBAGE,
                system(
                    BABBAGE,
                    "babbage",
                    "11111111-2222-3333-4444-555555555555",
                    "",
                ),
            ),
            (
                "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
                system("2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6", "hopper", "", ""),
            ),
        ];
        for (id, body) in rows {
            t.file(&format!("{c}/backotter/machines/{id}/system.json"), &body)
                .file(
                    &format!("{c}/backotter/machines/{id}/system.json.sha256"),
                    sum(&body),
                );
        }
    }

    fn source(image_id: &str, serial: &str) -> String {
        format!(
            "{{\"format\": \"backotter-config-copy\", \"schema\": 1, \"partuuid\": \"0a1b2c3d-0000-4000-8000-000000000003\", \"fat_serial\": \"{serial}\", \"label\": \"BACKOTTER\", \"image_id\": \"{image_id}\", \"copied\": \"2026-12-07T09:00:00Z\", \"complete\": true}}\n"
        )
    }

    #[test]
    fn run_from_ram_with_the_stick_pulled_reads_the_copy_made_at_boot() {
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, &source(IMAGE_ID, "3f2a-9c71"));
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.str_at(&["config", "state"]), Some("ok"));
        assert_eq!(v.get_str("config_from"), Some("ram_copy"));
        // Nothing to write to, and no boot disk read.
        assert!(v.at(&["config", "dev"]).is_some_and(Value::is_null));
        assert!(v.get("boot_disk").is_some_and(Value::is_null));
        assert_eq!(v.u64_at(&["config", "partition"]), Some(3));
        assert_eq!(v.str_at(&["ram_copy", "fat_serial"]), Some("3F2A-9C71"));
        assert_eq!(v.str_at(&["ram_copy", "image_id"]), Some(IMAGE_ID));
        assert_eq!(
            v.str_at(&["ram_copy", "copied"]),
            Some("2026-12-07T09:00:00Z")
        );
        assert_eq!(
            v.str_at(&["ram_copy", "partuuid"]),
            Some("0a1b2c3d-0000-4000-8000-000000000003")
        );
        assert_eq!(
            v.at(&["ram_copy", "complete"]).and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            v.str_at(&["stick", "stick_id"]),
            Some("9d8c7b6a-0000-4000-8000-000000000001")
        );
        let ms = v.arr_at(&["machines"]);
        let names: Vec<&str> = ms.iter().filter_map(|m| m.get_str("hostname")).collect();
        assert_eq!(names, ["lovelace", "babbage", "hopper"]);
        assert!(ms.iter().all(|m| m.get_str("state") == Some("ok")));
        let notes: Vec<&str> = v
            .arr_at(&["notes"])
            .iter()
            .filter_map(|n| n.get_str("code"))
            .collect();
        assert_eq!(notes, ["config_from_ram_copy"]);
        let text = v.arr_at(&["notes"])[0].get_str("text").unwrap().to_string();
        assert!(
            text.contains("live-media=") && text.contains("2026-12-07T09:00:00Z"),
            "{text}"
        );
        crate::testutil::golden_json("stick-json", "ram-copy", &v);
        // A copy that left files out says so.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(
            &t,
            &source(IMAGE_ID, "3F2A-9C71").replace("\"complete\": true", "\"complete\": false"),
        );
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(
            v.arr_at(&["notes"])[1].get_str("code"),
            Some("ram_copy_incomplete")
        );
        // So does one whose complete is missing or isn't a boolean
        // (rescue-ram.md, L4): only true is complete.
        for bad in [
            "",
            "\"complete\": \"true\", ",
            "\"complete\": 1, ",
            "\"complete\": null, ",
        ] {
            let t = linux_tree(&config(three()), None);
            toram(&t, false);
            ram_copy(
                &t,
                &source(IMAGE_ID, "3F2A-9C71")
                    .replace("\"complete\": true", &format!("{bad}\"bytes\": 1")),
            );
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{bad}: {}", v.pretty());
            assert_eq!(
                v.at(&["ram_copy", "complete"]).and_then(Value::as_bool),
                Some(false),
                "{bad}"
            );
            let notes: Vec<&str> = v
                .arr_at(&["notes"])
                .iter()
                .filter_map(|n| n.get_str("code"))
                .collect();
            assert_eq!(
                notes,
                ["config_from_ram_copy", "ram_copy_incomplete"],
                "{bad}"
            );
        }
        // The machine's copy (--copy) reads it the same way.
        let d = private_dir();
        let out = d.path().join("layout.json");
        let r = copy_layout(&sys_of(&t), None, LOVELACE, &out);
        let (code, _) = r.expect_err("lovelace's copy has no layout");
        assert_eq!(code, jsonout::ErrorCode::NoLayout);
    }

    #[test]
    fn the_copy_names_the_machine_folders_it_left_out() {
        // key-access records the folders it left out (rescue-ram.md, L4):
        // read from the copy, they give the notes the stick itself would,
        // with the same words.  Entries with another why, or no name, count
        // for nothing.
        let left = |entries: &str| {
            let t = linux_tree(&config(three()), None);
            toram(&t, false);
            ram_copy(
                &t,
                &source(IMAGE_ID, "3F2A-9C71").replace(
                    "\"complete\": true",
                    &format!("\"complete\": true, \"left_out\": {entries}"),
                ),
            );
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{entries}: {}", v.pretty());
            v
        };
        let codes = |v: &Value| -> Vec<(String, String)> {
            v.arr_at(&["notes"])
                .iter()
                .map(|n| {
                    (
                        n.get_str("code").unwrap_or("").to_string(),
                        n.get_str("text").unwrap_or("").to_string(),
                    )
                })
                .collect()
        };
        let v = left(
            "[{\"name\": \"old stuff\", \"why\": \"not_install_id\"}, {\"name\": \"../../etc\", \"why\": \"not_install_id\"}, \
             {\"name\": \"ffffffff-0000-4000-8000-000000000001\", \"why\": \"over_limit\"}, \
             {\"name\": \"x\", \"why\": \"something_else\"}, {\"why\": \"over_limit\"}, 7]",
        );
        let n = codes(&v);
        assert_eq!(
            n.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(),
            [
                "config_from_ram_copy",
                "machines_not_install_ids",
                "machines_over_limit"
            ]
        );
        // The stick's own words: 2 folders, and the 3 install IDs in the
        // copy with the 1 past them.
        assert_eq!(n[1].1, not_install_ids_note(2).get_str("text").unwrap());
        assert_eq!(
            n[1].1,
            "2 directories in backotter/machines/ aren't named by an install ID (a UUID) and are left out"
        );
        assert_eq!(
            n[2].1,
            "backotter/machines/ has 4 machines: the first 64 by name are listed"
        );
        // No names ever reach a path or a row.
        assert_eq!(v.arr_at(&["machines"]).len(), 3);
        assert!(!v.pretty().contains("../../etc") && !v.pretty().contains("old stuff"));
        // Empty, not a list, or missing: no notes.
        for none in ["[]", "{}", "\"x\"", "null"] {
            let v = left(none);
            assert_eq!(
                codes(&v)
                    .iter()
                    .map(|(c, _)| c.as_str())
                    .collect::<Vec<_>>(),
                ["config_from_ram_copy"],
                "{none}"
            );
        }
        // The stick itself, with the same folders, gives the same notes.
        let mut ms = three();
        let body = system(LOVELACE, "lovelace", "", "");
        ms.push(machine_dir("old stuff", &body, Some(&sum(&body))));
        let t = linux_tree(&config(ms), None);
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert!(codes(&v).contains(&(
            "machines_not_install_ids".to_string(),
            "1 directories in backotter/machines/ aren't named by an install ID (a UUID) and are left out".to_string()
        )));
    }

    #[test]
    fn the_stick_when_it_is_in_the_copy_only_when_it_is_gone() {
        // Plugged in (by /cdrom, or run from RAM by live-media=): the stick,
        // the fresher copy.
        for link in [None, Some(true)] {
            let t = linux_tree(&config(three()), None);
            if link.is_some() {
                toram(&t, true);
            }
            ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
            t.file(
                "/run/backotter/config/backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/system.json",
                "{}",
            );
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{}", v.pretty());
            assert_eq!(v.get_str("config_from"), Some("stick"));
            assert!(v.get("ram_copy").is_some_and(Value::is_null));
            assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/sdc3"));
            assert!(
                v.arr_at(&["machines"])
                    .iter()
                    .all(|m| m.get_str("state") == Some("ok"))
            );
        }
        // Another image's stick in its place: the copy of the one booted.
        let mut c = config(three());
        c[39] ^= 1;
        let t = linux_tree(&c, None);
        toram(&t, true);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(v.get_str("config_from"), Some("ram_copy"));
        assert!(v.get("boot_disk").is_some_and(Value::is_null));
        let text = v.arr_at(&["notes"])[0].get_str("text").unwrap().to_string();
        assert!(text.contains("FAT serial"), "{text}");
        // Booted normally (no toram), a /cdrom on the stick that reads
        // damaged is reported, never covered by the copy.
        let t = linux_tree(&c, None);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
        assert!(v.get("config_from").is_some_and(Value::is_null));
        // Neither: no copy, no stick, as before.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("missing")));
        assert!(v.get("config_from").is_some_and(Value::is_null));
        assert!(v.get("ram_copy").is_some_and(Value::is_null));
    }

    #[test]
    fn the_copy_made_at_boot_is_checked_as_the_stick_is() {
        use std::os::unix::fs::PermissionsExt;
        // A checksum that doesn't match: the row says so, as on the stick.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        t.file(
            &format!("/run/backotter/config/backotter/machines/{BABBAGE}/system.json.sha256"),
            sum("something else"),
        );
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        let ms = v.arr_at(&["machines"]);
        assert_eq!(ms[1].get_str("state"), Some("checksum_bad"));
        assert_eq!(ms[0].get_str("state"), Some("ok"));
        // A link in the copy is no file of it.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        let f = format!("/run/backotter/config/backotter/machines/{LOVELACE}/system.json");
        std::fs::remove_file(t.p(&f)).unwrap();
        t.symlink(&f, "/etc/shadow");
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        let m = &v.arr_at(&["machines"])[0];
        assert_eq!(m.get_str("state"), Some("unreadable"));
        assert!(
            m.get_str("why").unwrap().contains("is missing"),
            "{}",
            v.pretty()
        );
        // Each file's limit: a stick.json over 64 KiB.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        t.file(
            "/run/backotter/config/backotter/stick.json",
            " ".repeat(usize::try_from(SMALL_MAX + 1).unwrap()),
        );
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
        let why = v.str_at(&["config", "why"]).unwrap();
        assert!(
            why.contains("copy of its config made at boot") && why.contains("stick.json"),
            "{why}"
        );
        // A copy of another image's partition, or another serial: damaged.
        for src in [source(BABBAGE, "3F2A-9C71"), source(IMAGE_ID, "3F2A-9C72")] {
            let t = linux_tree(&config(three()), None);
            toram(&t, false);
            ram_copy(&t, &src);
            let (v, code) = doc(&t);
            assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
            assert!(
                v.str_at(&["config", "why"])
                    .unwrap()
                    .contains("another partition")
            );
            assert!(
                v.arr_at(&["machines"]).is_empty()
                    && v.get("config_from").is_some_and(Value::is_null)
            );
        }
        // source.json that isn't one.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, "{\"format\": \"something\"}");
        let (_, code) = doc(&t);
        assert_eq!(code, 1);
        // A directory others may write isn't taken.
        let t = linux_tree(&config(three()), None);
        toram(&t, false);
        ram_copy(&t, &source(IMAGE_ID, "3F2A-9C71"));
        std::fs::set_permissions(
            t.p("/run/backotter/config"),
            std::fs::Permissions::from_mode(0o777),
        )
        .unwrap();
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("no one else may write")
        );
    }

    #[test]
    fn an_old_marker_names_no_dump_schemas() {
        // Every stick built before 2026-11-26: image.dump_schemas is null,
        // never made up as [1] or [] (holt-json.md's stick --json).  Its
        // marker names no holt_features either (from before open question 21).
        let t = linux_tree(&config(three()), None);
        let old: String = marker(3)
            .lines()
            .filter(|l| !l.contains("dump_schemas") && !l.contains("holt_features"))
            .map(|l| format!("{l}\n"))
            .collect();
        t.file("/cdrom/.disk/backotter.json", old);
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        assert!(
            v.at(&["image", "dump_schemas"]).is_some_and(Value::is_null),
            "{}",
            v.pretty()
        );
        assert_eq!(
            v.at(&["image", "system_schemas"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );
        // Nor its bko-holt's features (open question 21).
        assert!(
            v.at(&["image", "holt_features"]).is_some_and(Value::is_null),
            "{}",
            v.pretty()
        );
        // A new one names its list.
        let (v, _) = doc(&linux_tree(&config(three()), None));
        let f: Vec<&str> = v
            .at(&["image", "holt_features"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(f, crate::load::jsonout::FEATURES);
        let l: Vec<u64> = v
            .at(&["image", "dump_schemas"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        assert_eq!(l, [1]);
    }

    #[test]
    fn a_machine_that_fails_its_checks_is_listed_with_why() {
        let good = system(LOVELACE, "lovelace", "", "");
        let edited = good.replace("lovelace\"", "lovelace2\"");
        let two = system(BABBAGE, "babbage", "", "").replace("\"schema\": 1", "\"schema\": 2");
        let other = system("ffffffff-0000-0000-0000-000000000000", "x", "", "");
        let c0 = system("c0000000-0000-0000-0000-000000000000", "c", "", "");
        let f0 = system("f0000000-0000-0000-0000-000000000000", "f", "", "");
        let ms = vec![
            machine_dir(LOVELACE, &edited, Some(&sum(&good))),
            machine_dir(BABBAGE, &two, Some(&sum(&two))),
            machine_dir("c0000000-0000-0000-0000-000000000000", &c0, None),
            machine_dir(
                "d0000000-0000-0000-0000-000000000000",
                "not json",
                Some(&sum("not json")),
            ),
            machine_dir(
                "e0000000-0000-0000-0000-000000000000",
                &other,
                Some(&sum(&other)),
            ),
            machine_dir(
                "f0000000-0000-0000-0000-000000000000",
                &f0,
                Some("cafe  system.json\n"),
            ),
        ];
        let t = linux_tree(&config(ms), None);
        let (v, code) = doc(&t);
        assert_eq!(code, 0);
        let st: Vec<(&str, &str)> = v
            .arr_at(&["machines"])
            .iter()
            .map(|m| {
                (
                    m.get_str("install_id").unwrap(),
                    m.get_str("state").unwrap(),
                )
            })
            .collect();
        assert_eq!(
            st,
            [
                (LOVELACE, "checksum_bad"),
                (BABBAGE, "schema_unknown"),
                ("c0000000-0000-0000-0000-000000000000", "checksum_missing"),
                ("d0000000-0000-0000-0000-000000000000", "unreadable"),
                ("e0000000-0000-0000-0000-000000000000", "unreadable"),
                ("f0000000-0000-0000-0000-000000000000", "checksum_bad"),
            ]
        );
        let ms = v.arr_at(&["machines"]);
        // A damaged copy still says what it can: the name it was written with.
        assert_eq!(ms[0].get_str("hostname"), Some("lovelace2"));
        assert!(ms[0].get_str("why").unwrap().contains("doesn't match"));
        assert_eq!(
            (ms[1].get_u64("schema"), ms[1].get_bool("known_schema")),
            (Some(2), Some(false))
        );
        assert!(ms[4].get_str("why").unwrap().contains("names install ID"));
        assert!(ms[5].get_str("why").unwrap().contains("64 hex digits"));
        assert!(
            ms.iter()
                .all(|m| m.get_bool("this_computer") == Some(false))
        );
        assert!(v.get("here").unwrap().get("dmi_uuid").unwrap().is_null());
        crate::testutil::golden_json("stick-json", "failing", &v);
    }

    #[test]
    fn a_directory_or_install_id_that_is_no_uuid() {
        let good = system(LOVELACE, "lovelace", "", "");
        let none = system(BABBAGE, "babbage", "", "")
            .replace(&format!("\"install_id\": \"{BABBAGE}\", "), "");
        let odd_id = "x".repeat(200_000);
        let odd = system(&odd_id, "hopper", "", "");
        let hopper = "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6";
        let ms = vec![
            machine_dir("../../etc", &good, Some(&sum(&good))),
            machine_dir("notes", &good, Some(&sum(&good))),
            machine_dir(LOVELACE, &good, Some(&sum(&good))),
            machine_dir(BABBAGE, &none, Some(&sum(&none))),
            machine_dir(hopper, &odd, Some(&sum(&odd))),
        ];
        let t = linux_tree(&config(ms), None);
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        let ms = v.arr_at(&["machines"]);
        let st: Vec<(&str, &str)> = ms
            .iter()
            .map(|m| {
                (
                    m.get_str("install_id").unwrap(),
                    m.get_str("state").unwrap(),
                )
            })
            .collect();
        assert_eq!(
            st,
            [
                (LOVELACE, "ok"),
                (BABBAGE, "unreadable"),
                (hopper, "unreadable")
            ]
        );
        assert!(
            ms.iter()
                .all(|m| !m.get_str("path").unwrap().contains(".."))
        );
        assert!(
            ms[1]
                .get_str("why")
                .unwrap()
                .contains("names no install ID")
        );
        let why = ms[2].get_str("why").unwrap();
        assert!(
            why.contains("isn't a UUID") && !why.contains("xxx"),
            "{why}"
        );
        assert!(jsonout::line(&v).len() < 8192);
        let notes: Vec<&str> = v
            .arr_at(&["notes"])
            .iter()
            .filter_map(|n| n.get_str("code"))
            .collect();
        assert_eq!(notes, ["machines_not_install_ids"]);
        assert!(!jsonout::line(&v).contains("etc"));
        crate::testutil::golden_json("stick-json", "not-install-ids", &v);
    }

    #[test]
    fn this_computer_only_by_a_uuid_that_names_one() {
        let lv = "4c4c4544-0000-1111-2222-333344445555";
        let mk = |dmis: [&str; 3]| {
            let ids = [LOVELACE, BABBAGE, "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6"];
            let names = ["lovelace", "babbage", "hopper"];
            config(
                (0..3)
                    .map(|k| {
                        let b = system(ids[k], names[k], dmis[k], "");
                        machine_dir(ids[k], &b, Some(&sum(&b)))
                    })
                    .collect(),
            )
        };
        let mine = |v: &Value| {
            v.arr_at(&["machines"])
                .iter()
                .map(|m| m.get_bool("this_computer").unwrap())
                .collect::<Vec<_>>()
        };
        let codes = |v: &Value| {
            v.arr_at(&["notes"])
                .iter()
                .filter_map(|n| n.get_str("code").map(str::to_string))
                .collect::<Vec<_>>()
        };
        // One match: that row.
        let (v, _) = doc(&linux_tree(
            &mk([lv, "11111111-2222-3333-4444-555555555555", ""]),
            Some(&lv.to_uppercase()),
        ));
        assert_eq!(mine(&v), [true, false, false]);
        // Two: cloned, or reinstalled under a new install ID: neither, said so.
        let (v, _) = doc(&linux_tree(&mk([lv, lv, ""]), Some(lv)));
        assert_eq!(mine(&v), [false, false, false]);
        assert_eq!(codes(&v), ["this_computer_ambiguous"]);
        assert!(
            v.arr_at(&["notes"])[0]
                .get_str("text")
                .unwrap()
                .contains("2 machines")
        );
        // Firmware's placeholders name no computer, here or on the stick.
        for p in [
            "00000000-0000-0000-0000-000000000000",
            "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
            "03000200-0400-0500-0006-000700080009",
            "Not Settable",
        ] {
            let (v, _) = doc(&linux_tree(&mk([p, lv, ""]), Some(p)));
            assert_eq!(mine(&v), [false, false, false], "{p}");
            assert!(codes(&v).is_empty(), "{p}");
            assert_eq!(v.str_at(&["here", "dmi_uuid"]), Some(p));
        }
        assert!(
            dmi_uuid_names_one(lv)
                && !dmi_uuid_names_one("")
                && !dmi_uuid_names_one("12345678-1234-5678-90AB-CDDEEFAABBCC")
        );
        assert!(
            is_uuid(LOVELACE)
                && is_uuid(&LOVELACE.to_uppercase())
                && !is_uuid("../../etc")
                && !is_uuid(&LOVELACE.replace('-', "_"))
        );
    }

    #[test]
    fn missing_reformatted_and_repartitioned() {
        // Not a stick at all: no marker.
        let t = Tree::new("stick");
        t.file("/proc/self/mountinfo", "");
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("missing")));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("/cdrom/.disk/backotter.json")
        );
        assert!(v.get("boot_disk").unwrap().is_null() && v.get("stick").unwrap().is_null());
        crate::testutil::golden_json("stick-json", "missing", &v);
        // Copied by a file-copying tool: no partition 3.
        let t = linux_tree(&config(three()), None);
        std::fs::remove_dir_all(t.p("/sys/block/sdc/sdc3")).unwrap();
        let (v, code) = doc(&t);
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("missing")));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("written raw")
        );
        // Reformatted: another serial.
        let mut c = config(three());
        c[39] ^= 1;
        let (v, code) = doc(&linux_tree(&c, None));
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("reformatted"),
            "{}",
            v.pretty()
        );
        crate::testutil::golden_json("stick-json", "reformatted", &v);
        assert!(v.arr_at(&["machines"]).is_empty());
        // Not FAT any more.
        let (v, _) = doc(&linux_tree(&vec![0u8; 32768 * 512], None));
        assert_eq!(v.str_at(&["config", "state"]), Some("damaged"));
        // Repartitioned: partition 3 of another size.
        let t = linux_tree(&config(three()), None);
        t.file("/sys/block/sdc/sdc3/size", "30000\n");
        let (v, _) = doc(&t);
        assert_eq!(v.str_at(&["config", "state"]), Some("damaged"));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("repartitioned")
        );
        // A stick.json from another image.
        let c = fat16(
            32768,
            0x3f2a_9c71,
            "BACKOTTER",
            &[dir(
                "backotter",
                vec![file(
                    "stick.json",
                    stick_json().replace(IMAGE_ID, "00000000-0000-0000-0000-000000000000"),
                )],
            )],
        );
        let (v, _) = doc(&linux_tree(&c, None));
        assert_eq!(v.str_at(&["config", "state"]), Some("damaged"));
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("is for image")
        );
        // Not root: unreadable, said so.
        let t = linux_tree(&config(three()), None);
        let (v, code) = document(
            &Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false),
            None,
        );
        assert_eq!(
            (code, v.str_at(&["config", "state"])),
            (1, Some("unreadable"))
        );
    }

    #[test]
    fn no_machines_yet_and_fields_too_long() {
        let (v, code) = doc(&linux_tree(&config(vec![]), None));
        assert_eq!(code, 0);
        assert!(v.arr_at(&["machines"]).is_empty());
        let long = "h".repeat(FIELD_MAX + 1);
        let a = system(LOVELACE, &long, "", "");
        let big = format!(", \"time\": {{\"zone\": \"{}\"}}", "z".repeat(SECTION_MAX));
        let b = system(BABBAGE, "babbage", "", &big);
        let kb =
            ", \"keyboard\": {\"canonical\": {\"layout\": \"de\", \"variant\": \"nodeadkeys\"}}";
        let c = system("2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6", "hopper", "", kb);
        let (v, _) = doc(&linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &a, Some(&sum(&a))),
                machine_dir(BABBAGE, &b, Some(&sum(&b))),
                machine_dir("2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6", &c, Some(&sum(&c))),
            ]),
            None,
        ));
        let ms = v.arr_at(&["machines"]);
        assert_eq!(ms[0].get_str("state"), Some("unreadable"));
        assert!(
            ms[0].get("hostname").unwrap().is_null()
                && ms[0].get_str("why").unwrap().contains("hostname")
        );
        assert_eq!(ms[1].get_str("state"), Some("unreadable"));
        assert!(ms[1].get_str("why").unwrap().contains("time section"));
        assert_eq!(ms[2].get_str("state"), Some("ok"));
        assert_eq!(
            ms[2].str_at(&["keyboard", "canonical", "layout"]),
            Some("de")
        );
    }

    /// RT10l: with no `keyboard` or `time` of its own, a machine's are its
    /// layout's (the dump's); its own win; an oversized one in the layout
    /// is passed as null and the row stays choosable; an oversized one of
    /// its own makes the row unreadable.
    #[test]
    fn sections_from_the_layout() {
        let lay = |kb: &str| {
            format!(
                ", \"layout\": {{\"format\": \"bko-holt\", \"schema\": 1, \"keyboard\": {kb}, \"time\": {{\"zone\": \"Europe/Berlin\", \"posix_rule\": \"CET-1CEST,M3.5.0,M10.5.0/3\"}}}}"
            )
        };
        let de = "{\"canonical\": {\"layout\": \"de\", \"variant\": null, \"from\": \"xkb\"}}";
        let a = system(LOVELACE, "lovelace", "", &lay(de));
        let own = format!(
            ", \"keyboard\": {{\"at_setup\": \"ssh\", \"canonical\": {{\"layout\": \"fr\"}}}}{}",
            lay(de)
        );
        let b = system(BABBAGE, "babbage", "", &own);
        let huge = format!("{{\"notes\": [\"{}\"]}}", "n".repeat(SECTION_MAX));
        let id = "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6";
        let c = system(id, "hopper", "", &lay(&huge));
        let (v, _) = doc(&linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &a, Some(&sum(&a))),
                machine_dir(BABBAGE, &b, Some(&sum(&b))),
                machine_dir(id, &c, Some(&sum(&c))),
            ]),
            None,
        ));
        let ms = v.arr_at(&["machines"]);
        let row = |h: &str| ms.iter().find(|m| m.get_str("hostname") == Some(h)).unwrap();
        let l = row("lovelace");
        assert_eq!(l.get_str("state"), Some("ok"));
        assert_eq!(l.str_at(&["keyboard", "canonical", "layout"]), Some("de"));
        assert_eq!(l.str_at(&["time", "zone"]), Some("Europe/Berlin"));
        let b = row("babbage");
        assert_eq!(b.str_at(&["keyboard", "canonical", "layout"]), Some("fr"));
        assert_eq!(b.str_at(&["keyboard", "at_setup"]), Some("ssh"));
        assert_eq!(b.str_at(&["time", "zone"]), Some("Europe/Berlin"));
        let h = row("hopper");
        assert_eq!(h.get_str("state"), Some("ok"));
        assert!(h.get("keyboard").is_some_and(Value::is_null));
        assert_eq!(h.str_at(&["time", "zone"]), Some("Europe/Berlin"));
    }

    #[test]
    fn checksum_lines() {
        let h = crate::bytes::sha256_hex(b"x");
        assert_eq!(
            checksum_ok(format!("{h}  system.json\n").as_bytes(), b"x"),
            Ok(true)
        );
        assert_eq!(
            checksum_ok(
                format!("{} *system.json\r\n", h.to_uppercase()).as_bytes(),
                b"x"
            ),
            Ok(true)
        );
        assert_eq!(checksum_ok(format!("{h}\n").as_bytes(), b"x"), Ok(true));
        assert_eq!(
            checksum_ok(format!("{h}  system.json\n").as_bytes(), b"y"),
            Ok(false)
        );
        assert!(
            checksum_ok(format!("{h}  other.json\n").as_bytes(), b"x")
                .unwrap_err()
                .contains("other.json")
        );
        assert!(checksum_ok(b"", b"x").is_err());
    }

    #[test]
    fn write_time_schema_check() {
        let m = parse_marker(&marker(3)).unwrap();
        let sys = |extra: &str| {
            crate::json::parse(&system(LOVELACE, "lovelace", "4c4c4544-0000", extra)).unwrap()
        };
        let codes = |m: &Marker, v: &Value| {
            schema_warnings(m, v)
                .iter()
                .map(|w| w.code)
                .collect::<Vec<_>>()
        };
        // Readable, with a layout and without one (no dump to check).
        assert!(
            schema_warnings(
                &m,
                &sys(", \"layout\": {\"format\": \"bko-holt\", \"schema\": 1}")
            )
            .is_empty()
        );
        assert!(schema_warnings(&m, &sys("")).is_empty());
        // A layout that isn't an object is no dump (stick --copy's no_layout), not a schema to name.
        assert!(schema_warnings(&m, &sys(", \"layout\": null")).is_empty());
        assert!(schema_warnings(&m, &sys(", \"layout\": \"x\"")).is_empty());
        // A dump schema the stick's bko-holt doesn't read: a warning, named.
        let w = schema_warnings(
            &m,
            &sys(", \"layout\": {\"format\": \"bko-holt\", \"schema\": 2}"),
        );
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].code, "dump_schema_unread");
        assert_eq!(
            w[0].text,
            "this stick's image reads dump schema 1, and this machine's layout is dump schema 2: the stick's restore would refuse it (layout_refused); write a newer image to the stick"
        );
        assert_eq!(
            codes(&m, &sys(", \"layout\": {\"format\": \"bko-holt\"}")),
            ["dump_schema_unread"]
        );
        assert!(
            schema_warnings(&m, &sys(", \"layout\": {\"schema\": \"1\"}"))[0]
                .text
                .contains("layout has no schema")
        );
        // A newer stick that reads both.
        let both =
            parse_marker(&marker(3).replace("\"dump_schemas\": [1]", "\"dump_schemas\": [1, 2]"))
                .unwrap();
        assert!(schema_warnings(&both, &sys(", \"layout\": {\"schema\": 2}")).is_empty());
        // A marker from before dump_schemas reads dump schema 1, and says so.
        let old = parse_marker(&marker(3).replace("  \"dump_schemas\": [1],\n", "")).unwrap();
        assert!(schema_warnings(&old, &sys(", \"layout\": {\"schema\": 1}")).is_empty());
        let w = schema_warnings(&old, &sys(", \"layout\": {\"schema\": 2}"));
        assert_eq!(
            w[0].text,
            "this stick's image reads dump schema 1 (its marker is from before images named them), and this machine's layout is dump schema 2: the stick's restore would refuse it (layout_refused); write a newer image to the stick"
        );
        // system.json's own schema, against system_schemas, as before; both warn at once.
        let v2 = crate::json::parse(
            &system(
                LOVELACE,
                "lovelace",
                "4c4c4544-0000",
                ", \"layout\": {\"schema\": 2}",
            )
            .replacen("\"schema\": 1", "\"schema\": 2", 1),
        )
        .unwrap();
        let w = schema_warnings(&m, &v2);
        assert_eq!(
            w.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["system_schema_unread", "dump_schema_unread"]
        );
        assert_eq!(
            w[0].text,
            "this stick's image reads system.json schema 1, and this machine's system.json is schema 2: the stick can't restore it; write a newer image to the stick"
        );
        let none =
            parse_marker(&marker(3).replace("\"system_schemas\": [1]", "\"system_schemas\": []"))
                .unwrap();
        assert!(
            schema_warnings(&none, &sys(""))[0]
                .text
                .starts_with("this stick's image reads system.json schema none,")
        );
    }

    #[test]
    fn write_time_feature_check() {
        // Open question 21: a stick whose bko-holt lacks snapshot_layout
        // restores the backup's own system.json onto the disks.
        let sys = crate::json::parse(&system(
            LOVELACE,
            "lovelace",
            "4c4c4544-0000",
            ", \"layout\": {\"format\": \"bko-holt\", \"schema\": 1}",
        ))
        .unwrap();
        let line = marker(3)
            .lines()
            .find(|l| l.contains("holt_features"))
            .unwrap()
            .to_string()
            + "\n";
        // The sample marker is marker.py's: this bko-holt's features.
        let m = parse_marker(&marker(3)).unwrap();
        assert_eq!(
            m.holt_features.as_deref().unwrap(),
            crate::load::jsonout::FEATURES
        );
        assert!(crate::load::jsonout::FEATURES.contains(&STICK_FEATURE));
        assert!(crate::load::jsonout::FEATURES.contains(&SINCE_FEATURE));
        assert!(schema_warnings(&m, &sys).is_empty());
        // A marker from before holt_features: warned, as it may lack it,
        // with or without a layout to write.
        let old = parse_marker(&marker(3).replace(&line, "")).unwrap();
        assert_eq!(old.holt_features, None);
        let w = schema_warnings(&old, &sys);
        assert_eq!(
            w.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["snapshot_layout_missing", "layouts_since_missing"]
        );
        assert_eq!(
            w[0].text,
            "this stick's image is from before images named their bko-holt's features, so it may restore every backup from the stick's copy of the disk layout, not the backup's own, and bring the backup's /.bko-holt/system.json back onto the restored disks; write a newer image to the stick"
        );
        let body = without_layout(&sys, "stick_full", 9);
        assert_eq!(schema_warnings(&old, &body).len(), 2);
        // Open question 32: the image's bko-holt may not pass layouts_since on.
        assert_eq!(
            w[1].text,
            "this stick's image is from before images named their bko-holt's features, so it may not tell a backup whose check failed (bko-unchecked, or made since this machine's backups began to hold their own layout) from an older one: if such a backup holds no layout of its own, the stick may restore it from the stick's copy, another backup's layout, and not say so; write a newer image to the stick"
        );
        // A list without it: it would.
        let short = parse_marker(&marker(3).replace(
            &line,
            "  \"holt_features\": [\"stick\", \"luks_headers\"],\n",
        ))
        .unwrap();
        let w = schema_warnings(&short, &sys);
        assert_eq!(w.len(), 2);
        assert!(
            w[0].text.starts_with("this stick's bko-holt doesn't list snapshot_layout among its features, so it would restore every backup"),
            "{}",
            w[0].text
        );
        assert!(
            w[1].text.starts_with("this stick's bko-holt doesn't list layouts_since among its features, so it may not tell"),
            "{}",
            w[1].text
        );
        // An image from 134286f up to open question 32 (round-20261206,
        // the mybig512 rescue disk): snapshot_layout, but not layouts_since.
        let mid = parse_marker(&marker(3).replace(", \"layouts_since\", \"stick_boot_default\", \"only_disk\", \"wipe_secret\", \"ssh_key\", \"repo_file\", \"loop_mounts\", \"snapshots_stage\"]", "]")).unwrap();
        assert!(mid.holt_features.as_ref().is_some_and(|f| f.iter().any(|x| x == STICK_FEATURE) && !f.iter().any(|x| x == SINCE_FEATURE)));
        assert_eq!(
            schema_warnings(&mid, &sys).iter().map(|w| w.code).collect::<Vec<_>>(),
            ["layouts_since_missing"]
        );
        let body = without_layout(&sys, "stick_full", 9);
        assert_eq!(schema_warnings(&mid, &body).len(), 1, "on any document");
        // An empty list, or one of no strings, has none either; after the
        // schema warnings.
        let empty =
            parse_marker(&marker(3).replace(&line, "  \"holt_features\": [1, null],\n")).unwrap();
        assert_eq!(empty.holt_features.as_deref(), Some(&[][..]));
        let v2 = crate::json::parse(
            &system(LOVELACE, "lovelace", "4c4c4544-0000", "").replacen("\"schema\": 1", "\"schema\": 2", 1),
        )
        .unwrap();
        assert_eq!(
            schema_warnings(&empty, &v2).iter().map(|w| w.code).collect::<Vec<_>>(),
            ["system_schema_unread", "snapshot_layout_missing", "layouts_since_missing"]
        );
    }

    #[test]
    fn write_time_login_check() {
        // BB12: a rest-server that wants a login needs --repo-file.
        let sys = |url: &str| {
            Obj::new()
                .set("schema", 1u64)
                .set(
                    "backup",
                    Obj::new().set(
                        "repository",
                        Obj::new().set("kind", "rest").set("url", url),
                    ),
                )
                .build()
        };
        let login = sys("rest:https://bko@nas:8000/m");
        let codes = |m: &Marker, v: &Value| {
            schema_warnings(m, v).iter().map(|w| w.code).collect::<Vec<_>>()
        };
        let new = parse_marker(&marker(3)).unwrap();
        assert!(crate::load::jsonout::FEATURES.contains(&LOGIN_FEATURE));
        assert_eq!(codes(&new, &login), Vec::<&str>::new());
        // An image from before BB12: this alone, and only for a login.
        let old = parse_marker(&marker(3).replace(", \"repo_file\"", "")).unwrap();
        assert_eq!(codes(&old, &login), ["rest_login_unsupported"]);
        assert_eq!(
            schema_warnings(&old, &login)[0].text,
            "this stick's bko-holt doesn't list repo_file among its features, so it can't log in to the server this machine's backups are on, and a restore from the stick stops there; write a newer image to the stick"
        );
        for none in [
            "rest:https://nas:8000/m",
            "rest:https://nas/m@x",
            "sftp://bko@nas/m",
            "/srv/bko@nas",
        ] {
            assert_eq!(codes(&old, &sys(none)), Vec::<&str>::new(), "{none}");
        }
        let line = marker(3)
            .lines()
            .find(|l| l.contains("holt_features"))
            .unwrap()
            .to_string()
            + "\n";
        let none = parse_marker(&marker(3).replace(&line, "")).unwrap();
        assert_eq!(
            codes(&none, &login),
            ["snapshot_layout_missing", "layouts_since_missing", "rest_login_unsupported"]
        );
    }

    #[test]
    fn layouts_since_is_passed_on_as_a_time() {
        // Open question 22: the row's layouts_since, null when system.json
        // has none or a null (its review); one that isn't a UTC time makes
        // the machine unreadable.
        let row = |extra: &str| {
            let body = system(LOVELACE, "lovelace", "4c4c4544-0000", extra);
            let t = linux_tree(&config(vec![machine_dir(LOVELACE, &body, Some(&sum(&body)))]), None);
            let (v, code) = doc(&t);
            assert_eq!(code, 0, "{}", v.pretty());
            v.at(&["machines", "0"]).cloned().unwrap()
        };
        let r = row(", \"layouts_since\": \"2026-12-01T02:00:03Z\"");
        assert_eq!(r.get_str("state"), Some("ok"));
        assert_eq!(r.get_str("layouts_since"), Some("2026-12-01T02:00:03Z"));
        for none in ["", ", \"layouts_since\": null"] {
            let r = row(none);
            assert_eq!(r.get_str("state"), Some("ok"), "{none}");
            assert!(r.get("why").is_some_and(Value::is_null), "{none}");
            assert!(r.get("layouts_since").is_some_and(Value::is_null), "{}", r.pretty());
        }
        for bad in ["\"2026-12-01T02:00:03+01:00\"", "\"2026-12-01 02:00:03Z\"", "\"yesterday\"", "1764554403", "\"\"", "false", "[]", "\"2026-02-30T00:00:00Z\""] {
            let r = row(&format!(", \"layouts_since\": {bad}"));
            assert_eq!(r.get_str("state"), Some("unreadable"), "{bad}");
            assert_eq!(
                r.get_str("why"),
                Some("its layouts_since isn't a time in UTC (YYYY-MM-DDTHH:MM:SSZ)"),
                "{bad}"
            );
            assert!(r.get("layouts_since").is_some_and(Value::is_null), "{bad}");
        }
    }

    #[test]
    fn utc_stamps() {
        for ok in ["2026-12-01T02:00:03Z", "1970-01-01T00:00:00Z", "2028-02-29T23:59:59Z"] {
            assert!(is_utc_stamp(ok), "{ok}");
        }
        for bad in [
            "",
            "2026-12-01T02:00:03",
            "2026-12-01T02:00:03.5Z",
            "2026-12-01T02:00:03z",
            "2026-13-01T02:00:03Z",
            "2027-02-29T00:00:00Z",
            "2026-12-01T24:00:00Z",
            "2026-12-01T02:60:00Z",
            "2026-12-01T02:00:60Z",
            "1969-12-31T23:59:59Z",
            "2026-12-0１T02:00:0Z",
            "+026-12-01T02:00:03Z",
        ] {
            assert!(!is_utc_stamp(bad), "{bad}");
        }
    }

    #[test]
    fn write_time_room_check() {
        const MIB: u64 = 1 << 20;
        let big =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 524288")).unwrap();
        // An older BSD, illumos or Haiku image's: 32 MiB.
        let small =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 65536")).unwrap();
        // The machine's folder is there when anything of it is; each .sha256 with its file.
        let room =
            |free: u64, current: Option<u64>, prev: Option<u64>, logs: Option<Vec<u64>>| Room {
                free,
                cluster: 4096,
                folder: current.is_some() || prev.is_some() || logs.is_some(),
                current,
                prev,
                prev_sum: prev.is_some(),
                logs,
                others: true,
                reports: vec![],
            };
        let codes = |r: Result<Vec<StickWarning>, StickRefusal>| match r {
            Ok(w) => w.iter().map(|w| w.code).collect::<Vec<_>>().join(","),
            Err(e) => format!("refused {}", e.code),
        };
        // A new stick with room: nothing to say.
        assert_eq!(
            room_check(&big, 3 * MIB, &room(250 * MIB, None, None, None)),
            Ok(vec![])
        );
        // SYSTEM_MAX is read; a byte more isn't, whatever the room, and its
        // size is rounded up, so it never prints as the limit.
        assert_eq!(
            codes(room_check(
                &big,
                SYSTEM_MAX,
                &room(250 * MIB, None, None, None)
            )),
            ""
        );
        let e = room_check(&big, SYSTEM_MAX + 1, &room(250 * MIB, None, None, None)).unwrap_err();
        assert_eq!(e.code, "system_too_big");
        assert_eq!(
            e.text,
            "this machine's system.json is 64.1 MiB, over the 64.0 MiB a stick's bko-holt reads"
        );
        assert_eq!(e.remedy, "", "no stick takes it");
        // No room for the file: refused, and an older image's smaller
        // partition named.  A new machine's folder takes a cluster too.
        let e = room_check(&small, 2 * MIB, &room(MIB, None, None, None)).unwrap_err();
        assert_eq!(e.code, "stick_full");
        assert_eq!(
            e.text,
            "this machine's system.json needs 2.1 MiB, and the stick's config partition has 1.0 MiB free"
        );
        assert_eq!(
            e.remedy,
            "remove other machines' folders from the stick, or write a newer image to it (this one's config partition is 32.0 MiB, a newer one's 256 MiB)"
        );
        assert!(
            !room_check(&big, 2 * MIB, &room(MIB, None, None, None))
                .unwrap_err()
                .remedy
                .contains("image")
        );
        // The only machine on the stick: no other folders to remove.
        let alone = Room {
            others: false,
            ..room(MIB, None, None, None)
        };
        assert_eq!(
            room_check(&big, 2 * MIB, &alone).unwrap_err().remedy,
            "free room on the stick's config partition"
        );
        // bko-rescue's reports there: copying them off is named, with their
        // room in whole clusters, rounded up (holt-json.md's open question 17).
        let reported = Room {
            reports: vec![MIB, 1],
            ..alone.clone()
        };
        assert_eq!(
            room_check(&big, 2 * MIB, &reported).unwrap_err().remedy,
            "copy the bug reports in backotter/reports off the stick, then remove them (they take 1.1 MiB)"
        );
        assert_eq!(
            room_check(
                &small,
                2 * MIB,
                &Room {
                    others: true,
                    ..reported
                }
            )
            .unwrap_err()
            .remedy,
            "remove other machines' folders from the stick, or copy the bug reports in backotter/reports off the stick, then remove them (they take 1.1 MiB), or write a newer image to it (this one's config partition is 32.0 MiB, a newer one's 256 MiB)"
        );
        // The new file is written while the old two stand: the old prev's
        // room comes too late for it, and the words give the room it has then.
        let (cur, prev) = (Some(5 * MIB), Some(5 * MIB));
        let e = room_check(&big, 5 * MIB, &room(5 * MIB - 1, cur, prev, Some(vec![]))).unwrap_err();
        assert_eq!(e.code, "stick_full");
        assert_eq!(
            e.text,
            "this machine's system.json needs 5.0 MiB while the stick still holds its two older copies, and the stick's config partition has 4.9 MiB free"
        );
        // Its .sha256 comes after the old prev is gone: 5 MiB free is enough, then.
        let need = 22 * MIB;
        assert_eq!(
            codes(room_check(
                &big,
                5 * MIB,
                &room(5 * MIB, cur, prev, Some(vec![]))
            )),
            "stick_room_short"
        );
        // Without a current system.json, the old prev isn't replaced, so frees nothing.
        let e = room_check(&big, 5 * MIB, &room(5 * MIB, None, prev, Some(vec![]))).unwrap_err();
        assert_eq!(e.code, "stick_full");
        assert_eq!(
            e.text,
            "this machine's system.json and its checksum need 5.1 MiB, and the stick's config partition has 5.0 MiB free"
        );
        // One older copy is named as one.
        assert_eq!(
            room_check(&big, 5 * MIB, &room(MIB, None, prev, Some(vec![])))
                .unwrap_err()
                .text,
            "this machine's system.json needs 5.0 MiB while the stick still holds its older copy, and the stick's config partition has 1.0 MiB free"
        );
        // The old prev's .sha256 frees its cluster only when it is there.
        let r = room(4096, Some(4096), Some(0), Some(vec![]));
        assert_eq!(codes(room_check(&big, 4096, &r)), "stick_room_short");
        assert_eq!(
            codes(room_check(
                &big,
                4096,
                &Room {
                    prev_sum: false,
                    ..r
                }
            )),
            "refused stick_full"
        );
        // Each file takes whole clusters: one byte takes 4 KiB, its .sha256
        // another, and a new machine's folder a third.
        assert_eq!(
            codes(room_check(&big, 1, &room(12287, None, None, None))),
            "refused stick_full"
        );
        assert_eq!(
            codes(room_check(&big, 1, &room(12288, None, None, None))),
            "stick_room_short"
        );
        assert_eq!(
            codes(room_check(&big, 1, &room(8192, None, None, Some(vec![])))),
            "stick_room_short"
        );
        // The logs: 11 of 2 MiB (the 10 kept and the one being written), less
        // what is there.  The words round room down and need up.
        let free = |logs_room: u64| 4 * MIB + 4096 + logs_room;
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(free(need), None, None, Some(vec![]))
            )),
            ""
        );
        let w = room_check(
            &big,
            4 * MIB,
            &room(free(need - 4096), None, None, Some(vec![])),
        )
        .unwrap();
        assert_eq!(w[0].code, "stick_room_short");
        assert_eq!(
            w[0].text,
            "once this machine's system.json is written, the stick's config partition has 21.9 MiB free, and its restore logs may need 22.0 MiB: a restore may not keep its log on the stick. Remove other machines' folders from the stick"
        );
        // No restore-logs/ yet: the first log makes it, a cluster more.
        let first = |logs_room: u64| free(logs_room) + 4096;
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(first(need + 4096), None, None, None)
            )),
            ""
        );
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(first(need), None, None, None)
            )),
            "stick_room_short"
        );
        let ten = vec![2 * MIB; 10];
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(free(2 * MIB), None, None, Some(ten.clone()))
            )),
            ""
        );
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(free(2 * MIB - 4096), None, None, Some(ten))
            )),
            "stick_room_short"
        );
        // More than 10 (a wrong clock: open question 26): the next log
        // still needs its 2 MiB.
        let twelve = vec![2 * MIB; 12];
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(free(2 * MIB), None, None, Some(twelve.clone()))
            )),
            ""
        );
        let w = room_check(
            &big,
            4 * MIB,
            &room(free(2 * MIB - 4096), None, None, Some(twelve)),
        )
        .unwrap();
        assert_eq!(w[0].code, "stick_room_short");
        assert!(w[0].text.contains("has 1.9 MiB free, and its restore logs may need 2.0 MiB"), "{}", w[0].text);
        // Logs take whole clusters too: ten of one byte take 40 KiB.
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(free(22 * MIB - 10 * 4096), None, None, Some(vec![1; 10]))
            )),
            ""
        );
        assert_eq!(
            codes(room_check(
                &big,
                4 * MIB,
                &room(
                    free(22 * MIB - 10 * 4096 - 1),
                    None,
                    None,
                    Some(vec![1; 10])
                )
            )),
            "stick_room_short"
        );
        // A cluster of 0 (no statvfs) counts bytes, a folder as one.
        let bytes = Room {
            free: 11,
            cluster: 0,
            folder: true,
            current: None,
            prev: None,
            prev_sum: false,
            logs: Some(vec![]),
            others: true,
            reports: vec![],
        };
        assert_eq!(codes(room_check(&big, 10, &bytes)), "stick_room_short");
        assert_eq!(
            codes(room_check(
                &big,
                10,
                &Room {
                    free: 10,
                    ..bytes.clone()
                }
            )),
            "refused stick_full"
        );
        assert_eq!(
            codes(room_check(
                &big,
                10,
                &Room {
                    folder: false,
                    ..bytes
                }
            )),
            "refused stick_full"
        );
    }

    #[test]
    fn write_time_stick_write() {
        // holt-json.md's open question 16: the whole file, else one without
        // its layout, else nothing and the older copies removed.
        const MIB: u64 = 1 << 20;
        let big =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 524288")).unwrap();
        let small =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 65536")).unwrap();
        let sys = crate::json::parse(&system(
            LOVELACE,
            "lovelace",
            "4c4c4544-0000",
            &with_layout(DUMP),
        ))
        .unwrap();
        let room = |free: u64, current: Option<u64>, prev: Option<u64>, others: bool| Room {
            free,
            cluster: 4096,
            folder: current.is_some() || prev.is_some(),
            current,
            prev,
            prev_sum: prev.is_some(),
            logs: Some(vec![]),
            others,
            reports: vec![],
        };
        // It fits: the whole file, with room_check's warnings.
        assert_eq!(
            stick_write(&big, &sys, 3 * MIB, &room(250 * MIB, None, None, true)),
            StickWrite::Whole {
                warnings: vec![],
                remove_old: false,
                remove_prev: false,
                text: String::new()
            }
        );
        let StickWrite::Whole {
            warnings,
            remove_old: false,
            ..
        } = stick_write(&big, &sys, 3 * MIB, &room(4 * MIB, None, None, true))
        else {
            panic!("whole")
        };
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["stick_room_short"]
        );
        // Too big for any stick: the file without its layout, which says why.
        let w = stick_write(
            &big,
            &sys,
            SYSTEM_MAX + 1,
            &room(250 * MIB, Some(5 * MIB), Some(5 * MIB), true),
        );
        let StickWrite::WithoutLayout {
            body,
            refused,
            warnings,
            text,
            remove_old,
        } = w
        else {
            panic!("{w:?}")
        };
        assert_eq!(refused.code, "system_too_big");
        assert!(
            !remove_old,
            "the older copies stay while it fits beside them"
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let v = crate::json::parse(&body).unwrap();
        assert!(v.get(LAYOUT_KEY).is_none(), "no layout");
        assert_eq!(
            v.at(&[LAYOUT_LEFT_OUT_KEY, "code"]).and_then(Value::as_str),
            Some("system_too_big")
        );
        assert_eq!(
            v.u64_at(&[LAYOUT_LEFT_OUT_KEY, "bytes"]),
            Some(SYSTEM_MAX + 1)
        );
        // Everything else is as it was: the stick still finds the backup.
        assert_eq!(
            v.str_at(&["backup", "repository", "url"]),
            Some("sftp://nas.local/backotter/lovelace")
        );
        assert_eq!(v.u64_at(&["sequence"]), Some(42));
        assert_eq!(
            body,
            without_layout(&sys, "system_too_big", SYSTEM_MAX + 1).pretty()
        );
        assert!(body.len() < 4096, "a few KiB: {}", body.len());
        // The schema warnings are of BODY: it has no dump for an older
        // image to refuse, so only system.json's own schema is checked.
        let old =
            parse_marker(&marker(3).replace("\"dump_schemas\": [1]", "\"dump_schemas\": [2]"))
                .unwrap();
        assert_eq!(
            schema_warnings(&old, &sys)
                .iter()
                .map(|w| w.code)
                .collect::<Vec<_>>(),
            ["dump_schema_unread"]
        );
        assert!(
            schema_warnings(&old, &v).is_empty(),
            "no layout on the stick to refuse"
        );
        assert_eq!(
            text,
            "this machine's system.json is 64.1 MiB, over the 64.0 MiB a stick's bko-holt reads. So the stick gets this machine's system.json without its disk layout. The backup keeps the whole file: the stick still finds the backup, and bko-rescue reads the layout from it at restore time."
        );
        // No room for the whole file, room for one without: the remedy is said.
        let w = stick_write(
            &small,
            &sys,
            20 * MIB,
            &room(MIB, Some(5 * MIB), Some(5 * MIB), true),
        );
        let StickWrite::WithoutLayout {
            refused,
            warnings,
            text,
            remove_old,
            ..
        } = w
        else {
            panic!("{w:?}")
        };
        assert_eq!(refused.code, "stick_full");
        assert!(!remove_old);
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["stick_room_short"],
            "its own write's warning"
        );
        assert!(text.starts_with("this machine's system.json needs 20.0 MiB while the stick still holds its two older copies, and the stick's config partition has 1.0 MiB free. It doesn't fit even once this machine's older copies (system.json and system.prev.json) are gone, so nothing is removed first. So the stick gets this machine's system.json without its disk layout. "), "{text}");
        assert!(text.ends_with("bko-rescue reads the layout from it at restore time. To keep the layout on the stick: remove other machines' folders from the stick, or write a newer image to it (this one's config partition is 32.0 MiB, a newer one's 256 MiB), then back the machine up again."), "{text}");
        // A layout_left_out that was there is replaced, not doubled.
        let again = without_layout(&without_layout(&sys, "stick_full", 9), "system_too_big", 7);
        assert_eq!(
            again
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, _)| k == LAYOUT_LEFT_OUT_KEY)
                .count(),
            1
        );
        assert_eq!(again.u64_at(&[LAYOUT_LEFT_OUT_KEY, "bytes"]), Some(7));
        // Not even that fits beside the older copies, but it does once they
        // are gone, as they would be anyway: removed first, then written.
        let w = stick_write(
            &big,
            &sys,
            20 * MIB,
            &room(4095, Some(5 * MIB), Some(5 * MIB), false),
        );
        let StickWrite::WithoutLayout {
            refused,
            warnings,
            text,
            remove_old,
            body,
        } = w
        else {
            panic!("{w:?}")
        };
        assert!(remove_old, "the older copies go first");
        assert_eq!(refused.code, "stick_full");
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["stick_room_short"],
            "BODY's own write, in the room once they are gone"
        );
        assert!(crate::json::parse(&body).unwrap().get(LAYOUT_KEY).is_none());
        assert_eq!(
            text,
            "this machine's system.json needs 20.0 MiB while the stick still holds its two older copies, and the stick's config partition has 0.0 MiB free. Even without its disk layout, this machine's system.json needs 0.1 MiB while the stick still holds its two older copies, and the stick's config partition has 0.0 MiB free. So this machine's older copies (system.json and system.prev.json) are removed from the stick first, then the stick gets this machine's system.json without its disk layout. The backup keeps the whole file: the stick still finds the backup, and bko-rescue reads the layout from it at restore time. To keep the layout on the stick: free room on the stick's config partition, then back the machine up again."
        );
        // Open questions 19 and 24: the whole file once the older copies
        // are gone is tried before BODY, and keeps the layout.  Their removal frees
        // 5 MiB + 5 MiB + prev's .sha256 (one cluster): 10 MiB + 4096 free.
        // The whole file and its .sha256 need exactly that at 10 MiB.
        let gone = room(0, Some(5 * MIB), Some(5 * MIB), false);
        let w = stick_write(&big, &sys, 10 * MIB, &gone);
        let StickWrite::Whole {
            warnings,
            remove_old,
            remove_prev: false,
            text,
        } = w
        else {
            panic!("{w:?}")
        };
        assert!(remove_old, "the older copies go first");
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["stick_room_short"],
            "the whole file's own write, in the room once they are gone"
        );
        assert_eq!(
            text,
            "this machine's system.json needs 10.0 MiB while the stick still holds its two older copies, and the stick's config partition has 0.0 MiB free. So this machine's older copies (system.json and system.prev.json) are removed from the stick first, then the whole system.json is written: the stick keeps this machine's disk layout."
        );
        // One byte more takes a cluster more: BODY, once they are gone.
        assert!(matches!(
            stick_write(&big, &sys, 10 * MIB + 1, &gone),
            StickWrite::WithoutLayout {
                remove_old: true,
                ..
            }
        ));
        // The same edge in free room: a byte short of the whole file is BODY.
        let edge = |free: u64| Room {
            free,
            ..room(0, Some(5 * MIB), None, false)
        };
        // Without a prev, the copy frees 5 MiB; the whole 5 MiB file and its
        // .sha256 need 5 MiB + 4096.  4095 free is short of BODY beside it.
        assert!(matches!(
            stick_write(&big, &sys, 5 * MIB, &edge(4096)),
            StickWrite::Whole {
                remove_old: true,
                ..
            }
        ));
        let w = stick_write(&big, &sys, 5 * MIB, &edge(4095));
        let StickWrite::WithoutLayout {
            remove_old: true,
            text,
            ..
        } = w
        else {
            panic!("{w:?}")
        };
        assert!(text.contains("So this machine's older copy (system.json) is removed from the stick first, then the stick gets this machine's system.json without its disk layout"), "{text}");
        // One older copy: the words name one, and say it isn't removed when
        // even its room is too little for the whole file.
        let w = stick_write(&small, &sys, 20 * MIB, &room(MIB, Some(5 * MIB), None, true));
        let StickWrite::WithoutLayout {
            remove_old: false,
            text,
            ..
        } = w
        else {
            panic!("{w:?}")
        };
        assert!(text.starts_with("this machine's system.json needs 20.0 MiB while the stick still holds its older copy, and the stick's config partition has 1.0 MiB free. It doesn't fit even once this machine's older copy (system.json) is gone, so nothing is removed first. So the stick gets "), "{text}");
        // Open question 24: room for BODY beside the older copies no longer
        // keeps them when the whole file fits once they are gone.
        let beside = without_layout(&sys, "stick_full", 5 * MIB).pretty().len() as u64;
        let w = stick_write(
            &big,
            &sys,
            5 * MIB,
            &edge(beside.div_ceil(4096) * 4096 + 4096),
        );
        assert!(
            matches!(
                w,
                StickWrite::Whole {
                    remove_old: true,
                    ..
                }
            ),
            "{w:?}"
        );
        // A file too big for any stick is never written whole, even once
        // the older copies are gone.
        assert!(matches!(
            stick_write(
                &big,
                &sys,
                SYSTEM_MAX + 1,
                &room(0, Some(40 * MIB), Some(40 * MIB), false)
            ),
            StickWrite::WithoutLayout {
                remove_old: true,
                ..
            }
        ));
        // Only a system.prev.json (a write that failed half-way): named alone.
        let w = stick_write(&big, &sys, 20 * MIB, &room(0, None, Some(1), true));
        let StickWrite::WithoutLayout {
            text,
            remove_old: true,
            ..
        } = w
        else {
            panic!("{w:?}")
        };
        assert!(text.contains("So this machine's older copy (system.prev.json) is removed from the stick first, then "), "{text}");
        // The room once they are gone is what decides: a 1-byte system.json
        // frees one cluster (its .sha256 isn't in Room, so isn't counted),
        // and BODY and its .sha256 need two.
        assert!(matches!(
            stick_write(&big, &sys, 20 * MIB, &room(4096, Some(1), None, true)),
            StickWrite::WithoutLayout {
                remove_old: true,
                ..
            }
        ));
        let w = stick_write(&big, &sys, 20 * MIB, &room(4095, Some(1), None, true));
        let StickWrite::RemoveOld {
            refused,
            bare,
            text,
        } = w
        else {
            panic!("{w:?}")
        };
        assert_eq!((refused.code, bare.code), ("stick_full", "stick_full"));
        assert!(text.contains("So this machine's older copy (system.json) is removed from the stick, so no restore plans onto an older layout: this stick can no longer find this machine's backup or restore it. Remove other machines' folders from the stick, then back the machine up again."), "{text}");
        // A new machine has none to remove: the words say nothing is written.
        let w = stick_write(&big, &sys, 20 * MIB, &room(4095, None, None, true));
        let StickWrite::RemoveOld { text, .. } = w else {
            panic!("{w:?}")
        };
        assert!(text.contains("So nothing is written to the stick for this machine: this stick can't find its backup or restore it. Remove other machines' folders from the stick, then back the machine up again."), "{text}");
        // The decision follows room_check at the edge: the bare file's own
        // need (folder, file and .sha256 in clusters) is what decides.
        let bare = without_layout(&sys, "stick_full", 20 * MIB).pretty().len() as u64;
        let need = 4096 + bare.div_ceil(4096) * 4096 + 4096;
        assert!(matches!(
            stick_write(
                &big,
                &sys,
                20 * MIB,
                &Room {
                    logs: None,
                    ..room(need, None, None, true)
                }
            ),
            StickWrite::WithoutLayout { .. }
        ));
        assert!(matches!(
            stick_write(
                &big,
                &sys,
                20 * MIB,
                &Room {
                    logs: None,
                    ..room(need - 1, None, None, true)
                }
            ),
            StickWrite::RemoveOld { .. }
        ));
    }

    #[test]
    fn markers() {
        let m = parse_marker(&marker(4)).unwrap();
        assert_eq!(
            (m.number, m.sectors, m.label.as_str(), m.fat_serial.as_str()),
            (4, 32768, "BACKOTTER", "3F2A-9C71")
        );
        assert_eq!(m.system_schemas, [1]);
        assert_eq!(m.dump_schemas.as_deref(), Some(&[1u64][..]));
        // A marker from before dump_schemas: its image reads dump schema 1.
        let old = parse_marker(&marker(4).replace("  \"dump_schemas\": [1],\n", "")).unwrap();
        assert_eq!(old.dump_schemas, None);
        assert_eq!(old.dump_schemas_read(), [1]);
        assert_eq!(
            parse_marker(&marker(4).replace("\"dump_schemas\": [1]", "\"dump_schemas\": [1, 2]"))
                .unwrap()
                .dump_schemas_read(),
            [1, 2]
        );
        assert!(parse_marker("{}").unwrap_err().contains("backotter-image"));
        let e = crate::json::parse("{").unwrap_err();
        assert_eq!(
            parse_marker("{").unwrap_err(),
            format!("not JSON ({} at byte {})", e.message, e.offset)
        );
        assert!(parse_marker(&marker(0)).unwrap_err().contains("number"));
        assert_eq!(marker_path(None), "/cdrom/.disk/backotter.json");
        assert_eq!(
            marker_path(Some(Family::Haiku)),
            "/boot/.disk/backotter.json"
        );
        assert_eq!(marker_path(Some(Family::OpenBsd)), "/.disk/backotter.json");
    }

    #[test]
    fn write_time_order() {
        // holt-json.md's open questions 24 and 44: the whole file beside the
        // older copies, the whole file once only system.prev.json is gone,
        // the whole file once both are gone, BODY beside them, BODY once
        // they are gone, then nothing.  Kind's second half is what goes
        // first: "keep" nothing, "prev" system.prev.json, "old" both.
        type Kind = (&'static str, &'static str);
        const MIB: u64 = 1 << 20;
        let big =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 524288")).unwrap();
        let sys = crate::json::parse(&system(
            LOVELACE,
            "lovelace",
            "4c4c4544-0000",
            &with_layout(DUMP),
        ))
        .unwrap();
        let room = |free: u64, current: Option<u64>, prev: Option<u64>| Room {
            free,
            cluster: 4096,
            folder: current.is_some() || prev.is_some(),
            current,
            prev,
            prev_sum: prev.is_some(),
            logs: Some(vec![]),
            others: false,
            reports: vec![],
        };
        // The question's own case: 1 MiB free, an old system.json of 10
        // MiB, a new one of 10 MiB.  BODY fits beside the old copy, but the
        // whole file fits once it is gone: the stick keeps the layout.
        let w = stick_write(&big, &sys, 10 * MIB, &room(MIB, Some(10 * MIB), None));
        let StickWrite::Whole {
            remove_old: true,
            text,
            ..
        } = &w
        else {
            panic!("{w:?}")
        };
        // The words name the one copy, in both of their halves.
        assert_eq!(
            text,
            "this machine's system.json needs 10.0 MiB while the stick still holds its older copy, and the stick's config partition has 1.0 MiB free. So this machine's older copy (system.json) is removed from the stick first, then the whole system.json is written: the stick keeps this machine's disk layout."
        );
        assert!(
            room_check(
                &big,
                without_layout(&sys, "stick_full", 10 * MIB).pretty().len() as u64,
                &room(MIB, Some(10 * MIB), None)
            )
            .is_ok(),
            "BODY would have fit beside it: the order is what chose"
        );
        // Open question 44's own case: the same with a system.prev.json of
        // 10 MiB too.  Removing it alone frees 10 MiB + 4096 (its .sha256):
        // 11 MiB + 4096 free takes the new file and its .sha256 while the
        // old system.json stands.
        let w = stick_write(
            &big,
            &sys,
            10 * MIB,
            &room(MIB, Some(10 * MIB), Some(10 * MIB)),
        );
        let StickWrite::Whole {
            remove_old: false,
            remove_prev: true,
            warnings,
            text,
        } = &w
        else {
            panic!("{w:?}")
        };
        assert_eq!(
            text,
            "this machine's system.json needs 10.0 MiB while the stick still holds its two older copies, and the stick's config partition has 1.0 MiB free. So this machine's oldest copy (system.prev.json) is removed from the stick first. Then the whole system.json is written, and the old one becomes system.prev.json: the stick keeps this machine's disk layout."
        );
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            ["stick_room_short"],
            "the whole file's own write, in the room once the prev is gone"
        );
        assert_eq!(
            write_steps(&w),
            [
                WriteStep::RemovePrev,
                WriteStep::SyncDir,
                WriteStep::WriteNew,
                WriteStep::PrevAside,
                WriteStep::NewInPlace,
                WriteStep::WriteSum,
                WriteStep::SyncDir
            ]
        );
        // The edge: with none free, the prev's room and its .sha256's are
        // exactly the new file's and its .sha256's.  A prev one cluster
        // smaller takes both copies.
        let edge = |prev: u64| room(0, Some(10 * MIB), Some(prev));
        assert!(matches!(
            stick_write(&big, &sys, 10 * MIB, &edge(10 * MIB)),
            StickWrite::Whole {
                remove_prev: true,
                ..
            }
        ));
        assert!(matches!(
            stick_write(&big, &sys, 10 * MIB, &edge(10 * MIB - 4096)),
            StickWrite::Whole {
                remove_old: true,
                remove_prev: false,
                ..
            }
        ));
        // Without its .sha256, the prev frees one cluster less.
        assert!(matches!(
            stick_write(
                &big,
                &sys,
                10 * MIB,
                &Room {
                    prev_sum: false,
                    ..edge(10 * MIB)
                }
            ),
            StickWrite::Whole {
                remove_old: true,
                ..
            }
        ));
        // Not for BODY: room for BODY once only the prev is gone, but not
        // beside both, removes both.
        let body = without_layout(&sys, "stick_full", 20 * MIB).pretty().len() as u64;
        let r = room(0, Some(MIB), Some(body));
        let w = stick_write(&big, &sys, 20 * MIB, &r);
        assert!(
            room_check(&big, body, &without_prev(&r).unwrap()).is_ok(),
            "BODY would fit once only the prev is gone"
        );
        assert!(
            matches!(
                w,
                StickWrite::WithoutLayout {
                    remove_old: true,
                    ..
                }
            ),
            "{w:?}"
        );
        // Every answer over a grid of rooms is the first of the six that
        // room_check takes.
        let kind = |w: &StickWrite| -> Kind {
            match w {
                StickWrite::Whole {
                    remove_old: true, ..
                } => ("whole", "old"),
                StickWrite::Whole {
                    remove_prev: true, ..
                } => ("whole", "prev"),
                StickWrite::Whole { .. } => ("whole", "keep"),
                StickWrite::WithoutLayout {
                    remove_old: true, ..
                } => ("body", "old"),
                StickWrite::WithoutLayout { .. } => ("body", "keep"),
                StickWrite::RemoveOld { .. } => ("none", "old"),
            }
        };
        let sizes = [None, Some(1), Some(4096), Some(3 * MIB), Some(10 * MIB)];
        let mut seen = std::collections::BTreeMap::<Kind, u32>::new();
        let mut moved = 0;
        let mut kept = 0;
        for len in [MIB, 3 * MIB, 10 * MIB, 20 * MIB, SYSTEM_MAX + 1] {
            for free in [
                0,
                4095,
                8192,
                64 * 1024,
                MIB,
                3 * MIB + 8192,
                12 * MIB,
                250 * MIB,
            ] {
                for current in sizes {
                    for prev in sizes {
                        let r = room(free, current, prev);
                        let got = kind(&stick_write(&big, &sys, len, &r));
                        let prev_gone = without_prev(&r);
                        let after = without_old(&r);
                        let fits = |n: u64, r: Option<&Room>| {
                            r.is_some_and(|r| room_check(&big, n, r).is_ok())
                        };
                        let want: Kind = match room_check(&big, len, &r) {
                            Ok(_) => ("whole", "keep"),
                            Err(e) => {
                                let body = without_layout(&sys, e.code, len).pretty().len() as u64;
                                if fits(len, prev_gone.as_ref()) {
                                    // Removing both would have fit too.
                                    if fits(len, after.as_ref()) {
                                        kept += 1;
                                    }
                                    ("whole", "prev")
                                } else if fits(len, after.as_ref()) {
                                    if fits(body, Some(&r)) {
                                        moved += 1;
                                    }
                                    ("whole", "old")
                                } else if fits(body, Some(&r)) {
                                    ("body", "keep")
                                } else if fits(body, after.as_ref()) {
                                    ("body", "old")
                                } else {
                                    ("none", "old")
                                }
                            }
                        };
                        assert_eq!(got, want, "len {len} {r:?}");
                        *seen.entry(got).or_default() += 1;
                    }
                }
            }
        }
        assert_eq!(seen.len(), 6, "all six answers met: {seen:?}");
        assert!(
            moved > 0,
            "cases where BODY beside them lost to the whole file"
        );
        assert!(
            kept > 0 && kept == seen[&("whole", "prev")],
            "removing only the prev always came before removing both"
        );
    }

    #[test]
    fn write_time_crash_safety() {
        // holt-json.md's open questions 24 and 44: only the answers that
        // keep the old system.json (removing at most system.prev.json
        // first) leave it in place until the new file is written.  Each
        // step of write_steps is applied in turn to the machine's folder, and the stick is read at each point a write
        // could be cut off (and half-way through writing system.json.new),
        // as bko-holt reads a stick.
        use crate::fatfs::testimg::Node;
        use std::collections::BTreeMap;
        const MIB: u64 = 1 << 20;
        type Folder = Option<BTreeMap<&'static str, String>>;
        let big =
            parse_marker(&marker(3).replace("\"sectors\": 32768", "\"sectors\": 524288")).unwrap();
        let sys =
            crate::json::parse(&system(LOVELACE, "lovelace", "", &with_layout(DUMP))).unwrap();
        let room = |free: u64, current: Option<u64>, prev: Option<u64>| Room {
            free,
            cluster: 4096,
            folder: current.is_some() || prev.is_some(),
            current,
            prev,
            prev_sum: prev.is_some(),
            logs: Some(vec![]),
            others: false,
            reports: vec![],
        };
        // Each answer with the room it was given: the folder each starts
        // from is that room's.  The last two are nothing written, with and
        // without restore-logs/.
        let rooms = [
            (3 * MIB, room(250 * MIB, Some(MIB), Some(MIB))),
            (10 * MIB, room(MIB, Some(10 * MIB), Some(10 * MIB))),
            (10 * MIB, room(MIB, Some(10 * MIB), None)),
            (20 * MIB, room(MIB, Some(5 * MIB), Some(5 * MIB))),
            (20 * MIB, room(4095, Some(5 * MIB), Some(5 * MIB))),
            (20 * MIB, room(4095, Some(1), None)),
            (
                20 * MIB,
                Room {
                    logs: None,
                    ..room(4095, Some(1), None)
                },
            ),
        ];
        let answers: Vec<StickWrite> = rooms
            .iter()
            .map(|(len, r)| stick_write(&big, &sys, *len, r))
            .collect();
        // The second half is what goes first, as in write_time_order.
        let kinds: Vec<(&str, &str)> = answers
            .iter()
            .map(|w| match w {
                StickWrite::Whole {
                    remove_old: true, ..
                } => ("whole", "old"),
                StickWrite::Whole {
                    remove_prev: true, ..
                } => ("whole", "prev"),
                StickWrite::Whole { .. } => ("whole", "keep"),
                StickWrite::WithoutLayout {
                    remove_old: true, ..
                } => ("body", "old"),
                StickWrite::WithoutLayout { .. } => ("body", "keep"),
                StickWrite::RemoveOld { .. } => ("none", "old"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("whole", "keep"),
                ("whole", "prev"),
                ("whole", "old"),
                ("body", "keep"),
                ("body", "old"),
                ("none", "old"),
                ("none", "old")
            ]
        );
        // Small stand-ins for the old and new files: the steps don't
        // depend on their size.
        let old = system(LOVELACE, "lovelace-old", "", "");
        let prev = system(LOVELACE, "lovelace-prev", "", "");
        let new = system(LOVELACE, "lovelace-new", "", "");
        // "restore-logs/" stands for that folder, with one log in it.
        let start = |r: &Room| -> Folder {
            let mut m = BTreeMap::new();
            if r.current.is_some() {
                m.insert("system.json", old.clone());
                m.insert("system.json.sha256", sum(&old));
            }
            if r.prev.is_some() {
                m.insert("system.prev.json", prev.clone());
                if r.prev_sum {
                    m.insert("system.prev.json.sha256", sum(&prev));
                }
            }
            if r.logs.is_some() {
                m.insert("restore-logs/", "a restore's log\n".to_string());
            }
            Some(m)
        };
        let apply = |f: &mut Folder, step: WriteStep| match step {
            WriteStep::RemovePrev => {
                let m = f.as_mut().unwrap();
                m.remove("system.prev.json");
                m.remove("system.prev.json.sha256");
            }
            WriteStep::RemoveOld => {
                if let Some(m) = f {
                    for n in [
                        "system.json",
                        "system.json.sha256",
                        "system.prev.json",
                        "system.prev.json.sha256",
                        "system.json.new",
                    ] {
                        m.remove(n);
                    }
                }
            }
            WriteStep::RemoveFolder => {
                // Only an empty folder goes: its restore-logs/ keep it.
                if f.as_ref().is_some_and(BTreeMap::is_empty) {
                    *f = None;
                }
            }
            WriteStep::WriteNew => {
                f.get_or_insert_with(BTreeMap::new)
                    .insert("system.json.new", new.clone());
            }
            WriteStep::PrevAside => {
                let m = f.as_mut().unwrap();
                if let Some(cur) = m.remove("system.json") {
                    m.insert("system.prev.json", cur);
                    match m.remove("system.json.sha256") {
                        Some(s) => m.insert("system.prev.json.sha256", s),
                        None => m.remove("system.prev.json.sha256"),
                    };
                }
            }
            WriteStep::NewInPlace => {
                let m = f.as_mut().unwrap();
                let n = m.remove("system.json.new").unwrap();
                m.insert("system.json", n);
            }
            WriteStep::WriteSum => {
                f.as_mut().unwrap().insert("system.json.sha256", sum(&new));
            }
            WriteStep::SyncDir => {}
        };
        // The hostname of the copy a stick can choose for the machine, if any.
        let mut cache = BTreeMap::<String, Option<String>>::new();
        let mut chosen = |f: &Folder| -> Option<String> {
            let key = format!("{f:?}");
            if let Some(c) = cache.get(&key) {
                return c.clone();
            }
            let machines: Vec<Node> = f
                .iter()
                .map(|m| {
                    let nodes = m
                        .iter()
                        .map(|(n, b)| match n.strip_suffix('/') {
                            Some(d) => dir(d, vec![file("20261201T010203Z.log", b)]),
                            None => file(n, b),
                        })
                        .collect();
                    dir(LOVELACE, nodes)
                })
                .collect();
            let (v, code) = doc(&linux_tree(&config(machines), None));
            assert_eq!(code, 0, "{}", v.pretty());
            let ms = v.arr_at(&["machines"]);
            assert!(ms.len() <= 1);
            let c = ms
                .iter()
                .find(|m| m.get_str("state") == Some("ok"))
                .and_then(|m| m.get_str("hostname"))
                .map(str::to_string);
            cache.insert(key, c.clone());
            c
        };
        for ((w, kind), (_, r)) in answers.iter().zip(&kinds).zip(&rooms) {
            let steps = write_steps(w);
            let mut f = start(r);
            // Point i: cut off once i steps are done; "during" is half-way
            // through system.json.new, its first half written.
            let mut points: Vec<(String, Option<String>)> = vec![("start".into(), chosen(&f))];
            let mut after_remove_prev: Folder = None;
            for &step in steps {
                if step == WriteStep::WriteNew {
                    let mut half = f.clone();
                    half.get_or_insert_with(BTreeMap::new)
                        .insert("system.json.new", new[..new.len() / 2].to_string());
                    points.push((format!("during {step:?}"), chosen(&half)));
                }
                apply(&mut f, step);
                if step == WriteStep::RemovePrev {
                    after_remove_prev.clone_from(&f);
                }
                points.push((format!("after {step:?}"), chosen(&f)));
            }
            let at = |p: &str| {
                points
                    .iter()
                    .find(|(n, _)| n == p)
                    .map_or_else(|| panic!("{kind:?}: no point {p}"), |(_, c)| c.as_deref())
            };
            assert_eq!(at("start"), Some("lovelace-old"), "{kind:?}");
            match kind {
                ("whole" | "body", "keep" | "prev") => {
                    if kind.1 == "prev" {
                        // Only the prev goes first: the old file stands.
                        assert_eq!(at("after RemovePrev"), Some("lovelace-old"), "{kind:?}");
                        // Gone right after RemovePrev, not only at the end.
                        for m in [after_remove_prev.as_ref().unwrap(), f.as_ref().unwrap()] {
                            assert!(!m.values().any(|b| b == &prev), "the old prev is gone");
                            assert!(!m.values().any(|b| b == &sum(&prev)), "and its .sha256");
                        }
                    }
                    // The old file stands while the new one is written.
                    assert_eq!(at("during WriteNew"), Some("lovelace-old"), "{kind:?}");
                    assert_eq!(at("after WriteNew"), Some("lovelace-old"), "{kind:?}");
                    // Only the renames and the small .sha256 come between.
                    assert_eq!(at("after PrevAside"), None, "{kind:?}");
                    assert_eq!(at("after NewInPlace"), None, "{kind:?}");
                    assert_eq!(at("after WriteSum"), Some("lovelace-new"), "{kind:?}");
                    let gaps: Vec<&str> = points
                        .iter()
                        .filter(|(_, c)| c.is_none())
                        .map(|(n, _)| n.as_str())
                        .collect();
                    assert_eq!(gaps, ["after PrevAside", "after NewInPlace"], "{kind:?}");
                    let prevf = f.as_ref().unwrap();
                    assert_eq!(prevf["system.prev.json"], old, "the old one became prev");
                    assert_eq!(
                        prevf["system.prev.json.sha256"],
                        sum(&old),
                        "with its .sha256"
                    );
                }
                ("whole" | "body", _) => {
                    // The older copies go first: no copy to choose while
                    // the new file is written.
                    assert_eq!(at("after RemoveOld"), None, "{kind:?}");
                    assert_eq!(at("during WriteNew"), None, "{kind:?}");
                    assert_eq!(at("after WriteNew"), None, "{kind:?}");
                    assert_eq!(at("after NewInPlace"), None, "{kind:?}");
                    assert_eq!(at("after WriteSum"), Some("lovelace-new"), "{kind:?}");
                    assert!(!f.as_ref().unwrap().contains_key("system.prev.json"));
                }
                _ => {
                    assert_eq!(at("after RemoveOld"), None, "{kind:?}");
                    assert_eq!(points.last().unwrap().1, None, "{kind:?}");
                    if r.logs.is_some() {
                        // Its restore-logs/ stay, and so does the folder.
                        assert_eq!(
                            f.as_ref().map(|m| m.keys().copied().collect::<Vec<_>>()),
                            Some(vec!["restore-logs/"])
                        );
                    } else {
                        assert!(f.is_none(), "the empty folder goes too");
                    }
                }
            }
            if kind.0 != "none" {
                assert_eq!(points.last().unwrap().1.as_deref(), Some("lovelace-new"));
                assert!(!f.as_ref().unwrap().contains_key("system.json.new"));
            }
        }
    }

    /// An MBR disk image whose slot SLOT is CONFIG (FreeBSD's, Haiku's and
    /// OpenBSD's images keep the config partition in an MBR slot).
    fn mbr_disk(slot: usize, config: &[u8]) -> Vec<u8> {
        let start = 2048u32;
        let n = (config.len() / 512) as u32;
        let mut img = vec![0u8; ((start + n + 2048) * 512) as usize];
        crate::parttable::build::mbr_entry(&mut img[..512], 0, 0x80, 0xa5, 64, 1024);
        crate::parttable::build::mbr_entry(&mut img[..512], slot, 0, 0x0e, start, n);
        img[start as usize * 512..start as usize * 512 + config.len()].copy_from_slice(config);
        img
    }

    #[test]
    fn freebsd_finds_it_on_the_root_file_systems_disk() {
        let t = Tree::new("stick");
        let stick = mbr_disk(2, &config(three()));
        let mut decoy = stick.clone();
        decoy[2048 * 512 + 39] ^= 1;
        t.file("/dev/da0", &decoy)
            .file("/dev/da1", &stick)
            .file("/.disk/backotter.json", marker(3));
        let info = |n: usize| {
            format!(
                "da{n}\t# Disk name\n512\t# sectorsize\n{}\t# mediasize in bytes\n\t# Disk descr.\n\t# Disk ident.\n",
                stick.len()
            )
        };
        let r = crate::sys::FakeRunner::default()
            .with("sysctl -n kern.disks", "da1 da0 cd0")
            .with("diskinfo -v da0", &info(0))
            .with("diskinfo -v da1", &info(1))
            .with(
                "mount -p",
                "/dev/ufs/BKOROOT\t/\tufs\tro\t1\t1\ntmpfs\t/tmp\ttmpfs\trw\t0\t0\n",
            )
            .with("glabel status -s", "ufs/BKOROOT  N/A  da1s2a\n");
        let (v, code) = document(
            &Sys::new(t.root(), Box::new(r), true),
            Some(Family::FreeBsd),
        );
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(
            (
                v.str_at(&["boot_disk", "node"]),
                v.str_at(&["boot_disk", "found_by"])
            ),
            (Some("da1"), Some("root_mount"))
        );
        assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/da1s3"));
        assert_eq!(v.arr_at(&["machines"]).len(), 3);
        // Here, no DMI UUID yet (as the plan document's here off Linux).
        assert!(
            v.arr_at(&["machines"])
                .iter()
                .all(|m| m.get_bool("this_computer") == Some(false))
        );
        // The root on the decoy's disk: its serial isn't the image's.
        let r = crate::sys::FakeRunner::default()
            .with("sysctl -n kern.disks", "da0")
            .with("diskinfo -v da0", &info(0))
            .with("mount -p", "/dev/da0s2a\t/\tufs\tro\t1\t1\n");
        let (v, code) = document(
            &Sys::new(t.root(), Box::new(r), true),
            Some(Family::FreeBsd),
        );
        assert_eq!((code, v.str_at(&["config", "state"])), (1, Some("damaged")));
    }

    #[test]
    fn illumos_finds_it_by_the_markers_partition_and_refuses_two() {
        let mut gpt = vec![0u8; (4096 + 32768 + 2048) * 512];
        crate::parttable::build::write_gpt(
            &mut gpt,
            512,
            &crate::parttable::build::GptSpec {
                disk_guid: "11111111-2222-3333-4444-555555555555",
                parts: vec![
                    (
                        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
                        "00000000-0000-0000-0000-000000000001",
                        64,
                        1087,
                        0,
                        "esp",
                    ),
                    (
                        "6a85cf4d-1dd2-11b2-99a6-080020736631",
                        "00000000-0000-0000-0000-000000000002",
                        1088,
                        2111,
                        0,
                        "boot",
                    ),
                    (
                        "6a85cf4d-1dd2-11b2-99a6-080020736631",
                        "00000000-0000-0000-0000-000000000003",
                        2112,
                        4095,
                        0,
                        "root",
                    ),
                    (
                        "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                        "00000000-0000-0000-0000-000000000004",
                        4096,
                        4096 + 32767,
                        0,
                        "BACKOTTER",
                    ),
                ],
            },
        );
        let c = config(three());
        gpt[4096 * 512..4096 * 512 + c.len()].copy_from_slice(&c);
        // Its boot sector's label in lower case: still the marker's, as
        // check_identity has it.
        gpt[4096 * 512 + 43..4096 * 512 + 52].copy_from_slice(b"backotter");
        let t = Tree::new("stick");
        t.file("/dev/rdsk/c1t0d0p0", vec![0u8; 1 << 20])
            .file("/dev/rdsk/c2t0d0p0", &gpt)
            .file("/.disk/backotter.json", marker(4));
        let list = |n: &[&str]| {
            n.iter()
                .map(|d| format!("USB\t{d}\tKingston\tDT\t{}\tyes\tno\n", gpt.len()))
                .collect::<String>()
        };
        let r =
            crate::sys::FakeRunner::default().with("diskinfo -Hp", &list(&["c1t0d0", "c2t0d0"]));
        let (v, code) = document(
            &Sys::new(t.root(), Box::new(r), true),
            Some(Family::Illumos),
        );
        assert_eq!(code, 0, "{}", v.pretty());
        assert_eq!(
            (
                v.str_at(&["boot_disk", "node"]),
                v.str_at(&["boot_disk", "found_by"])
            ),
            (Some("c2t0d0"), Some("marker_scan"))
        );
        assert_eq!(v.str_at(&["config", "dev"]), Some("/dev/dsk/c2t0d0s3"));
        // A second stick from the same image: it can't tell which.
        t.file("/dev/rdsk/c3t0d0p0", &gpt);
        let r = crate::sys::FakeRunner::default()
            .with("diskinfo -Hp", &list(&["c1t0d0", "c2t0d0", "c3t0d0"]));
        let (v, code) = document(
            &Sys::new(t.root(), Box::new(r), true),
            Some(Family::Illumos),
        );
        assert_eq!(
            (code, v.str_at(&["config", "state"])),
            (1, Some("two_sticks"))
        );
        assert!(
            v.str_at(&["config", "why"])
                .unwrap()
                .contains("c2t0d0, c3t0d0")
        );
        crate::testutil::golden_json("stick-json", "two-sticks", &v);
    }

    #[test]
    fn device_names_inside_disks() {
        let disks: Vec<RawDisk> = ["da0", "da1", "da10"]
            .iter()
            .map(|n| RawDisk {
                name: n.to_string(),
                path: format!("/dev/{n}"),
                size: 0,
                sector: 512,
                model: None,
                serial: None,
            })
            .collect();
        let sys = Sys::new(
            Tree::new("stick").root(),
            Box::new(crate::sys::FakeRunner::default()),
            true,
        );
        assert_eq!(
            disk_of(&sys, Family::FreeBsd, "/dev/da10s2a", &disks).as_deref(),
            Some("da10")
        );
        assert_eq!(
            disk_of(&sys, Family::FreeBsd, "/dev/da1p3", &disks).as_deref(),
            Some("da1")
        );
        assert_eq!(disk_of(&sys, Family::FreeBsd, "/dev/da2s1", &disks), None);
        let fb = Sys::new(
            Tree::new("stick").root(),
            Box::new(
                crate::sys::FakeRunner::default()
                    .with("glabel status -s", "ufs/BKOROOT  N/A  da1s2a\n"),
            ),
            true,
        );
        assert_eq!(
            disk_of(&fb, Family::FreeBsd, "/dev/ufs/BKOROOT", &disks).as_deref(),
            Some("da1")
        );
        let sd: Vec<RawDisk> = ["sd0", "sd1"]
            .iter()
            .map(|n| RawDisk {
                name: n.to_string(),
                path: format!("/dev/r{n}c"),
                size: 0,
                sector: 512,
                model: None,
                serial: Some(format!("{n}0123456789abcd")),
            })
            .collect();
        assert_eq!(
            disk_of(&sys, Family::OpenBsd, "/dev/sd1a", &sd).as_deref(),
            Some("sd1")
        );
        assert_eq!(
            disk_of(&sys, Family::OpenBsd, "sd10123456789abcd.a", &sd).as_deref(),
            Some("sd1")
        );
        let nb = Sys::new(
            Tree::new("stick").root(),
            Box::new(crate::sys::FakeRunner::default().with(
                "dkctl sd1 listwedges",
                "/dev/rsd1: 3 wedges:\ndk3: root, 2097152 blocks at 64, type: ffs\n",
            )),
            true,
        );
        assert_eq!(
            disk_of(&nb, Family::NetBsd, "/dev/dk3", &sd).as_deref(),
            Some("sd1")
        );
        let hk: Vec<RawDisk> = vec![RawDisk {
            name: "usb_0_0".into(),
            path: "/dev/disk/usb/0/0/raw".into(),
            size: 0,
            sector: 512,
            model: None,
            serial: None,
        }];
        assert_eq!(
            disk_of(&sys, Family::Haiku, "/dev/disk/usb/0/0/0", &hk).as_deref(),
            Some("usb_0_0")
        );
    }
    fn sys_answering(answers: &[(&str, &str)]) -> Sys {
        let mut r = crate::sys::FakeRunner::default();
        for (k, v) in answers {
            r = r.with(k, v);
        }
        Sys::new(Tree::new("stick").root(), Box::new(r), true)
    }

    /// The device each system mounts its root on (Haiku: /boot), as it
    /// tells it: Haiku's df, NetBSD's kern.root_device, OpenBSD's mount (a
    /// DUID beside the name left off), the others' mount -p.  None when the
    /// tool doesn't answer or names no root.
    #[test]
    fn root_devices_as_each_system_tells_them() {
        let haiku = sys_answering(&[(
            "df",
            "Volume\n Type Total Free Flags Used% Device\n/boot\n bfs 1.0 GiB 0.5 GiB QAM-P-W 50% /dev/disk/usb/0/0/0\n",
        )]);
        assert_eq!(
            root_spec(&haiku, Family::Haiku),
            Some(("/boot", "/dev/disk/usb/0/0/0".to_string()))
        );
        let nb = sys_answering(&[("sysctl -n kern.root_device", "dk3\n")]);
        assert_eq!(
            root_spec(&nb, Family::NetBsd),
            Some(("/", "/dev/dk3".to_string()))
        );
        let ob = sys_answering(&[(
            "mount",
            "/dev/sd1e (1a4a1728e6a303a2.e) on /home type ffs (rw, local)\n/dev/sd1a (1a4a1728e6a303a2.a) on / type ffs (rw, local, wxallowed)\n",
        )]);
        assert_eq!(
            root_spec(&ob, Family::OpenBsd),
            Some(("/", "/dev/sd1a".to_string()))
        );
        let mp = "/dev/ufs/BKOROOT\t/\tufs\trw\t1 1\ndevfs\t/dev\tdevfs\trw\t0 0\n";
        for fam in [Family::FreeBsd, Family::DragonFly, Family::Illumos] {
            let sys = sys_answering(&[("mount -p", mp)]);
            assert_eq!(
                root_spec(&sys, fam),
                Some(("/", "/dev/ufs/BKOROOT".to_string())),
                "{fam:?}"
            );
        }
        let none = sys_answering(&[
            ("sysctl -n kern.root_device", "\n"),
            ("mount -p", "devfs\t/dev\tdevfs\trw\t0 0\n"),
            ("mount", "/dev/sd1e on /home type ffs (local)\n"),
            ("df", "Volume\n Type Total Free Flags Used% Device\n"),
        ]);
        for fam in [
            Family::Haiku,
            Family::NetBsd,
            Family::OpenBsd,
            Family::FreeBsd,
            Family::DragonFly,
        ] {
            assert_eq!(root_spec(&none, fam), None, "{fam:?}");
            assert_eq!(root_spec(&sys_answering(&[]), fam), None, "{fam:?}");
        }
    }

    /// `DragonFly`'s devfs aliases (part-by-label, serno): the disk the
    /// link leads to; an alias that isn't a link, or whose device number is
    /// none (here a plain file), is on no disk; a raw device (/dev/rsd0c)
    /// is its disk's.
    #[test]
    fn dragonfly_aliases_and_raw_names() {
        let t = Tree::new("stick-dfly");
        t.symlink("/dev/part-by-label/ROOT", "../vbd1s1d");
        t.symlink("/dev/serno/QM00001.s1d", "/dev/vbd0s1d");
        t.symlink("/dev/part-by-label/ELSEWHERE", "../ad9s1a");
        t.file("/dev/part-by-uuid/f00", "");
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let disks: Vec<RawDisk> = ["vbd0", "vbd1"]
            .iter()
            .map(|n| RawDisk {
                name: n.to_string(),
                path: format!("/dev/{n}"),
                size: 0,
                sector: 512,
                model: None,
                serial: None,
            })
            .collect();
        let of = |spec: &str| disk_of(&sys, Family::DragonFly, spec, &disks);
        assert_eq!(of("/dev/vbd0s1a").as_deref(), Some("vbd0"));
        assert_eq!(of("/dev/part-by-label/ROOT").as_deref(), Some("vbd1"));
        assert_eq!(of("/dev/serno/QM00001.s1d").as_deref(), Some("vbd0"));
        assert_eq!(of("/dev/part-by-label/ELSEWHERE"), None);
        assert_eq!(of("/dev/part-by-uuid/f00"), None);
        assert_eq!(of("/dev/part-by-uuid/gone"), None);
        assert_eq!(
            disk_of(&sys, Family::OpenBsd, "/dev/rvbd1c", &disks).as_deref(),
            Some("vbd1")
        );
        assert!(inside(Family::NetBsd, "vbd0", "vbd0"));
        assert!(!inside(Family::NetBsd, "vbd0ab", "vbd0"));
        assert!(!inside(Family::FreeBsd, "vbd0x1", "vbd0"));
        assert!(!inside(Family::FreeBsd, "vbd0s", "vbd0"));
    }

    /// The stick's partition N as each system names its device: `FreeBSD`'s
    /// p or s by the table, `DragonFly`'s slice, Haiku's partition
    /// directory, illumos's slice (one less), NetBSD's wedge starting where
    /// the partition does, OpenBSD's msdos disklabel partition there; Redox
    /// and Genode name none, nor NetBSD or OpenBSD with no such wedge or
    /// label partition.
    #[test]
    fn partition_devices_as_each_system_names_them() {
        use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
        let mut mbr = vec![0u8; 1 << 20];
        mbr_entry(&mut mbr[..512], 0, 0x80, 0x0c, 64, 1024);
        let mbr_t = crate::parttable::read_table(&crate::bytes::MemSource(mbr), 512).unwrap();
        let mut gpt = vec![0u8; 1 << 20];
        write_gpt(
            &mut gpt,
            512,
            &GptSpec {
                disk_guid: "11111111-2222-3333-4444-555555555555",
                parts: vec![(
                    "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                    "66666666-7777-8888-9999-000000000000",
                    64,
                    1087,
                    0,
                    "BKO",
                )],
            },
        );
        let gpt_t = crate::parttable::read_table(&crate::bytes::MemSource(gpt), 512).unwrap();
        let disk = |n: &str| RawDisk {
            name: n.to_string(),
            path: format!("/dev/{n}"),
            size: 1 << 20,
            sector: 512,
            model: None,
            serial: None,
        };
        let start = 64 * 512;
        let quiet = sys_answering(&[]);
        let pd = |sys: &Sys, fam: Family, d: &str, n: u32, t: &crate::parttable::Table| {
            part_dev(sys, fam, &disk(d), n, start, t)
        };
        assert_eq!(
            pd(&quiet, Family::FreeBsd, "da1", 1, &gpt_t).as_deref(),
            Some("/dev/da1p1")
        );
        assert_eq!(
            pd(&quiet, Family::FreeBsd, "da1", 1, &mbr_t).as_deref(),
            Some("/dev/da1s1")
        );
        assert_eq!(
            pd(&quiet, Family::DragonFly, "da8", 2, &mbr_t).as_deref(),
            Some("/dev/da8s2")
        );
        assert_eq!(
            pd(&quiet, Family::DragonFly, "da8", 1, &gpt_t).as_deref(),
            Some("/dev/da8s0")
        );
        assert_eq!(
            pd(&quiet, Family::Haiku, "usb_0_0", 1, &mbr_t).as_deref(),
            Some("/dev/disk/usb/0/0/0")
        );
        // Haiku counts no empty entry: the table's 3 is its second here.
        let mut gap = vec![0u8; 1 << 20];
        mbr_entry(&mut gap[..512], 1, 0x80, 0xeb, 8, 56);
        mbr_entry(&mut gap[..512], 2, 0, 0x0c, 64, 1024);
        let gap_t = crate::parttable::read_table(&crate::bytes::MemSource(gap), 512).unwrap();
        assert_eq!(
            pd(&quiet, Family::Haiku, "usb_0_0", 3, &gap_t).as_deref(),
            Some("/dev/disk/usb/0/0/1")
        );
        assert_eq!(
            pd(&quiet, Family::Illumos, "c2t0d0", 1, &gpt_t).as_deref(),
            Some("/dev/dsk/c2t0d0s0")
        );
        let nb = sys_answering(&[(
            "dkctl sd1 listwedges",
            "/dev/rsd1: 2 wedges:\ndk4: BKOROOT, 9000 blocks at 2048, type: ffs\ndk5: BKO, 1024 blocks at 64, type: msdos\n",
        )]);
        assert_eq!(
            pd(&nb, Family::NetBsd, "sd1", 1, &mbr_t).as_deref(),
            Some("/dev/dk5")
        );
        assert_eq!(pd(&quiet, Family::NetBsd, "sd1", 1, &mbr_t), None);
        let label = |fstype: &str| {
            format!(
                "# /dev/rsd1c:\nduid: 1a4a1728e6a303a2\nbytes/sector: 512\ntotal sectors: 2048\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:              900             1100  4.2BSD   2048 16384 12960\n  c:             2048                0  unused\n  i:             1024               64  {fstype}\n"
            )
        };
        let ob = sys_answering(&[("disklabel sd1", &label("MSDOS"))]);
        assert_eq!(
            pd(&ob, Family::OpenBsd, "sd1", 1, &mbr_t).as_deref(),
            Some("/dev/sd1i")
        );
        let ob_ffs = sys_answering(&[("disklabel sd1", &label("4.2BSD"))]);
        assert_eq!(pd(&ob_ffs, Family::OpenBsd, "sd1", 1, &mbr_t), None);
        assert_eq!(pd(&quiet, Family::OpenBsd, "sd1", 1, &mbr_t), None);
        for fam in [Family::Redox, Family::Genode] {
            assert_eq!(pd(&quiet, fam, "disk0", 1, &gpt_t), None, "{fam:?}");
        }
    }

    // ---- --copy (open question 8) ----

    fn private_dir() -> crate::testutil::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testutil::TempDir::new("stick-copy");
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        d
    }

    fn sys_of(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
    }

    /// An error as main writes it: its document, for a golden.
    fn refused(
        r: Result<Value, (jsonout::ErrorCode, String)>,
        want: jsonout::ErrorCode,
    ) -> (Value, String) {
        let (code, line) = r.expect_err("a refusal");
        assert_eq!(code, want, "{line}");
        assert!(
            line.starts_with("bko-holt stick --copy: ") && !line.contains('\n'),
            "{line}"
        );
        (
            crate::json::parse(&jsonout::error_doc(1, code, &line)).unwrap(),
            line,
        )
    }

    #[test]
    fn copy_writes_the_checked_layout_of_the_machine_asked_for() {
        use std::os::unix::fs::PermissionsExt;
        let ms = two_with_layouts();
        let t = linux_tree(&config(ms), None);
        let d = private_dir();
        let out = d.path().join("layout.json");
        let v = copy_layout(&sys_of(&t), None, BABBAGE, &out).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        // The dump babbage's system.json carries, whole, as dump prints it.
        let b = system(
            BABBAGE,
            "babbage",
            "",
            &with_layout(&DUMP.replace("\"hostname\": \"t\"", "\"hostname\": \"babbage-host\"")),
        );
        let carried = crate::json::parse(&b)
            .unwrap()
            .get(LAYOUT_KEY)
            .unwrap()
            .clone();
        assert_eq!(crate::json::parse(&text).unwrap(), carried);
        assert_eq!(text, carried.pretty());
        assert_eq!(
            crate::json::parse(&text)
                .unwrap()
                .str_at(&["host", "hostname"]),
            Some("babbage-host")
        );
        // load takes it as it takes a dump.
        assert!(crate::load::layout::Layout::from_json(crate::json::parse(&text).unwrap()).is_ok());
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(v.get_str("format"), Some("bko-holt-stick-copy"));
        assert_eq!(
            (v.get_str("install_id"), v.get_str("path")),
            (
                Some(BABBAGE),
                Some(format!("{MACHINES}/{BABBAGE}/system.json").as_str())
            )
        );
        assert_eq!(v.get_u64("bytes"), Some(text.len() as u64));
        assert_eq!(
            v.get_str("sha256"),
            Some(crate::bytes::sha256_hex(text.as_bytes()).as_str())
        );
        assert_eq!(
            v.get_str("system_sha256"),
            Some(crate::bytes::sha256_hex(b.as_bytes()).as_str())
        );
        assert_eq!(v.get_str("out"), Some(out.to_str().unwrap()));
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
                "install_id",
                "path",
                "out",
                "bytes",
                "sha256",
                "system_sha256",
                "luks_headers"
            ]
        );
        let mut g = v.clone();
        g.put("out", "OUT");
        crate::testutil::golden_json("stick-copy-json", "ok", &g);
        // The ID in capitals: the same machine, case aside.
        let out2 = d.path().join("again.json");
        let v = copy_layout(&sys_of(&t), None, &LOVELACE.to_uppercase(), &out2).unwrap();
        assert_eq!(v.get_str("install_id"), Some(LOVELACE));
        assert_eq!(
            crate::json::parse(&std::fs::read_to_string(&out2).unwrap()).unwrap(),
            crate::json::parse(DUMP).unwrap()
        );
        // OUT there already: refused, and the file there left as it is.
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            jsonout::ErrorCode::CopyFailed,
        );
        assert!(
            line.contains("layout.json")
                && line.contains("left as it is")
                && !line.contains("nothing left"),
            "{line}"
        );
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
    }

    #[test]
    fn each_machine_says_whether_it_carries_a_layout() {
        // holt-json.md's open question 18: present, left out (with the
        // checked code and bytes, as stick --copy names them), or none;
        // null when the file couldn't be judged.
        let sys = |id: &str, host: &str, extra: &str| {
            crate::json::parse(&system(id, host, "", extra)).unwrap()
        };
        let ids = [
            LOVELACE,
            BABBAGE,
            "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
            "3e4f5a6b-7c8d-4e9f-a0b1-c2d3e4f5a6b7",
            "4f5a6b7c-8d9e-4fa0-b1c2-d3e4f5a6b7c8",
            "5a6b7c8d-9eaf-4b01-c2d3-e4f5a6b7c8d9",
            "6b7c8d9e-afb0-4c12-d3e4-f5a6b7c8d9ea",
            "7c8d9eaf-b0c1-4d23-e4f5-a6b7c8d9eafb",
        ];
        let bodies = [
            system(ids[0], "lovelace", "", &with_layout(DUMP)),
            without_layout(
                &sys(ids[1], "babbage", &with_layout(DUMP)),
                "stick_full",
                20 << 20,
            )
            .pretty(),
            without_layout(&sys(ids[2], "hopper", ""), "system_too_big", SYSTEM_MAX + 1).pretty(),
            // A size at the limit isn't "over" it: no bytes.
            without_layout(&sys(ids[3], "turing", ""), "system_too_big", SYSTEM_MAX).pretty(),
            // A code it doesn't know: neither it nor its bytes passed on.
            system(
                ids[4],
                "noether",
                "",
                ", \"layout_left_out\": {\"code\": \"x\\u001b[2J\", \"bytes\": 9}",
            ),
            // Today's system.json, and a layout that isn't a document.
            system(ids[5], "hamilton", "", ""),
            system(ids[6], "liskov", "", ", \"layout\": \"see the backup\""),
            "{\"format\": \"backot".to_string(),
        ];
        let dirs = ids
            .iter()
            .zip(&bodies)
            .map(|(id, b)| machine_dir(id, b, Some(&sum(b))))
            .collect();
        let t = linux_tree(&config(dirs), None);
        let (v, code) = doc(&t);
        assert_eq!(code, 0, "{}", v.pretty());
        let got: Vec<String> = v
            .arr_at(&["machines"])
            .iter()
            .map(|m| m.get("layout").map_or("missing".into(), Value::compact))
            .collect();
        assert_eq!(
            got,
            [
                r#"{"state":"present","code":null,"bytes":null}"#.to_string(),
                r#"{"state":"left_out","code":"stick_full","bytes":20971520}"#.into(),
                r#"{"state":"left_out","code":"system_too_big","bytes":67108865}"#.into(),
                r#"{"state":"left_out","code":"system_too_big","bytes":null}"#.into(),
                r#"{"state":"left_out","code":null,"bytes":null}"#.into(),
                r#"{"state":"none","code":null,"bytes":null}"#.into(),
                r#"{"state":"none","code":null,"bytes":null}"#.into(),
                "null".into(),
            ]
        );
        crate::testutil::golden_json("stick-json", "layouts", &v);
        // The row's code is the one stick --copy's words name.
        let out = private_dir();
        for (id, said) in [
            (ids[1], "as the stick had no room for it"),
            (ids[2], "the file was 64.1 MiB, over"),
            (ids[4], "the backup tool left it out. The backup holds"),
            (ids[5], "it has no \"layout\""),
        ] {
            let (_, line) = refused(
                copy_layout(&sys_of(&t), None, id, &out.path().join("l.json")),
                jsonout::ErrorCode::NoLayout,
            );
            assert!(line.contains(said), "{id}: {line}");
        }
    }

    #[test]
    fn copy_refuses_what_it_cant_take() {
        use jsonout::ErrorCode as E;
        let d = private_dir();
        let out = d.path().join("layout.json");
        let gone = |out: &std::path::Path| assert!(!out.exists(), "{} written", out.display());
        // No such machine.
        let t = linux_tree(&config(two_with_layouts()), None);
        let (_, line) = refused(
            copy_layout(
                &sys_of(&t),
                None,
                "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
                &out,
            ),
            E::NoSuchMachine,
        );
        assert!(line.contains("it has 2"), "{line}");
        gone(&out);
        // Two directories named by it, case aside.
        let up = LOVELACE.to_uppercase();
        let a = system(LOVELACE, "lovelace", "", &with_layout(DUMP));
        let b = system(&up, "lovelace", "", &with_layout(DUMP));
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &a, Some(&sum(&a))),
                machine_dir(&up, &b, Some(&sum(&b))),
            ]),
            None,
        );
        let (dv, _) = document(&sys_of(&t), None);
        assert_eq!(dv.arr_at(&["machines"]).len(), 2, "{}", dv.pretty());
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::TwoMachines,
        );
        assert!(line.contains("2 directories"), "{line}");
        gone(&out);
        // A checksum that doesn't match: not copied, said why.
        let edited = a.replace("\"vda1\"", "\"vda9\"");
        let t = linux_tree(
            &config(vec![machine_dir(LOVELACE, &edited, Some(&sum(&a)))]),
            None,
        );
        let (v, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::MachineNotOk,
        );
        assert!(
            line.contains("(lovelace) is checksum_bad: ")
                && line.contains("doesn't match its .sha256"),
            "{line}"
        );
        crate::testutil::golden_json("stick-copy-json", "checksum-bad", &v);
        gone(&out);
        // Damaged: no .sha256, or not JSON.
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &a, None),
                machine_dir(
                    BABBAGE,
                    "{\"format\": \"backot",
                    Some(&sum("{\"format\": \"backot")),
                ),
            ]),
            None,
        );
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::MachineNotOk,
        );
        assert!(line.contains("checksum_missing"), "{line}");
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, BABBAGE, &out),
            E::MachineNotOk,
        );
        assert!(
            line.contains("unreadable") && line.contains("isn't JSON"),
            "{line}"
        );
        gone(&out);
        // Today's system.json, with no layout in it; or one that isn't a document.
        let plain = system(LOVELACE, "lovelace", "", "");
        let odd = system(BABBAGE, "babbage", "", ", \"layout\": \"see the backup\"");
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &plain, Some(&sum(&plain))),
                machine_dir(BABBAGE, &odd, Some(&sum(&odd))),
            ]),
            None,
        );
        let (v, line) = refused(copy_layout(&sys_of(&t), None, LOVELACE, &out), E::NoLayout);
        assert!(line.contains("carries no disk layout"), "{line}");
        crate::testutil::golden_json("stick-copy-json", "no-layout", &v);
        let (_, line) = refused(copy_layout(&sys_of(&t), None, BABBAGE, &out), E::NoLayout);
        assert!(line.contains("isn't a bko-holt dump document"), "{line}");
        gone(&out);
        // One the backup tool wrote without its layout, saying why (open
        // question 16): still no_layout, in words that say the backup holds it.
        let sys = |id: &str, host: &str, extra: &str| {
            crate::json::parse(&system(id, host, "", extra)).unwrap()
        };
        let full = without_layout(
            &sys(LOVELACE, "lovelace", &with_layout(DUMP)),
            "stick_full",
            20 << 20,
        )
        .pretty();
        let huge = without_layout(
            &sys(BABBAGE, "babbage", ""),
            "system_too_big",
            SYSTEM_MAX + 1,
        )
        .pretty();
        let odd = system(
            "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
            "hopper",
            "",
            ", \"layout_left_out\": {\"code\": \"x\\u001b[2J\", \"bytes\": \"many\"}",
        );
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &full, Some(&sum(&full))),
                machine_dir(BABBAGE, &huge, Some(&sum(&huge))),
                machine_dir(
                    "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
                    &odd,
                    Some(&sum(&odd)),
                ),
            ]),
            None,
        );
        assert_eq!(
            doc(&t).1,
            0,
            "each machine is ok: only the layout is missing"
        );
        let (v, line) = refused(copy_layout(&sys_of(&t), None, LOVELACE, &out), E::NoLayout);
        assert_eq!(
            line,
            format!(
                "bko-holt stick --copy: backotter/machines/{LOVELACE}/system.json carries no disk layout: the backup tool left it out, as the stick had no room for it at this machine's last backup (with it, the file was 20.0 MiB). The backup holds the layout; this stick can't restore the machine's disks until it comes from the backup"
            )
        );
        crate::testutil::golden_json("stick-copy-json", "layout-left-out", &v);
        let (_, line) = refused(copy_layout(&sys_of(&t), None, BABBAGE, &out), E::NoLayout);
        assert!(line.contains("carries no disk layout: the backup tool left it out, as with it the file was 64.1 MiB, over the 64.0 MiB a stick's bko-holt reads. The backup holds the layout;"), "{line}");
        // A code it doesn't know isn't repeated, nor a size that isn't one.
        let (_, line) = refused(
            copy_layout(
                &sys_of(&t),
                None,
                "2d3e4f5a-6b7c-4d8e-9fa0-b1c2d3e4f5a6",
                &out,
            ),
            E::NoLayout,
        );
        assert!(line.ends_with("system.json carries no disk layout: the backup tool left it out. The backup holds the layout; this stick can't restore the machine's disks until it comes from the backup"), "{line}");
        // A system_too_big at or under the limit doesn't say a size "over" it.
        let said = |code: &str, bytes: u64| {
            left_out(
                &crate::json::parse(&format!(
                    "{{\"{LAYOUT_LEFT_OUT_KEY}\": {{\"code\": \"{code}\", \"bytes\": {bytes}}}}}"
                ))
                .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            said("system_too_big", 1 << 20),
            "the backup tool left it out, as with it the file was over the 64.0 MiB a stick's bko-holt reads"
        );
        assert_eq!(
            said("system_too_big", SYSTEM_MAX),
            said("system_too_big", 1 << 20)
        );
        assert!(said("system_too_big", SYSTEM_MAX + 1).contains("the file was 64.1 MiB, over"));
        assert!(
            said("stick_full", 1 << 20).ends_with("(with it, the file was 1.0 MiB)"),
            "any size for stick_full"
        );
        gone(&out);
        // A layout load wouldn't take: another format, an OS it doesn't support.
        let other = system(
            LOVELACE,
            "lovelace",
            "",
            &with_layout(&DUMP.replace("\"bko-holt\"", "\"other\"")),
        );
        let os = system(
            BABBAGE,
            "babbage",
            "",
            &with_layout(&DUMP.replace("\"debian\"", "\"plan9\"")),
        );
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &other, Some(&sum(&other))),
                machine_dir(BABBAGE, &os, Some(&sum(&os))),
            ]),
            None,
        );
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::LayoutRefused,
        );
        assert!(line.contains("not a bko-holt dump"), "{line}");
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, BABBAGE, &out),
            E::LayoutRefused,
        );
        assert!(line.contains("plan9"), "{line}");
        gone(&out);
        // A dump that kept LUKS2 headers: copied, the document counting
        // them, for bko-rescue to fetch from the backup (open question 12).
        let one = format!(
            "{{\"device\": \"vda1\", \"file\": \"luks2-header-1111.img\", \"bytes\": 16777216, \"sha256\": \"{}\"}}",
            "ab".repeat(32)
        );
        let kept = DUMP.replace(
            "\"fstab\":",
            &format!("\"luks_headers\": [{one}],\n    \"fstab\":"),
        );
        assert!(crate::load::layout::Layout::from_json(crate::json::parse(&kept).unwrap()).is_ok());
        let none = DUMP.replace("\"fstab\":", "\"luks_headers\": [],\n    \"fstab\":");
        let a = system(LOVELACE, "lovelace", "", &with_layout(&kept));
        let b = system(BABBAGE, "babbage", "", &with_layout(&none));
        let t = linux_tree(
            &config(vec![
                machine_dir(LOVELACE, &a, Some(&sum(&a))),
                machine_dir(BABBAGE, &b, Some(&sum(&b))),
            ]),
            None,
        );
        let v = copy_layout(&sys_of(&t), None, LOVELACE, &out).expect("a kept header: copied");
        assert_eq!(v.get_u64("luks_headers"), Some(1));
        std::fs::remove_file(&out).unwrap();
        let v = copy_layout(&sys_of(&t), None, BABBAGE, &out).expect("none kept: copied");
        assert_eq!(v.get_u64("luks_headers"), Some(0));
        std::fs::remove_file(&out).unwrap();
        // One that couldn't be fetched (a file name dump never makes): said now.
        let bad = DUMP.replace(
            "\"fstab\":",
            &format!(
                "\"luks_headers\": [{}],\n    \"fstab\":",
                one.replace("luks2-header-1111.img", "../../etc/shadow")
            ),
        );
        let c = system(LOVELACE, "lovelace", "", &with_layout(&bad));
        let t = linux_tree(
            &config(vec![machine_dir(LOVELACE, &c, Some(&sum(&c)))]),
            None,
        );
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::LayoutRefused,
        );
        assert!(
            line.contains("can't fetch from the backup")
                && line.contains("isn't a header file's name"),
            "{line}"
        );
        gone(&out);
        // The config partition itself: missing, or reformatted.
        let t = Tree::new("stick");
        t.file("/proc/self/mountinfo", "");
        let (_, line) = refused(
            copy_layout(&sys_of(&t), None, LOVELACE, &out),
            E::ConfigNotOk,
        );
        assert!(line.contains("is missing: "), "{line}");
        let mut c = config(two_with_layouts());
        c[39] ^= 1;
        let (_, line) = refused(
            copy_layout(&sys_of(&linux_tree(&c, None)), None, LOVELACE, &out),
            E::ConfigNotOk,
        );
        assert!(
            line.contains("is damaged: ") && line.contains("reformatted"),
            "{line}"
        );
        // Not root.
        let t = linux_tree(&config(two_with_layouts()), None);
        let (_, line) = refused(
            copy_layout(
                &Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false),
                None,
                LOVELACE,
                &out,
            ),
            E::ConfigNotOk,
        );
        assert!(line.contains("is unreadable: "), "{line}");
        gone(&out);
        // OUT in a directory that isn't there: nothing left behind.
        let (_, line) = refused(
            copy_layout(
                &sys_of(&t),
                None,
                LOVELACE,
                &d.path().join("no/such/layout.json"),
            ),
            E::CopyFailed,
        );
        assert!(line.contains("nothing left there"), "{line}");
    }

    #[test]
    fn a_stick_document_keeps_no_bytes() {
        // --json alone: what --copy keeps is never kept, nor the layout shown.
        let t = linux_tree(&config(two_with_layouts()), None);
        let s = scan(&sys_of(&t), None, None);
        assert_eq!(s.code, 0);
        assert!(s.kept.is_empty() && s.others == 0);
        assert_eq!(s.doc.arr_at(&["machines"]).len(), 2);
        // Each row says only whether it carries one (open question 18).
        let line = jsonout::line(&s.doc);
        assert!(
            !line.contains("ext4") && !line.contains("storage"),
            "{line}"
        );
        assert!(
            s.doc
                .arr_at(&["machines"])
                .iter()
                .all(|m| m.str_at(&["layout", "state"]) == Some("present"))
        );
        // --copy reads the machine asked for only; the other is counted.
        let s = scan(&sys_of(&t), None, Some(BABBAGE));
        assert_eq!(s.kept.len(), 1);
        assert_eq!(s.kept[0].0, BABBAGE);
        assert_eq!(s.others, 1);
        let rows: Vec<&str> = s
            .doc
            .arr_at(&["machines"])
            .iter()
            .filter_map(|m| m.get_str("install_id"))
            .collect();
        assert_eq!(rows, [BABBAGE]);
    }

    #[test]
    fn copy_values_are_never_flags() {
        let a = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            without_copy_values(&a(&["--copy", "ID", "-h", "--json"])),
            a(&["--copy", "--json"])
        );
        assert_eq!(
            without_copy_values(&a(&["--json", "--copy", "--help", "/o"])),
            a(&["--json", "--copy"])
        );
        assert_eq!(
            without_copy_values(&a(&["--", "--copy", "x", "y"])),
            a(&["--", "--copy", "x", "y"])
        );
        assert_eq!(without_copy_values(&a(&["--copy"])), a(&["--copy"]));
    }
}
