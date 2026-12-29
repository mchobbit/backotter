//! The layout as text for the user.

use super::Level;
use super::accept::Judged;
use super::make::{MADE_UP, NO_RECORD};
use super::nolog::ONLY_LOG;
use super::parttypes::{self, TypeGuess};
use crate::entry::show;
use crate::json::Value;
use crate::render::plain;
use std::collections::BTreeSet;
use std::io::{self, Write};

/// LAYOUT, its open points and notes; with JUDGED the edits too, and the open
/// points are those of the layout made again.
///
/// # Errors
///
/// OUT can't be written.
pub fn text(layout: &Value, judged: Option<&Judged>, out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    let said = judged.map_or(layout, |j| &j.made);
    let open = said.arr_at(&["mondo", "open"]);
    let guessed = open
        .iter()
        .filter(|o| o.get_str("kind") == Some("guess"))
        .flat_map(|o| o.arr_at(&["paths"]))
        .filter_map(Value::as_str)
        .collect();
    let page = Page {
        layout,
        grade: said.str_at(&["mondo", "grade", "text"]),
        guessed,
    };
    page.head(out)?;
    page.disks(out)?;
    page.volumes(out)?;
    print_answers(said.arr_at(&["mondo", "answers"]), out)?;
    if let Some(j) = judged {
        print_edits(j, out)?;
    }
    print_open(open, out)?;
    print_notes(said.arr_at(&["mondo", "notes"]), out)
}

fn print_answers(answers: &[Value], out: &mut dyn Write) -> io::Result<()> {
    if answers.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nGiven by you:")?;
    for a in answers.iter().filter_map(Value::as_str) {
        writeln!(out, "  {}", plain(a))?;
    }
    Ok(())
}

fn print_edits(judged: &Judged, out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    if judged.edits.is_empty() {
        return Ok(());
    }
    let value = |v: &Option<Value>| match v {
        Some(v) => plain(&v.compact()),
        None => "nothing".into(),
    };
    writeln!(out, "\nChanged in the file ({}):", judged.edits.len())?;
    for e in &judged.edits {
        let (path, file, made) = (plain(&e.path), value(&e.file), value(&e.made));
        writeln!(out, "! {path}: {file}, made as {made}")?;
    }
    Ok(())
}

/// The OPEN points by level, the worst first.
fn print_open(open: &[Value], out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    if open.is_empty() {
        return Ok(());
    }
    paragraph(&intro(open), out)?;
    if open.iter().any(|o| o.get_str("why") == Some(ONLY_LOG)) {
        paragraph(NO_LOG, out)?;
    }
    for level in Level::ALL {
        let mut of_it = open.iter().filter(|o| level_of(o) == level).peekable();
        if of_it.peek().is_some() {
            paragraph(level.heading(), out)?;
        }
        for o in of_it {
            point(o, out)?;
        }
    }
    Ok(())
}

fn print_notes(notes: &[Value], out: &mut dyn Write) -> io::Result<()> {
    if notes.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nNotes ({}):", notes.len())?;
    for n in notes {
        wrap(out, "  ", "    ", &plain(n.get_str("text").unwrap_or("")))?;
    }
    Ok(())
}

/// TEXT from the margin on, after an empty line.
fn paragraph(text: &str, out: &mut dyn Write) -> io::Result<()> {
    writeln!(out)?;
    wrap(out, "", "", text)
}

/// Where the texts of an open point start.
const TEXTS: usize = 17;

/// The open points whose answers under `change it` say what is used already.
/// Those of the others say something else.
pub(super) const USED: [&str; 6] = [
    "disk_id",
    "disk_size",
    "starts",
    "types",
    "fs_uuid",
    "lvm_layout",
];

/// Said once, and not at each of the points that come from it.
const NO_LOG: &str = "Mondo's log is missing or can't be used.  What only the log has of the \
                      disks, their sizes, places and types, is worked out from other records.";

/// What stands above the OPEN points, once.
fn intro(open: &[Value]) -> String {
    // autorewritten
    let is = |o: &Value, key, what| o.get_str(key) == Some(what);
    let guess = |o: &&Value| is(o, "kind", "guess");
    let gone = |o: &&Value| {
        // Of a part of the system too, where it won't start without the rest.
        let counts = level_of(o) == Level::Loss || is(o, "code", "part_saved");
        is(o, "kind", "left_out") && counts
    };
    let guesses = open.iter().filter(guess).count();
    let gone = open.iter().filter(gone).count();

    let things = |n: usize| match n {
        1 => "1 thing".to_string(),
        n => format!("{n} things"),
    };
    let missing = format!("{} will be missing", things(gone));
    match (guesses, gone) {
        // What was never tested is nothing that was filled in.
        (0, 0) => "Read this before you erase a disk.".into(),
        (0, _) => format!("{missing}.  Read this before you erase a disk."),
        _ => {
            let filled_in = things(guesses);
            let more = if gone > 0 {
                format!(", and {missing}")
            } else {
                String::new()
            };
            let them = if guesses + gone == 1 { "it" } else { "them" };
            format!(
                "Mondo didn't record everything that is needed to make this machine again.  \
                 bko-mondo filled in {filled_in} itself{more}.  Read {them} before you erase a \
                 disk."
            )
        }
    }
}

/// The level of the open point O; without one that is known it is the worst.
pub(super) fn level_of(o: &Value) -> Level {
    let name = o.get_str("level");
    let found = Level::ALL.into_iter().find(|l| Some(l.name()) == name);
    found.unwrap_or(Level::Stop)
}

