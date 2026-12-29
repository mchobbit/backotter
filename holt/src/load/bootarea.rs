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
    // it.  Haiku's and DragonFly's always say "bios"; Redox's and Sculpt's go
    // by what the disks can boot with.
    let started_without = bios(v)
        && matches!(
            fam,
            Family::FreeBsd | Family::NetBsd | Family::OpenBsd | Family::Illumos
        );
    // Load makes these systems' anew with no loader on it, so it asks.
    let comes_back_empty = matches!(
        fam,
        Family::FreeBsd | Family::Haiku | Family::Redox | Family::Genode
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
    use crate::load::{Parsed, Stage, parse_args};

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        parse(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    /// The plan of V, its first disk mapped, with ARGS.
    fn plan(v: &Value, args: &[&str]) -> Built {
        let l = Layout::from_json(v.clone()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = parse_args(&a) else {
            panic!("{args:?}");
        };
        let m = Mapping {
            pairs: vec![(l.disks[0].name.clone(), "sdq".into())],
            ..Mapping::default()
        };
        commands::build(&l, &o, &m)
    }

    fn missing(b: &Built) -> Vec<Problem> {
        b.coded_problems()
            .0
            .into_iter()
            .filter(|p| p.code == ProblemCode::BootAreaMissing)
            .collect()
    }

    fn field(p: &Problem, k: &str) -> String {
        p.fields
            .iter()
            .find(|(n, _)| n == k)
            .and_then(|(_, v)| v.as_str())
            .unwrap_or_default()
            .to_string()
    }

    fn part<'a>(v: &'a mut Value, i: &str) -> &'a mut Value {
        v.at_mut(&["storage", "disks", "0", "partitions", i])
            .unwrap()
    }

    fn drop_key(v: &mut Value, k: &str) {
        let Value::Obj(o) = v else {
            panic!("no object")
        };
        o.retain(|(n, _)| n != k);
    }

    /// Partition I's ESP as a dump that couldn't read it leaves it.
    fn unread_esp(v: &mut Value, i: &str) {
        let p = part(v, i);
        drop_key(p, "esp_image");
        drop_key(p, "esp_image_format");
        p.put("esp_image_error", "reading stopped at byte 4096 of 1048576");
    }

    fn dumps() -> Vec<(String, Value)> {
        let dir = format!("{}/tests/corpus", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path().join("src.json");
                p.is_file().then(|| {
                    (
                        p.display().to_string(),
                        parse(&std::fs::read_to_string(&p).unwrap()).unwrap(),
                    )
                })
            })
            .collect()
    }

    /// A UFS that a power cut left is put right before the mount stage, which
    /// refuses it.
    #[test]
    fn freebsd_a_ufs_cut_short_is_put_right_on_opening() {
        let b = plan(&corpus("hardenedbsd15"), &[]);
        let open: Vec<String> = b.open.iter().map(|c| c.shell()).collect();
        assert!(
            open.iter().any(|c| c.contains("fsck_ffs -fp ")
                && c.contains(" /dev/sdq")
                && c.contains("start again")),
            "{open:#?}"
        );
    }

    /// A disk used before: an old pool's labels at the new UFS's place outlast
    /// newfs, and stopped the restore after the wipe.
    #[test]
    fn freebsd_what_a_used_disk_held_is_zeroed_first() {
        let v = corpus("hardenedbsd15");
        let b = plan(&v, &["--erase", "sdq"]);
        let part: Vec<String> = b.stage(Stage::Partition).iter().map(|c| c.shell()).collect();
        let at = |w: &str| {
            let n = part.iter().position(|c| c.contains(w));
            n.unwrap_or_else(|| panic!("{w}: {part:#?}"))
        };
        for p in &Layout::from_json(v).unwrap().disks[0].parts {
            let zeros = |seek: u64, count: u64| {
                at(&format!("dd if=/dev/zero of=/dev/sdq bs=512 seek={seek} count={count} "))
            };
            let head = zeros(p.start_lba, p.sectors.min(8192));
            assert!(at("gpart destroy -F sdq") < head && head < at(" write-table "), "{part:#?}");
            if p.sectors > 8192 + 2048 {
                zeros(p.start_lba + p.sectors - 2048, 2048);
            }
        }
    }

    /// A source disk with a file system on the whole of it: both ends go too,
    /// on the disk that --erase names and on no other.
    #[test]
    fn freebsd_both_ends_of_a_disk_without_a_table_are_cleared_by_erase() {
        let mut v = corpus("hardenedbsd15");
        let d = v.at_mut(&["storage", "disks", "0"]).unwrap();
        d.put("partition_table", Value::Null);
        d.put("partitions", Value::Arr(vec![]));
        let part = |a: &[&str]| -> Vec<String> {
            plan(&v, a).stage(Stage::Partition).iter().map(|c| c.shell()).collect()
        };
        let erased = part(&["--erase", "sdq"]);
        assert!(
            erased[0].contains("gpart destroy -F sdq")
                && erased[0].contains("dd if=/dev/zero of=/dev/sdq bs=1m count=1 ")
                && erased[0].contains("dd if=/dev/zero of=/dev/sdq bs=$2 seek=$(($4 - 1048576 / $2))"),
            "{erased:#?}"
        );
        assert!(!erased.iter().any(|c| c.contains("write-table")), "{erased:#?}");
        for a in [&[][..], &["--erase", "sdz"][..]] {
            assert!(!part(a).iter().any(|c| c.contains("dd ")), "{a:?}");
        }
        // Named by another path (/dev/diskid/...): the mapping knows it.
        let l = Layout::from_json(v.clone()).unwrap();
        let a = ["l.json", "--erase", "/dev/diskid/DISK-TT1"].map(String::from);
        let Ok(Parsed::Run(o)) = parse_args(&a) else { panic!() };
        let m = Mapping {
            pairs: vec![(l.disks[0].name.clone(), "sdq".into())],
            erased: vec!["sdq".into()],
            ..Mapping::default()
        };
        let b = commands::build(&l, &o, &m);
        assert!(b.stage(Stage::Partition)[0].shell().contains("gpart destroy -F sdq"));
    }

    /// A backup made with the EFI partition not mounted has nothing of it:
    /// the restored disk won't start with UEFI, and the run says so.
    #[test]
    fn freebsd_an_efi_partition_without_a_loader_is_said() {
        let run = |dir: &std::path::Path| {
            let b = plan(&corpus("freebsd15-geli"), &["--target", dir.to_str().unwrap()]);
            let c = b.stage(Stage::Boot).iter().find(|c| c.shell().contains("*.efi")).unwrap();
            assert!(c.warns);
            let o = std::process::Command::new(&c.argv[0]).args(&c.argv[1..]).output().unwrap();
            assert!(o.status.success());
            String::from_utf8(o.stderr).unwrap()
        };
        let t = crate::testutil::Tree::new("bootarea-esp");
        t.dir("/boot/efi");
        let e = run(&t.p("/"));
        assert!(
            e.starts_with("warning: the restored EFI partition (/boot/efi) has no loader on it")
                && e.ends_with("copy it to efi/boot/bootx64.efi on that partition\n"),
            "{e}"
        );
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", "MZ");
        assert_eq!(run(&t.p("/")), "");
        // A BIOS source's: nothing is looked at.
        let b = plan(&corpus("freebsd15"), &[]);
        assert!(!b.stage(Stage::Boot).iter().any(|c| c.shell().contains("*.efi")));
    }

    /// A mistyped target isn't put down to the backup's fstab as well.
    #[test]
    fn a_source_disk_without_a_target_is_no_fstab_without_a_root() {
        let l = Layout::from_json(corpus("hardenedbsd15")).unwrap();
        let o = match parse_args(&["l.json".to_string()]) {
            Ok(Parsed::Run(o)) => o,
            _ => panic!(),
        };
        let mut m = Mapping::default();
        m.problems.push("--map vtbd0=vtbd9: no whole disk vtbd9 here".to_string());
        let said = |m: &Mapping| commands::build(&l, &o, m).problems.join("\n");
        let p = said(&m);
        assert!(p.contains("/ can't be restored while a disk of the source has no target"), "{p}");
        assert!(!p.contains("nothing in fstab"), "{p}");
        // Still a problem, whatever the mapping says.
        assert!(said(&Mapping::default()).contains("nothing in fstab"));
    }

    /// No dump there is says anything of its boot areas.
    #[test]
    fn a_whole_dump_says_nothing() {
        let all = dumps();
        assert!(all.len() > 20, "{}", all.len());
        for (p, v) in all {
            assert_eq!(unkept(&v), [], "{p}");
            assert_eq!(dump_warnings(&v), vec![], "{p}");
            assert_eq!(old_signs(&v, &BootFiles::rescue()), [], "{p}");
        }
    }

    /// An ESP the dump couldn't read, on each of the systems whose dump
    /// keeps one: a warning, a coded problem with nothing planned past it,
    /// and with --accept-empty a note.
    #[test]
    fn an_unread_esp_is_refused_unless_accepted() {
        for (guest, i, dev, boots, says) in [
            (
                "alpinebsd",
                "0",
                "dk0",
                "yes",
                "with this system's own boot loader and nothing else",
            ),
            (
                "oi2610",
                "0",
                "c2t0d0s0",
                "yes",
                "with this system's own boot loader and nothing else",
            ),
            (
                "omnios58",
                "0",
                "c3t0d0s0",
                "yes",
                "the source started by BIOS, without it",
            ),
            (
                "redox",
                "1",
                "vdb2",
                "unsure",
                "until its boot loader is put there",
            ),
            (
                "sculpt2610",
                "1",
                "vdb2",
                "unsure",
                "until its boot loader is put there",
            ),
        ] {
            let whole = corpus(guest);
            let base = plan(&whole, &[]);
            assert!(missing(&base).is_empty(), "{guest}");
            let mut v = whole;
            unread_esp(&mut v, i);
            let w = dump_warnings(&v);
            assert_eq!(w.len(), 1, "{guest}: {w:?}");
            assert!(
                w[0].0.starts_with(&format!(
                    "{dev}: this EFI system partition was mounted nowhere"
                )) && w[0].0.contains("reading stopped at byte 4096 of 1048576")
                    && w[0].0.contains(&format!(
                        "refuses this layout unless given --accept-empty {dev}"
                    )),
                "{guest}: {w:?}"
            );
            let b = plan(&v, &[]);
            let m = missing(&b);
            assert_eq!(m.len(), 1, "{guest}: {:?}", b.problems);
            assert_eq!(
                b.problems.len(),
                base.problems.len() + 1,
                "{guest}: {:?}",
                b.problems
            );
            assert_eq!(
                ["dev", "what", "why", "boots"].map(|k| field(&m[0], k)),
                [dev, "esp", "unread", boots],
                "{guest}"
            );
            assert!(m[0].text.contains(says), "{guest}: {}", m[0].text);
            assert!(
                m[0].text.contains(&format!("--accept-empty {dev}")),
                "{guest}"
            );
            let b = plan(&v, &["--accept-empty", dev]);
            assert_eq!(b.problems, base.problems, "{guest}");
            assert!(
                b.notes
                    .iter()
                    .any(|n| n.starts_with(&format!("--accept-empty: {dev}: ")) && n.contains(says)),
                "{guest}: {:?}",
                b.notes
            );
        }
    }

    /// The flag naming a partition the dump did read is still wrong, and so
    /// is another name beside the right one.
    #[test]
    fn accept_empty_of_a_kept_area_is_unknown() {
        let unknown = |b: &Built, n: &str| {
            b.problems
                .iter()
                .any(|p| p.starts_with(&format!("--accept-empty {n}: ")))
        };
        let mut v = corpus("redox");
        assert!(unknown(&plan(&v, &["--accept-empty", "vdb2"]), "vdb2"));
        unread_esp(&mut v, "1");
        let b = plan(&v, &["--accept-empty", "vdb2", "--accept-empty", "vdb1"]);
        assert!(
            !unknown(&b, "vdb2") && unknown(&b, "vdb1"),
            "{:?}",
            b.problems
        );
        assert!(missing(&b).is_empty());
    }

    /// An ESP with nothing recognised on it either (its first sector was the
    /// bad one): refused the same, once, and accepted, nothing is planned on
    /// it: no file system is made, none mounted for a loader.
    #[test]
    fn an_unread_esp_of_no_known_file_system() {
        for (guest, i, dev) in [
            ("alpinebsd", "0", "dk0"),
            ("oi2610", "0", "c2t0d0s0"),
            ("redox", "1", "vdb2"),
        ] {
            let base = plan(&corpus(guest), &[]).problems;
            let mut v = corpus(guest);
            unread_esp(&mut v, i);
            part(&mut v, i).put("content", Value::Null);
            let b = plan(&v, &[]);
            assert_eq!(missing(&b).len(), 1, "{guest}: {:?}", b.problems);
            // No FAT, so no loader of this system's own either.
            assert_eq!(field(&missing(&b)[0], "boots"), "unsure", "{guest}");
            assert!(
                field(&missing(&b)[0], "again").contains("make a FAT file system on it and put"),
                "{guest}"
            );
            let b = plan(&v, &["--accept-empty", dev]);
            assert_eq!(b.problems, base, "{guest}");
            let ran: Vec<String> = [Stage::Format, Stage::Mount, Stage::Boot]
                .iter()
                .flat_map(|s| b.stage(*s))
                .filter(|c| !c.is_note())
                .map(Cmd::shell)
                .filter(|c| {
                    c.contains("newfs_msdos")
                        || c.contains("mkfs.fat")
                        || c.contains("mount_msdos")
                        || c.contains("pcfs")
                })
                .collect();
            assert_eq!(ran, Vec::<String>::new(), "{guest}");
        }
    }

    /// FreeBSD: an unread ESP, one too big, and an unread boot partition,
    /// each with the commands that put its loader back.
    #[test]
    fn freebsd_says_how_to_start_again() {
        let args = ["--key-file", "vtbd0p3=/k/geli.pass"];
        let mut v = corpus("freebsd15-geli");
        // Mounted nowhere, so in no fstab.
        part(&mut v, "0").put("mounted_at", Vec::<String>::new());
        for k in ["mounts", "fstab"] {
            v.at_mut(&["storage", k])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|m| {
                    m.get("target")
                        .or_else(|| m.get("file"))
                        .and_then(Value::as_str)
                        != Some("/boot/efi")
                });
        }
        assert!(missing(&plan(&v, &args)).is_empty());
        for (key, x, why) in [
            (
                "esp_image_error",
                Value::from("reading stopped at byte 0 of 1048576"),
                "unread",
            ),
            ("esp_image_too_big", Value::from(true), "too_big"),
        ] {
            let mut v = v.clone();
            part(&mut v, "0").put(key, x);
            let b = plan(&v, &args);
            let m = missing(&b);
            assert_eq!(m.len(), 1, "{:?}", b.problems);
            assert_eq!(
                [field(&m[0], "why"), field(&m[0], "boots")],
                [why, "unsure"]
            );
            let mut a = args.to_vec();
            a.extend(["--accept-empty", "vtbd0p1"]);
            let b = plan(&v, &a);
            assert!(missing(&b).is_empty(), "{:?}", b.problems);
            assert!(
                b.notes.iter().any(|n| n.starts_with("--accept-empty: vtbd0p1: ")
                    && n.contains("mount -t msdosfs /dev/sdqp1 /mnt && mkdir -p /mnt/EFI/BOOT && cp /boot/loader.efi /mnt/EFI/BOOT/BOOTX64.EFI && umount /mnt")),
                "{:?}",
                b.notes
            );
        }

        let mut v = corpus("freebsd15");
        part(&mut v, "0").put(
            "boot_code",
            crate::other::boot_partition_obj(
                "empty",
                Err("reading stopped at byte 0 of 524288".into()),
            ),
        );
        assert_eq!(dump_warnings(&v).len(), 1);
        let b = plan(&v, &[]);
        let m = missing(&b);
        assert_eq!(m.len(), 1, "{:?}", b.problems);
        assert_eq!(
            ["dev", "what", "why", "boots"].map(|k| field(&m[0], k)),
            ["vtbd0p1", "boot_code", "unread", "unsure"]
        );
        let b = plan(&v, &["--accept-empty", "vtbd0p1"]);
        assert!(missing(&b).is_empty(), "{:?}", b.problems);
        // Neither stage says its boot code was written.
        let said = |st: Stage| -> String {
            b.stage(st)
                .iter()
                .map(|c| format!("{} {}\n", c.shell(), c.why.as_deref().unwrap_or_default()))
                .collect()
        };
        for st in [Stage::Partition, Stage::Boot] {
            let t = said(st);
            assert!(
                t.contains("(but not vtbd0p1's, which the dump has no copy of)"),
                "{t}"
            );
        }
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains("gpart bootcode -p /boot/gptzfsboot -i 1 DISK")),
            "{:?}",
            b.notes
        );
    }

    /// Too big to keep: the systems whose load makes the ESP empty, with no
    /// loader, ask; the others only say so, and illumos as it did.
    #[test]
    fn a_big_esp_asks_where_it_would_come_back_empty() {
        for (guest, i, asks, notes) in [
            ("redox", "1", 1, 0),
            ("sculpt2610", "1", 1, 0),
            ("alpinebsd", "0", 0, 1),
            ("oi2610", "0", 0, 0),
        ] {
            let mut v = corpus(guest);
            unread_esp(&mut v, i);
            drop_key(part(&mut v, i), "esp_image_error");
            part(&mut v, i).put("esp_image_too_big", true);
            let b = plan(&v, &[]);
            assert_eq!(missing(&b).len(), asks, "{guest}: {:?}", b.problems);
            assert_eq!(
                b.notes
                    .iter()
                    .filter(|n| n.contains("more than a dump keeps"))
                    .count(),
                notes,
                "{guest}: {:?}",
                b.notes
            );
            assert_eq!(
                dump_warnings(&v)[0].0.contains("refuses this layout"),
                asks == 1,
                "{guest}"
            );
        }
    }

    /// An illumos ESP too big to keep with nothing recognised on it: its
    /// format stage makes nothing there, so it is a note here.
    #[test]
    fn a_big_illumos_esp_of_no_known_file_system_is_a_note() {
        let mut v = corpus("oi2610");
        unread_esp(&mut v, "0");
        drop_key(part(&mut v, "0"), "esp_image_error");
        part(&mut v, "0").put("esp_image_too_big", true);
        part(&mut v, "0").put("content", Value::Null);
        let b = plan(&v, &[]);
        assert!(missing(&b).is_empty(), "{:?}", b.problems);
        assert!(
            b.notes.iter().any(|n| n.contains("more than a dump keeps")
                && n.contains("the restore makes no file system there")),
            "{:?}",
            b.notes
        );
    }

    /// A dump that couldn't tell the firmware: nothing says BIOS started it.
    #[test]
    fn an_unknown_firmware_is_not_bios() {
        for (guest, i) in [("omnios58", "0"), ("freebsd15", "0")] {
            let mut v = corpus(guest);
            for k in ["bios", "unknown"] {
                v.at_mut(&["firmware"]).unwrap().put("mode", k);
                if let Some(l) = v.at_mut(&["boot", "loader"]) {
                    l.put("firmware", k);
                }
                if guest == "omnios58" {
                    unread_esp(&mut v, i);
                    let a = unkept(&v);
                    assert_eq!(
                        a[0].boots,
                        if k == "bios" {
                            Boots::Yes
                        } else {
                            Boots::Unsure
                        }
                    );
                    assert_eq!(dump_warnings(&v)[0].0.contains("BIOS"), k == "bios");
                } else {
                    let empty = parse(r#"{"kind": "empty", "image_b64": ""}"#).unwrap();
                    part(&mut v, i).put("boot_code", empty);
                    assert_eq!(
                        old_signs(&v, &BootFiles::rescue()).len(),
                        usize::from(k == "bios")
                    );
                }
            }
        }
    }

    /// A disk `dump --disk` was given by a link, or an image, has the rest
    /// of that path in its name and its partitions': the refusal's own words
    /// answer it, in a dump that couldn't read its ESP and in an older one
    /// that called it too big.
    #[test]
    fn a_disk_named_by_a_link_can_be_accepted() {
        for disk in [
            "disk/by-id/ata-X_1",
            "disk/by-path/pci-0000:00:04.0-ata-",
            "/srv/redox.img",
        ] {
            let text = corpus("redox").compact().replace("vdb", disk);
            let whole = parse(&text).unwrap();
            let base = plan(&whole, &[]);
            assert!(missing(&base).is_empty(), "{disk}: {:?}", base.problems);
            for big in [false, true] {
                let mut v = whole.clone();
                unread_esp(&mut v, "1");
                if big {
                    drop_key(part(&mut v, "1"), "esp_image_error");
                    part(&mut v, "1").put("esp_image_too_big", true);
                }
                let m = missing(&plan(&v, &[]));
                assert_eq!(m.len(), 1, "{disk}");
                let dev = field(&m[0], "dev");
                assert_eq!(dev, format!("{disk}2"));
                let b = plan(&v, &["--accept-empty", &dev]);
                assert_eq!(b.problems, base.problems, "{disk}");
            }
        }
    }

    /// A GPT disk whose first sector couldn't be read (its backup GPT could)
    /// has no copy of its MBR's code: refused by the disk's name, and with
    /// the commands to write it again on FreeBSD.  Not on illumos, whose
    /// installboot writes it.
    #[test]
    fn an_unread_first_sector_is_the_disks() {
        let unread = crate::other::boot_code_obj(&[], "none").build();
        let first = |v: &mut Value| {
            v.at_mut(&["storage", "disks", "0"])
                .unwrap()
                .put("boot_code", unread.clone());
        };
        for (guest, disk, says) in [
            ("freebsd15", "vtbd0", "gpart bootcode -b /boot/pmbr DISK"),
            ("redox", "vdb", "from the system's own image or installer"),
        ] {
            let base = plan(&corpus(guest), &[]);
            let mut v = corpus(guest);
            first(&mut v);
            let w = dump_warnings(&v);
            assert_eq!(w.len(), 1, "{guest}: {w:?}");
            assert!(
                w[0].0.starts_with(&format!(
                    "{disk}: the dump has no copy of the boot code in its first sector: it couldn't be read whole (reading stopped at byte 0 of 512)"
                )) && w[0].0.contains(&format!("--accept-empty {disk};")),
                "{w:?}"
            );
            let b = plan(&v, &[]);
            let m = missing(&b);
            assert_eq!(m.len(), 1, "{guest}: {:?}", b.problems);
            assert_eq!(
                ["dev", "what", "why", "boots"].map(|k| field(&m[0], k)),
                [disk, "mbr", "unread", "unsure"],
                "{guest}"
            );
            let b = plan(&v, &["--accept-empty", disk]);
            assert_eq!(b.problems, base.problems, "{guest}");
            assert!(b.notes.iter().any(|n| n.contains(says)), "{:?}", b.notes);
            let not = format!("(but not the code in {disk}'s first sector, which the dump has no copy of)");
            assert!(
                b.stage(Stage::Partition)
                    .iter()
                    .any(|c| c.why.as_deref().is_some_and(|w| w.contains(&not))),
                "{guest}"
            );
        }
        let mut v = corpus("omnios58");
        first(&mut v);
        assert_eq!(unkept(&v), []);
    }

    /// The corpus's GUEST as `MidnightBSD` would be, its ESP (if any) mounted
    /// nowhere.
    fn as_midnightbsd(guest: &str) -> Value {
        let text = corpus(guest)
            .compact()
            .replace(FREEBSD_BOOT, MIDNIGHTBSD_BOOT);
        let mut v = parse(&text).unwrap();
        let os = v.at_mut(&["os"]).unwrap();
        os.put("id", "midnightbsd");
        os.put("version_id", "4.1.0");
        for k in ["mounts", "fstab"] {
            v.at_mut(&["storage", k])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|m| {
                    let at = m.get("target").or_else(|| m.get("file"));
                    at.and_then(Value::as_str) != Some("/boot/efi")
                });
        }
        v
    }

    /// V's boot partition I has no code in the dump: as an old bko-holt left
    /// it (`old_signs`).
    fn empty_code(v: &mut Value, i: &str) {
        let code = parse(r#"{"kind": "empty", "image_b64": ""}"#).unwrap();
        part(v, i).put("boot_code", code);
    }

    /// `MidnightBSD`'s boot areas are FreeBSD's under types of its own, but
    /// what the user is told to put back is the restored system's own: the
    /// FreeBSD rescue system's code doesn't know those types.  Close has
    /// unmounted the restored system by then, so each says how to mount it.
    #[test]
    fn midnightbsd_takes_its_own_boot_files() {
        const OWN: &str = "from the restored system's own /boot, not this rescue system's, which doesn't know MidnightBSD's partition types: ";
        const ZFS: &str =
            "zpool import -N -o readonly=on -R /tmp/root zroot && zfs mount zroot/ROOT/default && ";
        const UFS: &str = "mkdir -p /tmp/root && mount -t ufs -o ro /dev/sdqp2 /tmp/root && ";
        let says = |b: &Built, what: &str| {
            assert!(
                b.notes.iter().any(|n| n.ends_with(what)),
                "{what}: {:?}",
                b.notes
            );
            let rescue = |n: &String| n.contains("from this rescue system:");
            assert!(!b.notes.iter().any(rescue), "{:?}", b.notes);
        };
        for (guest, open, file, close) in [
            ("freebsd15", ZFS, "gptzfsboot", " && zpool export zroot"),
            ("ghostbsd26", UFS, "gptboot", " && umount /tmp/root"),
        ] {
            let v = as_midnightbsd(guest);
            assert_eq!(plan(&v, &[]).problems, Vec::<String>::new(), "{guest}");
            let mut empty = v.clone();
            empty_code(&mut empty, "0");
            let b = plan(&empty, &[]);
            assert!(
                b.notes
                    .iter()
                    .any(|n| n.contains("in this mnbsd-boot partition")),
                "{:?}",
                b.notes
            );
            says(
                &b,
                &format!(
                    "; if the restored machine doesn't start, write it again {OWN}{open}gpart bootcode -p /tmp/root/boot/{file} -i 1 DISK{close} (after load's close stage; DISK: the new disk)"
                ),
            );
            let mut unread = v.clone();
            let code = crate::other::boot_code_obj(&[], "none").build();
            unread
                .at_mut(&["storage", "disks", "0"])
                .unwrap()
                .put("boot_code", code);
            says(
                &plan(&unread, &["--accept-empty", "vtbd0"]),
                &format!(
                    "; if it doesn't start by BIOS, write it again {OWN}{open}gpart bootcode -b /tmp/root/boot/pmbr DISK{close} (after load's close stage; DISK: the new disk)"
                ),
            );
        }
        // By UEFI, on GELI: its providers are attached first.  The ESP isn't
        // mounted on /mnt, which would hide what load has under it.
        for (guest, keys, open, close) in [
            (
                "freebsd15-geli",
                &["--key-file", "vtbd0p3=/k/geli.pass"][..],
                "zpool import -N -o readonly=on -R /tmp/root zroot && zfs mount zroot/ROOT/default",
                "zpool export zroot",
            ),
            (
                "freebsd15-geli-ufs",
                &[
                    "--key-file",
                    "vtbd0p3=/k/geli.pass",
                    "--key-file",
                    "vtbd0p3:1=/k/geli.pass1",
                ],
                "mkdir -p /tmp/root && mount -t ufs -o ro /dev/sdqp3.eli /tmp/root",
                "umount /tmp/root",
            ),
        ] {
            let mut v = as_midnightbsd(guest);
            unread_esp(&mut v, "0");
            let b = plan(&v, &[keys, &["--accept-empty", "vtbd0p1"]].concat());
            assert_eq!(b.problems, Vec::<String>::new(), "{guest}");
            says(
                &b,
                &format!(
                    "; before the first start by UEFI, put its boot loader there {OWN}geli attach /dev/sdqp3 && {open} && mkdir -p /tmp/esp && mount -t msdosfs /dev/sdqp1 /tmp/esp && mkdir -p /tmp/esp/EFI/BOOT && cp /tmp/root/boot/loader.efi /tmp/esp/EFI/BOOT/BOOTX64.EFI && umount /tmp/esp && {close} && geli detach /dev/sdqp3.eli (after load's close stage; geli attach takes a key file with -k; as root)"
                ),
            );
            // What it says of the pool and the providers is what close does.
            let closes: Vec<String> = b
                .stage(Stage::Close)
                .iter()
                .map(|c| c.shell().trim_end().to_string())
                .collect();
            assert!(
                closes.iter().any(|c| c.ends_with("; geli detach /dev/sdqp3.eli'")),
                "{guest}: {closes:?}"
            );
            assert_eq!(
                closes.iter().any(|c| c.ends_with("; zpool export zroot'")),
                guest == "freebsd15-geli"
            );
        }
        // A pool of its name is imported here: its import again gives it
        // another name too.
        let mut v = as_midnightbsd("freebsd15");
        empty_code(&mut v, "0");
        let l = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(o)) = parse_args(&["l.json".to_string()]) else {
            panic!()
        };
        let m = Mapping {
            pairs: vec![("vtbd0".into(), "sdq".into())],
            pool_names: vec![("zroot".into(), "zroot_bko".into())],
            ..Mapping::default()
        };
        let b = commands::build(&l, &o, &m);
        assert!(
            b.notes.iter().any(|n| n.contains("zpool import -N -o readonly=on -R /tmp/root -t zroot zroot_bko && zfs mount zroot_bko/ROOT/default && ")
                && n.contains(" && zpool export zroot_bko (")),
            "{:?}",
            b.notes
        );
    }

    /// A disk FreeBSD and `MidnightBSD` share has a boot partition of each.
    /// Only the dumped system's own counts, and only it is given that
    /// system's boot files.
    #[test]
    fn a_shared_disks_other_boot_partition_isnt_its_own() {
        for (midnight, own, other) in [
            (false, "freebsd-boot", "mnbsd-boot"),
            (true, "mnbsd-boot", "freebsd-boot"),
        ] {
            let mut v = if midnight {
                as_midnightbsd("freebsd15-mirror")
            } else {
                corpus("freebsd15-mirror")
            };
            let theirs = if midnight {
                FREEBSD_BOOT
            } else {
                MIDNIGHTBSD_BOOT
            };
            v.at_mut(&["storage", "disks", "1", "partitions", "0"])
                .unwrap()
                .put("type", theirs);
            let files = BootFiles::rescue();
            assert_eq!(old_signs(&v, &files), []);
            // Its own has no code: the other's, which has, doesn't hide it.
            let mut empty = v.clone();
            empty_code(&mut empty, "0");
            let w = old_signs(&empty, &files);
            assert_eq!(w.len(), 1, "{w:?}");
            assert!(
                w[0].1.starts_with("WARNING: vtbd0p1: ")
                    && w[0].1.contains(&format!("in this {own} partition")),
                "{w:?}"
            );
            // The other's has none: nothing to say of this system.
            let mut foreign = v.clone();
            foreign
                .at_mut(&["storage", "disks", "1", "partitions", "0"])
                .unwrap()
                .put(
                    "boot_code",
                    parse(r#"{"kind": "empty", "image_b64": ""}"#).unwrap(),
                );
            assert_eq!(old_signs(&foreign, &files), []);
            // Unread, it is asked about, without this system's files.
            assert_eq!(
                bootcode_again(&v, "vtbd1p1", &files),
                format!(
                    "put its boot code back from the system it belongs to: this {other} partition doesn't start the one restored"
                )
            );
            assert!(bootcode_again(&v, "vtbd0p1", &files).contains("gpart bootcode -p "));
        }
    }

    /// A gap that couldn't be read is named by its disk.
    #[test]
    fn an_unread_gap_is_the_disks() {
        let mut v = corpus("redox");
        v.at_mut(&["storage", "disks", "0", "boot_code"])
            .unwrap()
            .put("gap_error", "reading stopped at byte 0 of 1048064");
        let b = plan(&v, &[]);
        let m = missing(&b);
        assert_eq!(
            ["dev", "what", "boots"].map(|k| field(&m[0], k)),
            ["vdb", "gap", "unsure"]
        );
        assert!(field(&m[0], "again").contains("from the system's own image or installer"));
        let b = plan(&v, &["--accept-empty", "vdb"]);
        assert!(missing(&b).is_empty(), "{:?}", b.problems);
        // The MBR's own code is written; the stage says what isn't.
        let why = "boot code exactly (but not the code in the gap after vdb's MBR, which the dump has no copy of)";
        assert!(
            b.stage(Stage::Partition)
                .iter()
                .any(|c| c.why.as_deref().is_some_and(|w| w.contains(why)))
        );
    }

    /// Tiny Hat and Ubuntu Core: refused where the source started by BIOS
    /// (and the 32-bit Tiny Hat always), a note where by UEFI; the note a
    /// dump without the reason gets is as it was.
    #[test]
    fn an_images_boot_areas_ask_where_bios_starts_it() {
        for (guest, key) in [("tinyhat64", "tinyhat"), ("uc24", "snapcore")] {
            for (mode, i686, boots) in [
                ("uefi", false, None),
                ("bios", false, Some("unsure")),
                ("uefi", true, Some("no")),
            ] {
                if i686 && key != "tinyhat" {
                    continue;
                }
                let mut v = corpus(guest);
                v.at_mut(&["firmware"]).unwrap().put("mode", mode);
                if let Some(l) = v.at_mut(&["boot", "loader"]) {
                    l.put("firmware", mode);
                }
                let b = v.at_mut(&["boot", key]).unwrap();
                b.put("boot_areas", Value::Null);
                if i686 {
                    b.at_mut(&["boot", "arch_cfg"]).unwrap().put("arch", "i686");
                }
                let old = plan(&v, &[]);
                assert!(missing(&old).is_empty(), "{guest}");
                v.at_mut(&["boot", key]).unwrap().put(
                    "boot_areas_error",
                    "reading stopped at byte 48640 of 1048064",
                );
                let b = plan(&v, &[]);
                let m = missing(&b);
                assert_eq!(
                    m.first().map(|p| field(p, "boots")).as_deref(),
                    boots,
                    "{guest} {mode} {i686}: {:?}",
                    b.problems
                );
                let said = |b: &Built| {
                    b.notes
                        .iter()
                        .filter(|n| n.contains("reading stopped at byte 48640"))
                        .count()
                };
                assert_eq!(
                    said(&b),
                    usize::from(boots.is_none()),
                    "{guest}: {:?}",
                    b.notes
                );
                assert_eq!(
                    dump_warnings(&v)[0].0.contains("refuses this layout"),
                    boots.is_some()
                );
                if boots.is_some() {
                    assert_eq!(field(&m[0], "dev"), "vda");
                    assert_eq!(
                        field(&m[0], "again").ends_with("it won't start before that"),
                        i686
                    );
                    let b = plan(&v, &["--accept-empty", "vda"]);
                    assert!(missing(&b).is_empty(), "{:?}", b.problems);
                    assert_eq!(said(&b), 1, "{guest}: {:?}", b.notes);
                    // Nor that the boot stage writes them back.
                    assert!(
                        !b.notes
                            .iter()
                            .any(|n| n.contains("the boot stage writes back")),
                        "{:?}",
                        b.notes
                    );
                    assert!(
                        !b.problems
                            .iter()
                            .any(|p| p.contains("the restored disk wouldn't boot")),
                        "{:?}",
                        b.problems
                    );
                }
            }
        }
    }

    /// The two signs in a dump an older bko-holt made: notes, no refusal.
    #[test]
    fn an_old_dumps_signs_are_notes() {
        let mut v = corpus("redox");
        part(&mut v, "1").put(
            "esp_image_format",
            parse(r#"{"version": 1, "kind": "raw", "why": "the FAT can't be read", "crc32": "00000000"}"#).unwrap(),
        );
        let base = plan(&corpus("redox"), &[]);
        let b = plan(&v, &[]);
        assert_eq!(b.problems, base.problems);
        assert!(
            b.notes.iter().any(|n| n.starts_with(
                "WARNING: vdb2: the dump's copy of this EFI system partition may be damaged"
            )),
            "{:?}",
            b.notes
        );

        let mut v = corpus("freebsd15-mirror");
        let empty = parse(r#"{"kind": "empty", "image_b64": ""}"#).unwrap();
        part(&mut v, "0").put("boot_code", empty.clone());
        // Its twin has the code: nothing to say.
        assert_eq!(old_signs(&v, &BootFiles::rescue()), []);
        v.at_mut(&["storage", "disks", "1", "partitions", "0"])
            .unwrap()
            .put("boot_code", empty);
        let w = old_signs(&v, &BootFiles::rescue());
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            w[0].1
                .contains("gpart bootcode -p /boot/gptzfsboot -i 1 DISK"),
            "{w:?}"
        );
        v.at_mut(&["firmware"]).unwrap().put("mode", "uefi");
        if let Some(l) = v.at_mut(&["boot", "loader"]) {
            l.put("firmware", "uefi");
        }
        assert_eq!(old_signs(&v, &BootFiles::rescue()), []);
    }
}
