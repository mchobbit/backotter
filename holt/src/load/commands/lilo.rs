//! LILO and ELILO.

use super::Builder;
use super::cmd::{Cmd, safe_target_subpath};
use super::efientries::efi_dedupe;
use super::slackware::{kernel_dev_path, md_name};
use crate::boot::{LILO_CONF, LiloItem, lilo_get};
use crate::json::Value;
use crate::load::shell_quote;

/// The name of the lilo.conf copy `lilo_cmds` runs lilo on: the config's
/// own name with this added, beside it.
const LILO_COPY_SUFFIX: &str = ".bko-holt";

/// lilo 24.2's longest kernel command line (lilo.h's `COMMAND_LINE_SIZE`
/// 512, less its NUL): a longer append= it refuses, a longer line it cuts.
const LILO_CMDLINE_MAX: usize = 511;

/// Whether H is a number as lilo writes root= into the kernel's command
/// line (`bsect_common`'s `root=%x`): 1 to 8 hex digits.
fn lilo_hex(h: &str) -> bool {
    (1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The block majors a driver that asks for any gets: `register_blkdev`(0,
/// ..) takes the first free one from 254 down (block/genhd.c), within
/// devices.txt's 240-254 for local use.  `virtio_blk`'s is one, 254 under
/// one kernel and 253 under another, as other such drivers load first.
const DYNAMIC_BLOCK_MAJORS: std::ops::RangeInclusive<u64> = 240..=254;

/// `BLOCK_EXT_MAJOR` (include/linux/major.h): the extended block major,
/// whose minors the kernel hands out in discovery order (`NVMe` partitions,
/// sd partitions past 15, mmcblk past 7), so a number in it may name
/// another device on the restored hardware (a second `NVMe` found first).
const BLOCK_EXT_MAJOR: u64 = 259;

/// Whether lilo's `root=HEX` (glibc's makedev of the device's `st_rdev` where
/// lilo ran) is the device the source's kernel numbers DEVNO
/// (major, minor), so the map's number alone finds the same / on the
/// restored machine: the same minor, and the same major, or two dynamic
/// majors (`DYNAMIC_BLOCK_MAJORS`) when no other device in the dump
/// (OTHERS, every device's devno, DEVNO's included or not) has HEX's own
/// major:minor, since lilo may have run under another kernel than the one
/// dumped (Slackware's installer: `virtio_blk` 254 there, 253 under the huge
/// kernel).  The minor is the device's place on its driver's disks (vda2
/// 2, vdb2 18), which a renumbered major keeps.  Never for
/// `BLOCK_EXT_MAJOR`, on either side: its minors are discovery order.
pub(super) fn lilo_hex_is(h: &str, (ma, mi): (u64, u64), others: &[(u64, u64)]) -> bool {
    // autorewritten
    if !lilo_hex(h) {
        return false;
    }
    let Ok(number) = u64::from_str_radix(h, 16) else {
        return false;
    };
    let major = (number >> 8) & 0xfff;
    let minor = (number & 0xff) | ((number >> 12) & 0xf_ff00);
    if major == BLOCK_EXT_MAJOR || ma == BLOCK_EXT_MAJOR || minor != mi {
        return false;
    }
    let both_dynamic = [major, ma].iter().all(|m| DYNAMIC_BLOCK_MAJORS.contains(m));
    major == ma || (both_dynamic && !others.contains(&(major, minor)))
}

/// Whether lilo writes this root= as a device number (bsect.c's
/// `bsect_common)`: any but `current`, /dev/mapper/..., LABEL= and UUID=,
/// which go through as text.  Only /dev/ paths are rewritten here.
fn lilo_numbers_root(root: &str) -> bool {
    root.starts_with("/dev/") && !root.starts_with("/dev/mapper/")
}

/// Whether TEXT, some of a kernel's command line, has a root=.
fn has_root(text: Option<&str>) -> bool {
    let mut words = text.unwrap_or_default().split_whitespace();
    words.any(|w| w.starts_with("root="))
}

/// LINE added to LINES, unless it is there.
fn push_once(lines: &mut Vec<String>, line: String) {
    if !lines.contains(&line) {
        lines.push(line);
    }
}

/// An image= or other= of lilo.conf with its items.
struct LiloSection {
    kind: String,
    path: String,
    items: Vec<LiloItem>,
}

impl LiloSection {
    fn get(&self, key: &str) -> Option<&str> {
        lilo_get(&self.items, key)
    }

    fn label(&self) -> &str {
        self.get("label").unwrap_or(&self.path)
    }
}

/// lilo.conf as boot.lilo recorded it.
struct LiloConf {
    /// Its path.
    name: String,
    global: Vec<LiloItem>,
    sections: Vec<LiloSection>,
}

impl LiloConf {
    /// KEY's value for SECTION: its own, else the global one.
    fn inherited<'a>(&'a self, section: &'a LiloSection, key: &str) -> Option<&'a str> {
        section.get(key).or_else(|| lilo_get(&self.global, key))
    }

    /// The length of the kernel command line lilo makes for SECTION
    /// (`bsect_common`), its append= being APPEND: [ro ][rw ]root=HEX
    /// [ramdisk=N ]APPEND [ADDAPPEND], less a last space; the
    /// device number at its longest, 8 hex digits.
    fn command_line_len(&self, section: &LiloSection, append: &str) -> usize {
        // autorewritten
        let items = section.items.iter().chain(&self.global);
        let has = |key: &str| items.clone().any(|(k, _)| k == key);
        let ro = if has("read-only") { "ro " } else { "" };
        let rw = if has("read-write") { "rw " } else { "" };
        let ramdisk = self.inherited(section, "ramdisk");
        let ramdisk = ramdisk.map_or_else(String::new, |n| format!("ramdisk={n} "));
        let more = section.get("addappend").unwrap_or_default();
        let line = format!("{ro}{rw}root=ffffffff {ramdisk}{append} {more}");
        line.strip_suffix(' ').unwrap_or(&line).len()
    }

    /// `root=DEV` added to the end of SECTION's append=, where it is an image
    /// whose root= lilo writes as a number; not where `IS_STOCK`.
    fn name_root(
        &self,
        section: &mut LiloSection,
        is_stock: bool,
        names: &LiloNames<'_>,
        copy: &mut LiloCopy,
    ) -> Result<(), String> {
        // autorewritten
        let Some(root) = self.inherited(section, "root").map(str::to_string) else {
            return Ok(());
        };
        let own = section.items.iter().rposition(|(k, _)| k == "append");
        let append = match own {
            Some(i) => section.items[i].1.as_deref(),
            None => lilo_get(&self.global, "append"),
        };
        if section.kind != "image"
            || !lilo_numbers_root(&root)
            || section.get("literal").is_some()
            || has_root(append)
            || has_root(section.get("addappend"))
        {
            return Ok(());
        }
        let (label, dev) = (section.label().to_string(), md_name(&root));
        // The source booted it with lilo's line from a stock lilo.conf
        // (root= only as the number), and the copy gives lilo that
        // number: the map gets the source's line as it was.
        let trimmed = root.trim();
        if is_stock && kernel_dev_path(trimmed) && (names.number)(trimmed).is_some() {
            copy.unnamed.push(format!("{label}: root={dev}"));
            return Ok(());
        }
        let append = match append {
            Some(append) if !append.trim().is_empty() => format!("{append} root={dev}"),
            _ => format!("root={dev}"),
        };
        let len = self.command_line_len(section, &append);
        if len > LILO_CMDLINE_MAX {
            return Err(format!(
                "{}'s image {label} would have a kernel command line of up to {len} characters with root={dev} added to its append=, over lilo's {LILO_CMDLINE_MAX}; bko-holt adds it because lilo writes root={root} as the device's number under the rescue kernel, which the restored kernel may number otherwise",
                self.name
            ));
        }
        match own {
            Some(i) => section.items[i].1 = Some(append),
            None => section.items.push(("append".into(), Some(append))),
        }
        copy.added.push(format!("{label}: root={dev}"));
        Ok(())
    }

    /// literal= replaces the whole command line: with no root= in it the
    /// kernel takes the device number lilo writes for root=, which lilo
    /// would take from the rescue's device of the target's name here, a
    /// number the restored kernel needn't give it.
    fn check_literal(&self, section: &LiloSection, names: &LiloNames<'_>) -> Result<(), String> {
        // autorewritten
        let literal = section.get("literal").filter(|_| section.kind == "image");
        let (Some(literal), Some(root)) = (literal, self.inherited(section, "root")) else {
            return Ok(());
        };
        let by_rescues_number = lilo_numbers_root(root)
            && kernel_dev_path(root)
            && (names.rescue)(root).is_some()
            && (names.number)(root).is_none();
        if has_root(Some(literal)) || !by_rescues_number {
            return Ok(());
        }
        Err(format!(
            "{}'s image {} has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root={root}, which lilo would take here from the rescue's name for the target's disk (a number the restored kernel needn't give it); bko-holt can't give that image root= by name",
            self.name,
            section.label()
        ))
    }

    /// Every device lilo opens when it runs, here in the rescue, named as the
    /// rescue names the target's (`LiloNames::rename`), and each other=
    /// section's device (whose boot sector it chain-loads).
    fn rename(&mut self, names: &LiloNames<'_>, copy: &mut LiloCopy) {
        // autorewritten
        for section in &mut self.sections {
            let prefix = format!("{}'s ", section.label());
            let path = &section.path;
            if section.kind == "other"
                && kernel_dev_path(path)
                && let Some(here) = (names.rescue)(path)
            {
                push_once(&mut copy.renamed, format!("{prefix}other={path} as {here}"));
                section.path = here;
            }
            names.rename(&prefix, &mut section.items, copy);
        }
        names.rename("", &mut self.global, copy);
    }

    /// `lilo_items` reads no escapes or variables, so an item with a quote, a
    /// backslash or a $ (lilo expands $VAR) may not be what lilo read; and
    /// password="" keeps the passwords in CONF.shs, named after the config
    /// lilo runs on, which the copy's name would miss.
    fn check_writable(&self) -> Result<(), String> {
        // autorewritten
        let conf = &self.name;
        let in_sections = self.sections.iter().flat_map(|section| &section.items);
        let items = self.global.iter().chain(in_sections);
        let mut items = items.map(|(key, value)| (key.as_str(), value.as_deref()));
        if items.clone().any(|item| item == ("password", Some(""))) {
            return Err(format!(
                "{conf} has password=\"\", whose passwords lilo keeps in {conf}.shs, beside the config it runs on; bko-holt runs lilo on a copy of {conf} (to give the kernel root= by name) and doesn't support that"
            ));
        }
        let is_odd = |text: &str| text.contains(['"', '\\', '$']);
        let is_bad = |(key, value): &(&str, Option<&str>)| is_odd(key) || value.is_some_and(is_odd);
        let mut heads = self
            .sections
            .iter()
            .map(|section| (section.kind.as_str(), Some(section.path.as_str())));
        let Some((key, value)) = items.find(is_bad).or_else(|| heads.find(is_bad)) else {
            return Ok(());
        };
        Err(format!(
            "{conf}'s {key}{} has a quote, backslash or $, which bko-holt can't write into the copy of {conf} it runs lilo on (to give the kernel root= by name, and lilo the target's disks by the rescue's names) as lilo reads it",
            value.map(|v| format!("={v}")).unwrap_or_default()
        ))
    }

    /// Written out again, changed as COPY says.
    fn text(&self, copy: &LiloCopy) -> String {
        // autorewritten
        let line = |(key, value): &LiloItem| match value {
            Some(value) => format!("{key}=\"{value}\"\n"),
            None => format!("{key}\n"),
        };
        let mut text = format!(
            "# bko-holt load: {} {}; lilo is run on this copy, then it is removed\n",
            self.name,
            copy.what()
        );
        text.extend(self.global.iter().map(line));
        for section in &self.sections {
            text += &format!("{}=\"{}\"\n", section.kind, section.path);
            text.extend(section.items.iter().map(|item| format!("  {}", line(item))));
        }
        text
    }
}

/// What lilo is to call the source's devices in the rescue (`lilo_root_copy`'s
/// RESCUE and NUMBER).
struct LiloNames<'a> {
    rescue: &'a dyn Fn(&str) -> Option<String>,
    number: &'a dyn Fn(&str) -> Option<String>,
}

impl LiloNames<'_> {
    /// The devices in ITEMS that lilo opens: boot= (the disk whose MBR it
    /// writes), disk= (one it describes), root= (whose number it writes; the
    /// kernel finds / by root= by name in append=, the source's, when it has
    /// one), table= (an other= section's partition table) and
    /// raid-extra-boot='s disks.  PREFIX names the items' section.
    fn rename(&self, prefix: &str, items: &mut [LiloItem], copy: &mut LiloCopy) {
        // autorewritten
        for (key, value) in items {
            let is_root = key == "root";
            let is_device =
                is_root || matches!(key.as_str(), "boot" | "disk" | "table" | "raid-extra-boot");
            let Some(old) = value.as_deref().filter(|_| is_device) else {
                continue;
            };
            let opens = |path: &str| kernel_dev_path(path) && (!is_root || lilo_numbers_root(path));
            // root=: the source's number, which lilo writes as it is.
            if is_root
                && opens(old.trim())
                && let Some(number) = (self.number)(old.trim())
            {
                push_once(
                    &mut copy.numbered,
                    format!("{prefix}root={old} as {number}"),
                );
                *value = Some(number);
                continue;
            }
            let here = |path: &str| {
                let renamed = Some(path.trim()).filter(|p| opens(p)).and_then(self.rescue);
                renamed.unwrap_or_else(|| path.to_string())
            };
            let new = if key == "raid-extra-boot" {
                let disks: Vec<String> = old.split(',').map(here).collect();
                disks.join(",")
            } else {
                here(old)
            };
            if new != old {
                push_once(&mut copy.renamed, format!("{prefix}{key}={old} as {new}"));
                *value = Some(new);
            }
        }
    }
}

/// The items of V, boot.lilo or one of its images, as written (`lilo_list`'s
/// `key` or `key=value`).
fn lilo_dump_items(v: &Value) -> Option<Vec<LiloItem>> {
    let options = v.get_arr("options")?.iter().filter_map(Value::as_str);
    let item = |option: &str| match option.split_once('=') {
        Some((key, value)) => (key.to_string(), Some(value.to_string())),
        None => (option.to_string(), None),
    };
    Some(options.map(item).collect())
}

/// lilo.conf as boot.lilo recorded it (its global items, then each image=
/// or other= with its items, in order), written out again for lilo -C,
/// with `root=DEV` at the end of the append= of each image whose root=
/// (its own, else the global one) lilo would turn into a device number.
/// lilo writes such a root= as the device's major:minor under the rescue
/// kernel, and `virtio_blk`'s major is dynamic (254 under the rescue kernel,
/// 253 under Slackware 15's huge kernel), so a kernel with no initrd would
/// look for another device; the kernel takes the last root= it sees and
/// finds /dev/NAME by itself.  The image gets its own append= with it: the
/// one it has, else the global one it inherits (an image's append= replaces
/// the global one in lilo), so other images, which may have other roots,
/// keep theirs.  Images with literal=, or a root= already in append= or
/// addappend=, are left as they are.  So is STOCK, the image the source
/// booted when its command line is the one lilo makes from a stock
/// lilo.conf, with root= only as the number (`lilo_stock_image`), and its
/// root= has the source's number (NUMBER, below): the map then gives its
/// kernel the source's line, byte for byte, and the source's number, which
/// the restored kernel gives the same device.  A source whose line also
/// has a root= by name (Slackware's installer as the test guests' bootstrap
/// runs it, or a map from an earlier bko-holt load) gets it again.
///
/// lilo also opens the devices boot=, disk=, root=, table=,
/// raid-extra-boot= and other= name when it runs, in the rescue, where the
/// source's names may be other disks (the rescue's own /dev/vda while the
/// target is /dev/vdb): RESCUE gives the name the rescue has for a source
/// device when it differs, and the copy names that one in each of them,
/// global or a section's, and in each other= section's device.  The
/// kernel's root= by name stays the source's, the name it has at boot
/// (Decision 5).
///
/// lilo writes a root= it numbers into the map, as the kernel's
/// `root=HEX` (bsect.c's `bsect_common`: `root=%x` of the device's `st_rdev`),
/// so under the rescue kernel it would store the rescue's number for the
/// target's partition (fe12 for /dev/vdb2), not the source's.  NUMBER
/// gives the number the source's map has for a source device, as lilo.conf
/// takes it (`0xfe02`: `dev_number`'s stat fails on it, and `to_number`'s
/// strtol(..., 0) reads it); the copy's root= is that, wherever it has one,
/// so the map stores the source's.  Without one it is renamed as above,
/// and an image with literal= and no root= in it, whose kernel would take
/// the number lilo writes, is refused when its root= is renamed.
/// Ok(None) when the copy would change nothing, else the copy; Err when
/// the copy couldn't say what the user's file says, or lilo would refuse
/// it.
pub(super) fn lilo_root_copy(
    lilo: &Value,
    rescue: &dyn Fn(&str) -> Option<String>,
    number: &dyn Fn(&str) -> Option<String>,
    stock: Option<&Value>,
) -> Result<Option<LiloCopy>, String> {
    // autorewritten
    let name = lilo.get_str("conf").unwrap_or(LILO_CONF);
    let Some(global) = lilo_dump_items(lilo) else {
        return Err(format!(
            "the dump's boot.lilo doesn't keep {name}'s items (options), so bko-holt can't write the copy of it lilo runs on"
        ));
    };
    let mut conf = LiloConf {
        name: name.to_string(),
        global,
        sections: Vec::new(),
    };
    let names = LiloNames { rescue, number };
    let mut copy = LiloCopy::default();
    for image in lilo.arr_at(&["images"]) {
        let kind = image.get_str("kind").unwrap_or("image");
        let path = image.get_str("path").unwrap_or_default();
        let Some(items) = lilo_dump_items(image) else {
            return Err(format!(
                "the dump's boot.lilo doesn't keep the items of {name}'s {kind}={path} (options), so bko-holt can't write the copy of it lilo runs on"
            ));
        };
        let mut section = LiloSection {
            kind: kind.to_string(),
            path: path.to_string(),
            items,
        };
        conf.name_root(&mut section, stock == Some(image), &names, &mut copy)?;
        conf.check_literal(&section, &names)?;
        conf.sections.push(section);
    }
    conf.rename(&names, &mut copy);
    if copy == LiloCopy::default() {
        return Ok(None);
    }
    conf.check_writable()?;
    copy.text = conf.text(&copy);
    Ok(Some(copy))
}

/// `lilo_root_copy`'s copy of lilo.conf: its text, each `LABEL: root=DEV`
/// added to an append=, each device named as the rescue names it
/// (`boot=/dev/vda as /dev/vdb`), each root= given as the source's
/// device number (`Linux's root=/dev/vda2 as 0xfe02`), and each
/// `LABEL: root=DEV` not added, as the source's command line has none.
#[derive(Debug, Default, PartialEq)]
pub(super) struct LiloCopy {
    pub(super) text: String,
    pub(super) added: Vec<String>,
    pub(super) renamed: Vec<String>,
    pub(super) numbered: Vec<String>,
    pub(super) unnamed: Vec<String>,
}

impl LiloCopy {
    /// What the copy changes, as its first line and the plan say it.
    fn what(&self) -> String {
        // autorewritten
        let changes = [
            (&self.added, "with root= by name added to append="),
            (
                &self.renamed,
                "with the devices lilo opens named as the rescue names the target's",
            ),
            (
                &self.numbered,
                "with root= as the device number the source's map has",
            ),
            (
                &self.unnamed,
                "with no root= by name added to append= where the source's command line has none",
            ),
        ];
        let made = changes.iter().filter(|(items, _)| !items.is_empty());
        let made: Vec<String> = made
            .map(|(items, what)| format!("{what} ({})", items.join(", ")))
            .collect();
        made.join(" and ")
    }

    /// And why, for the step that writes it: the copy of CONF.
    fn why(&self, conf: &str) -> String {
        // autorewritten
        let as_it_is = format!(
            "the source booted it with lilo's line from {conf} as it is, root= only as that number, which the restored kernel gives the same device, so the map gives it the source's line"
        );
        let changes = [
            (
                &self.added,
                "with root= by name at the end of append=",
                "lilo writes root=/dev/... as the major:minor the rescue kernel gives it, and virtio_blk's major is dynamic, so the restored kernel would look for another device",
            ),
            (
                &self.renamed,
                "with the target's disks by the names the rescue gives them",
                "lilo opens those devices here, where the source's names may be other disks (the rescue's own), and the restored kernel still finds / by the source's",
            ),
            (
                &self.numbered,
                "with root= as the device number the source's map has",
                "lilo writes a root=/dev/... into the map as the number the rescue kernel gives that device, here the target's, and a number as it is",
            ),
            (
                &self.unnamed,
                "with no root= by name added to append=",
                &as_it_is,
            ),
        ];
        let made = changes.iter().filter(|(items, ..)| !items.is_empty());
        let made: Vec<String> = made
            .map(|(items, what, why)| format!("{what} ({}): {why}", items.join(", ")))
            .collect();
        made.join(", and ")
    }
}

/// Where the ESP of CONF, an elilo.conf of the dump's, is mounted in the
/// target at T.
fn elilo_esp(t: &str, conf: &Value) -> String {
    let mounted_at = conf.get_str("mounted_at");
    let mounted_at = mounted_at.filter(|m| safe_target_subpath(m));
    let mounted_at = mounted_at.unwrap_or("/boot/efi").trim_end_matches('/');
    format!("{t}{mounted_at}")
}

/// The step that copies CONF's ELILO directory on ESP to the fallback path,
/// its loader as FALLBACK, unless that is there.
fn elilo_at_fallback(esp: &str, conf: &Value, fallback: &str) -> Cmd {
    // autorewritten
    let dir = conf.get_str("dir").unwrap_or_default();
    let loader = conf.get_str("loader").unwrap_or_default();
    let name = loader.rsplit('/').next().unwrap_or("elilo.efi");
    let from = shell_quote(&format!("{esp}/{dir}"));
    let to = shell_quote(&format!("{esp}/EFI/BOOT"));
    let script = format!(
        "[ -e {to}/{fallback} ] || {{ mkdir -p {to} && cp -r {from}/. {to}/ && mv {to}/{} {to}/{fallback}; }}",
        shell_quote(name)
    );
    Cmd::new(&["sh", "-c", &script]).why(format!("--removable: {dir} at the fallback path too, {name} as {fallback} (ELILO reads the elilo.conf beside itself)"))
}

impl Builder<'_> {
    /// The source's kernel command line as the dump recorded it, word by
    /// word (boot.cmdline.words; none in a dump that has no boot.cmdline).
    fn cmdline_words(&self) -> Vec<&str> {
        let words = self.layout.arr(&["boot", "cmdline", "words"]).iter();
        words.filter_map(Value::as_str).map(str::trim).collect()
    }

    /// The image of the dump's boot.lilo the source booted: LILO is the
    /// loader, and the image's label (else its file's name) is the command
    /// line's `BOOT_IMAGE`=.  None when the dump says neither.
    fn lilo_booted(&self) -> Option<&Value> {
        // autorewritten
        if self.layout.str_at(&["boot", "loader", "name"]) != Some("lilo") {
            return None;
        }
        let words = self.cmdline_words();
        let booted = words.iter().find_map(|w| w.strip_prefix("BOOT_IMAGE="))?;
        let is_it = |image: &&Value| {
            let file = || image.get_str("path")?.rsplit('/').next();
            image.get_str("kind") != Some("other")
                && image.get_str("label").or_else(file) == Some(booted)
        };
        self.layout
            .arr(&["boot", "lilo", "images"])
            .iter()
            .find(is_it)
    }

    /// The root= of the image that the source booted: its own, else the
    /// global one.
    fn lilo_booted_root(&self) -> Option<&str> {
        let image = self.lilo_booted()?;
        image
            .get_str("root")
            .or_else(|| self.layout.str_at(&["boot", "lilo", "root"]))
    }

    /// The image the source booted (`lilo_booted`) when its command line
    /// is the one lilo makes from a stock lilo.conf: one root=, lilo's
    /// `root=HEX` (`bsect_common`'s), and no root= by name after it, as
    /// Slackware's own lilo writes it after a kernel update.  For
    /// `lilo_root_copy`, which then adds no root= by name to its append=,
    /// so the map's number alone finds /.  So HEX must be the device the
    /// image's root= names now (`lilo_hex_is`): lilo.conf's root= changed
    /// and lilo run again, with the dump taken before the reboot, the line
    /// still has the old device's number, which the copy would keep.
    /// None when the dump has no command line (an older dump, or one with
    /// no boot.cmdline), the line has a root= by name, or HEX can't be
    /// checked against the dump's devno, isn't that device, or is in major
    /// 259, whose minors are discovery order: root= by name is added as
    /// before.
    fn lilo_stock_image(&self) -> Option<&Value> {
        // autorewritten
        let words = self.cmdline_words();
        let roots: Vec<&str> = words
            .iter()
            .filter_map(|w| w.strip_prefix("root="))
            .collect();
        let [hex] = roots[..] else {
            return None;
        };
        let root = self.lilo_booted_root()?.trim();
        if !kernel_dev_path(root) || !lilo_numbers_root(root) {
            return None;
        }
        let devno = self.source_devno(root)?;
        let all = self.dump_devnos().into_iter();
        let all: Vec<(u64, u64)> = all.map(|(_, devno)| devno).collect();
        self.lilo_booted().filter(|_| lilo_hex_is(hex, devno, &all))
    }

    /// The device number the source's /boot/map has for lilo.conf's root=
    /// source device P, as lilo.conf takes a number (`0xfe02`), for
    /// `lilo_root_copy`.  The source's lilo wrote it where it ran, which may
    /// not be the source's own kernel (Slackware's installer runs lilo
    /// under its own, where `virtio_blk` is 254, and the huge kernel's is
    /// 253), so the booted image's is read back from the source's command
    /// line, where LILO put it (`BOOT_IMAGE=Linux ro root=fe02 ...`), for
    /// every root= naming that image's device.  Another device's is the one
    /// the source's kernel gave it (the dump's devno), what the source's
    /// lilo would write when run there.  None when the dump has neither.
    fn lilo_root_number(&self, p: &str) -> Option<String> {
        // autorewritten
        self.layout.v.at(&["boot", "lilo"])?;
        // bsect_common's `root=%x`, the first root= on the line: after it
        // only the append= the user gave.
        let words = self.cmdline_words();
        let hex = words.iter().find_map(|w| w.strip_prefix("root="));
        if let Some(hex) = hex.filter(|h| lilo_hex(h))
            && let Some(root) = self.lilo_booted_root()
            && md_name(root) == md_name(p)
        {
            return Some(format!("0x{}", hex.to_ascii_lowercase()));
        }
        let (major, minor) = self.source_devno(p)?;
        if major > 0xfff || minor > 0xf_ffff {
            return None;
        }
        // glibc's makedev, as lilo's int st_rdev holds it.
        let number = ((minor & 0xf_ff00) << 12) | (major << 8) | (minor & 0xff);
        Some(format!("0x{number:x}"))
    }

    /// The major:minor the source's kernel gave source device P (a kernel
    /// name), from the dump's devno; None when the dump has none for it.
    fn source_devno(&self, p: &str) -> Option<(u64, u64)> {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))?;
        let mut devnos = self.dump_devnos().into_iter();
        devnos
            .find(|(name, _)| *name == src)
            .map(|(_, devno)| devno)
    }

    /// LILO (BIOS): `lilo -t -v` (a check that writes nothing), then
    /// `lilo -v`, which writes the MBR of boot= and /boot/map.  Only boot=
    /// a whole disk: LILO in a partition's boot sector is refused by name.
    /// When an image's root= is a /dev/ name lilo would write as a device
    /// number, or a device lilo opens (boot=, disk=, root=, other=, ...) is
    /// one the rescue names otherwise (`lilo_root_copy`), both run with -C on
    /// a copy of lilo.conf
    /// that gives lilo root= as the source's number and the rescue's names,
    /// and the kernel root= by name too unless the source booted that image
    /// with lilo's stock line (`lilo_stock_image`), removed after; the
    /// user's lilo.conf stays as restored.
    pub(super) fn lilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        let lilo = layout.v.at(&["boot", "lilo"]);
        let Some(lilo) = lilo.filter(|v| !v.is_null()) else {
            self.problems.push(format!(
                "LILO: the dump has no {LILO_CONF} (boot.lilo), so lilo has nothing to install from"
            ));
            return Vec::new();
        };
        let conf = lilo.get_str("conf").unwrap_or(LILO_CONF);
        // The copy is written, and removed, at {t}{conf}.bko-holt from
        // outside the chroot, while the host's /dev, /proc, /sys and /run
        // are bound onto the target's: CONF must be the one file the dump
        // ever keeps, /etc/lilo.conf (ext-audit 001).
        if conf != LILO_CONF {
            self.problems.push(format!(
                "LILO: the dump's boot.lilo.conf {conf:?} isn't {LILO_CONF}, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system"
            ));
            return Vec::new();
        }
        self.lilo_disk_problems(lilo, conf);
        // lilo opens boot=, disk=, root= and other= here, not at boot.
        let rescue = |p: &str| self.rescue_name(p);
        let number = |p: &str| self.lilo_root_number(p);
        let copied = match lilo_root_copy(lilo, &rescue, &number, self.lilo_stock_image()) {
            Ok(copied) => copied,
            Err(why) => {
                self.problems.push(format!("LILO: {why}"));
                return Vec::new();
            }
        };
        // lilo keeps the boot sector it overwrites in /boot/boot.NNNN, NNNN
        // boot='s device number here (the rescue's vdb, FE10), a file the
        // source doesn't have; the source's own backup came back with
        // /boot.  -S sets force-backup=, which lilo takes before any
        // backup= or force-backup= in the config (lilo.c, raid.c), and
        // make_backup writes nothing to /dev/null (a 1:3 character device).
        let no_backup = "-S /dev/null: no backup of the boot sector it overwrites, which lilo would name /boot/boot.NNNN after boot='s device number in the rescue, a file the source never had (its own came back with /boot)";
        let run = |on_copy: &[&str], options: &[&str]| {
            Cmd::new(
                &[
                    &["chroot", t, "lilo"],
                    on_copy,
                    &["-S", "/dev/null"],
                    options,
                ]
                .concat(),
            )
        };
        let Some(copied) = copied else {
            return vec![
                run(&[], &["-t", "-v"]).why(format!("LILO: {conf} checked against the restored kernels; nothing is written (-t)")),
                run(&[], &["-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them; {no_backup}")),
            ];
        };
        let copy = format!("{conf}{LILO_COPY_SUFFIX}");
        let file = format!("{t}{copy}");
        let on_copy = ["-C", copy.as_str()];
        let why = copied.why(conf);
        vec![
            // 0600: lilo.conf can hold password=.
            Cmd::write_file(&file, copied.text).private().why(format!("LILO: {conf} copied {why}; {conf} stays as restored")),
            run(&on_copy, &["-t", "-v"]).why(format!("LILO: {copy} checked against the restored kernels; nothing is written (-t)")),
            run(&on_copy, &["-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them from {copy}; {no_backup}")),
            Cmd::new(&["rm", "-f", &file]).why(format!("LILO: {copy} removed; the map is written")),
        ]
    }

    /// The problems with the disks that LILO, CONF, is written to.
    fn lilo_disk_problems(&mut self, lilo: &Value, conf: &str) {
        // autorewritten
        let boot = lilo.get_str("boot");
        let source = boot.and_then(|b| self.names.src_of_path(b));
        let is_disk = |name: &String| self.layout.disks.iter().any(|d| d.name == *name);
        match (boot, source) {
            (None, _) => self.problems.push(format!("LILO: {conf} has no boot=, so lilo would write to the root partition's boot sector; bko-holt load supports LILO in a disk's MBR only (boot=/dev/DISK)")),
            (Some(_), Some(name)) if is_disk(&name) => {}
            (Some(b), Some(name)) => self.problems.push(format!(
                "LILO: {conf} has boot={b}, partition {name}: LILO in a partition's boot sector (with another loader in the MBR) isn't supported in this release, only boot= a whole disk"
            )),
            (Some(b), None) => self.problems.push(format!("LILO: {conf} has boot={b}, which isn't one of the layout's disks")),
        }
        // lilo resolves boot= and disk= on this machine: a link
        // (/dev/disk/by-id/...) could name the source's disk, still
        // attached, and lilo would write its MBR.  Only kernel names, which
        // slackware_device_names checks against the target.
        let options = lilo.arr_at(&["options"]).iter().filter_map(Value::as_str);
        let disks = options.filter_map(|o| Some(("disk", o.strip_prefix("disk=")?)));
        for (key, path) in boot.map(|b| ("boot", b)).into_iter().chain(disks) {
            if !kernel_dev_path(path) {
                self.problems.push(format!("LILO: {conf} has {key}={path}, not a kernel device name: lilo would resolve it on this machine, where it may name another disk than the target (the source's, still attached); bko-holt load supports only names like /dev/vda there"));
            }
        }
    }

    /// The elilo.conf of the ELILO in a directory of its own on an ESP, not
    /// at the fallback path.
    fn elilo_of_its_own(&self) -> Option<&Value> {
        let mut confs = self.layout.arr(&["boot", "elilo", "configs"]).iter();
        confs.find(|c| {
            let dir = c.get_str("dir");
            dir.is_some_and(|d| !d.eq_ignore_ascii_case("EFI/BOOT"))
                && c.get_str("loader").is_some()
        })
    }

    /// ELILO (UEFI): nothing installed.  After the mkinitrd step, the new
    /// image is copied over each ESP initrd that was a copy of it on the
    /// source (EFI/Slackware's, and EFI/BOOT's), beside a kernel that is a
    /// /boot kernel's copy; an ESP kernel that is no /boot kernel's copy
    /// gets a note.  --removable copies the ESP's ELILO directory to
    /// EFI/BOOT, elilo.efi as BOOTX64.EFI, unless the fallback is there.
    pub(super) fn elilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let confs = self.layout.arr(&["boot", "elilo", "configs"]);
        if confs.is_empty() {
            self.problems.push("ELILO: the dump found no elilo.conf on an ESP (boot.elilo), so there is nothing to boot".into());
            return Vec::new();
        }
        self.notes.push("ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP; nothing to install".into());
        // The images the initrd step remade, if it did.
        let remade = self.slackware_remade(t);
        let mut out = Vec::new();
        for conf in confs {
            for image in conf.arr_at(&["images"]) {
                out.extend(self.elilo_initrd(t, conf, image, &remade));
            }
        }
        if self.opts.removable {
            match self.elilo_of_its_own() {
                Some(conf) => out.push(elilo_at_fallback(
                    &elilo_esp(t, conf),
                    conf,
                    self.boot_names().fallback_file,
                )),
                None => self.notes.push(
                    "--removable: ELILO is at the fallback path (EFI/BOOT) only already".into(),
                ),
            }
        }
        out
    }

    /// The steps that copy the remade initrd over the ESP's of IMAGE, one of
    /// CONF's (an elilo.conf).  REMADE: the images that were remade.
    fn elilo_initrd(
        &mut self,
        t: &str,
        conf: &Value,
        image: &Value,
        remade: &[String],
    ) -> Vec<Cmd> {
        // autorewritten
        if image.get_str("same_as").is_none() {
            self.notes.push(format!(
                "ELILO: {}'s image {} is a copy of no /boot kernel (the source was upgraded and eliloconfig not run): the restored machine boots the same old kernel the source did, with the ESP's initrd as restored",
                conf.get_str("conf").unwrap_or_default(),
                image.get_str("file").unwrap_or_default()
            ));
            return Vec::new();
        }
        let initrd = image.get_str("initrd_file").filter(|_| !remade.is_empty());
        let Some(initrd) = initrd else {
            return Vec::new();
        };
        let copied = image.get_str("initrd_same_as");
        let Some(new) = copied.filter(|i| remade.iter().any(|r| r == i)) else {
            self.notes.push(format!(
                "ELILO: {initrd} on the ESP wasn't a copy of {} on the source; it stays as restored",
                remade.join(" or ")
            ));
            return Vec::new();
        };
        let from = format!("{t}{new}");
        let to = format!("{}/{initrd}", elilo_esp(t, conf));
        vec![
            Cmd::new(&["cp", &from, &to]).why(format!(
                "ELILO: the remade {new} over the ESP's {initrd}, as eliloconfig copies it"
            )),
            Cmd::new(&["touch", "-r", &from, &to]),
        ]
    }

    /// ELILO's boot entry, as eliloconfig makes it (label Slackware, the
    /// loader EFI/Slackware/elilo.efi), when `efi_entries` made none for an
    /// elilo.efi: the test guests' NVRAM is blank, and they boot the
    /// fallback path.  Last, so that it comes first in `BootOrder`.
    pub(super) fn elilo_entry(&mut self) -> Vec<Cmd> {
        // autorewritten
        let order = self.boot_order();
        let starts_elilo = |e: &&Value| {
            let number = e.get_str("number");
            let file = e.get_str("file").unwrap_or_default().replace('/', "\\");
            number.is_some_and(|n| order.iter().any(|o| o == n))
                && file.to_ascii_lowercase().ends_with("\\elilo.efi")
        };
        if self.layout_entries().iter().any(starts_elilo) {
            return Vec::new();
        }
        let Some(conf) = self.elilo_of_its_own() else {
            self.notes.push("ELILO: only at the fallback path (EFI/BOOT), so no boot entry is made: the firmware boots it as removable media".into());
            return Vec::new();
        };
        let part = conf.get_str("device").unwrap_or_default();
        let mut disks = self.layout.disks.iter();
        let found = disks.find_map(|d| Some((d, d.parts.iter().find(|p| p.name == part)?)));
        let Some((disk, part)) = found else {
            let note =
                format!("ELILO: its ESP {part} isn't on the layout's disks; no boot entry made");
            self.notes.push(note);
            return Vec::new();
        };
        let Some(target) = self.names.mapping.target_of(&disk.name) else {
            return Vec::new();
        };
        let (dev, number) = (format!("/dev/{target}"), part.number.to_string());
        let loader = conf.get_str("loader").unwrap_or_default();
        let loader = format!("\\{}", loader.replace('/', "\\"));
        let create = [
            "efibootmgr",
            "--quiet",
            "--create",
            "--disk",
            &dev,
            "--part",
            &number,
            "--label",
            "Slackware",
            "--loader",
            &loader,
        ];
        vec![
            efi_dedupe(&dev, part.number, &loader),
            Cmd::new(&create).why(
                "ELILO: the boot entry eliloconfig makes (the source's NVRAM had none for it)",
            ),
        ]
    }
}