fn point(o: &Value, out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    wrap(out, "  ", "    ", &field(o, "what"))?;
    let why = format!("{}{}", field(o, "why"), origin(o));
    labelled(out, "      why:", why.split(' '))?;
    labelled(out, "      if wrong:", field(o, "risk").split(' '))?;

    let answers = o.arr_at(&["change"]).iter().filter_map(Value::as_str);
    // With its value each is one word: it is there to be copied.
    let mut change: Vec<String> = answers
        .map(|a| format!("--set {}", word(&plain(a))))
        .collect();
    if change.is_empty() {
        return Ok(());
    }
    if o.get_str("code").is_some_and(|c| USED.contains(&c)) {
        change.push("(used now)".into());
    }
    labelled(out, "      change it:", change.iter().map(String::as_str))
}

/// What stands after the `why` of O: where its value comes from.  Nothing
/// where O has no value, or the user or no record is behind it.
fn origin(o: &Value) -> String {
    // autorewritten
    let (kind, from) = (o.get_str("kind"), o.get_str("from"));
    let source = field(o, "source");
    let no_value = matches!(kind, Some("unproven" | "possible"));
    if no_value || from == Some("user") || source == NO_RECORD {
        return String::new();
    }
    let how = match from {
        _ if source == MADE_UP => "",
        Some("derived") => "worked out from ",
        Some("default") => "by default: ",
        _ => "from ",
    };
    format!(" ({how}{source})")
}

/// The text KEY of the open point O, empty if it has none.
fn field(o: &Value, key: &str) -> String {
    plain(o.get_str(key).unwrap_or(""))
}

/// WORDS after LABEL, all their lines from `TEXTS` on.
fn labelled<'a>(
    out: &mut dyn Write,
    label: &str,
    words: impl Iterator<Item = &'a str>,
) -> io::Result<()> {
    broken(out, &format!("{label:TEXTS$}"), &" ".repeat(TEXTS), words)
}

/// TEXT as one word for a shell, where a name in it has a space.
pub(super) fn word(text: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"/._-+=:,@%".contains(&b);
    if !text.is_empty() && text.bytes().all(safe) {
        text.into()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// What to look at in a system that was just restored: each of POINTS and what
/// it leads to if it is wrong.
///
/// # Errors
///
/// OUT can't be written.
pub fn afterwards(points: &[Value], out: &mut dyn Write) -> io::Result<()> {
    for o in points {
        wrap(out, "  ", "    ", &field(o, "what"))?;
        labelled(out, "      if wrong:", field(o, "risk").split(' '))?;
    }
    Ok(())
}

/// Where a line is broken: a console has 80 columns.
const WIDTH: usize = 78;

/// TEXT in lines of `WIDTH`, the first after FIRST and the others after REST.
fn wrap(out: &mut dyn Write, first: &str, rest: &str, text: &str) -> io::Result<()> {
    broken(out, first, rest, text.split(' '))
}

/// As `wrap`, but only between the WORDS.  An empty one is one more space
/// before the next: there are two after a sentence.
fn broken<'a>(
    out: &mut dyn Write,
    first: &str,
    rest: &str,
    words: impl Iterator<Item = &'a str>,
) -> io::Result<()> {
    // autorewritten
    let mut line = first.to_string();
    // Whether LINE has a word yet: a line has at least one, however long, and
    // no spaces before its first.
    let mut begun = false;
    let mut spaces = 0;
    for word in words {
        if word.is_empty() {
            spaces += 1;
            continue;
        }
        if begun && line.chars().count() + spaces + word.chars().count() > WIDTH {
            writeln!(out, "{}", line.trim_end())?;
            line = rest.into();
            begun = false;
        }
        if begun {
            line.extend(std::iter::repeat_n(' ', spaces));
        }
        line.push_str(word);
        begun = true;
        spaces = 1;
    }
    writeln!(out, "{}", line.trim_end())
}

/// ROWS with their columns under each other, the sizes to the right.  The
/// UUIDs come on lines of their own where one row would be too long.
fn table_of(rows: &[[String; 6]], out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let widths: [usize; 6] = std::array::from_fn(width);
    let apart = widths.iter().map(|w| 2 + w).sum::<usize>() > WIDTH;
    let [names, sizes, kinds, systems, places, _] = widths;
    for [name, size, kind, fs, files, uuid] in rows {
        let mut line = format!(
            "  {name:names$}  {size:>sizes$}  {kind:kinds$}  {fs:systems$}  {files:places$}"
        );
        if !apart {
            line.push_str("  ");
            line.push_str(uuid);
        }
        writeln!(out, "{}", line.trim_end())?;
        if apart && uuid != "-" {
            writeln!(out, "  {:names$}  UUID {uuid}", "")?;
        }
    }
    Ok(())
}

struct Page<'a> {
    layout: &'a Value,
    /// How well restores of this system are tested.
    grade: Option<&'a str>,
    /// The paths of the values that are guesses.
    guessed: BTreeSet<&'a str>,
}

