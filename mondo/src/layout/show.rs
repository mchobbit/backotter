//! The layout as text for the user.

use super::Level;
use super::accept::Judged;
use super::parttypes::{self, TypeGuess};
use crate::entry::show;
use crate::json::Value;
use crate::render::plain;
use std::collections::BTreeSet;
use std::io::{self, Write};

/// Where a line of an open point is broken.
const WIDTH: usize = 78;

/// LAYOUT, its open points and notes; with JUDGED the edits too, and the open
/// points are those of the layout made again.
///
/// # Errors
///
/// OUT can't be written.
pub fn text(layout: &Value, judged: Option<&Judged>, out: &mut dyn Write) -> io::Result<()> {
    let said = judged.map_or(layout, |j| &j.made);
    let open = said.arr_at(&["mondo", "open"]);
    let guessed: BTreeSet<&str> = open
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

    let answers = said.arr_at(&["mondo", "answers"]);
    if !answers.is_empty() {
        writeln!(out, "\nGiven by you:")?;
        for a in answers.iter().filter_map(Value::as_str) {
            writeln!(out, "  {}", plain(a))?;
        }
    }
    if let Some(j) = judged.filter(|j| !j.edits.is_empty()) {
        writeln!(out, "\nChanged in the file ({}):", j.edits.len())?;
        for e in &j.edits {
            let side = |v: Option<&Value>| match v {
                Some(v) => plain(&v.compact()),
                None => "nothing".into(),
            };
            let (made, file) = (side(e.made.as_ref()), side(e.file.as_ref()));
            writeln!(out, "! {}: {file}, made as {made}", plain(&e.path))?;
        }
    }
    if !open.is_empty() {
        writeln!(out, "\n{}", intro(open))?;
    }
    for level in Level::ALL {
        let mut of_it = open.iter().filter(|o| level_of(o) == level).peekable();
        if of_it.peek().is_some() {
            writeln!(out)?;
            // As it is, however long: it is what is looked for.
            writeln!(out, "{}", level.heading())?;
        }
        for o in of_it {
            point(o, out)?;
        }
    }
    let notes = said.arr_at(&["mondo", "notes"]);
    if !notes.is_empty() {
        writeln!(out, "\nNotes ({}):", notes.len())?;
        for n in notes {
            wrap(out, "  ", "    ", &plain(n.get_str("text").unwrap_or("")))?;
        }
    }
    Ok(())
}

/// What stands above the OPEN points, once.
fn intro(open: &[Value]) -> String {
    let guess = |o: &&Value| o.get_str("kind") == Some("guess");
    let (n, them) = match open.iter().filter(guess).count() {
        // What is lost, or was never tested, is nothing that was filled in.
        0 => return "Read this before you erase a disk.".into(),
        1 => ("1 thing".into(), "it"),
        n => (format!("{n} things"), "them"),
    };
    format!(
        "Mondo didn't record everything that is needed to make this machine again.\n\
         bko-mondo filled in {n} itself.  Read {them} before you erase a disk."
    )
}

/// The level of the open point O; without one that is known it is the worst.
pub(super) fn level_of(o: &Value) -> Level {
    let name = o.get_str("level");
    let found = Level::ALL.into_iter().find(|l| Some(l.name()) == name);
    found.unwrap_or(Level::Stop)
}

fn point(o: &Value, out: &mut dyn Write) -> io::Result<()> {
    let get = |k| plain(o.get_str(k).unwrap_or(""));
    wrap(out, "  ", "    ", &get("what"))?;
    let (from, source, why) = (get("from"), get("source"), get("why"));
    let from = match from.as_str() {
        _ if o.get_str("kind") == Some("unproven") => String::new(),
        "user" => String::new(),
        "derived" => format!(" (worked out from {source})"),
        "default" => format!(" (by default: {source})"),
        _ => format!(" (from {source})"),
    };
    let rest = " ".repeat(17);
    wrap(out, "      why:       ", &rest, &format!("{why}{from}"))?;
    wrap(out, "      if wrong:  ", &rest, &get("risk"))?;
    let change = o.arr_at(&["change"]).iter().filter_map(Value::as_str);
    let change: Vec<String> = change
        .map(|c| format!("--set {}", word(&plain(c))))
        .collect();
    if change.is_empty() {
        return Ok(());
    }
    wrap(out, "      change it: ", &rest, &change.join(" "))
}

/// TEXT as one word for a shell, where a name in it has a space.
pub(super) fn word(text: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"/._-+=:,@%".contains(&b);
    if !text.is_empty() && text.bytes().all(safe) {
        text.into()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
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
        let get = |k| plain(o.get_str(k).unwrap_or(""));
        wrap(out, "  ", "    ", &get("what"))?;
        wrap(out, "      if wrong:  ", &" ".repeat(17), &get("risk"))?;
    }
    Ok(())
}

