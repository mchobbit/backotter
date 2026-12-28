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
    use super::super::testing::*;
    use super::super::{Facts, accept};
    use super::*;
    use crate::json::Obj;

    fn shown(v: &Value, j: Option<&Judged>) -> String {
        let mut out = Vec::new();
        text(v, j, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn of(f: &Facts) -> String {
        shown(&made(f, &[]), None)
    }

    #[test]
    fn the_text_for_the_uefi_machine() {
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

    /// Without a name for people the first line has the ID and the version, also where the
    /// name's line is empty.
    #[test]
    fn an_empty_name_is_no_name() {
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

    #[test]
    fn the_uuids_are_in_the_rows_where_there_is_room() {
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

    #[test]
    fn the_introduction_counts_what_will_be_gone_too() {
        let point = |kind: &str, level: &str| Obj::new().set("kind", kind).set("level", level);
        let guess = || point("guess", "start").build();
        let gone = || point("left_out", "loss").build();
        let other = || point("left_out", "start").build();
        let part = || point("left_out", "start").set("code", "part_saved").build();
        let one = "Mondo didn't record everything that is needed to make this machine again.  \
                   bko-mondo filled in ";
        for (open, want) in [
            (vec![other()], "Read this before you erase a disk.".into()),
            (
                vec![gone()],
                "1 thing will be missing.  Read this before you erase a disk.".into(),
            ),
            (
                vec![part()],
                "1 thing will be missing.  Read this before you erase a disk.".into(),
            ),
            (
                vec![guess()],
                format!("{one}1 thing itself.  Read it before you erase a disk."),
            ),
            (
                vec![guess(), other(), gone()],
                format!(
                    "{one}1 thing itself, and 1 thing will be missing.  Read them before you \
                     erase a disk."
                ),
            ),
            (
                vec![guess(), gone(), guess(), gone()],
                format!(
                    "{one}2 things itself, and 2 things will be missing.  Read them before you \
                     erase a disk."
                ),
            ),
        ] {
            assert_eq!(intro(&open), want);
        }
    }

    /// A name with its value is one word, whatever its length.
    #[test]
    fn an_answer_is_not_broken() {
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
    fn volumes_and_guesses_are_marked() {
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

    #[test]
    fn edits_and_answers_are_shown() {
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

    /// One of each level, in no order; `disk_id` where a PARTUUID is made of it.
    #[test]
    fn the_levels_have_their_headings_in_their_order() {
        let mut f = no_log(deb());
        f.mbr = super::super::Found::Absent;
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

    #[test]
    fn two_spaces_after_a_sentence_stay() {
        let mut out = Vec::new();
        wrap(&mut out, "  ", "    ", "One.  Two  three").unwrap();
        assert_eq!(out, b"  One.  Two  three\n");
    }

    #[test]
    fn nothing_from_a_file_can_forge_a_line() {
        let mut v = made(&deb(), &[]);
        set(&mut v, "/host/hostname", "a\nWritten");
        set(&mut v, "/mondo/backup/system", "\u{1b}[2J");
        set(&mut v, "/mondo/notes/0/text", "b\nc\u{1b}");
        set(&mut v, "/storage/fstab/1/file", "/boot\nx");
        let got = shown(&v, None);
        assert!(
            !got.contains('\u{1b}') && !got.contains("\nWritten"),
            "{got}"
        );
        assert!(!got.contains("\nc") && !got.contains("\nx"), "{got}");
    }

    #[test]
    fn sizes_have_three_digits_or_so() {
        for (bytes, want) in [
            (0, "0 bytes"),
            (512, "512 bytes"),
            (1 << 20, "1 MiB"),
            (800_063_488, "763 MiB"),
            (16_377_708_544, "15.3 GiB"),
            (17_179_869_184, "16 GiB"),
            (u64::MAX, "16384 PiB"),
        ] {
            assert_eq!(size(bytes), want);
        }
    }

    #[test]
    fn a_layout_with_nothing_in_it_is_shown_all_the_same() {
        assert!(!shown(&Value::Null, None).is_empty());
    }
}