impl Page<'_> {
    fn head(&self, out: &mut dyn Write) -> io::Result<()> {
        // autorewritten
        let get = |path: &[&str]| self.layout.str_at(path).map(plain);
        let host = get(&["host", "hostname"]).unwrap_or_else(|| "a machine without a name".into());
        let system = get(&["mondo", "backup", "system"]).unwrap_or_else(|| {
            let os = |key| get(&["os", key]).unwrap_or_default();
            format!("{} {}", os("id"), os("version_id"))
        });
        let made = get(&["mondo", "backup", "made"]);
        let made = made.map_or(String::new(), |m| format!(", made {m}"));
        let line = format!("Backup of {host}: {}{made}", system.trim_end());
        wrap(out, "", "  ", &line)?;
        if let Some(grade) = self.grade {
            wrap(out, "", "", &plain(grade))?;
        }
        let mode = match self.layout.str_at(&["firmware", "mode"]) {
            Some("uefi") => "UEFI",
            _ => "BIOS",
        };
        let how = match self.layout.bool_at(&["boot", "loader", "via_shim"]) {
            Some(true) => "GRUB through shim",
            _ => "GRUB",
        };
        writeln!(out, "{mode}, {how}")
    }

    fn disks(&self, out: &mut dyn Write) -> io::Result<()> {
        let disks = self.layout.arr_at(&["storage", "disks"]);
        for (i, d) in disks.iter().enumerate() {
            self.disk(d, &format!("/storage/disks/{i}"), out)?;
        }
        Ok(())
    }

    /// The disk D, which is AT this path of the layout, and its partitions.
    fn disk(&self, d: &Value, at: &str, out: &mut dyn Write) -> io::Result<()> {
        // autorewritten
        let bytes = d.get_u64("size_bytes").unwrap_or(0);
        let size = marked(size(bytes), self.guess(at, "size_bytes"));
        let table = match d.str_at(&["partition_table", "type"]) {
            Some("gpt") => "GPT",
            _ => "MBR",
        };
        let table = marked(table.into(), self.guess(at, "partition_table/type"));
        let sector = d.get_u64("logical_sector_size").unwrap_or(512);
        let sectors = match sector {
            512 => String::new(),
            n => format!(", {n}-byte sectors"),
        };
        let starts = match d.get("boot_code") {
            None | Some(Value::Null) => "",
            Some(_) => ", starts the machine",
        };
        let name = plain(name_of(d));
        writeln!(out, "\nDisk {name}, {size}, {table}{sectors}{starts}")?;

        let partitions = d.arr_at(&["partitions"]).iter().enumerate();
        let row = |(j, p)| self.partition(p, &format!("{at}/partitions/{j}"), sector);
        table_of(&partitions.map(row).collect::<Vec<_>>(), out)
    }

    /// The row of the partition P on a disk with sectors of SECTOR bytes.
    fn partition(&self, p: &Value, at: &str, sector: u64) -> [String; 6] {
        // autorewritten
        let bytes = p.get_u64("sectors").unwrap_or(0).saturating_mul(sector);
        let guess = self.guess(at, "start_lba") || self.guess(at, "sectors");
        let kind = type_name(p.get_str("type").unwrap_or("?"));
        let [fs, files, uuid] = self.content(p, at);
        [
            plain(name_of(p)),
            marked(size(bytes), guess),
            marked(kind, self.guess(at, "type")),
            fs,
            files,
            uuid,
        ]
    }

    fn volumes(&self, out: &mut dyn Write) -> io::Result<()> {
        // autorewritten
        let volumes = self.layout.arr_at(&["storage", "dm_devices"]);
        if volumes.is_empty() {
            return Ok(());
        }
        writeln!(out, "\nVolumes")?;
        // What is guessed is the whole list of a group, never one volume.
        let guess = self.guessed.iter().any(|g| g.ends_with("/logical_volumes"));
        let volumes = volumes.iter().enumerate();
        let row = |(k, v)| self.volume(v, &format!("/storage/dm_devices/{k}"), guess);
        table_of(&volumes.map(row).collect::<Vec<_>>(), out)
    }

    /// The row of the volume V; GUESS: its size is one.
    fn volume(&self, v: &Value, at: &str, guess: bool) -> [String; 6] {
        // autorewritten
        let of = |key| v.str_at(&["dm", key]).unwrap_or("?");
        let bytes = v.get_u64("size_bytes").unwrap_or(0);
        let on = v.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
        let on = on.collect::<Vec<_>>().join(", ");
        let [fs, files, uuid] = self.content(v, at);
        [
            plain(&format!("{}/{}", of("vg"), of("lv"))),
            marked(size(bytes), guess),
            plain(&format!("on {on}")),
            fs,
            files,
            uuid,
        ]
    }

    /// File system, mount points and UUID of D, a partition or a volume.
    fn content(&self, d: &Value, at: &str) -> [String; 3] {
        // autorewritten
        let fs = match d.str_at(&["content", "type"]) {
            Some("LVM2_member") => "LVM".into(),
            Some(fs) => plain(fs),
            None => "-".into(),
        };
        let name = name_of(d);
        let fstab = self.layout.arr_at(&["storage", "fstab"]).iter();
        let files: Vec<String> = fstab
            .filter(|line| line.get_str("resolves_to") == Some(name))
            .filter_map(|line| line.get_str("file"))
            .filter(|file| file.starts_with('/'))
            .map(|file| show(file.as_bytes()))
            .collect();
        let files = if files.is_empty() {
            "-".into()
        } else {
            files.join(", ")
        };
        let uuid = match d.str_at(&["content", "uuid"]) {
            Some(uuid) => marked(plain(uuid), self.guess(at, "content/uuid")),
            None => "-".into(),
        };
        [fs, files, uuid]
    }

    /// Whether the value of KEY below the path AT is a guess.
    fn guess(&self, at: &str, key: &str) -> bool {
        self.guessed.contains(format!("{at}/{key}").as_str())
    }
}

/// VALUE, with a ` ?` if it is a GUESS.
fn marked(value: String, guess: bool) -> String {
    if guess { value + " ?" } else { value }
}

/// As the layout has it: fstab's lines are found by it.
fn name_of(d: &Value) -> &str {
    d.get_str("name").unwrap_or("?")
}

/// fdisk's name of the types that are usual; else the type itself.
pub(super) fn type_name(kind: &str) -> String {
    // autorewritten
    const NAMES: [&str; 9] = [
        "EFI System",
        "BIOS boot",
        "PowerPC PReP boot",
        "Linux filesystem",
        "Linux swap",
        "Linux LVM",
        "Linux extended boot",
        "Microsoft reserved",
        "Microsoft basic data",
    ];
    let is = |n: &&str| matches!(parttypes::gpt(n), TypeGuess::One(guid) if guid == kind);
    plain(match kind {
        "0x83" => "Linux",
        "0x82" => "Linux swap",
        "0x8e" => "Linux LVM",
        "0x05" | "0x0f" | "0x85" => "Extended",
        "0xef" => "EFI System",
        _ => NAMES.into_iter().find(is).unwrap_or(kind),
    })
}

