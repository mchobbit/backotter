//! Boot areas the dump should hold a copy of and doesn't: an EFI system
//! partition nothing mounts, a boot partition's code, the code in a disk's
//! first sector and in the gap after an MBR, and the boot areas of Tiny Hat,
//! EasyOS and Ubuntu Core.  Either the dump couldn't read them whole (a bad
//! sector: `esp_image_error`, `boot_code.error`, `boot_code.gap_error`,
//! `boot_areas_error`), or the ESP was too big to keep
//! (`esp_image_too_big`).  No file of the backup has what was in them, and
//! load would leave them empty without a word.
//!
//! So `dump` warns of each.  `load` refuses the plan until `--accept-empty`
//! names it, or only notes it (`Area::refused` says which).
//!
//! A dump without these marks is taken at its word: a damaged copy that an
//! older bko-holt kept can't be told from a good one, but for the two signs
//! `old_signs` knows, which are notes.

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::device_in;
use super::shell_quote;
use super::unrecognised;
use crate::json::Value;
use crate::other::Family;
use crate::other::freebsd::{FREEBSD_BOOT, MIDNIGHTBSD_BOOT, boot_type, is_midnightbsd};
use crate::other::geli::fstab_src;
use crate::sys::Sys;
use crate::zfs_be::mounted_root;

/// Which boot area it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// An EFI system partition mounted nowhere.
    Esp,
    /// A boot partition's code (`freebsd-boot`, `mnbsd-boot`, a BIOS boot
    /// partition).
    BootCode,
    /// The code in a GPT disk's first sector (an MBR disk whose first
    /// sector can't be read has no partition table to restore).
    Mbr,
    /// The code between an MBR and the first partition.
    Gap,
    /// The MBR's code and the gap's, or BIOS Boot's, of the system named.
    Image(&'static str),
}

impl What {
    fn as_str(self) -> &'static str {
        match self {
            Self::Esp => "esp",
            Self::BootCode => "boot_code",
            Self::Mbr => "mbr",
            Self::Gap => "gap",
            Self::Image(_) => "boot_areas",
        }
    }
}

/// Whether the restored system starts without what was in the area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boots {
    /// Load puts this system's own loader there, or the source started by
    /// the other firmware mode.
    Yes,
    Unsure,
    /// Nothing else starts it.
    No,
}

impl Boots {
    fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::Unsure => "unsure",
            Self::No => "no",
        }
    }
}

/// A boot area with no copy in the dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Area {
    /// What messages call it and `--accept-empty` takes: the partition, or
    /// the whole disk for code in no partition.
    pub dev: String,
    /// The whole disk it is on.
    pub disk: String,
    pub what: What,
    /// Why there is no copy, as messages say it.
    pub why: String,
    /// It couldn't be read (else it was too big to keep).
    pub unread: bool,
    pub boots: Boots,
    /// Load puts this system's own loader on the new ESP.
    pub loader: bool,
    /// Load asks; else it only says so.  It asks about every area the dump
    /// couldn't read, but for an image's where the system starts without
    /// them (`Boots::Yes`), and about an ESP too big to keep on the systems
    /// that `esp_area` lists in `comes_back_empty`.
    pub refused: bool,
    /// The dump knows no file system of this ESP: load makes none.
    pub no_fs: bool,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get_str(k)
}

fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    v.arr_at(path)
}

/// `Layout::uefi`, of a dump's report too.
fn uefi(v: &Value) -> bool {
    v.str_at(&["boot", "loader", "firmware"]) == Some("uefi")
        || v.str_at(&["firmware", "mode"]) == Some("uefi")
}

/// The source started by BIOS, as the dump says: not where it couldn't tell
/// (`firmware.mode` "unknown").
fn bios(v: &Value) -> bool {
    !uefi(v) && v.str_at(&["firmware", "mode"]) == Some("bios")
}

/// The systems whose `boot` section holds their boot areas (`boot_areas`),
/// and what messages call them.
const IMAGES: [(&str, &str); 3] = [
    ("tinyhat", "Tiny Hat"),
    ("easyos", "EasyOS"),
    ("snapcore", "Ubuntu Core"),
];

/// Every boot area of dump or layout V that has no copy and says why.
pub(crate) fn unkept(v: &Value) -> Vec<Area> {
    // autorewritten
    let mut areas: Vec<Area> = IMAGES
        .into_iter()
        .filter_map(|(key, who)| image_area(v, key, who))
        .collect();
    // The rest is what write-table puts back: only these systems' tables go
    // on with it.
    let Some(fam) = Family::of_layout(v) else {
        return areas;
    };
    let named = unrecognised::named(v);
    for d in arr(v, &["storage", "disks"]) {
        areas.extend(disk_areas(v, fam, &named, d));
    }
    areas
}

/// The boot areas of WHO, whose section of `boot` is KEY.
fn image_area(v: &Value, key: &str, who: &'static str) -> Option<Area> {
    // autorewritten
    let image = v.at(&["boot", key])?;
    let error = s(image, "boot_areas_error")?;
    let disk = s(image, "disk")?;
    // Tiny Hat's 32-bit image: its kernel has no EFI.
    let bios_only = image.str_at(&["boot", "arch_cfg", "arch"]) == Some("i686");
    let boots = match (bios_only, uefi(v)) {
        (true, _) => Boots::No,
        (false, true) => Boots::Yes,
        (false, false) => Boots::Unsure,
    };
    Some(Area {
        refused: boots != Boots::Yes,
        ..unread_code_area(disk, disk, What::Image(who), error, boots)
    })
}

/// The areas of disk D of a FAM: its own code first, then each partition's.
/// NAMED: `unrecognised::named`.
fn disk_areas(v: &Value, fam: Family, named: &[unrecognised::Named], d: &Value) -> Vec<Area> {
    // autorewritten
    let mut areas = Vec::new();
    let Some(disk) = s(d, "name") else {
        return areas;
    };
    // FreeBSD alone says for sure which firmware started it.
    let boots = if fam == Family::FreeBsd && uefi(v) {
        Boots::Yes
    } else {
        Boots::Unsure
    };
    let unread_code = |holder: &Value, key: &str, dev: &str, what: What| {
        let error = holder.str_at(&["boot_code", key])?;
        Some(unread_code_area(disk, dev, what, error, boots))
    };
    // illumos' first sector isn't missed: installboot writes a GPT disk's
    // (other/load.rs `illumos_boot`), or the source started by UEFI, without
    // it.
    if fam != Family::Illumos {
        areas.extend(unread_code(d, "error", disk, What::Mbr));
    }
    areas.extend(unread_code(d, "gap_error", disk, What::Gap));
    for p in arr(d, &["partitions"]) {
        let Some(dev) = s(p, "name") else {
            continue;
        };
        areas.extend(unread_code(p, "error", dev, What::BootCode));
        // An ESP that fstab or a mount names, with nothing recognised on it,
        // is `fs_unrecognised`'s: the same flag, and the mount left out too.
        if !named.iter().any(|n| n.dev == dev) {
            areas.extend(esp_area(v, fam, disk, dev, p));
        }
    }
    areas
}

/// DEV on DISK, boot code the dump couldn't read for ERROR.
fn unread_code_area(disk: &str, dev: &str, what: What, error: &str, boots: Boots) -> Area {
    // autorewritten
    Area {
        dev: dev.to_string(),
        disk: disk.to_string(),
        what,
        why: unread_words(error),
        unread: true,
        boots,
        loader: false,
        refused: true,
        no_fs: false,
    }
}

fn unread_words(error: &str) -> String {
    format!("couldn't be read whole ({error})")
}

/// DEV on DISK, partition P of a FAM, where it is an ESP without its image.
fn esp_area(v: &Value, fam: Family, disk: &str, dev: &str, p: &Value) -> Option<Area> {
    // autorewritten
    if p.get("esp_image").is_some() {
        return None;
    }
    let error = s(p, "esp_image_error");
    let why = match error {
        Some(e) => unread_words(e),
        None if p.get_bool("esp_image_too_big") == Some(true) => too_big_words(p).to_string(),
        None => return None,
    };
    let no_fs = p.get("content").is_none_or(Value::is_null);
    let loader = !no_fs && uefi(v) && load_has_loader(fam, p);
    // Only these systems' dumps ask the running system which firmware started
    // it.  Haiku's always says "bios"; Redox's and Sculpt's go by what the
    // disks can boot with.
    let started_without = bios(v)
        && matches!(
            fam,
            Family::FreeBsd
                | Family::DragonFly
                | Family::NetBsd
                | Family::OpenBsd
                | Family::Illumos
        );
    // Load makes these systems' anew with no loader on it, so it asks.
    let comes_back_empty = matches!(
        fam,
        Family::FreeBsd | Family::DragonFly | Family::Haiku | Family::Redox | Family::Genode
    );
    Some(Area {
        dev: dev.to_string(),
        disk: disk.to_string(),
        what: What::Esp,
        why,
        unread: error.is_some(),
        boots: if loader || started_without {
            Boots::Yes
        } else {
            Boots::Unsure
        },
        loader,
        refused: error.is_some() || comes_back_empty,
        no_fs,
    })
}

/// Whether load puts FAM's own loader on ESP P, on UEFI: other/load.rs'
/// `illumos_boot` (installboot), and `labelled_boot` (`esp_loader`), which
/// does it on a GPT's ESP only.
fn load_has_loader(fam: Family, p: &Value) -> bool {
    match fam {
        Family::Illumos => true,
        Family::NetBsd | Family::OpenBsd => {
            s(p, "type").is_some_and(|t| t.eq_ignore_ascii_case(crate::parttable::ESP))
        }
        _ => false,
    }
}

/// Which of a dump's two limits ESP P is over: its own size, or what is in
/// it.
fn too_big_words(p: &Value) -> &'static str {
    if p.get_u64("size_bytes").unwrap_or(0) > crate::other::ESP_SIZE_MAX {
        "is over 4 GiB, more than a dump keeps"
    } else {
        "holds over 64 MiB, more than a dump keeps"
    }
}

/// What the boot areas of system WHO are.  WHO is one of the names in
/// `IMAGES`.
fn image_words(who: &str) -> &'static str {
    match who {
        "EasyOS" => "the MBR's boot code and Limine's stage 2 in the gap after it",
        "Ubuntu Core" => "the MBR's boot code and BIOS Boot's core.img",
        _ => "the MBR's boot code and GRUB's core.img in the gap after it",
    }
}

impl Area {
    /// The area and why it has no copy.
    fn head(&self) -> String {
        // autorewritten
        let Self { dev, why, .. } = self;
        match self.what {
            What::Esp => format!(
                "{dev}: this EFI system partition was mounted nowhere, so its files aren't in the backup, and the dump has no copy of it: it {why}"
            ),
            What::BootCode => {
                format!("{dev}: the dump has no copy of this partition's boot code: it {why}")
            }
            What::Mbr => format!(
                "{dev}: the dump has no copy of the boot code in its first sector: it {why}"
            ),
            What::Gap => format!(
                "{dev}: the dump has no copy of the boot code between its MBR and its first partition: it {why}"
            ),
            What::Image(who) => format!(
                "{who}: the dump has no copy of {dev}'s boot areas, {}: they {why}",
                image_words(who)
            ),
        }
    }

    /// What a restore without it leaves, and whether that starts.
    fn comes_back(&self) -> String {
        format!("{}{}", self.left_there(), self.then_starts())
    }

    /// What load leaves in the area's place.
    fn left_there(&self) -> &'static str {
        // autorewritten
        match self.what {
            What::Esp if self.no_fs => "the restore makes no file system there",
            What::Esp if self.loader => {
                "the restore makes it anew with this system's own boot loader and nothing else"
            }
            What::Esp => "the restore makes it anew, empty",
            What::BootCode | What::Mbr | What::Gap => "the restore writes none there",
            What::Image(_) => "the restore writes none",
        }
    }

    /// Whether the restored machine then starts: the rest of `left_there`'s
    /// sentence.  (`Boots::No` is an image's only.)
    fn then_starts(&self) -> &'static str {
        // autorewritten
        match (self.what, self.boots) {
            // (With its own loader it starts: nothing to add.)
            (What::Esp, Boots::Yes) if self.loader => "",
            (What::Esp, Boots::Yes) => " (the source started by BIOS, without it)",
            (What::Esp, Boots::Unsure | Boots::No) => {
                ", and the restored machine may not start until its boot loader is put there"
            }
            (What::BootCode | What::Mbr | What::Gap, Boots::Yes) => {
                " (the source started by UEFI, without it)"
            }
            (What::BootCode | What::Mbr | What::Gap, Boots::Unsure | Boots::No) => {
                ", and the restored machine may not start by BIOS"
            }
            (What::Image(_), Boots::Yes) => ", so the restored disk boots by UEFI only",
            (What::Image(_), Boots::Unsure) => {
                ", and the restored disk boots by UEFI only, though the source boots by BIOS"
            }
            (What::Image(_), Boots::No) => {
                ", and the restored disk won't start: this 32-bit image boots by BIOS only"
            }
        }
    }

    /// How to get it into a backup.
    fn fix(&self, fam: Option<Family>) -> &'static str {
        if self.unread {
            "dump and back up again (a second try may read it)"
        } else if fam == Some(Family::FreeBsd) {
            "mount it, then dump and back up again, so that its files are in the backup"
        } else if fam == Some(Family::DragonFly) {
            // (Its files can be misread: `dfly::mounted_fats`.)
            "copy the slice to another place with dd first"
        } else {
            "copy its files to another place first"
        }
    }
}