/// TEXT in lines of `WIDTH`, the first after FIRST and the others after REST.
fn wrap(out: &mut dyn Write, first: &str, rest: &str, text: &str) -> io::Result<()> {
    let mut line = first.to_string();
    // The spaces before the next word: two after a sentence.
    let (mut empty, mut gap) = (true, 0);
    for word in text.split(' ') {
        if word.is_empty() {
            gap += 1;
            continue;
        }
        if !empty && line.chars().count() + 1 + gap + word.chars().count() > WIDTH {
            writeln!(out, "{}", line.trim_end())?;
            line = rest.into();
            empty = true;
        }
        if !empty {
            line.push_str(&" ".repeat(1 + gap));
        }
        line.push_str(word);
        (empty, gap) = (false, 0);
    }
    writeln!(out, "{}", line.trim_end())
}

struct Page<'a> {
    layout: &'a Value,
    /// How well restores of this system are tested.
    grade: Option<&'a str>,
    guessed: BTreeSet<&'a str>,
}

impl Page<'_> {
    /// ` ?` for a value that is a guess.
    fn mark(&self, paths: &[String]) -> &'static str {
        let any = paths.iter().any(|p| self.guessed.contains(p.as_str()));
        if any { " ?" } else { "" }
    }

    fn head(&self, out: &mut dyn Write) -> io::Result<()> {
        let l = self.layout;
        let get = |path: &[&str]| l.str_at(path).map(plain);
        let host = get(&["host", "hostname"]).unwrap_or_else(|| "a machine without a name".into());
        let os = || {
            let (id, version) = (get(&["os", "id"]), get(&["os", "version_id"]));
            format!("{} {}", id.unwrap_or_default(), version.unwrap_or_default())
        };
        let os = get(&["mondo", "backup", "system"]).unwrap_or_else(os);
        write!(out, "Backup of {host}: {}", os.trim_end())?;
        if let Some(made) = get(&["mondo", "backup", "made"]) {
            write!(out, ", made {made}")?;
        }
        writeln!(out)?;
        if let Some(grade) = self.grade {
            writeln!(out, "{}", plain(grade))?;
        }
        let uefi = l.str_at(&["firmware", "mode"]) == Some("uefi");
        let shim = l.bool_at(&["boot", "loader", "via_shim"]) == Some(true);
        let mode = if uefi { "UEFI" } else { "BIOS" };
        let how = if shim { "GRUB through shim" } else { "GRUB" };
        writeln!(out, "{mode}, {how}")
    }

    fn disks(&self, out: &mut dyn Write) -> io::Result<()> {
        for (i, d) in self.layout.arr_at(&["storage", "disks"]).iter().enumerate() {
            let at = format!("/storage/disks/{i}");
            let sector = d.get_u64("logical_sector_size").unwrap_or(512);
            let gpt = d.str_at(&["partition_table", "type"]) == Some("gpt");
            let size = size(d.get_u64("size_bytes").unwrap_or(0));
            let of_size = self.mark(&[format!("{at}/size_bytes")]);
            let table = if gpt { "GPT" } else { "MBR" };
            let of_table = self.mark(&[format!("{at}/partition_table/type")]);
            let mut more = String::new();
            if sector != 512 {
                more = format!(", {sector}-byte sectors");
            }
            let boot = d.get("boot_code").is_some_and(|b| !b.is_null());
            if boot {
                more.push_str(", starts the machine");
            }
            let name = plain(d.get_str("name").unwrap_or("?"));
            writeln!(
                out,
                "\nDisk {name}, {size}{of_size}, {table}{of_table}{more}"
            )?;
            let mut rows = Vec::new();
            for (j, p) in d.arr_at(&["partitions"]).iter().enumerate() {
                let at = format!("{at}/partitions/{j}");
                let bytes = p.get_u64("sectors").unwrap_or(0).saturating_mul(sector);
                let places = [format!("{at}/start_lba"), format!("{at}/sectors")];
                let kind = p.get_str("type").unwrap_or("?");
                let of_kind = self.mark(&[format!("{at}/type")]);
                rows.push(self.row(p, &at, bytes, self.mark(&places), |_| {
                    format!("{}{of_kind}", type_name(kind))
                }));
            }
            table_of(&rows, out)?;
        }
        Ok(())
    }

    fn volumes(&self, out: &mut dyn Write) -> io::Result<()> {
        let all = self.layout.arr_at(&["storage", "dm_devices"]);
        if all.is_empty() {
            return Ok(());
        }
        writeln!(out, "\nVolumes")?;
        let mut rows = Vec::new();
        for (k, d) in all.iter().enumerate() {
            let at = format!("/storage/dm_devices/{k}");
            let bytes = d.get_u64("size_bytes").unwrap_or(0);
            let guess = self.guessed.iter().any(|g| g.ends_with("/logical_volumes"));
            let mark = if guess { " ?" } else { "" };
            let mut row = self.row(d, &at, bytes, mark, |d| {
                let on = d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
                format!("on {}", plain(&on.collect::<Vec<_>>().join(", ")))
            });
            let of = |key| d.str_at(&["dm", key]).unwrap_or("?");
            row[0] = plain(&format!("{}/{}", of("vg"), of("lv")));
            rows.push(row);
        }
        table_of(&rows, out)
    }

    /// Name, size, type, file system, mount point, UUID.
    fn row(
        &self,
        d: &Value,
        at: &str,
        bytes: u64,
        mark: &str,
        kind: impl Fn(&Value) -> String,
    ) -> [String; 6] {
        let name = d.get_str("name").unwrap_or("?");
        let content = d.get("content").filter(|c| !c.is_null());
        let get = |key| content.and_then(|c| c.get_str(key)).map(plain);
        let lines = self.layout.arr_at(&["storage", "fstab"]).iter();
        let files = lines.filter(|l| l.get_str("resolves_to") == Some(name));
        let files = files
            .filter_map(|l| l.get_str("file"))
            .filter(|f| f.starts_with('/'));
        let files: Vec<String> = files.map(|f| show(f.as_bytes())).collect();
        let of_uuid = self.mark(&[format!("{at}/content/uuid")]);
        let fs = match get("type").as_deref() {
            Some("LVM2_member") => "LVM".into(),
            Some(t) => t.to_string(),
            None => "-".into(),
        };
        let files = if files.is_empty() {
            "-".into()
        } else {
            files.join(", ")
        };
        [
            plain(name),
            format!("{}{mark}", size(bytes)),
            kind(d),
            fs,
            files,
            get("uuid").map_or_else(|| "-".into(), |u| format!("{u}{of_uuid}")),
        ]
    }
}