/// BYTES to three digits or so.
pub(crate) fn size(bytes: u64) -> String {
    // autorewritten
    const UNITS: [(&str, u128); 5] = [
        ("PiB", 1 << 50),
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    // Ten times the most bytes there can be is too much for a u64.
    let bytes = u128::from(bytes);
    let Some((unit, one)) = UNITS.into_iter().find(|(_, one)| bytes >= *one) else {
        return format!("{bytes} bytes");
    };
    let tenths = (bytes * 10 + one / 2) / one;
    match (tenths / 10, tenths % 10) {
        (whole, 0) => format!("{whole} {unit}"),
        (whole, tenth) => format!("{whole}.{tenth} {unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::make::NO_RECORD;
    use super::super::testing::*;
    use super::super::{Edit, Facts, Found, accept};
    use super::*;
    use crate::json::{Obj, parse};
    use std::io::{self, Write};

    /// What PRINT writes.
    fn written(print: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> String {
        let mut out = Vec::new();
        print(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn shown(v: &Value, j: Option<&Judged>) -> String {
        written(|out| text(v, j, out))
    }

    fn of(f: &Facts) -> String {
        shown(&made(f, &[]), None)
    }

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    fn an_open(kind: &str, code: &str, level: &str) -> Value {
        let o = Obj::new().set("kind", kind).set("code", code);
        o.set("level", level).build()
    }

    /// MADE and what else of a judged file is shown.
    fn judged(made: Value, edits: Vec<Edit>) -> Judged {
        Judged {
            made,
            edits,
            token: String::new(),
            accepted: false,
            loads: true,
        }
    }

    /// A BIOS machine with a disk that has large sectors, another of which
    /// nothing is known, and volumes; much of it is guessed.
    fn odd() -> Value {
        // autorewritten
        json(
            r#"{
  "host": {"hostname": "old"},
  "os": {"id": "debian", "version_id": "12"},
  "storage": {
    "disks": [
      {"name": "sda", "size_bytes": 17179869184, "logical_sector_size": 4096,
       "partition_table": {"type": "dos"}, "boot_code": false,
       "partitions": [
         {"name": "sda1", "start_lba": 1, "sectors": 25600, "type": "0x83",
          "content": {"type": "ext4", "uuid": "AAAA-1"}},
         {"name": "sda2", "start_lba": 2, "sectors": 256, "type": "0x82",
          "content": {"type": "swap", "uuid": "AAAA-2"}},
         {"name": "sda3", "start_lba": 3, "sectors": 3, "type": "0x8e",
          "content": {"type": "LVM2_member"}},
         {"name": "sda4", "sectors": 4503599627370497, "content": null}]},
      {"boot_code": null, "size_bytes": -1, "partitions": [{}]}],
    "dm_devices": [
      {"name": "dm-0", "size_bytes": 1024, "dm": {"vg": "g", "lv": "root"},
       "slaves": ["sda3", "sdb1"], "content": {"type": "xfs", "uuid": "BBBB"}},
      {"name": "dm-1"}],
    "fstab": [
      {"file": "/", "resolves_to": "sda1"},
      {"file": "none", "resolves_to": "sda2"},
      {"file": "/srv", "resolves_to": "dm-0"},
      {"file": "/a\\b", "resolves_to": "sda1"},
      {"file": "/not", "resolves_to": "g/root"},
      {"file": "/no", "resolves_to": null}]},
  "mondo": {
    "backup": {"made": "today"},
    "grade": {"text": "Not tested."},
    "open": [
      {"kind": "guess", "level": "differs", "code": "types", "what": "a guess", "why": "why",
       "from": "derived", "source": "df", "change": ["sda1.type=83", 7, "sda2.fs=a b"],
       "paths": ["/storage/disks/0/size_bytes",
                 "/storage/disks/0/partitions/0/start_lba",
                 "/storage/disks/0/partitions/1/sectors",
                 "/storage/disks/0/partitions/1/content/uuid",
                 "/storage/disks/0/partitions/2/type",
                 "/storage/disks/0/partitions/2/content/uuid",
                 "/storage/disks/1/partition_table/type",
                 "/storage/dm_devices/0/content/uuid",
                 "/storage/lvm/volume_groups/0/logical_volumes", 1]},
      {"kind": "possible", "level": "start", "what": "no guess", "risk": "a risk",
       "paths": ["/storage/disks/1/size_bytes"]}],
    "answers": ["sda.id=1", 2],
    "notes": [
      {"text": "One.  Two is so long that a line has no room for it, and it goes on in the next."},
      {}]}
}"#,
        )
    }

    #[test]
    fn the_text_for_the_uefi_machine() {
        // autorewritten
        let want = "\
Backup of ubuntu24-uefi: Ubuntu 24.04.5 LTS, made Tue Dec 22 10:45:58 AM UTC
  2026
Restores of this system from Mondo backups have been tested.
UEFI, GRUB through shim

Disk vda, 16 GiB, GPT
  vda1   763 MiB  EFI System        vfat  /boot/efi
        UUID DF75-11F7
  vda2  15.3 GiB  Linux filesystem  ext4  /
        UUID 29c1c826-d4e3-460d-bc21-c0c1df419ae1

Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in 2 things itself.  Read them before you erase a disk.

If one of these is wrong, the restored system may not start:
  ext4 on vda2: block size 4096, inode size 256, features has_journal ext_attr
    resize_inode dir_index filetype extent 64bit flex_bg sparse_super
    large_file huge_file dir_nlink extra_isize metadata_csum
      why:       Mondo doesn't record which features a file system had.  Nor
                 does it record other settings, such as what the kernel does
                 after an error (`tune2fs -e`): the new file system has the
                 usual ones (from /etc/mke2fs.conf)
      if wrong:  the system doesn't start if its GRUB or its kernel can't read
                 one of them; if the blocks of a file system had another size,
                 its numbers of blocks (all, free, kept for root), the groups
                 of blocks and inodes, the first block and the room to grow
                 were others too
  the firmware's entry Ubuntu for EFI/ubuntu/shimx64.efi
      why:       Mondo doesn't record the firmware's boot entries (worked out
                 from EFI/ubuntu/BOOTX64.CSV)
      if wrong:  the firmware may not find the system by itself, or show it by
                 another name

Notes (5):
  ";
        let got = of(&ubuefi());
        assert!(got.starts_with(want), "{got}");
        assert!(got.lines().all(|l| l.chars().count() <= WIDTH), "{got}");
    }

    /// Only the values that are guesses have their ` ?`, each its own.
    #[test]
    fn the_text_for_an_odd_machine() {
        // autorewritten
        let want = "\
Backup of old: debian 12, made today
Not tested.
BIOS, GRUB

Disk sda, 16 GiB ?, MBR, 4096-byte sectors, starts the machine
  sda1  100 MiB ?  Linux        ext4  /, /a\\\\b  AAAA-1
  sda2    1 MiB ?  Linux swap   swap  -         AAAA-2 ?
  sda3     12 KiB  Linux LVM ?  LVM   -         -
  sda4  16384 PiB  ?            -     -         -

Disk ?, 0 bytes, MBR ?
  ?  0 bytes  ?  -  -  -

Volumes
  g/root    1 KiB ?  on sda3, sdb1  xfs  /srv  BBBB ?
  ?/?     0 bytes ?  on             -    -     -

Given by you:
  sda.id=1

Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in 1 thing itself.  Read it before you erase a disk.

If one of these is wrong, the restored system may not start:
  no guess
      why:
      if wrong:  a risk

These may differ from the old machine:
  a guess
      why:       why (worked out from df)
      if wrong:
      change it: --set sda1.type=83 --set 'sda2.fs=a b' (used now)

Notes (2):
  One.  Two is so long that a line has no room for it, and it goes on in the
    next.

";
        assert_eq!(shown(&odd(), None), want);
    }

    #[test]
    fn a_layout_with_nothing_in_it_is_shown_all_the_same() {
        let want = "Backup of a machine without a name:\nBIOS, GRUB\n";
        assert_eq!(shown(&Value::Null, None), want);
        let empty = r#"{"storage": {"disks": [], "dm_devices": []},
                        "mondo": {"open": [], "answers": [], "notes": []}}"#;
        assert_eq!(shown(&json(empty), None), want);
        let os = r#"{"os": {"id": "arch"}, "mondo": {"backup": {"made": "today"}}}"#;
        let want = "Backup of a machine without a name: arch, made today\nBIOS, GRUB\n";
        assert_eq!(shown(&json(os), None), want);
    }

    /// Without a name for people the first line has the ID and the version, also where the
    /// name's line is empty.
    #[test]
    fn an_empty_name_is_no_name() {
        // autorewritten
        let mut f = deb();
        let first = |f: &Facts| of(f).lines().next().unwrap().to_string();
        assert!(first(&f).starts_with("Backup of deb12: Debian GNU/Linux 12 (bookworm), made"));
        let mut all = Vec::new();
        for name in [None, Some(""), Some("  ")] {
            let os = here(&mut f.os_release);
            os.remove("PRETTY_NAME");
            os.extend(name.map(|n| ("PRETTY_NAME".to_string(), n.to_string())));
            all.push(first(&f));
        }
        let want = "Backup of deb12: debian 12, made Tue Dec 22 06:19:58 AM UTC 2026";
        assert_eq!(all, [want; 3]);
    }

    /// The disks are those of the file; what is open, and so what is a guess,
    /// comes from the layout made again.
    #[test]
    fn a_judged_file_is_shown_with_what_is_open_now() {
        // autorewritten
        let file = json(
            r#"{"storage": {"disks": [{"name": "file"}]},
                "mondo": {"grade": {"text": "old grade"}, "answers": ["old"], "notes": [{}],
                          "open": [{"kind": "guess", "what": "old"}]}}"#,
        );
        let made = json(
            r#"{"storage": {"disks": [{"name": "made"}]},
                "mondo": {"grade": {"text": "new grade"}, "answers": ["new"],
                          "open": [{"kind": "guess", "what": "new",
                                    "paths": ["/storage/disks/0/size_bytes"]}]}}"#,
        );
        let edits = vec![
            Edit {
                path: "/a".into(),
                made: None,
                file: Some(json(r#"{"k": [1, "x"]}"#)),
            },
            Edit {
                path: "/b".into(),
                made: Some(Value::Null),
                file: None,
            },
        ];
        let above = "\
Backup of a machine without a name:
new grade
BIOS, GRUB

Disk file, 0 bytes ?, MBR

Given by you:
  new
";
        let changed = "
Changed in the file (2):
! /a: {\"k\":[1,\"x\"]}, made as nothing
! /b: nothing, made as null
";
        let below = "
Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in 1 thing itself.  Read it before you erase a disk.

If one of these is wrong, the restore can stop halfway, with the disks already
erased:
  new
      why:       (from )
      if wrong:
";
        let got = shown(&file, Some(&judged(made.clone(), edits)));
        assert_eq!(got, format!("{above}{changed}{below}"));
        let got = shown(&file, Some(&judged(made, vec![])));
        assert_eq!(got, format!("{above}{below}"));
    }

    #[test]
    fn edits_and_answers_are_shown() {
        // autorewritten
        let f = deb();
        let mut file = made(&f, &["vda.id=11223344"]);
        set(&mut file, "/host/hostname", "x");
        let j = accept::judge(&file, &f).unwrap();
        let got = shown(&file, Some(&j));
        assert!(
            got.contains("\nGiven by you:\n  vda.id=11223344\n"),
            "{got}"
        );
        assert!(
            got.contains(
                "\nChanged in the file (1):\n! /host/hostname: \"x\", made as \"deb12\"\n"
            ),
            "{got}"
        );
        assert!(got.contains("\n  vda.id is 11223344, as you say"), "{got}");
        assert!(
            // Of an answer the backup's own is offered.
            got.contains("\n      change it: --set vda.id=6fbfc5db\n"),
            "{got}"
        );
        // Accepted it is shown as before: it is as true as it was.
        let file = accept::accept(&file, &j, "2026-12-22T12:30:00Z");
        let j = accept::judge(&file, &f).unwrap();
        assert_eq!(shown(&file, Some(&j)), got);
    }

    #[test]
    fn volumes_and_guesses_are_marked() {
        // autorewritten
        let got = of(&rlvm());
        assert!(
            got.contains("\nVolumes\n  rl_rocky10-lvm/root  13.4 GiB  on vda3  xfs   /\n"),
            "{got}"
        );
        assert!(!got.contains(" ?"), "{got}");
        let got = of(&no_log(deb()));
        assert!(got.contains("Disk vda, 16 GiB ?, MBR ?"), "{got}");
        assert!(got.contains("vda1   976 MiB ?  Linux ?"), "{got}");
    }

    /// One of each level, in no order; `disk_id` where a PARTUUID is made of it.
    #[test]
    fn the_levels_have_their_headings_in_their_order() {
        // autorewritten
        let mut f = no_log(deb());
        f.mbr = Found::Absent;
        let v = made(&f, &["vda.table=dos"]);
        let got = shown(&v, None);
        let places: Vec<usize> = [
            "If one of these is wrong, the restore can stop halfway, with the disks already\n\
             erased:\n",
            "If one of these is wrong, the restored system may not start:\n",
            "These will be gone or unprotected after the restore:\n",
            "These may differ from the old machine:\n",
        ]
        .iter()
        .map(|h| {
            got.find(&format!("\n\n{h}  "))
                .unwrap_or_else(|| panic!("{h}: {got}"))
        })
        .collect();
        assert!(places.is_sorted(), "{got}");
        assert!(!got.contains("--hash"), "{got}");
        let n = v.arr_at(&["mondo", "open"]).iter();
        let n = n.filter(|o| o.get_str("kind") == Some("guess")).count();
        // Once for all of them that there is no log.
        assert_eq!(
            got.matches("Mondo's log is missing or can't be used.")
                .count(),
            1
        );
        assert_eq!(
            got.matches("\n      why:       only Mondo's log has it (")
                .count(),
            6,
            "{got}"
        );
        assert!(got.contains(&format!(
            "\nbko-mondo filled in {n} things itself.  Read them "
        )));
        // A level without entries isn't shown.
        let got = of(&deb());
        assert_eq!(got.matches("If one of these is wrong").count(), 1, "{got}");
        assert!(
            got.contains("filled in 1 thing itself.  Read it before"),
            "{got}"
        );
        assert!(!got.contains("These may differ"), "{got}");
    }

    /// It must not look harmless.
    #[test]
    fn an_unknown_level_is_the_worst() {
        for level in Level::ALL {
            assert_eq!(level_of(&an_open("", "", level.name())), level);
        }
        for o in [r#"{"level": "Loss"}"#, r#"{"level": 2}"#, "{}"] {
            assert_eq!(level_of(&json(o)), Level::Stop);
        }
    }

    #[test]
    fn the_introduction_counts_what_will_be_gone_too() {
        // autorewritten
        let guess = || an_open("guess", "", "start");
        let gone = || an_open("left_out", "", "loss");
        // Without it the system won't start.
        let part = || an_open("left_out", "part_saved", "start");
        let other = || an_open("left_out", "", "start");
        let untested = || an_open("unproven", "", "loss");
        let read = "Read this before you erase a disk.";
        let filled = "Mondo didn't record everything that is needed to make this machine again.  \
                      bko-mondo filled in";
        for (open, want) in [
            (vec![], read.to_string()),
            (vec![other(), untested()], read.into()),
            (vec![gone()], format!("1 thing will be missing.  {read}")),
            (vec![part()], format!("1 thing will be missing.  {read}")),
            (
                vec![gone(), part()],
                format!("2 things will be missing.  {read}"),
            ),
            (
                vec![guess()],
                format!("{filled} 1 thing itself.  Read it before you erase a disk."),
            ),
            (
                // A guess that is wrong may lose something, but it isn't gone.
                vec![guess(), an_open("guess", "", "loss")],
                format!("{filled} 2 things itself.  Read them before you erase a disk."),
            ),
            (
                vec![guess(), other(), gone()],
                format!(
                    "{filled} 1 thing itself, and 1 thing will be missing.  Read them before you \
                     erase a disk."
                ),
            ),
            (
                vec![guess(), gone(), guess(), gone()],
                format!(
                    "{filled} 2 things itself, and 2 things will be missing.  Read them before \
                     you erase a disk."
                ),
            ),
        ] {
            assert_eq!(intro(&open), want);
        }
    }

    #[test]
    fn a_point_says_where_its_value_is_from() {
        // autorewritten
        let why = |kind: &str, from: &str, source: &str| {
            let o = Obj::new().set("kind", kind).set("why", "why");
            let o = o.set("from", from).set("source", source).build();
            let got = written(|out| point(&o, out));
            let why = got.lines().nth(1).unwrap();
            why.strip_prefix("      why:       ").unwrap().to_string()
        };
        assert_eq!(why("guess", "file", "fstab"), "why (from fstab)");
        assert_eq!(why("guess", "derived", "df"), "why (worked out from df)");
        assert_eq!(why("guess", "default", "mkfs"), "why (by default: mkfs)");
        for from in ["file", "derived", "default"] {
            assert_eq!(why("guess", from, MADE_UP), "why (made up)");
            assert_eq!(why("guess", from, NO_RECORD), "why");
            // These have no value.
            assert_eq!(why("unproven", from, "df"), "why");
            assert_eq!(why("possible", from, MADE_UP), "why");
        }
        assert_eq!(why("guess", "user", "you"), "why");
        assert_eq!(why("guess", "user", MADE_UP), "why");
    }

    /// A name with its value is one word, whatever its length.
    #[test]
    fn an_answer_is_not_broken() {
        // autorewritten
        let answers: Vec<Value> = (1..9)
            .map(|n| format!("vda{n}.sectors=2755174{n}").as_str().into())
            .collect();
        let o = Obj::new()
            .set("code", "starts")
            .set("from", "derived")
            .set("source", MADE_UP)
            .set("why", "why")
            .set("change", Value::Arr(answers));
        let mut out = Vec::new();
        point(&o.build(), &mut out).unwrap();
        let got = String::from_utf8(out).unwrap();
        assert!(got.contains("\n      why:       why (made up)\n"), "{got}");
        let change = got.split_once("change it: ").unwrap().1;
        assert!(change.trim_end().ends_with("(used now)"), "{got}");
        assert!(change.lines().all(|l| !l.ends_with("--set")), "{got}");
        assert!(got.lines().all(|l| l.chars().count() <= WIDTH), "{got}");
    }

    #[test]
    fn only_some_answers_are_used_now() {
        // autorewritten
        let change = |code: &str| {
            let o = Obj::new().set("code", code);
            let o = o.set("change", vec!["a=b c", "d=e"]).build();
            let got = written(|out| point(&o, out));
            got.lines().nth(3).unwrap().to_string()
        };
        let all = "      change it: --set 'a=b c' --set d=e";
        for code in USED {
            assert_eq!(change(code), format!("{all} (used now)"));
        }
        assert_eq!(change("disk_left_out"), all);
        let want = [
            "disk_id",
            "disk_size",
            "starts",
            "types",
            "fs_uuid",
            "lvm_layout",
        ];
        assert_eq!(USED, want);
    }

    #[test]
    fn a_word_is_quoted_where_a_shell_would_read_more_into_it() {
        // autorewritten
        for (text, want) in [
            ("vda1.type=83", "vda1.type=83"),
            ("aZ09/._-+=:,@%", "aZ09/._-+=:,@%"),
            ("", "''"),
            ("a b", "'a b'"),
            ("$x", "'$x'"),
            ("~", "'~'"),
            ("\u{e9}", "'\u{e9}'"),
            ("it's", r"'it'\''s'"),
        ] {
            assert_eq!(word(text), want);
        }
    }

    /// Of any kind, and without what can't be changed any more.
    #[test]
    fn afterwards_the_points_have_only_what_and_risk() {
        // autorewritten
        let points = [
            json(
                r#"{"kind": "left_out", "what": "a", "why": "why", "change": ["c"],
                    "risk": "it is gone, and so is all that was made of it by those who used it"}"#,
            ),
            json("{}"),
        ];
        let want = "  a
      if wrong:  it is gone, and so is all that was made of it by those who
                 used it

      if wrong:
";
        assert_eq!(written(|out| afterwards(&points, out)), want);
        assert_eq!(written(|out| afterwards(&[], out)), "");
    }

    #[test]
    fn a_line_is_broken_where_it_would_be_too_long() {
        // autorewritten
        let wrapped = |text: &str| written(|out| wrap(out, "1: ", "  ", text));
        // Two spaces after a sentence stay, but none at the ends of a line.
        assert_eq!(wrapped("One.  Two  three"), "1: One.  Two  three\n");
        assert_eq!(wrapped("  a  "), "1: a\n");
        assert_eq!(wrapped(""), "1:\n");
        // Characters count, not bytes, and all the spaces too.
        let long = "\u{e9}".repeat(WIDTH - 6);
        let fits = format!("{long}  \u{e9}");
        assert_eq!(wrapped(&fits), format!("1: {fits}\n"));
        assert_eq!(
            wrapped(&format!("{long}  bc")),
            format!("1: {long}\n  bc\n")
        );
        assert_eq!(wrapped(&format!("{long}   b")), format!("1: {long}\n  b\n"));
        // What stands before the later lines counts for them.
        let long = "x".repeat(WIDTH - 4);
        assert_eq!(
            wrapped(&format!("a {long} b {long} cd")),
            format!("1: a\n  {long} b\n  {long}\n  cd\n")
        );
        // A word is never broken, however long, nor at other white space.
        let long = "x\u{a0}\u{3000}y".repeat(WIDTH);
        assert_eq!(wrapped(&format!("{long} b")), format!("1: {long}\n  b\n"));
    }

    #[test]
    fn the_uuids_are_in_the_rows_where_there_is_room() {
        // autorewritten
        let row = |uuid: &str| ["vda1", "1 GiB", "Linux", "vfat", "/boot", uuid].map(Into::into);
        let table = |uuid: &str| {
            let mut out = Vec::new();
            table_of(&[row(uuid)], &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let line = "  vda1  1 GiB  Linux  vfat  /boot";
        assert_eq!(table("DF75-11F7"), format!("{line}  DF75-11F7\n"));
        assert_eq!(table("-"), format!("{line}  -\n"));
        let long = "x".repeat(43);
        assert_eq!(table(&long), format!("{line}  {long}\n"));
        let long = "x".repeat(44);
        assert_eq!(table(&long), format!("{line}\n        UUID {long}\n"));
    }

    /// The UUIDs of a table are all in their rows or all below them.
    #[test]
    fn the_columns_of_a_table_stand_under_each_other() {
        // autorewritten
        let long = "x".repeat(60);
        let table = |uuid: &str| {
            let rows = [
                ["a", "10 GiB", "\u{e9}\u{e9}\u{e9}", "ext4", "/", uuid],
                ["bcd", "1 GiB", "Linux", "-", "/boot", "-"],
                ["e", "2 GiB", "-", "-", "-", ""],
            ];
            written(|out| table_of(&rows.map(|r| r.map(Into::into)), out))
        };
        let want = "  a    10 GiB  \u{e9}\u{e9}\u{e9}    ext4  /      1
  bcd   1 GiB  Linux  -     /boot  -
  e     2 GiB  -      -     -
";
        assert_eq!(table("1"), want);
        let want = format!(
            "  a    10 GiB  \u{e9}\u{e9}\u{e9}    ext4  /
       UUID {long}
  bcd   1 GiB  Linux  -     /boot
  e     2 GiB  -      -     -
       UUID \n"
        );
        assert_eq!(table(&long), want);
        assert_eq!(written(|out| table_of(&[], out)), "");
    }

    #[test]
    fn nothing_from_a_file_can_forge_a_line() {
        // autorewritten
        /// All texts in V but the keys.
        fn texts(v: &mut Value) -> Vec<&mut String> {
            match v {
                Value::Str(s) => vec![s],
                Value::Arr(all) => all.iter_mut().flat_map(texts).collect(),
                Value::Obj(all) => all.iter_mut().flat_map(|(_, v)| texts(v)).collect(),
                _ => vec![],
            }
        }
        let forge = |v: &mut Value, n: usize| match texts(v).into_iter().nth(n) {
            Some(text) => {
                text.push_str("\nforged\u{1b}\u{200b}");
                true
            }
            None => false,
        };
        let harmless = |got: &str| {
            let forged = got.contains(['\u{1b}', '\u{200b}']) || got.contains("\nforged");
            assert!(!forged, "{got}");
        };
        let mut n = 0;
        let mut v = odd();
        while forge(&mut v, n) {
            harmless(&shown(&v, None));
            harmless(&written(|out| {
                afterwards(v.arr_at(&["mondo", "open"]), out)
            }));
            v = odd();
            n += 1;
        }
        assert!(n > 50, "{n}");

        let mut v = made(&deb(), &[]);
        set(&mut v, "/host/hostname", "a\nforged");
        set(&mut v, "/mondo/backup/system", "\u{1b}[2J");
        set(&mut v, "/mondo/notes/0/text", "b\nforged\u{1b}\u{200b}");
        set(&mut v, "/storage/fstab/1/file", "/boot\nforged");
        let bad = || Some("\nforged\u{1b}\u{200b}".into());
        let edit = Edit {
            path: "/a\nforged".into(),
            made: bad(),
            file: bad(),
        };
        harmless(&shown(&v, Some(&judged(v.clone(), vec![edit]))));
    }

    /// What was printed before a write that fails is there, and nothing after it.
    #[test]
    fn a_writer_that_fails_ends_it() {
        // autorewritten
        struct Full {
            room: usize,
            got: Vec<u8>,
        }
        impl Write for Full {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let n = bytes.len().min(self.room - self.got.len());
                if n == 0 && !bytes.is_empty() {
                    return Err(io::Error::other("full"));
                }
                self.got.extend(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let v = odd();
        let points = v.arr_at(&["mondo", "open"]);
        let page = |out: &mut dyn Write| {
            text(&v, None, out)?;
            afterwards(points, out)
        };
        let whole = written(page);
        for room in 0..whole.len() {
            let mut out = Full {
                room,
                got: Vec::new(),
            };
            assert_eq!(page(&mut out).unwrap_err().to_string(), "full");
            assert_eq!(out.got, &whole.as_bytes()[..room]);
        }
    }

    #[test]
    fn the_usual_types_have_fdisks_names() {
        // autorewritten
        for (kind, want) in [
            ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "EFI System"),
            ("21686148-6449-6e6f-744e-656564454649", "BIOS boot"),
            ("9e1a2d38-c612-4316-aa26-8b49521e5a8b", "PowerPC PReP boot"),
            ("0fc63daf-8483-4772-8e79-3d69d8477de4", "Linux filesystem"),
            ("0657fd6d-a4ab-43c4-84e5-0933c84b4f4f", "Linux swap"),
            ("e6d6d379-f507-44c2-a23c-238f2a3df928", "Linux LVM"),
            (
                "bc13c2ff-59e6-4262-a352-b275fd6f7172",
                "Linux extended boot",
            ),
            ("e3c9e316-0b5c-4db8-817d-f92df00215ae", "Microsoft reserved"),
            (
                "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                "Microsoft basic data",
            ),
            ("0x83", "Linux"),
            ("0x82", "Linux swap"),
            ("0x8e", "Linux LVM"),
            ("0x05", "Extended"),
            ("0x0f", "Extended"),
            ("0x85", "Extended"),
            ("0xef", "EFI System"),
        ] {
            assert_eq!(type_name(kind), want);
        }
        // fdisk has a name for the first, but it isn't usual.
        for kind in ["933ac7e1-2eb4-4f13-b844-0e14e2aef915", "0x5", "0x07", "?"] {
            assert_eq!(type_name(kind), kind);
        }
        assert_eq!(type_name("a\nb"), "a?b");
    }

    #[test]
    fn sizes_have_three_digits_or_so() {
        // autorewritten
        for (bytes, want) in [
            (0, "0 bytes"),
            (512, "512 bytes"),
            (1023, "1023 bytes"),
            (1024, "1 KiB"),
            // Half a tenth is rounded up.
            (1075, "1 KiB"),
            (1076, "1.1 KiB"),
            // The unit is that of the bytes, not of what they are rounded to.
            ((1 << 20) - 1, "1024 KiB"),
            (1 << 20, "1 MiB"),
            (800_063_488, "763 MiB"),
            (16_377_708_544, "15.3 GiB"),
            (17_179_869_184, "16 GiB"),
            (3 << 39, "1.5 TiB"),
            (1 << 50, "1 PiB"),
            (u64::MAX, "16384 PiB"),
        ] {
            assert_eq!(size(bytes), want);
        }
    }
}