/// For the messages that say DISKS' boot code was written with their
/// tables: what of it wasn't, as the dump has no copy; "" where all was.
pub(crate) fn but_unread_code(v: &Value, disks: &[&str]) -> String {
    // autorewritten
    let unwritten: Vec<String> = unkept(v)
        .iter()
        .filter(|a| disks.contains(&a.disk.as_str()))
        .filter_map(|a| match a.what {
            What::BootCode => Some(format!("{}'s", a.dev)),
            What::Mbr => Some(format!("the code in {}'s first sector", a.dev)),
            // (The MBR's own code is written.)
            What::Gap => Some(format!("the code in the gap after {}'s MBR", a.dev)),
            What::Esp | What::Image(_) => None,
        })
        .collect();
    if unwritten.is_empty() {
        return String::new();
    }
    format!(
        " (but not {}, which the dump has no copy of)",
        unwritten.join(" or ")
    )
}

/// `dump`'s warnings for the report V, each with whether load refuses the
/// layout for it.
pub(super) fn dump_warnings(v: &Value) -> Vec<(String, bool)> {
    // autorewritten
    let fam = Family::of_layout(v);
    let warning = |a: &Area| {
        let refusal = if a.refused {
            format!(
                "; bko-holt load refuses this layout unless given --accept-empty {}",
                a.dev
            )
        } else {
            String::new()
        };
        format!("{}; {}{refusal}; {}", a.head(), a.comes_back(), a.fix(fam))
    };
    unkept(v).iter().map(|a| (warning(a), a.refused)).collect()
}

/// Gives `dump`'s warnings for the report V.
pub(crate) fn warn(sys: &Sys, v: &Value) {
    for (text, refused) in dump_warnings(v) {
        if refused {
            sys.warn_refused(text, Some("--accept-empty"));
        } else {
            sys.warn(text);
        }
    }
}

/// The two signs an older bko-holt's dump gives of a boot area it read in
/// part and kept as if whole, each with its disk: `damaged_esp`'s, then
/// `codeless_boot_partitions`'.  FILES: `Builder::boot_files`.
fn old_signs(v: &Value, files: &BootFiles) -> Vec<(String, String)> {
    // autorewritten
    let Some(fam) = Family::of_layout(v) else {
        return Vec::new();
    };
    let mut signs: Vec<_> = partitions_with_disks(v)
        .filter_map(|(disk, dev, p)| damaged_esp(disk, dev, p))
        .collect();
    if fam == Family::FreeBsd && bios(v) {
        signs.extend(codeless_boot_partitions(v, files));
    }
    signs
}

/// Every partition of V: its disk's name, its own, and the partition.
fn partitions_with_disks(v: &Value) -> impl Iterator<Item = (&str, &str, &Value)> {
    arr(v, &["storage", "disks"]).iter().flat_map(|d| {
        let disk = s(d, "name").unwrap_or_default();
        arr(d, &["partitions"])
            .iter()
            .map(move |p| (disk, s(p, "name").unwrap_or_default(), p))
    })
}

/// The first sign: P, partition DEV on DISK, is an ESP kept raw because its
/// FAT couldn't be read.  Dumps have said why one is kept raw since
/// 2026-12-18, and have kept no image of one with a read error since
/// 2026-12-22.
fn damaged_esp(disk: &str, dev: &str, p: &Value) -> Option<(String, String)> {
    let why = p.str_at(&["esp_image_format", "why"])?;
    if !why.ends_with("can't be read") || p.get("esp_image").is_none() {
        return None;
    }
    let text = format!(
        "WARNING: {dev}: the dump's copy of this EFI system partition may be damaged: a read error stopped the look at its FAT ({why}), and that bko-holt kept zeros for what it couldn't read; it is written back as it is, so if the restored machine doesn't start, put its boot loader there again"
    );
    Some((disk.to_string(), text))
}

/// The second sign, of a FreeBSD started by BIOS: nothing but zeros in every
/// boot partition of its own.  With code in one of them (a mirror's twin),
/// that one started it, and there is nothing to say.
fn codeless_boot_partitions(v: &Value, files: &BootFiles) -> Vec<(String, String)> {
    // autorewritten
    let own = own_boot_type(v);
    let boot_partitions: Vec<_> = partitions_with_disks(v)
        .filter(|(_, _, p)| s(p, "type").is_some_and(|t| t.eq_ignore_ascii_case(own)))
        .collect();
    let empty = |p: &Value| p.str_at(&["boot_code", "kind"]) == Some("empty");
    if !boot_partitions.iter().all(|(_, _, p)| empty(p)) {
        return Vec::new();
    }
    let ty = boot_type(own).unwrap_or_default();
    boot_partitions
        .into_iter()
        .map(|(disk, dev, _)| {
            let again = bootcode_again(v, dev, files);
            let text = format!(
                "WARNING: {dev}: the dump found no boot code in this {ty} partition, though the source started by BIOS: an older bko-holt said that of one it couldn't read too; if the restored machine doesn't start, {again}"
            );
            (disk.to_string(), text)
        })
        .collect()
}

/// The type of the boot partitions that start V's system.  A disk it shares
/// with the other of FreeBSD and `MidnightBSD` can have that one's too.
fn own_boot_type(v: &Value) -> &'static str {
    if is_midnightbsd(v) {
        MIDNIGHTBSD_BOOT
    } else {
        FREEBSD_BOOT
    }
}

/// Where the user takes the boot files from that start the restored system,
/// in the words and commands of the messages that say to.
struct BootFiles {
    from: &'static str,
    /// The commands that mount what they are in, before the one that takes
    /// them, and those that unmount it, after.
    open: String,
    close: String,
    /// What /boot is under.
    root: &'static str,
    /// An ESP's mount point meanwhile, and the command that makes it.
    esp: &'static str,
    make_esp: &'static str,
    /// What else to know, in the brackets after the commands.
    know: &'static str,
}

impl BootFiles {
    /// The rescue system's own: FreeBSD's.
    fn rescue() -> Self {
        // autoreviewed: original kept
        Self {
            from: "from this rescue system",
            open: String::new(),
            close: String::new(),
            root: "",
            esp: "/mnt",
            make_esp: "",
            know: "",
        }
    }
}

/// What gpart calls partition P's type, where it is a boot partition of the
/// other of FreeBSD and `MidnightBSD`, not of V's system.
fn others_boot_type(v: &Value, p: &Value) -> Option<&'static str> {
    let ty = s(p, "type")?;
    if ty.eq_ignore_ascii_case(own_boot_type(v)) {
        return None;
    }
    boot_type(ty)
}

/// How to put FreeBSD's boot code back in the source's partition DEV, once
/// restored.
fn bootcode_again(v: &Value, dev: &str, files: &BootFiles) -> String {
    // autorewritten
    let part = device_in(v, dev);
    if let Some(other) = part.and_then(|p| others_boot_type(v, p)) {
        return format!(
            "put its boot code back from the system it belongs to: this {other} partition doesn't start the one restored"
        );
    }
    let zfs_root = arr(v, &["storage", "mounts"])
        .iter()
        .any(|m| s(m, "target") == Some("/") && s(m, "fstype") == Some("zfs"));
    let code = if zfs_root { "gptzfsboot" } else { "gptboot" };
    let number = part
        .and_then(|p| p.get_u64("number"))
        .map_or_else(|| "N".to_string(), |n| n.to_string());
    let BootFiles {
        from,
        open,
        close,
        root,
        know,
        ..
    } = files;
    format!(
        "write it again {from}: {open}gpart bootcode -p {root}/boot/{code} -i {number} DISK{close} ({know}DISK: the new disk)"
    )
}

/// Where the user mounts a restored `MidnightBSD`'s root for its boot files:
/// under /tmp, like the ESP, since a rescue system's /mnt can hold load's
/// target.
const OWN_ROOT_AT: &str = "/tmp/root";

/// How the user mounts the restored root, read-only, once load is done.
struct OwnRoot {
    /// The commands that mount it, each with its " && " after it.
    mount: String,
    /// Those that unmount it, each with its " && " before it.
    unmount: String,
    /// The device nodes it is on.
    nodes: Vec<String>,
}