/// ROWS with their columns under each other, the sizes to the right.
fn table_of(rows: &[[String; 6]], out: &mut dyn Write) -> io::Result<()> {
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let w: [usize; 6] = std::array::from_fn(width);
    for [name, size, kind, fs, file, uuid] in rows {
        let line = format!(
            "  {name:<a$}  {size:>b$}  {kind:<c$}  {fs:<d$}  {file:<e$}  {uuid}",
            a = w[0],
            b = w[1],
            c = w[2],
            d = w[3],
            e = w[4],
        );
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

/// fdisk's name of the types that are usual; else the type itself.
pub(super) fn type_name(kind: &str) -> String {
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
    let is = |n: &&str| matches!(parttypes::gpt(n), TypeGuess::One(g) if g == kind);
    if let Some(n) = NAMES.into_iter().find(is) {
        return n.into();
    }
    match kind {
        "0x83" => "Linux".into(),
        "0x82" => "Linux swap".into(),
        "0x8e" => "Linux LVM".into(),
        "0x05" | "0x0f" | "0x85" => "Extended".into(),
        "0xef" => "EFI System".into(),
        k => plain(k),
    }
}

/// BYTES to three digits or so.
pub(super) fn size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 5] = [
        ("PiB", 1 << 50),
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    let Some((unit, one)) = UNITS.into_iter().find(|(_, n)| bytes >= *n) else {
        return format!("{bytes} bytes");
    };
    let tenths = (u128::from(bytes) * 10 + u128::from(one) / 2) / u128::from(one);
    if tenths % 10 == 0 {
        format!("{} {unit}", tenths / 10)
    } else {
        format!("{}.{} {unit}", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Facts, accept};
    use super::*;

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
Backup of ubuntu24-uefi: Ubuntu 24.04.5 LTS, made Tue Dec 22 10:45:58 AM UTC 2026
Restores of this system from Mondo backups have been tested.
UEFI, GRUB through shim

Disk vda, 16 GiB, GPT
  vda1   763 MiB  EFI System        vfat  /boot/efi  DF75-11F7
  vda2  15.3 GiB  Linux filesystem  ext4  /          29c1c826-d4e3-460d-bc21-c0c1df419ae1

Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in 2 things itself.  Read them before you erase a disk.

If one of these is wrong, the restored system may not start:
  ext4 on vda2: block size 4096, inode size 256, features has_journal ext_attr
    resize_inode dir_index filetype extent 64bit flex_bg sparse_super
    large_file huge_file dir_nlink extra_isize metadata_csum
      why:       Mondo doesn't record which features a file system had (from
                 /etc/mke2fs.conf)
      if wrong:  the system doesn't start if its GRUB or its kernel can't read
                 one of them
  the firmware's entry Ubuntu for EFI/ubuntu/shimx64.efi
      why:       Mondo doesn't record the firmware's boot entries (worked out
                 from EFI/ubuntu/BOOTX64.CSV)
      if wrong:  the firmware may not find the system by itself, or show it by
                 another name

Notes (4):
  ";
        let got = of(&ubuefi());
        assert!(got.starts_with(want), "{got}");
        assert!(got.lines().all(|l| l.chars().count() <= 100), "{got}");
    }

    #[test]
    fn volumes_and_guesses_are_marked() {
        let got = of(&rlvm());
        assert!(
            got.contains("\nVolumes\n  rl_rocky10-lvm/root  13.4 GiB  on vda3"),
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
            "If one of these is wrong, the restore can stop halfway, with the disks already \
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