impl Builder<'_> {
    /// The plan's problem for each of `unkept` on a disk being restored, or
    /// with --accept-empty the note of what is left to do; and a note for
    /// each of `old_signs`.  Before `unrecognised_problems`, which calls the
    /// names in `accepted` answered.
    pub(crate) fn boot_area_problems(&mut self) {
        // autorewritten
        let layout = self.layout;
        for a in unkept(&layout.v) {
            let accepted = self.opts.accept_empty.contains(&a.dev);
            if accepted {
                self.accepted.insert(a.dev.clone());
            }
            if self.names.mapping.target_of(&a.disk).is_none() {
                continue;
            }
            match (a.refused, accepted) {
                (false, _) => self.note_harmless_boot_area(&a),
                (true, true) => self.note_accepted_boot_area(&a),
                (true, false) => self.refuse_boot_area(&a),
            }
        }
        for (disk, text) in old_signs(&layout.v, &self.boot_files()) {
            if self.names.mapping.target_of(&disk).is_some() {
                self.notes.push(text);
            }
        }
    }

    fn note_harmless_boot_area(&mut self, a: &Area) {
        // illumos' format stage says it of an ESP it makes a FAT on.
        if self.fam == Some(Family::Illumos) && !a.no_fs {
            return;
        }
        self.notes.push(format!("{}; {}", a.head(), a.comes_back()));
    }

    fn note_accepted_boot_area(&mut self, a: &Area) {
        let again = self.boot_area_again(a);
        let again = again.map_or_else(String::new, |x| format!("; {x}"));
        self.notes.push(format!(
            "--accept-empty: {}; {}{again}",
            a.head(),
            a.comes_back()
        ));
    }

    fn refuse_boot_area(&mut self, a: &Area) {
        // autorewritten
        // DECISION(boot-area-missing): a boot area that the backup hasn't is refused until
        // --accept-empty, where the system may not start without it. Alternative: always
        // only a note. User, 2026-12-22.
        let text = format!(
            "{}; {}; {}, or give --accept-empty {} to restore without it",
            a.head(),
            a.comes_back(),
            a.fix(self.fam),
            a.dev
        );
        let again = self.boot_area_again(a);
        self.coded(
            Problem::new(ProblemCode::BootAreaMissing, text)
                .with("dev", a.dev.as_str())
                .with("what", a.what.as_str())
                .with("why", if a.unread { "unread" } else { "too_big" })
                .with("boots", a.boots.as_str())
                .with("loader", a.loader)
                .with("again", again),
        );
    }

    /// Where the boot files are that start the restored system.  FreeBSD's
    /// are the rescue system's.  `MidnightBSD`'s are its own, in what was
    /// restored: FreeBSD's know none of its partition types.  The user reads
    /// this once close has unmounted that, exported its pool and detached
    /// GELI's providers: the commands bring it all back, and take it down
    /// after.
    fn boot_files(&self) -> BootFiles {
        // autorewritten
        let v = &self.layout.v;
        if !is_midnightbsd(v) {
            return BootFiles::rescue();
        }
        let root = match v.get("storage").and_then(mounted_root) {
            Some(dataset) => self.own_zfs_root(&dataset),
            None => self.own_ufs_root(),
        };
        let geli: Vec<&str> = root
            .nodes
            .iter()
            .filter_map(|n| n.strip_suffix(".eli"))
            .collect();
        BootFiles {
            from: "from the restored system's own /boot, not this rescue system's, which doesn't know MidnightBSD's partition types",
            open: geli
                .iter()
                .map(|d| format!("geli attach {d} && "))
                .chain([root.mount])
                .collect(),
            close: [root.unmount]
                .into_iter()
                .chain(geli.iter().map(|d| format!(" && geli detach {d}.eli")))
                .collect(),
            root: OWN_ROOT_AT,
            esp: "/tmp/esp",
            make_esp: "mkdir -p /tmp/esp && ",
            know: if geli.is_empty() {
                "after load's close stage; "
            } else {
                "after load's close stage; geli attach takes a key file with -k; "
            },
        }
    }

    /// The restored root on ZFS, DATASET at the source.  Its pool was
    /// exported by close, so the import needs no -f.
    fn own_zfs_root(&self, dataset: &str) -> OwnRoot {
        // autorewritten
        let pool = dataset.split('/').next().unwrap_or_default();
        // Under a name of its own where a pool here has its name, as load
        // had it (`Mapping::pool_names`).
        let name_here = self.zname(pool);
        let import = if name_here == pool {
            shell_quote(pool)
        } else {
            format!("-t {} {}", shell_quote(pool), shell_quote(&name_here))
        };
        let nodes = arr(&self.layout.v, &["storage", "zfs", "pools_from_labels"])
            .iter()
            .filter(|p| s(p, "name") == Some(pool))
            .flat_map(|p| arr(p, &["member_devices"]))
            .filter_map(|d| self.names.dev(d.as_str()?))
            .collect();
        OwnRoot {
            mount: format!(
                "zpool import -N -o readonly=on -R {OWN_ROOT_AT} {import} && zfs mount {} && ",
                shell_quote(&self.zname(dataset))
            ),
            unmount: format!(" && zpool export {}", shell_quote(&name_here)),
            nodes,
        }
    }

    /// The restored root on UFS, by fstab's line for it; NODE where that
    /// gives no device.
    fn own_ufs_root(&self) -> OwnRoot {
        // autorewritten
        let node = arr(&self.layout.v, &["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file") == Some("/"))
            .and_then(|e| {
                let src = s(e, "resolves_to")?.to_string();
                self.names.dev(&fstab_src(self.layout, e, src))
            });
        OwnRoot {
            mount: format!(
                "mkdir -p {OWN_ROOT_AT} && mount -t ufs -o ro {} {OWN_ROOT_AT} && ",
                node.as_deref().unwrap_or("NODE")
            ),
            unmount: format!(" && umount {OWN_ROOT_AT}"),
            nodes: node.into_iter().collect(),
        }
    }

    /// What the user does about area A, accepted, once this restore is done.
    fn boot_area_again(&self, a: &Area) -> Option<String> {
        // autorewritten
        if a.boots == Boots::Yes {
            return None;
        }
        let freebsd = self.fam == Some(Family::FreeBsd);
        Some(match a.what {
            What::Esp if freebsd => self.freebsd_loader_again(a),
            What::Esp => {
                let make_fs = if a.no_fs {
                    "make a FAT file system on it and "
                } else {
                    ""
                };
                let file = self.boot_names().fallback_file;
                format!(
                    "before the first start by UEFI, {make_fs}put its boot loader (EFI/BOOT/{file}) there"
                )
            }
            What::BootCode if freebsd => format!(
                "if it doesn't start, {}",
                bootcode_again(&self.layout.v, &a.dev, &self.boot_files())
            ),
            What::Mbr if freebsd => self.freebsd_pmbr_again(),
            _ if a.boots == Boots::No => "put its boot code back from the system's own image or installer: it won't start before that"
                .into(),
            _ => "if it doesn't start by BIOS, put its boot code back from the system's own image or installer"
                .into(),
        })
    }

    /// The commands that put FreeBSD's loader on the restored ESP A.
    fn freebsd_loader_again(&self, a: &Area) -> String {
        // autorewritten
        let BootFiles {
            from,
            open,
            close,
            root,
            esp,
            make_esp,
            know,
        } = self.boot_files();
        let file = self.boot_names().fallback_file;
        let node = self.names.dev(&a.dev).unwrap_or_else(|| "NODE".into());
        let newfs = if a.no_fs {
            format!("newfs_msdos {node} && ")
        } else {
            String::new()
        };
        format!(
            "before the first start by UEFI, put its boot loader there {from}: {open}{newfs}{make_esp}mount -t msdosfs {node} {esp} && mkdir -p {esp}/EFI/BOOT && cp {root}/boot/loader.efi {esp}/EFI/BOOT/{file} && umount {esp}{close} ({know}as root)"
        )
    }

    /// The command that writes FreeBSD's boot code for a GPT disk's first
    /// sector (/boot/pmbr) on the restored disk.
    fn freebsd_pmbr_again(&self) -> String {
        // autorewritten
        let BootFiles {
            from,
            open,
            close,
            root,
            know,
            ..
        } = self.boot_files();
        format!(
            "if it doesn't start by BIOS, write it again {from}: {open}gpart bootcode -b {root}/boot/pmbr DISK{close} ({know}DISK: the new disk)"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::commands::{self, Built, Cmd};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Options, Parsed, Stage, parse_args};
    use crate::sys::FakeRunner;

    // ---- dumps ----

    const STOPPED: &str = "reading stopped at byte 0 of 512";
    const ESP: &str = crate::parttable::ESP;
    const GIB: u64 = 1 << 30;

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    /// The sample dump of GUEST.
    fn corpus(guest: &str) -> Value {
        let dir = env!("CARGO_MANIFEST_DIR");
        json(&std::fs::read_to_string(format!("{dir}/tests/corpus/{guest}/src.json")).unwrap())
    }

    /// A dump of nothing but a FAMILY started by MODE, and DISKS.
    fn small(family: &str, mode: &str, disks: &str) -> Value {
        json(&format!(
            r#"{{"os": {{"family": "{family}"}}, "firmware": {{"mode": "{mode}"}},
                "storage": {{"disks": {disks}}}}}"#
        ))
    }

    /// `small` with one disk, sd0, whose one partition, sd0a, has KEYS.
    fn small_partition(family: &str, mode: &str, keys: &str) -> Value {
        let disks = format!(r#"[{{"name": "sd0", "partitions": [{{"name": "sd0a", {keys}}}]}}]"#);
        small(family, mode, &disks)
    }

    fn disk(v: &mut Value, i: usize) -> &mut Value {
        v.at_mut(&["storage", "disks", &i.to_string()]).unwrap()
    }

    /// Partition I (from 0) of the first disk.
    fn part(v: &mut Value, i: usize) -> &mut Value {
        disk(v, 0).at_mut(&["partitions", &i.to_string()]).unwrap()
    }

    /// The first partition of a mirror's second disk.
    fn twin(v: &mut Value) -> &mut Value {
        disk(v, 1).at_mut(&["partitions", "0"]).unwrap()
    }

    fn remove(v: &mut Value, key: &str) {
        let Value::Obj(o) = v else {
            panic!("no object")
        };
        o.retain(|(k, _)| k != key);
    }

    /// Partition I's ESP as a dump that couldn't read it leaves it.
    fn unread_esp(v: &mut Value, i: usize) {
        let p = part(v, i);
        remove(p, "esp_image");
        remove(p, "esp_image_format");
        p.put("esp_image_error", STOPPED);
    }

    /// Partition I's ESP as a dump leaves one that holds too much.
    fn big_esp(v: &mut Value, i: usize) {
        unread_esp(v, i);
        remove(part(v, i), "esp_image_error");
        part(v, i).put("esp_image_too_big", true);
    }

    /// The `boot_code` of a boot partition an older bko-holt read as zeros.
    fn empty_code() -> Value {
        json(r#"{"kind": "empty", "image_b64": ""}"#)
    }

    /// The `boot_code` of a disk whose first sector couldn't be read.
    fn unread_sector() -> Value {
        crate::other::boot_code_obj(&[], "none").build()
    }

    fn started_by(v: &mut Value, mode: &str) {
        v.at_mut(&["firmware"]).unwrap().put("mode", mode);
        if let Some(l) = v.at_mut(&["boot", "loader"]) {
            l.put("firmware", mode);
        }
    }

    /// No mount and no fstab line of V has /boot/efi.
    fn unmount_esp(v: &mut Value) {
        for (list, at) in [("mounts", "target"), ("fstab", "file")] {
            v.at_mut(&["storage", list])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|m| m.get_str(at) != Some("/boot/efi"));
        }
    }

    /// GUEST as `MidnightBSD` would be, its ESP (if any) mounted nowhere.
    fn as_midnightbsd(guest: &str) -> Value {
        let text = corpus(guest).compact();
        let mut v = json(&text.replace(FREEBSD_BOOT, MIDNIGHTBSD_BOOT));
        let os = v.at_mut(&["os"]).unwrap();
        os.put("id", "midnightbsd");
        os.put("version_id", "4.1.0");
        unmount_esp(&mut v);
        v
    }

    // ---- plans ----

    fn options(args: &[&str]) -> Options {
        // autorewritten
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(args)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        o
    }

    /// The layout's first disk to sdq, and no other.
    fn first_to_sdq(l: &Layout) -> Mapping {
        Mapping {
            pairs: vec![(l.disks[0].name.clone(), "sdq".into())],
            ..Mapping::default()
        }
    }

    /// The plan of V with ARGS, its first disk mapped.
    fn plan(v: &Value, args: &[&str]) -> Built {
        let l = Layout::from_json(v.clone()).unwrap();
        commands::build(&l, &options(args), &first_to_sdq(&l))
    }

    fn missing(b: &Built) -> Vec<Problem> {
        let all = b.coded_problems().0.into_iter();
        all.filter(|p| p.code == ProblemCode::BootAreaMissing)
            .collect()
    }

    /// The one `boot_area_missing` problem of B, with no note beside it that
    /// says the same.
    #[track_caller]
    fn only_missing(b: &Built) -> Problem {
        let mut all = missing(b);
        assert_eq!(all.len(), 1, "{:?}", b.problems);
        let said = |n: &String| n.contains("the dump has no copy of");
        assert!(!b.notes.iter().any(said), "{:?}", b.notes);
        all.remove(0)
    }

    /// P's fields in their order, as JSON.
    fn fields(p: &Problem) -> String {
        Value::Obj(p.fields.clone()).compact()
    }

    fn field(p: &Problem, k: &str) -> Value {
        let found = p.fields.iter().find(|(n, _)| n == k);
        found.unwrap_or_else(|| panic!("no {k}")).1.clone()
    }

    #[track_caller]
    fn assert_note(b: &Built, note: &str) {
        assert!(
            b.notes.iter().any(|n| n == note),
            "no {note}\nin {:#?}",
            b.notes
        );
    }

    fn shells(cmds: &[Cmd]) -> Vec<String> {
        cmds.iter().map(Cmd::shell).collect()
    }

    /// Whether a command of stage ST is explained with WHY.
    fn explains(b: &Built, st: Stage, why: &str) -> bool {
        let mut whys = b.stage(st).iter().filter_map(|c| c.why.as_deref());
        whys.any(|w| w.contains(why))
    }

    // ---- the areas with no copy ----

    /// WHAT on sd0a of sd0, unread for the error E: refused, nothing sure.
    fn area(what: What) -> Area {
        // autorewritten
        Area {
            dev: "sd0a".into(),
            disk: "sd0".into(),
            what,
            why: "couldn't be read whole (E)".into(),
            unread: true,
            boots: Boots::Unsure,
            loader: false,
            refused: true,
            no_fs: false,
        }
    }

    #[test]
    fn the_words_of_fields() {
        // autorewritten
        let whats = [
            What::Esp,
            What::BootCode,
            What::Mbr,
            What::Gap,
            What::Image("X"),
        ];
        assert_eq!(
            whats.map(What::as_str),
            ["esp", "boot_code", "mbr", "gap", "boot_areas"]
        );
        let boots = [Boots::Yes, Boots::Unsure, Boots::No];
        assert_eq!(boots.map(Boots::as_str), ["yes", "unsure", "no"]);
    }

    /// No sample dump says anything of its boot areas.
    #[test]
    fn a_whole_dump_says_nothing() {
        // autorewritten
        let dir = format!("{}/tests/corpus", env!("CARGO_MANIFEST_DIR"));
        let mut dumps = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path().join("src.json");
            if !p.is_file() {
                continue;
            }
            dumps += 1;
            let v = json(&std::fs::read_to_string(&p).unwrap());
            assert_eq!(unkept(&v), [], "{}", p.display());
            assert_eq!(dump_warnings(&v), [], "{}", p.display());
            assert_eq!(old_signs(&v, &BootFiles::rescue()), [], "{}", p.display());
        }
        assert!(dumps > 20, "{dumps}");
    }

    /// Either of the two places says UEFI; BIOS only where neither does and
    /// the dump could tell.
    #[test]
    fn which_firmware_started_the_source() {
        // autorewritten
        for (loader, mode, by_uefi, by_bios) in [
            ("null", r#""uefi""#, true, false),
            (r#""uefi""#, "null", true, false),
            (r#""uefi""#, r#""bios""#, true, false),
            (r#""bios""#, r#""bios""#, false, true),
            (r#""bios""#, r#""unknown""#, false, false),
            (r#""bios""#, "null", false, false),
            ("null", "null", false, false),
        ] {
            let v = json(&format!(
                r#"{{"boot": {{"loader": {{"firmware": {loader}}}}}, "firmware": {{"mode": {mode}}}}}"#
            ));
            assert_eq!((uefi(&v), bios(&v)), (by_uefi, by_bios), "{loader} {mode}");
        }
        assert!(!uefi(&json("{}")) && !bios(&json("{}")));
    }

    #[test]
    fn what_isnt_there_is_none_or_empty() {
        let v = json(r#"{"a": "x", "n": 1, "l": {"m": [1, 2]}}"#);
        assert_eq!(
            (s(&v, "a"), s(&v, "n"), s(&v, "b")),
            (Some("x"), None, None)
        );
        assert_eq!(arr(&v, &["l", "m"]).len(), 2);
        assert!(arr(&v, &["l"]).is_empty() && arr(&v, &["l", "x"]).is_empty());
    }

    /// The disk's own code comes first, then each partition's; what has no
    /// name is left out.
    #[test]
    fn unread_code_in_the_order_of_the_disks() {
        // autorewritten
        const DISKS: &str = r#"[
            {"name": "sd0", "boot_code": {"error": "E1", "gap_error": "E2"}, "partitions": [
                {"name": "sd0a", "boot_code": {"error": "E3"}, "esp_image_error": "E4"},
                {"boot_code": {"error": "no name"}, "esp_image_error": "no name"},
                {"name": "sd0b", "boot_code": {"kind": "empty"}},
                {"name": "sd0c", "boot_code": {"error": "E5"}}]},
            {"boot_code": {"error": "no name"}, "partitions": [
                {"name": "x", "boot_code": {"error": "of a disk with no name"}}]},
            {"name": "sd1", "boot_code": {"gap_error": "E6"}}]"#;
        let v = small("redox", "bios", DISKS);
        let found: Vec<_> = unkept(&v)
            .into_iter()
            .map(|a| (a.dev, a.disk, a.what, a.why))
            .collect();
        let want = [
            ("sd0", "sd0", What::Mbr, "E1"),
            ("sd0", "sd0", What::Gap, "E2"),
            ("sd0a", "sd0", What::BootCode, "E3"),
            ("sd0a", "sd0", What::Esp, "E4"),
            ("sd0c", "sd0", What::BootCode, "E5"),
            ("sd1", "sd1", What::Gap, "E6"),
        ]
        .map(|(dev, disk, what, e)| {
            (
                dev.to_string(),
                disk.to_string(),
                what,
                format!("couldn't be read whole ({e})"),
            )
        });
        assert_eq!(found, want);
        // Another system's table isn't write-table's to put back, nor one of
        // a dump that doesn't say whose it is.
        assert_eq!(unkept(&small("linux", "bios", DISKS)), []);
        let mut nobodys = v;
        remove(&mut nobodys, "os");
        assert_eq!(unkept(&nobodys), []);
        // illumos' installboot writes the first sector, not the gap.
        let illumos = unkept(&small("illumos", "bios", DISKS));
        assert_eq!((illumos.len(), illumos[0].what), (5, What::Gap));
        assert!(illumos.iter().all(|a| a.what != What::Mbr));
    }

    /// Only FreeBSD says for sure that UEFI started it, without the code.
    /// It is refused all the same.
    #[test]
    fn whether_a_system_starts_without_its_boot_code() {
        // autorewritten
        for (family, mode, boots) in [
            ("freebsd", "uefi", Boots::Yes),
            ("freebsd", "bios", Boots::Unsure),
            ("freebsd", "unknown", Boots::Unsure),
            ("netbsd", "uefi", Boots::Unsure),
            ("illumos", "uefi", Boots::Unsure),
        ] {
            let v = small_partition(
                family,
                mode,
                r#""boot_code": {"error": "E"}, "content": null"#,
            );
            let want = Area {
                boots,
                ..area(What::BootCode)
            };
            assert_eq!(unkept(&v), [want], "{family} {mode}");
        }
    }

    /// Of each system's ESP: whether load puts a loader on it, whether the
    /// source started without it, and whether one too big to keep is refused
    /// (an unread one always is).
    #[test]
    fn what_becomes_of_each_systems_esp() {
        // autorewritten
        const OTHER_TYPE: &str = "0xef";
        // In capitals: types are compared whatever their case.
        const ESP: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
        use Boots::{Unsure, Yes};
        for (family, mode, ptype, loader, boots, big_refused) in [
            ("freebsd", "uefi", ESP, false, Unsure, true),
            ("freebsd", "bios", ESP, false, Yes, true),
            ("freebsd", "unknown", ESP, false, Unsure, true),
            ("netbsd", "uefi", ESP, true, Yes, false),
            ("netbsd", "uefi", OTHER_TYPE, false, Unsure, false),
            ("netbsd", "bios", ESP, false, Yes, false),
            ("openbsd", "uefi", ESP, true, Yes, false),
            ("openbsd", "uefi", OTHER_TYPE, false, Unsure, false),
            ("openbsd", "bios", OTHER_TYPE, false, Yes, false),
            ("illumos", "uefi", ESP, true, Yes, false),
            ("illumos", "uefi", OTHER_TYPE, true, Yes, false),
            ("illumos", "bios", ESP, false, Yes, false),
            ("illumos", "unknown", ESP, false, Unsure, false),
            ("dragonfly", "uefi", ESP, false, Unsure, true),
            ("dragonfly", "bios", ESP, false, Yes, true),
            ("haiku", "uefi", ESP, false, Unsure, true),
            ("haiku", "bios", ESP, false, Unsure, true),
            ("redox", "bios", ESP, false, Unsure, true),
            ("genode", "bios", ESP, false, Unsure, true),
        ] {
            let keys =
                |mark: &str| format!(r#""type": "{ptype}", "content": {{"type": "vfat"}}, {mark}"#);
            let unread = small_partition(family, mode, &keys(r#""esp_image_error": "E""#));
            let want = Area {
                boots,
                loader,
                ..area(What::Esp)
            };
            assert_eq!(
                unkept(&unread),
                std::slice::from_ref(&want),
                "{family} {mode}"
            );
            let big = small_partition(family, mode, &keys(r#""esp_image_too_big": true"#));
            let want = Area {
                why: "holds over 64 MiB, more than a dump keeps".into(),
                unread: false,
                refused: big_refused,
                ..want
            };
            assert_eq!(unkept(&big), [want], "{family} {mode}");
        }
        // One without a type isn't known to be on a GPT.
        let untyped = r#""content": {"type": "vfat"}, "esp_image_error": "E""#;
        for family in ["netbsd", "openbsd"] {
            let v = small_partition(family, "uefi", untyped);
            assert_eq!(unkept(&v), [area(What::Esp)], "{family}");
        }
    }

    /// With no file system known on it, load makes none, so has no place for
    /// a loader; the source started by BIOS still did without.
    #[test]
    fn an_esp_of_no_known_file_system_gets_no_loader() {
        // autorewritten
        for content in [r#""content": null, "#, ""] {
            for (mode, boots) in [("uefi", Boots::Unsure), ("bios", Boots::Yes)] {
                let keys = format!(r#""type": "{ESP}", {content}"esp_image_error": "E""#);
                let a = &unkept(&small_partition("netbsd", mode, &keys))[0];
                assert_eq!(
                    (a.no_fs, a.loader, a.boots),
                    (true, false, boots),
                    "{content}{mode}"
                );
            }
        }
    }

    /// Of the two limits, the partition's size is named where that is over
    /// 4 GiB; a read error goes before either.
    #[test]
    fn why_an_esp_has_no_copy() {
        // autorewritten
        const HOLDS: &str = "holds over 64 MiB, more than a dump keeps";
        const OVER: &str = "is over 4 GiB, more than a dump keeps";
        let why = |keys: &str| {
            let a = unkept(&small_partition("redox", "bios", keys)).remove(0);
            (a.why, a.unread)
        };
        let big = |size: u64| format!(r#""esp_image_too_big": true, "size_bytes": {size}"#);
        assert_eq!(why(&big(4 * GIB)), (HOLDS.into(), false));
        assert_eq!(why(&big(4 * GIB + 1)), (OVER.into(), false));
        assert_eq!(why(r#""esp_image_too_big": true"#), (HOLDS.into(), false));
        let both = format!(r#"{}, "esp_image_error": "E""#, big(5 * GIB));
        assert_eq!(why(&both), ("couldn't be read whole (E)".into(), true));
        for kept in [
            r#""esp_image": [], "esp_image_error": "E""#,
            r#""esp_image": null, "esp_image_too_big": true"#,
            r#""esp_image_too_big": false"#,
            r#""esp_image_too_big": "yes""#,
        ] {
            assert_eq!(
                unkept(&small_partition("redox", "bios", kept)),
                [],
                "{kept}"
            );
        }
    }

    /// One that fstab names, with nothing recognised on it, is
    /// `fs_unrecognised`'s; the first sector's code of a disk that it names
    /// isn't.
    #[test]
    fn an_unrecognised_esp_that_fstab_names_is_not_said_twice() {
        // autorewritten
        let said = |disk: &str, named: &str| {
            let mut v = small(
                "freebsd",
                "bios",
                &format!(r#"[{{"name": "sd0", {disk}}}]"#),
            );
            let line =
                format!(r#"[{{"file": "/x", "type": "msdosfs", "resolves_to": "{named}"}}]"#);
            v.at_mut(&["storage"]).unwrap().put("fstab", json(&line));
            unkept(&v).len()
        };
        let esp = |content: &str| {
            format!(
                r#""partitions": [{{"name": "sd0a", "content": {content}, "esp_image_error": "E"}}]"#
            )
        };
        assert_eq!(said(&esp("null"), "sd0a"), 0);
        assert_eq!(said(&esp("null"), "sd0b"), 1);
        assert_eq!(said(&esp(r#"{"type": "vfat"}"#), "sd0a"), 1);
        assert_eq!(
            said(r#""content": null, "boot_code": {"error": "E"}"#, "sd0"),
            1
        );
    }

    /// The images' (`IMAGES`): refused but where UEFI started the
    /// source, and a 32-bit image always.  They come before the disks' own.
    #[test]
    fn unread_boot_areas_of_images() {
        // autorewritten
        const I686: &str = r#", "boot": {"arch_cfg": {"arch": "i686"}}"#;
        const X64: &str = r#", "boot": {"arch_cfg": {"arch": "x86_64"}}"#;
        let image = |key: &str, mode: &str, more: &str| {
            json(&format!(
                r#"{{"firmware": {{"mode": "{mode}"}}, "boot": {{"{key}": {{"disk": "vda", "boot_areas_error": "E"{more}}}}}}}"#
            ))
        };
        for (key, who) in [
            ("tinyhat", "Tiny Hat"),
            ("easyos", "EasyOS"),
            ("snapcore", "Ubuntu Core"),
        ] {
            for (mode, more, boots, refused) in [
                ("uefi", "", Boots::Yes, false),
                ("uefi", X64, Boots::Yes, false),
                ("bios", "", Boots::Unsure, true),
                ("unknown", X64, Boots::Unsure, true),
                ("uefi", I686, Boots::No, true),
                ("bios", I686, Boots::No, true),
            ] {
                let want = Area {
                    dev: "vda".into(),
                    disk: "vda".into(),
                    boots,
                    refused,
                    ..area(What::Image(who))
                };
                assert_eq!(
                    unkept(&image(key, mode, more)),
                    [want],
                    "{key} {mode} {more}"
                );
            }
            let mut v = image(key, "bios", "");
            remove(v.at_mut(&["boot", key]).unwrap(), "disk");
            assert_eq!(unkept(&v), []);
            let mut v = image(key, "bios", "");
            v.at_mut(&["boot", key])
                .unwrap()
                .put("boot_areas_error", Value::Null);
            assert_eq!(unkept(&v), []);
        }
        let mut v = small(
            "redox",
            "bios",
            r#"[{"name": "sd0", "boot_code": {"error": "E"}}]"#,
        );
        v.put(
            "boot",
            json(
                r#"{"snapcore": {"disk": "c", "boot_areas_error": "E"},
                    "easyos": {"disk": "b", "boot_areas_error": "E"},
                    "tinyhat": {"disk": "a", "boot_areas_error": "E"}}"#,
            ),
        );
        let devs: Vec<String> = unkept(&v).into_iter().map(|a| a.dev).collect();
        assert_eq!(devs, ["a", "b", "c", "sd0"]);
    }

    // ---- what is said of an area ----

    #[test]
    fn the_head_names_the_area_and_why() {
        // autorewritten
        for (what, says) in [
            (
                What::Esp,
                "sd0a: this EFI system partition was mounted nowhere, so its files aren't in the backup, and the dump has no copy of it: it couldn't be read whole (E)",
            ),
            (
                What::BootCode,
                "sd0a: the dump has no copy of this partition's boot code: it couldn't be read whole (E)",
            ),
            (
                What::Mbr,
                "sd0a: the dump has no copy of the boot code in its first sector: it couldn't be read whole (E)",
            ),
            (
                What::Gap,
                "sd0a: the dump has no copy of the boot code between its MBR and its first partition: it couldn't be read whole (E)",
            ),
            (
                What::Image("Tiny Hat"),
                "Tiny Hat: the dump has no copy of sd0a's boot areas, the MBR's boot code and GRUB's core.img in the gap after it: they couldn't be read whole (E)",
            ),
            (
                What::Image("EasyOS"),
                "EasyOS: the dump has no copy of sd0a's boot areas, the MBR's boot code and Limine's stage 2 in the gap after it: they couldn't be read whole (E)",
            ),
            (
                What::Image("Ubuntu Core"),
                "Ubuntu Core: the dump has no copy of sd0a's boot areas, the MBR's boot code and BIOS Boot's core.img: they couldn't be read whole (E)",
            ),
        ] {
            assert_eq!(area(what).head(), says);
        }
    }

    #[test]
    fn what_comes_back_and_whether_it_starts() {
        // autorewritten
        const NO_LOADER: &str =
            ", and the restored machine may not start until its boot loader is put there";
        const BY_BIOS: &str = " (the source started by BIOS, without it)";
        let esp = |boots, loader, no_fs| {
            Area {
                boots,
                loader,
                no_fs,
                ..area(What::Esp)
            }
            .comes_back()
        };
        assert_eq!(
            esp(Boots::Yes, true, false),
            "the restore makes it anew with this system's own boot loader and nothing else"
        );
        assert_eq!(
            esp(Boots::Yes, false, false),
            format!("the restore makes it anew, empty{BY_BIOS}")
        );
        assert_eq!(
            esp(Boots::Unsure, false, false),
            format!("the restore makes it anew, empty{NO_LOADER}")
        );
        assert_eq!(
            esp(Boots::Yes, false, true),
            format!("the restore makes no file system there{BY_BIOS}")
        );
        assert_eq!(
            esp(Boots::Unsure, false, true),
            format!("the restore makes no file system there{NO_LOADER}")
        );
        let of = |what, boots| {
            Area {
                boots,
                ..area(what)
            }
            .comes_back()
        };
        for what in [What::BootCode, What::Mbr, What::Gap] {
            assert_eq!(
                of(what, Boots::Yes),
                "the restore writes none there (the source started by UEFI, without it)"
            );
            assert_eq!(
                of(what, Boots::Unsure),
                "the restore writes none there, and the restored machine may not start by BIOS"
            );
        }
        for (boots, says) in [
            (
                Boots::Yes,
                "the restore writes none, so the restored disk boots by UEFI only",
            ),
            (
                Boots::Unsure,
                "the restore writes none, and the restored disk boots by UEFI only, though the source boots by BIOS",
            ),
            (
                Boots::No,
                "the restore writes none, and the restored disk won't start: this 32-bit image boots by BIOS only",
            ),
        ] {
            assert_eq!(of(What::Image("EasyOS"), boots), says);
        }
    }

    #[test]
    fn how_to_get_it_into_a_backup() {
        // autorewritten
        let unread = area(What::Esp);
        let big = Area {
            unread: false,
            ..area(What::Esp)
        };
        for fam in [None, Some(Family::FreeBsd), Some(Family::Redox)] {
            assert_eq!(
                unread.fix(fam),
                "dump and back up again (a second try may read it)"
            );
        }
        assert_eq!(
            big.fix(Some(Family::FreeBsd)),
            "mount it, then dump and back up again, so that its files are in the backup"
        );
        assert_eq!(
            big.fix(Some(Family::Redox)),
            "copy its files to another place first"
        );
        assert_eq!(big.fix(None), "copy its files to another place first");
    }

    /// Only of the disks asked about, and only code that write-table writes.
    #[test]
    fn what_wasnt_written_with_the_tables() {
        // autorewritten
        let mut v = small(
            "freebsd",
            "bios",
            r#"[{"name": "sd0", "boot_code": {"error": "E", "gap_error": "E"}, "partitions": [
                    {"name": "sd0a", "boot_code": {"error": "E"}}]},
                {"name": "sd1", "partitions": [{"name": "sd1a", "boot_code": {"error": "E"}}]},
                {"name": "sd2", "partitions": [{"name": "sd2a", "esp_image_error": "E"}]}]"#,
        );
        v.put(
            "boot",
            json(r#"{"easyos": {"disk": "sd2", "boot_areas_error": "E"}}"#),
        );
        assert_eq!(
            but_unread_code(&v, &["sd1"]),
            " (but not sd1a's, which the dump has no copy of)"
        );
        assert_eq!(
            but_unread_code(&v, &["sd1", "sd0"]),
            " (but not the code in sd0's first sector or the code in the gap after sd0's MBR or sd0a's or sd1a's, which the dump has no copy of)"
        );
        for none in [&["sd2"][..], &["sd0a"], &[]] {
            assert_eq!(but_unread_code(&v, none), "", "{none:?}");
        }
    }

    /// `dump` warns of each area, and marks those that load refuses.
    #[test]
    fn dump_warns_of_each() {
        // autorewritten
        const REFUSED: &str = "sd0: the dump has no copy of the boot code between its MBR and its first partition: it couldn't be read whole (E); the restore writes none there, and the restored machine may not start by BIOS; bko-holt load refuses this layout unless given --accept-empty sd0; dump and back up again (a second try may read it)";
        const SAID: &str = "sd0a: this EFI system partition was mounted nowhere, so its files aren't in the backup, and the dump has no copy of it: it holds over 64 MiB, more than a dump keeps; the restore makes it anew, empty (the source started by BIOS, without it); copy its files to another place first";
        let v = small(
            "netbsd",
            "bios",
            r#"[{"name": "sd0", "boot_code": {"gap_error": "E"}, "partitions": [
                {"name": "sd0a", "content": {"type": "vfat"}, "esp_image_too_big": true}]}]"#,
        );
        assert_eq!(
            dump_warnings(&v),
            [(REFUSED.to_string(), true), (SAID.to_string(), false)]
        );
        let sys = Sys::new("/nonexistent", Box::new(FakeRunner::default()), false);
        warn(&sys, &v);
        assert_eq!(sys.warnings(), [REFUSED, SAID]);
        assert_eq!(
            Value::from(sys.restore_refused().unwrap()),
            json(&format!(
                r#"[{{"text": "{REFUSED}", "accept": "--accept-empty"}}]"#
            ))
        );
        // FreeBSD's fix for one too big is its own.
        let v = small_partition("freebsd", "uefi", r#""esp_image_too_big": true"#);
        let (text, refused) = dump_warnings(&v).remove(0);
        assert!(refused);
        assert!(
            text.ends_with("; bko-holt load refuses this layout unless given --accept-empty sd0a; mount it, then dump and back up again, so that its files are in the backup"),
            "{text}"
        );
    }

    // ---- an older dump's signs, and FreeBSD's boot code ----

    fn damaged(dev: &str) -> String {
        format!(
            "WARNING: {dev}: the dump's copy of this EFI system partition may be damaged: a read error stopped the look at its FAT (the FAT can't be read), and that bko-holt kept zeros for what it couldn't read; it is written back as it is, so if the restored machine doesn't start, put its boot loader there again"
        )
    }

    /// DEV's sign, of type TY, with what to do.
    fn codeless(dev: &str, ty: &str, again: &str) -> String {
        format!(
            "WARNING: {dev}: the dump found no boot code in this {ty} partition, though the source started by BIOS: an older bko-holt said that of one it couldn't read too; if the restored machine doesn't start, {again}"
        )
    }

    fn sign(disk: &str, text: String) -> (String, String) {
        (disk.to_string(), text)
    }

    /// An ESP kept raw since its FAT couldn't be read, on any of the systems
    /// whose table load writes.
    #[test]
    fn an_esp_kept_with_a_read_error() {
        // autorewritten
        const RAW: &str = r#""esp_image_format": {"kind": "raw", "why": "the FAT can't be read"}"#;
        let of = |family: &str, keys: &str| {
            old_signs(&small_partition(family, "uefi", keys), &BootFiles::rescue())
        };
        let kept = format!(r#""esp_image": [], {RAW}"#);
        for family in ["freebsd", "redox", "illumos"] {
            assert_eq!(
                of(family, &kept),
                [sign("sd0", damaged("sd0a"))],
                "{family}"
            );
        }
        assert_eq!(of("linux", &kept), []);
        let mut nobodys = small_partition("redox", "uefi", &kept);
        remove(&mut nobodys, "os");
        assert_eq!(old_signs(&nobodys, &BootFiles::rescue()), []);
        assert_eq!(of("redox", RAW), []);
        assert_eq!(
            of(
                "redox",
                &kept.replace("can't be read", "can't be read: not FAT")
            ),
            []
        );
    }

    /// Zeros in every boot partition of a FreeBSD that BIOS started; first
    /// come the ESPs of all disks.
    #[test]
    fn freebsds_boot_partitions_all_without_code() {
        // autorewritten
        const AGAIN: &str = "write it again from this rescue system: gpart bootcode -p /boot/gptboot -i N DISK (DISK: the new disk)";
        let upper = FREEBSD_BOOT.to_ascii_uppercase();
        let disks = format!(
            r#"[{{"name": "sd0", "partitions": [
                    {{"name": "sd0a", "type": "{upper}", "boot_code": {{"kind": "empty"}}}},
                    {{"name": "no type"}}, {{"name": "nor here", "boot_code": {{"kind": "empty"}}}}]}},
                {{"name": "sd1", "partitions": [
                    {{"name": "sd1a", "type": "{FREEBSD_BOOT}", "boot_code": {{"kind": "empty"}}}},
                    {{"name": "sd1b", "type": "{ESP}", "esp_image": [],
                      "esp_image_format": {{"why": "the FAT can't be read"}}}}]}}]"#
        );
        let files = BootFiles::rescue();
        let code = |dev: &str| codeless(dev, "freebsd-boot", AGAIN);
        assert_eq!(
            old_signs(&small("freebsd", "bios", &disks), &files),
            [
                sign("sd1", damaged("sd1b")),
                sign("sd0", code("sd0a")),
                sign("sd1", code("sd1a"))
            ]
        );
        // Not where BIOS isn't said to have started it, or not FreeBSD.
        for (family, mode) in [
            ("freebsd", "uefi"),
            ("freebsd", "unknown"),
            ("dragonfly", "bios"),
        ] {
            let signs = old_signs(&small(family, mode, &disks), &files);
            assert_eq!(signs, [sign("sd1", damaged("sd1b"))], "{family} {mode}");
        }
        // One with code, or not said to be empty, started it.
        for started in [
            r#"{"kind": "gptboot"}"#,
            r#"{"kind": "unread", "error": "E"}"#,
            "null",
        ] {
            let mut v = small("freebsd", "bios", &disks);
            part(&mut v, 0).put("boot_code", json(started));
            assert_eq!(
                old_signs(&v, &files),
                [sign("sd1", damaged("sd1b"))],
                "{started}"
            );
        }
    }

    /// What has no name is called "", the disk and the partition alike.
    #[test]
    fn signs_of_what_has_no_name() {
        // autorewritten
        let keys = format!(
            r#""type": "{FREEBSD_BOOT}", "number": 8, "boot_code": {{"kind": "empty"}},
                "esp_image": [], "esp_image_format": {{"why": "the FAT can't be read"}}"#
        );
        let disks = format!(
            r#"[{{"name": "sd0", "partitions": [{{{keys}}}]}},
                {{"partitions": [{{"name": "x", {keys}}}]}}]"#
        );
        let code = |dev: &str, n: &str| {
            let again = format!(
                "write it again from this rescue system: gpart bootcode -p /boot/gptboot -i {n} DISK (DISK: the new disk)"
            );
            codeless(dev, "freebsd-boot", &again)
        };
        assert_eq!(
            old_signs(&small("freebsd", "bios", &disks), &BootFiles::rescue()),
            [
                sign("sd0", damaged("")),
                sign("", damaged("x")),
                sign("sd0", code("", "N")),
                sign("", code("x", "8")),
            ]
        );
    }

    /// A mirror's twin has the code: nothing to say.
    #[test]
    fn a_mirrors_boot_partitions() {
        // autorewritten
        const AGAIN: &str = "write it again from this rescue system: gpart bootcode -p /boot/gptzfsboot -i 1 DISK (DISK: the new disk)";
        let mut v = corpus("freebsd15-mirror");
        part(&mut v, 0).put("boot_code", empty_code());
        assert_eq!(old_signs(&v, &BootFiles::rescue()), []);
        twin(&mut v).put("boot_code", empty_code());
        let says = |dev: &str| codeless(dev, "freebsd-boot", AGAIN);
        assert_eq!(
            old_signs(&v, &BootFiles::rescue()),
            [
                sign("vtbd0", says("vtbd0p1")),
                sign("vtbd1", says("vtbd1p1"))
            ]
        );
        // The plan says it of the disk that is restored only.
        let b = plan(&v, &[]);
        assert_note(&b, &says("vtbd0p1"));
        assert!(
            !b.notes
                .iter()
                .any(|n| n.contains("vtbd1p1: the dump found")),
            "{:?}",
            b.notes
        );
        started_by(&mut v, "uefi");
        assert_eq!(old_signs(&v, &BootFiles::rescue()), []);
    }

    /// A disk FreeBSD and `MidnightBSD` share has a boot partition of each.
    /// Only the dumped system's own counts, and only it is given that
    /// system's boot files.
    #[test]
    fn a_shared_disks_other_boot_partition_isnt_its_own() {
        // autorewritten
        const MIRROR: &str = "freebsd15-mirror";
        let files = BootFiles::rescue();
        for (mut v, own, theirs) in [
            (corpus(MIRROR), FREEBSD_BOOT, MIDNIGHTBSD_BOOT),
            (as_midnightbsd(MIRROR), MIDNIGHTBSD_BOOT, FREEBSD_BOOT),
        ] {
            let [own_name, their_name] = [own, theirs].map(|t| boot_type(t).unwrap());
            assert_eq!(own_boot_type(&v), own);
            twin(&mut v).put("type", theirs);
            assert_eq!(old_signs(&v, &files), []);
            let again = "write it again from this rescue system: gpart bootcode -p /boot/gptzfsboot -i 1 DISK (DISK: the new disk)";
            assert_eq!(bootcode_again(&v, "vtbd0p1", &files), again);
            // Unread, theirs is asked about, without this system's files.
            assert_eq!(
                bootcode_again(&v, "vtbd1p1", &files),
                format!(
                    "put its boot code back from the system it belongs to: this {their_name} partition doesn't start the one restored"
                )
            );
            // Its own has no code: theirs, which has, doesn't hide it.
            let mut empty = v.clone();
            part(&mut empty, 0).put("boot_code", empty_code());
            assert_eq!(
                old_signs(&empty, &files),
                [sign("vtbd0", codeless("vtbd0p1", own_name, again))]
            );
            // Theirs has none: nothing to say of this system.
            twin(&mut v).put("boot_code", empty_code());
            assert_eq!(old_signs(&v, &files), []);
        }
    }

    /// The file is that of the root's file system, the number the
    /// partition's, or N where the dump has none.
    #[test]
    fn the_command_for_a_boot_partition() {
        // autorewritten
        let mut v = small_partition("freebsd", "bios", r#""number": 7"#);
        let files = BootFiles {
            from: "FROM",
            open: "OPEN && ".into(),
            close: " && CLOSE".into(),
            root: "/r",
            esp: "unused",
            make_esp: "unused",
            know: "KNOW; ",
        };
        let says = |file: &str, n: &str| {
            format!(
                "write it again FROM: OPEN && gpart bootcode -p /r/boot/{file} -i {n} DISK && CLOSE (KNOW; DISK: the new disk)"
            )
        };
        assert_eq!(bootcode_again(&v, "sd0a", &files), says("gptboot", "7"));
        assert_eq!(bootcode_again(&v, "sd9", &files), says("gptboot", "N"));
        for (mounts, file) in [
            (
                r#"[{"target": "/x", "fstype": "zfs"}, {"target": "/", "fstype": "ufs"}]"#,
                "gptboot",
            ),
            (
                r#"[{"target": "/x", "fstype": "ufs"}, {"target": "/", "fstype": "zfs"}]"#,
                "gptzfsboot",
            ),
        ] {
            v.at_mut(&["storage"]).unwrap().put("mounts", json(mounts));
            assert_eq!(bootcode_again(&v, "sd0a", &files), says(file, "7"));
        }
        // Types are compared whatever their case.
        for (ptype, own) in [(FREEBSD_BOOT, true), (MIDNIGHTBSD_BOOT, false), (ESP, true)] {
            part(&mut v, 0).put("type", ptype.to_ascii_uppercase());
            let again = bootcode_again(&v, "sd0a", &files);
            assert_eq!(again.starts_with("write it again"), own, "{again}");
        }
    }

    // ---- load's plan ----

    const HOLDS_TOO_MUCH: &str = "holds over 64 MiB, more than a dump keeps";
    const WITH_LOADER: &str =
        "the restore makes it anew with this system's own boot loader and nothing else";
    const EMPTY: &str = "the restore makes it anew, empty, and the restored machine may not start until its boot loader is put there";
    const NO_FS: &str = "the restore makes no file system there, and the restored machine may not start until its boot loader is put there";

    /// What is said of ESP DEV, which has no copy for WHY and COMES BACK so.
    fn lost_esp(dev: &str, why: &str, comes_back: &str) -> String {
        format!(
            "{dev}: this EFI system partition was mounted nowhere, so its files aren't in the backup, and the dump has no copy of it: it {why}; {comes_back}"
        )
    }

    /// An ESP the dump couldn't read, on each of the systems whose dump keeps
    /// one: a warning, a coded problem with nothing planned past it, and with
    /// --accept-empty a note.
    #[test]
    fn an_unread_esp_is_refused_unless_accepted() {
        // autorewritten
        const BY_BIOS: &str =
            "the restore makes it anew, empty (the source started by BIOS, without it)";
        const PUT: &str =
            "before the first start by UEFI, put its boot loader (EFI/BOOT/BOOTX64.EFI) there";
        for (guest, i, dev, says, boots, again) in [
            ("alpinebsd", 0, "dk0", WITH_LOADER, "yes", None),
            ("oi2610", 0, "c2t0d0s0", WITH_LOADER, "yes", None),
            ("omnios58", 0, "c3t0d0s0", BY_BIOS, "yes", None),
            ("redox", 1, "vdb2", EMPTY, "unsure", Some(PUT)),
            ("sculpt2610", 1, "vdb2", EMPTY, "unsure", Some(PUT)),
        ] {
            let mut v = corpus(guest);
            let base = plan(&v, &[]);
            assert!(missing(&base).is_empty(), "{guest}");
            unread_esp(&mut v, i);
            let head = lost_esp(dev, &format!("couldn't be read whole ({STOPPED})"), says);
            let fix = "dump and back up again (a second try may read it)";
            assert_eq!(
                dump_warnings(&v),
                [(
                    format!(
                        "{head}; bko-holt load refuses this layout unless given --accept-empty {dev}; {fix}"
                    ),
                    true
                )]
            );
            let b = plan(&v, &[]);
            let m = only_missing(&b);
            assert_eq!(
                b.problems.len(),
                base.problems.len() + 1,
                "{guest}: {:?}",
                b.problems
            );
            assert_eq!(
                m.text,
                format!("{head}; {fix}, or give --accept-empty {dev} to restore without it")
            );
            let again_field = again.map_or("null".to_string(), |a| format!("\"{a}\""));
            assert_eq!(
                fields(&m),
                format!(
                    r#"{{"dev":"{dev}","what":"esp","why":"unread","boots":"{boots}","loader":{},"again":{again_field}}}"#,
                    says == WITH_LOADER
                )
            );
            let b = plan(&v, &["--accept-empty", dev]);
            assert_eq!(b.problems, base.problems, "{guest}");
            let then = again.map_or(String::new(), |a| format!("; {a}"));
            assert_note(&b, &format!("--accept-empty: {head}{then}"));
        }
    }

    /// The flag naming a partition the dump did read is still wrong, and so
    /// is another name beside the right one.  On a disk that isn't restored
    /// nothing is asked, and the name isn't wrong.
    #[test]
    fn accept_empty_takes_the_names_of_unkept_areas_only() {
        // autorewritten
        let unknown = |b: &Built, n: &str| {
            let start = format!("--accept-empty {n}: ");
            b.problems.iter().any(|p| p.starts_with(&start))
        };
        let mut v = corpus("redox");
        assert!(unknown(&plan(&v, &["--accept-empty", "vdb2"]), "vdb2"));
        unread_esp(&mut v, 1);
        let b = plan(&v, &["--accept-empty", "vdb2", "--accept-empty", "vdb1"]);
        assert!(
            !unknown(&b, "vdb2") && unknown(&b, "vdb1"),
            "{:?}",
            b.problems
        );
        assert!(missing(&b).is_empty());

        let mut v = corpus("freebsd15-mirror");
        assert!(unknown(&plan(&v, &["--accept-empty", "vtbd1"]), "vtbd1"));
        disk(&mut v, 1).put("boot_code", unread_sector());
        assert!(missing(&plan(&v, &[])).is_empty());
        let b = plan(&v, &["--accept-empty", "vtbd1"]);
        assert!(!unknown(&b, "vtbd1"), "{:?}", b.problems);
        assert!(
            !b.notes.iter().any(|n| n.starts_with("--accept-empty: ")),
            "{:?}",
            b.notes
        );
    }

    /// Problems and notes keep the areas' order; one name answers for all of
    /// a disk's own code; the old signs come last.
    #[test]
    fn several_areas_in_their_order() {
        // autorewritten
        let mut v = corpus("redox");
        disk(&mut v, 0).put("boot_code", unread_sector());
        disk(&mut v, 0)
            .at_mut(&["boot_code"])
            .unwrap()
            .put("gap_error", "E");
        part(&mut v, 0).put("boot_code", json(r#"{"kind": "unread", "error": "E"}"#));
        unread_esp(&mut v, 1);
        // (The fourth partition gets an ESP's marks, for a sign beside the areas.)
        part(&mut v, 3).put("esp_image", json("[]"));
        part(&mut v, 3).put(
            "esp_image_format",
            json(r#"{"why": "the FAT can't be read"}"#),
        );
        let whats =
            |b: &Built| -> Vec<Value> { missing(b).iter().map(|p| field(p, "what")).collect() };
        assert_eq!(
            whats(&plan(&v, &[])),
            ["mbr", "gap", "boot_code", "esp"].map(Value::from)
        );
        let b = plan(&v, &["--accept-empty", "vdb2", "--accept-empty", "vdb"]);
        assert_eq!(whats(&b), ["boot_code"].map(Value::from));
        let starts: Vec<&str> = b
            .notes
            .iter()
            .filter(|n| n.starts_with("--accept-empty: ") || **n == damaged("vdb4"))
            .map(|n| n.split(':').nth(1).unwrap().trim())
            .collect();
        assert_eq!(starts, ["vdb", "vdb", "vdb2", "vdb4"]);
        assert_note(
            &b,
            "--accept-empty: vdb: the dump has no copy of the boot code between its MBR and its first partition: it couldn't be read whole (E); the restore writes none there, and the restored machine may not start by BIOS; if it doesn't start by BIOS, put its boot code back from the system's own image or installer",
        );
    }

    /// An ESP with nothing recognised on it either (its first sector was the
    /// bad one): refused the same, once, and accepted, nothing is planned on
    /// it: no file system is made, none mounted for a loader.
    #[test]
    fn an_unread_esp_of_no_known_file_system() {
        // autorewritten
        for (guest, i, dev) in [
            ("alpinebsd", 0, "dk0"),
            ("oi2610", 0, "c2t0d0s0"),
            ("redox", 1, "vdb2"),
        ] {
            let mut v = corpus(guest);
            let base = plan(&v, &[]).problems;
            unread_esp(&mut v, i);
            part(&mut v, i).put("content", Value::Null);
            // No FAT, so no loader of this system's own either.
            assert_eq!(
                fields(&only_missing(&plan(&v, &[]))),
                format!(
                    r#"{{"dev":"{dev}","what":"esp","why":"unread","boots":"unsure","loader":false,"again":"before the first start by UEFI, make a FAT file system on it and put its boot loader (EFI/BOOT/BOOTX64.EFI) there"}}"#
                )
            );
            let b = plan(&v, &["--accept-empty", dev]);
            assert_eq!(b.problems, base, "{guest}");
            for st in [Stage::Format, Stage::Mount, Stage::Boot] {
                for c in b.stage(st).iter().filter(|c| !c.is_note()).map(Cmd::shell) {
                    let fat = ["newfs_msdos", "mkfs.fat", "mount_msdos", "pcfs"];
                    assert!(!fat.iter().any(|w| c.contains(w)), "{guest}: {c}");
                }
            }
        }
    }

    /// The loader's file name is the source's architecture's.
    #[test]
    fn an_arm64_sources_loader() {
        // autorewritten
        for (guest, i, args, says) in [
            (
                "redox",
                1,
                &[][..],
                "put its boot loader (EFI/BOOT/BOOTAA64.EFI) there",
            ),
            (
                "freebsd15-geli",
                0,
                &GELI_KEY,
                "cp /boot/loader.efi /mnt/EFI/BOOT/BOOTAA64.EFI && ",
            ),
        ] {
            let mut v = corpus(guest);
            unmount_esp(&mut v);
            unread_esp(&mut v, i);
            let os = v.at_mut(&["os"]).unwrap();
            remove(os, "machine");
            os.put("architecture", "aarch64");
            let again = field(&only_missing(&plan(&v, args)), "again");
            assert!(again.as_str().unwrap().contains(says), "{again:?}");
        }
    }

    /// Too big to keep: the systems whose load makes the ESP empty, with no
    /// loader, ask; the others only say so, and illumos' format stage says it
    /// itself, but of one with nothing recognised on it.
    #[test]
    fn a_big_esp_asks_where_it_would_come_back_empty() {
        // autorewritten
        const FIX: &str = "copy its files to another place first";
        const AGAIN: &str =
            "before the first start by UEFI, put its boot loader (EFI/BOOT/BOOTX64.EFI) there";
        for (guest, i, dev, says, asks, notes) in [
            ("redox", 1, "vdb2", EMPTY, true, 0),
            ("sculpt2610", 1, "vdb2", EMPTY, true, 0),
            ("alpinebsd", 0, "dk0", WITH_LOADER, false, 1),
            ("oi2610", 0, "c2t0d0s0", WITH_LOADER, false, 0),
            ("oi2610", 0, "c2t0d0s0", NO_FS, false, 1),
        ] {
            let mut v = corpus(guest);
            big_esp(&mut v, i);
            if says == NO_FS {
                part(&mut v, i).put("content", Value::Null);
            }
            let note = lost_esp(dev, HOLDS_TOO_MUCH, says);
            let refuses = if asks {
                format!("; bko-holt load refuses this layout unless given --accept-empty {dev}")
            } else {
                String::new()
            };
            assert_eq!(
                dump_warnings(&v),
                [(format!("{note}{refuses}; {FIX}"), asks)]
            );
            let b = plan(&v, &[]);
            let too_big = |b: &Built| -> Vec<String> {
                let mut all = b.notes.clone();
                all.retain(|n| n.contains("more than a dump keeps"));
                all
            };
            assert_eq!(too_big(&b), vec![note.clone(); notes], "{guest}");
            let accepted = plan(&v, &["--accept-empty", dev]);
            if !asks {
                // Accepting one that is only noted isn't wrong, and changes
                // nothing.
                assert!(missing(&b).is_empty(), "{guest}: {:?}", b.problems);
                assert_eq!((accepted.problems, accepted.notes), (b.problems, b.notes));
                continue;
            }
            let m = only_missing(&b);
            assert_eq!(
                m.text,
                format!("{note}; {FIX}, or give --accept-empty {dev} to restore without it")
            );
            assert_eq!(
                fields(&m),
                format!(
                    r#"{{"dev":"{dev}","what":"esp","why":"too_big","boots":"unsure","loader":false,"again":"{AGAIN}"}}"#
                )
            );
            assert!(missing(&accepted).is_empty(), "{:?}", accepted.problems);
            assert_eq!(
                too_big(&accepted),
                [format!("--accept-empty: {note}; {AGAIN}")]
            );
        }
    }

    /// A disk `dump --disk` was given by a link, or an image, has the rest of
    /// that path in its name and its partitions': the refusal's own words
    /// answer it, in a dump that couldn't read its ESP and in an older one
    /// that called it too big.
    #[test]
    fn a_disk_named_by_a_link_can_be_accepted() {
        // autorewritten
        for name in [
            "disk/by-id/ata-X_1",
            "disk/by-path/pci-0000:00:04.0-ata-",
            "/srv/redox.img",
        ] {
            let whole = json(&corpus("redox").compact().replace("vdb", name));
            let base = plan(&whole, &[]);
            assert!(missing(&base).is_empty(), "{name}: {:?}", base.problems);
            for spoil in [unread_esp, big_esp] {
                let mut v = whole.clone();
                spoil(&mut v, 1);
                let dev = field(&only_missing(&plan(&v, &[])), "dev");
                assert_eq!(dev, Value::from(format!("{name}2")));
                let b = plan(&v, &["--accept-empty", dev.as_str().unwrap()]);
                assert_eq!(b.problems, base.problems, "{name}");
            }
        }
    }

    /// A GPT disk whose first sector couldn't be read (its backup GPT could)
    /// has no copy of its MBR's code: refused by the disk's name, and with
    /// the commands to write it again on FreeBSD.  Not on illumos, whose
    /// installboot writes it.
    #[test]
    fn an_unread_first_sector_is_the_disks() {
        // autorewritten
        for (guest, dev, again) in [
            (
                "freebsd15",
                "vtbd0",
                "if it doesn't start by BIOS, write it again from this rescue system: gpart bootcode -b /boot/pmbr DISK (DISK: the new disk)",
            ),
            (
                "redox",
                "vdb",
                "if it doesn't start by BIOS, put its boot code back from the system's own image or installer",
            ),
        ] {
            let mut v = corpus(guest);
            let base = plan(&v, &[]);
            disk(&mut v, 0).put("boot_code", unread_sector());
            let head = format!(
                "{dev}: the dump has no copy of the boot code in its first sector: it couldn't be read whole ({STOPPED}); the restore writes none there, and the restored machine may not start by BIOS"
            );
            let w = dump_warnings(&v);
            assert_eq!(w.len(), 1, "{guest}: {w:?}");
            assert!(
                w[0].0.starts_with(&head) && w[0].0.contains(&format!("--accept-empty {dev};")),
                "{w:?}"
            );
            assert_eq!(
                fields(&only_missing(&plan(&v, &[]))),
                format!(
                    r#"{{"dev":"{dev}","what":"mbr","why":"unread","boots":"unsure","loader":false,"again":"{again}"}}"#
                )
            );
            let b = plan(&v, &["--accept-empty", dev]);
            assert_eq!(b.problems, base.problems, "{guest}");
            assert_note(&b, &format!("--accept-empty: {head}; {again}"));
            let but = format!(
                "(but not the code in {dev}'s first sector, which the dump has no copy of)"
            );
            assert!(explains(&b, Stage::Partition, &but), "{guest}");
        }
        let mut v = corpus("omnios58");
        disk(&mut v, 0).put("boot_code", unread_sector());
        assert_eq!(unkept(&v), []);
    }

    /// A gap that couldn't be read is named by its disk.  The MBR's own code
    /// is written, and the stage says what isn't.
    #[test]
    fn an_unread_gap_is_the_disks() {
        // autorewritten
        const AGAIN: &str = "if it doesn't start by BIOS, put its boot code back from the system's own image or installer";
        let mut v = corpus("redox");
        disk(&mut v, 0)
            .at_mut(&["boot_code"])
            .unwrap()
            .put("gap_error", STOPPED);
        assert_eq!(
            fields(&only_missing(&plan(&v, &[]))),
            format!(
                r#"{{"dev":"vdb","what":"gap","why":"unread","boots":"unsure","loader":false,"again":"{AGAIN}"}}"#
            )
        );
        let b = plan(&v, &["--accept-empty", "vdb"]);
        assert!(missing(&b).is_empty(), "{:?}", b.problems);
        let but = "boot code exactly (but not the code in the gap after vdb's MBR, which the dump has no copy of)";
        assert!(explains(&b, Stage::Partition, but));
        // FreeBSD has a command for its other code, none for this.
        let mut v = corpus("freebsd15");
        disk(&mut v, 0).put("boot_code", json(r#"{"gap_error": "E"}"#));
        assert_eq!(
            field(&only_missing(&plan(&v, &[])), "again"),
            Value::from(AGAIN)
        );
    }

    /// Tiny Hat and Ubuntu Core: a problem or a note, never both, and nothing
    /// that says the boot areas are written back.  Without the reason (an
    /// older dump's) neither.
    #[test]
    fn an_images_boot_areas_in_the_plan() {
        // autorewritten
        const IMAGE: &str = "put its boot code back from the system's own image or installer";
        const TINY_HAT: &str = "Tiny Hat: the dump has no copy of vda's boot areas, the MBR's boot code and GRUB's core.img in the gap after it";
        const UBUNTU_CORE: &str = "Ubuntu Core: the dump has no copy of vda's boot areas, the MBR's boot code and BIOS Boot's core.img";
        const BY_UEFI: &str = "so the restored disk boots by UEFI only";
        const BY_BIOS: &str =
            "and the restored disk boots by UEFI only, though the source boots by BIOS";
        const BIOS_ONLY: &str =
            "and the restored disk won't start: this 32-bit image boots by BIOS only";
        let unsure = Some(("unsure", format!("if it doesn't start by BIOS, {IMAGE}")));
        let never = Some(("no", format!("{IMAGE}: it won't start before that")));
        for (guest, key, mode, head, starts, refused) in [
            ("tinyhat64", "tinyhat", "uefi", TINY_HAT, BY_UEFI, &None),
            ("tinyhat64", "tinyhat", "bios", TINY_HAT, BY_BIOS, &unsure),
            ("tinyhat64", "tinyhat", "uefi", TINY_HAT, BIOS_ONLY, &never),
            ("uc24", "snapcore", "uefi", UBUNTU_CORE, BY_UEFI, &None),
            ("uc24", "snapcore", "bios", UBUNTU_CORE, BY_BIOS, &unsure),
        ] {
            let mut v = corpus(guest);
            started_by(&mut v, mode);
            let image = v.at_mut(&["boot", key]).unwrap();
            image.put("boot_areas", Value::Null);
            if starts == BIOS_ONLY {
                image
                    .at_mut(&["boot", "arch_cfg"])
                    .unwrap()
                    .put("arch", "i686");
            }
            assert!(missing(&plan(&v, &[])).is_empty(), "{guest}");
            v.at_mut(&["boot", key])
                .unwrap()
                .put("boot_areas_error", STOPPED);
            let said = format!(
                "{head}: they couldn't be read whole ({STOPPED}); the restore writes none, {starts}"
            );
            let (warning, marked) = &dump_warnings(&v)[0];
            assert_eq!(warning.contains("refuses this layout"), refused.is_some());
            assert_eq!(*marked, refused.is_some());
            let b = plan(&v, &[]);
            let about = |b: &Built| b.notes.iter().filter(|n| n.contains(STOPPED)).count();
            let Some((boots, again)) = refused else {
                assert!(missing(&b).is_empty(), "{guest}: {:?}", b.problems);
                assert_note(&b, &said);
                assert_eq!(about(&b), 1, "{:?}", b.notes);
                continue;
            };
            assert_eq!(
                fields(&only_missing(&b)),
                format!(
                    r#"{{"dev":"vda","what":"boot_areas","why":"unread","boots":"{boots}","loader":false,"again":"{again}"}}"#
                )
            );
            assert_eq!(about(&b), 0, "{:?}", b.notes);
            let b = plan(&v, &["--accept-empty", "vda"]);
            assert!(missing(&b).is_empty(), "{:?}", b.problems);
            assert_note(&b, &format!("--accept-empty: {said}; {again}"));
            assert_eq!(about(&b), 1, "{:?}", b.notes);
            let written = |n: &String| n.contains("the boot stage writes back");
            assert!(!b.notes.iter().any(written), "{:?}", b.notes);
            let wont_boot = |p: &String| p.contains("the restored disk wouldn't boot");
            assert!(!b.problems.iter().any(wont_boot), "{:?}", b.problems);
        }
    }

    /// The signs of a dump an older bko-holt made are notes, no refusal.
    #[test]
    fn an_old_dumps_signs_are_notes() {
        // autorewritten
        let mut v = corpus("redox");
        let base = plan(&v, &[]);
        part(&mut v, 1).put(
            "esp_image_format",
            json(r#"{"version": 1, "kind": "raw", "why": "the FAT can't be read", "crc32": "00000000"}"#),
        );
        let b = plan(&v, &[]);
        assert_eq!(b.problems, base.problems);
        assert_note(&b, &damaged("vdb2"));
    }

    // ---- FreeBSD's commands ----

    const GELI_KEY: [&str; 2] = ["--key-file", "vtbd0p3=/k/geli.pass"];

    /// FreeBSD's ESP, unread or too big, with the commands that put its
    /// loader back.
    #[test]
    fn freebsd_says_how_to_put_its_loader_back() {
        // autorewritten
        const MOUNT: &str = "mount -t msdosfs /dev/sdqp1 /mnt && mkdir -p /mnt/EFI/BOOT && cp /boot/loader.efi /mnt/EFI/BOOT/BOOTX64.EFI && umount /mnt (as root)";
        const START: &str =
            "before the first start by UEFI, put its boot loader there from this rescue system: ";
        let mut whole = corpus("freebsd15-geli");
        // Mounted nowhere, so in no fstab.
        part(&mut whole, 0).put("mounted_at", Vec::<String>::new());
        unmount_esp(&mut whole);
        assert!(missing(&plan(&whole, &GELI_KEY)).is_empty());
        let unread = format!("couldn't be read whole ({STOPPED})");
        for (spoil, why, words) in [
            (unread_esp as fn(&mut Value, usize), "unread", &*unread),
            (big_esp, "too_big", HOLDS_TOO_MUCH),
        ] {
            for (says, newfs) in [(EMPTY, ""), (NO_FS, "newfs_msdos /dev/sdqp1 && ")] {
                let mut v = whole.clone();
                spoil(&mut v, 0);
                if says == NO_FS {
                    part(&mut v, 0).put("content", Value::Null);
                }
                let again = format!("{START}{newfs}{MOUNT}");
                assert_eq!(
                    fields(&only_missing(&plan(&v, &GELI_KEY))),
                    format!(
                        r#"{{"dev":"vtbd0p1","what":"esp","why":"{why}","boots":"unsure","loader":false,"again":"{again}"}}"#
                    )
                );
                let b = plan(
                    &v,
                    &[&GELI_KEY[..], &["--accept-empty", "vtbd0p1"]].concat(),
                );
                assert!(missing(&b).is_empty(), "{:?}", b.problems);
                let lost = lost_esp("vtbd0p1", words, says);
                assert_note(&b, &format!("--accept-empty: {lost}; {again}"));
            }
        }
        // A partition with no node here.
        unread_esp(&mut whole, 0);
        let mut l = Layout::from_json(whole).unwrap();
        l.disks[0].parts.retain(|p| p.name != "vtbd0p1");
        let b = commands::build(&l, &options(&GELI_KEY), &first_to_sdq(&l));
        let again = format!("{START}{}", MOUNT.replace("/dev/sdqp1", "NODE"));
        assert_eq!(field(&only_missing(&b), "again"), Value::from(again));
    }

    /// FreeBSD's unread boot partition: neither stage says its code was
    /// written.
    #[test]
    fn freebsd_says_how_to_write_its_boot_partition_again() {
        // autorewritten
        const AGAIN: &str = "if it doesn't start, write it again from this rescue system: gpart bootcode -p /boot/gptzfsboot -i 1 DISK (DISK: the new disk)";
        let mut v = corpus("freebsd15");
        let unread = crate::other::boot_partition_obj("empty", Err(STOPPED.into()));
        part(&mut v, 0).put("boot_code", unread);
        assert_eq!(dump_warnings(&v).len(), 1);
        assert_eq!(
            fields(&only_missing(&plan(&v, &[]))),
            format!(
                r#"{{"dev":"vtbd0p1","what":"boot_code","why":"unread","boots":"unsure","loader":false,"again":"{AGAIN}"}}"#
            )
        );
        let b = plan(&v, &["--accept-empty", "vtbd0p1"]);
        assert!(missing(&b).is_empty(), "{:?}", b.problems);
        assert_note(
            &b,
            &format!(
                "--accept-empty: vtbd0p1: the dump has no copy of this partition's boot code: it couldn't be read whole ({STOPPED}); the restore writes none there, and the restored machine may not start by BIOS; {AGAIN}"
            ),
        );
        for st in [Stage::Partition, Stage::Boot] {
            let said = b
                .stage(st)
                .iter()
                .map(|c| format!("{} {}", c.shell(), c.why.as_deref().unwrap_or_default()));
            let said: Vec<String> = said.collect();
            let but = "(but not vtbd0p1's, which the dump has no copy of)";
            assert!(said.iter().any(|t| t.contains(but)), "{said:#?}");
        }
        // Started by UEFI, it does without: nothing to do again.
        started_by(&mut v, "uefi");
        let m = only_missing(&plan(&v, &[]));
        assert_eq!(
            (field(&m, "boots"), field(&m, "again")),
            (Value::from("yes"), Value::Null)
        );
    }

    const OWN_BOOT: &str = "from the restored system's own /boot, not this rescue system's, which doesn't know MidnightBSD's partition types: ";

    /// B has NOTE, and no note that sends the user to the rescue system's
    /// files.
    #[track_caller]
    fn assert_own_files(b: &Built, note: &str) {
        assert_note(b, note);
        let rescue = |n: &String| n.contains("from this rescue system:");
        assert!(!b.notes.iter().any(rescue), "{:?}", b.notes);
    }

    /// `MidnightBSD`'s boot areas are FreeBSD's under types of its own, but
    /// what the user is told to put back is the restored system's own: the
    /// FreeBSD rescue system's code doesn't know those types.  Close has
    /// unmounted the restored system by then, so each says how to mount it.
    #[test]
    fn midnightbsd_takes_its_own_boot_code() {
        // autorewritten
        const KNOW: &str = "(after load's close stage; DISK: the new disk)";
        const ZFS: &str =
            "zpool import -N -o readonly=on -R /tmp/root zroot && zfs mount zroot/ROOT/default && ";
        const UFS: &str = "mkdir -p /tmp/root && mount -t ufs -o ro /dev/sdqp2 /tmp/root && ";
        for (guest, open, file, close) in [
            ("freebsd15", ZFS, "gptzfsboot", " && zpool export zroot"),
            ("ghostbsd26", UFS, "gptboot", " && umount /tmp/root"),
        ] {
            let whole = as_midnightbsd(guest);
            assert_eq!(plan(&whole, &[]).problems, Vec::<String>::new(), "{guest}");
            let mut v = whole.clone();
            part(&mut v, 0).put("boot_code", empty_code());
            let again = format!(
                "write it again {OWN_BOOT}{open}gpart bootcode -p /tmp/root/boot/{file} -i 1 DISK{close} {KNOW}"
            );
            assert_own_files(&plan(&v, &[]), &codeless("vtbd0p1", "mnbsd-boot", &again));
            let mut v = whole;
            disk(&mut v, 0).put("boot_code", unread_sector());
            let again = format!(
                "if it doesn't start by BIOS, write it again {OWN_BOOT}{open}gpart bootcode -b /tmp/root/boot/pmbr DISK{close} {KNOW}"
            );
            assert_eq!(
                field(&only_missing(&plan(&v, &[])), "again"),
                Value::from(&*again)
            );
            assert_own_files(
                &plan(&v, &["--accept-empty", "vtbd0"]),
                &format!(
                    "--accept-empty: vtbd0: the dump has no copy of the boot code in its first sector: it couldn't be read whole ({STOPPED}); the restore writes none there, and the restored machine may not start by BIOS; {again}"
                ),
            );
        }
    }

    /// By UEFI, on GELI: its providers are attached first.  The ESP isn't
    /// mounted on /mnt, which would hide what load has under it.
    #[test]
    fn midnightbsd_takes_its_own_loader() {
        // autorewritten
        const UFS_KEYS: [&str; 4] = [
            "--key-file",
            "vtbd0p3=/k/geli.pass",
            "--key-file",
            "vtbd0p3:1=/k/geli.pass1",
        ];
        for (guest, keys, open, close, exports) in [
            (
                "freebsd15-geli",
                &GELI_KEY[..],
                "zpool import -N -o readonly=on -R /tmp/root zroot && zfs mount zroot/ROOT/default",
                "zpool export zroot",
                true,
            ),
            (
                "freebsd15-geli-ufs",
                &UFS_KEYS,
                "mkdir -p /tmp/root && mount -t ufs -o ro /dev/sdqp3.eli /tmp/root",
                "umount /tmp/root",
                false,
            ),
        ] {
            let mut v = as_midnightbsd(guest);
            unread_esp(&mut v, 0);
            let b = plan(&v, &[keys, &["--accept-empty", "vtbd0p1"]].concat());
            assert_eq!(b.problems, Vec::<String>::new(), "{guest}");
            let lost = lost_esp(
                "vtbd0p1",
                &format!("couldn't be read whole ({STOPPED})"),
                EMPTY,
            );
            assert_own_files(
                &b,
                &format!(
                    "--accept-empty: {lost}; before the first start by UEFI, put its boot loader there {OWN_BOOT}geli attach /dev/sdqp3 && {open} && mkdir -p /tmp/esp && mount -t msdosfs /dev/sdqp1 /tmp/esp && mkdir -p /tmp/esp/EFI/BOOT && cp /tmp/root/boot/loader.efi /tmp/esp/EFI/BOOT/BOOTX64.EFI && umount /tmp/esp && {close} && geli detach /dev/sdqp3.eli (after load's close stage; geli attach takes a key file with -k; as root)"
                ),
            );
            // What it says of the pool and the providers is what close does.
            let closes = shells(b.stage(Stage::Close));
            let ends = |w: &str| closes.iter().any(|c| c.trim_end().ends_with(w));
            assert!(ends("; geli detach /dev/sdqp3.eli'"), "{guest}: {closes:?}");
            assert_eq!(
                ends("; zpool export zroot'"),
                exports,
                "{guest}: {closes:?}"
            );
        }
    }

    /// Where a pool of its name is imported here, its import again gives it
    /// another name too.  A name that the shell would split is quoted.
    #[test]
    fn midnightbsds_pool_under_another_name_or_quoted() {
        // autorewritten
        let whole = as_midnightbsd("freebsd15");
        for (source, here, import, dataset, export) in [
            (
                "zroot",
                "zroot_bko",
                "-t zroot zroot_bko",
                "zroot_bko/ROOT/default",
                "zroot_bko",
            ),
            (
                "zroot",
                "z bko",
                "-t zroot 'z bko'",
                "'z bko/ROOT/default'",
                "'z bko'",
            ),
            (
                "z root",
                "z root",
                "'z root'",
                "'z root/ROOT/default'",
                "'z root'",
            ),
            (
                "z root",
                "zroot",
                "-t 'z root' zroot",
                "zroot/ROOT/default",
                "zroot",
            ),
        ] {
            let mut v = json(&whole.compact().replace("zroot", source));
            part(&mut v, 0).put("boot_code", empty_code());
            let l = Layout::from_json(v).unwrap();
            let mut m = first_to_sdq(&l);
            if here != source {
                m.pool_names = vec![(source.into(), here.into())];
            }
            let b = commands::build(&l, &options(&[]), &m);
            let again = format!(
                "write it again {OWN_BOOT}zpool import -N -o readonly=on -R /tmp/root {import} && zfs mount {dataset} && gpart bootcode -p /tmp/root/boot/gptzfsboot -i 1 DISK && zpool export {export} (after load's close stage; DISK: the new disk)"
            );
            assert_own_files(&b, &codeless("vtbd0p1", "mnbsd-boot", &again));
        }
    }

    /// Every GELI provider of the root's pool is attached and detached, in
    /// the pool's order; another pool's isn't.
    #[test]
    fn midnightbsds_pool_on_several_providers() {
        // autorewritten
        let mut v = as_midnightbsd("freebsd15-geli-bios");
        part(&mut v, 0).put("boot_code", empty_code());
        // Two more partitions with GELI, like the third.
        let third = part(&mut v, 2).compact();
        let all = disk(&mut v, 0).at_mut(&["partitions"]);
        let all = all.and_then(Value::as_array_mut).unwrap();
        for n in [4, 5] {
            let mut p = json(&third.replace("vtbd0p3", &format!("vtbd0p{n}")));
            p.put("number", n);
            p.put("partlabel", format!("zfs{n}"));
            all.push(p);
        }
        v.at_mut(&["storage", "zfs"]).unwrap().put(
            "pools_from_labels",
            json(
                r#"[{"name": "other", "member_devices": ["vtbd0p5.eli"]},
                    {"name": "zroot", "member_devices": ["vtbd0p4.eli", null, "vtbd0p2", "vtbd0p3.eli"]}]"#,
            ),
        );
        let b = plan(
            &v,
            &[
                "--key-file",
                "vtbd0p3=/k/3",
                "--key-file",
                "vtbd0p4=/k/4",
                "--key-file",
                "vtbd0p5=/k/5",
            ],
        );
        let again = format!(
            "write it again {OWN_BOOT}geli attach /dev/sdqp4 && geli attach /dev/sdqp3 && zpool import -N -o readonly=on -R /tmp/root zroot && zfs mount zroot/ROOT/default && gpart bootcode -p /tmp/root/boot/gptzfsboot -i 1 DISK && zpool export zroot && geli detach /dev/sdqp4.eli && geli detach /dev/sdqp3.eli (after load's close stage; geli attach takes a key file with -k; DISK: the new disk)"
        );
        assert_own_files(&b, &codeless("vtbd0p1", "mnbsd-boot", &again));
    }

    /// Where fstab doesn't tell the root's device, NODE stands for it.
    #[test]
    fn midnightbsds_root_that_fstab_does_not_name() {
        // autorewritten
        let mut v = as_midnightbsd("ghostbsd26");
        part(&mut v, 0).put("boot_code", empty_code());
        v.at_mut(&["storage", "fstab", "0"])
            .unwrap()
            .put("resolves_to", Value::Null);
        let again = format!(
            "write it again {OWN_BOOT}mkdir -p /tmp/root && mount -t ufs -o ro NODE /tmp/root && gpart bootcode -p /tmp/root/boot/gptboot -i 1 DISK && umount /tmp/root (after load's close stage; DISK: the new disk)"
        );
        assert_own_files(&plan(&v, &[]), &codeless("vtbd0p1", "mnbsd-boot", &again));
    }

    // ---- other files of load, on the same systems ----

    /// A UFS that a power cut left is put right before the mount stage, which
    /// refuses it.
    #[test]
    fn freebsd_a_ufs_cut_short_is_put_right_on_opening() {
        let open = shells(&plan(&corpus("hardenedbsd15"), &[]).open);
        let words = ["fsck_ffs -fp ", " /dev/sdq", "start again"];
        assert!(
            open.iter().any(|c| words.iter().all(|w| c.contains(w))),
            "{open:#?}"
        );
    }

    /// A disk used before: an old pool's labels at the new UFS's place outlast
    /// newfs, and stopped the restore after the wipe.
    #[test]
    fn freebsd_what_a_used_disk_held_is_zeroed_first() {
        // autorewritten
        let v = corpus("hardenedbsd15");
        let cmds = shells(plan(&v, &["--erase", "sdq"]).stage(Stage::Partition));
        let at = |w: &str| {
            let n = cmds.iter().position(|c| c.contains(w));
            n.unwrap_or_else(|| panic!("{w}: {cmds:#?}"))
        };
        let zeros = |seek: u64, count: u64| {
            at(&format!(
                "dd if=/dev/zero of=/dev/sdq bs=512 seek={seek} count={count} "
            ))
        };
        for p in &Layout::from_json(v).unwrap().disks[0].parts {
            let head = zeros(p.start_lba, p.sectors.min(8192));
            assert!(
                at("gpart destroy -F sdq") < head && head < at(" write-table "),
                "{cmds:#?}"
            );
            if p.sectors > 8192 + 2048 {
                zeros(p.start_lba + p.sectors - 2048, 2048);
            }
        }
    }

    /// A source disk with a file system on the whole of it: both ends go too,
    /// on the disk that --erase names and on no other.
    #[test]
    fn freebsd_both_ends_of_a_disk_without_a_table_are_cleared_by_erase() {
        // autorewritten
        let mut v = corpus("hardenedbsd15");
        disk(&mut v, 0).put("partition_table", Value::Null);
        disk(&mut v, 0).put("partitions", Value::Arr(vec![]));
        let cmds = |args: &[&str]| shells(plan(&v, args).stage(Stage::Partition));
        let erased = cmds(&["--erase", "sdq"]);
        for w in [
            "gpart destroy -F sdq",
            "dd if=/dev/zero of=/dev/sdq bs=1m count=1 ",
            "dd if=/dev/zero of=/dev/sdq bs=$2 seek=$(($4 - 1048576 / $2))",
        ] {
            assert!(erased[0].contains(w), "{w}: {erased:#?}");
        }
        assert!(
            !erased.iter().any(|c| c.contains("write-table")),
            "{erased:#?}"
        );
        for args in [&[][..], &["--erase", "sdz"]] {
            assert!(!cmds(args).iter().any(|c| c.contains("dd ")), "{args:?}");
        }
        // Named by another path (/dev/diskid/...): the mapping knows it.
        let l = Layout::from_json(v.clone()).unwrap();
        let m = Mapping {
            erased: vec!["sdq".into()],
            ..first_to_sdq(&l)
        };
        let b = commands::build(&l, &options(&["--erase", "/dev/diskid/DISK-TT1"]), &m);
        assert!(
            b.stage(Stage::Partition)[0]
                .shell()
                .contains("gpart destroy -F sdq")
        );
    }

    /// A backup made with the EFI partition not mounted has nothing of it:
    /// the restored disk won't start with UEFI, and the run says so.
    #[test]
    fn freebsd_an_efi_partition_without_a_loader_is_said() {
        // autorewritten
        let looks = |c: &&Cmd| c.shell().contains("*.efi");
        let t = crate::testutil::Tree::new("bootarea-esp");
        t.dir("/boot/efi");
        let root = t.p("/");
        let b = plan(
            &corpus("freebsd15-geli"),
            &["--target", root.to_str().unwrap()],
        );
        let check = b.stage(Stage::Boot).iter().find(looks).unwrap();
        assert!(check.warns);
        let run = || {
            let o = std::process::Command::new(&check.argv[0])
                .args(&check.argv[1..])
                .output()
                .unwrap();
            assert!(o.status.success());
            String::from_utf8(o.stderr).unwrap()
        };
        let e = run();
        assert!(
            e.starts_with("warning: the restored EFI partition (/boot/efi) has no loader on it")
                && e.ends_with("copy it to efi/boot/bootx64.efi on that partition\n"),
            "{e}"
        );
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", "MZ");
        assert_eq!(run(), "");
        // A BIOS source's: nothing is looked at.
        let b = plan(&corpus("freebsd15"), &[]);
        assert!(!b.stage(Stage::Boot).iter().any(|c| looks(&c)));
    }

    /// A mistyped target isn't put down to the backup's fstab as well.
    #[test]
    fn a_source_disk_without_a_target_is_no_fstab_without_a_root() {
        // autorewritten
        const NO_ROOT: &str = "nothing in fstab";
        let l = Layout::from_json(corpus("hardenedbsd15")).unwrap();
        let said = |m: &Mapping| commands::build(&l, &options(&[]), m).problems.join("\n");
        let mut mistyped = Mapping::default();
        mistyped
            .problems
            .push("--map vtbd0=vtbd9: no whole disk vtbd9 here".to_string());
        let p = said(&mistyped);
        assert!(
            p.contains("/ can't be restored while a disk of the source has no target"),
            "{p}"
        );
        assert!(!p.contains(NO_ROOT), "{p}");
        // Still a problem, whatever the mapping says.
        assert!(said(&Mapping::default()).contains(NO_ROOT));
    }
}
