//! The directories under EFI/ on the ESP that GRUB is installed to: which are
//! this system's, which another's, and the `--bootloader-id` that follows.

use super::Builder;
use super::gazelle::not_gazelles;
use super::names::s;
use crate::json::Value;
use crate::load::layout::{Disk, Part};

/// Of those, the ones that install their loader in EFI/ubuntu, not in a
/// directory of their own name (elementary's distinst says so, Mint's
/// grub-install is Ubuntu's: docs/design/elementary.md, sparky.md S4).
/// LMDE, by Mint's ID too, does so in EFI/debian (`Builder::is_lmde`).
const EFI_UBUNTU_IDS: [&str; 2] = ["linuxmint", "elementary"];

/// Directories under EFI/ that an installer names after its system, beside
/// those called by an os-release ID of `osrel::SUPPORTED`, but Aurora's
/// (`Builder::others_vendor_dir`).  Not MX's and antiX's: their own
/// os-release says debian, so EFI/MX can be such a "debian"'s own
/// (`GAZELLE_EFI_DIRS`).
const VENDOR_EFI_DIRS: [&str; 3] = ["microsoft", "opensuse", "redhat"];

/// Whether two entries of a dump's ESP file list (`esp_inventory`) are byte
/// copies of each other, as its `same_as` says (the first copy found):
/// either names the other, or both name a third; paths matched without
/// case, as FAT does.
pub(super) fn esp_entries_same(a: &Value, b: &Value) -> bool {
    let names = |x: &Value, y: &Value| {
        s(x, "same_as")
            .zip(s(y, "path"))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(&y))
    };
    names(a, b)
        || names(b, a)
        || s(a, "same_as")
            .zip(s(b, "same_as"))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(&y))
}

/// The directory under EFI/ (not EFI/BOOT) a loader's path F names
/// ("debian" of `\EFI\debian\shimx64.efi`), as the source spells it
/// (BigLinux's EFI/BigLinux): FAT ignores case, but the plan says what
/// the installer did.
pub(super) fn efi_dir_of(f: &str) -> Option<String> {
    let parts: Vec<&str> = f.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    (parts.len() >= 3
        && parts[0].eq_ignore_ascii_case("EFI")
        && !parts[1].eq_ignore_ascii_case("BOOT"))
    .then(|| parts[1].to_string())
}

/// Whether FILES, an ESP's file list in the dump, has a file under EFI/DIR
/// whose path ends in END (lower case).
pub(super) fn dir_has(files: &[Value], dir: &str, end: &str) -> bool {
    files.iter().filter_map(|f| s(f, "path")).any(|p| {
        p.to_ascii_lowercase().ends_with(end)
            && efi_dir_of(&p).is_some_and(|d| d.eq_ignore_ascii_case(dir))
    })
}

/// Whether an installer names its own system's directory under EFI/ DIR
/// (`Builder::others_vendor_dir`).
pub(super) fn installers_efi_dir(dir: &str) -> bool {
    let is = |n: &&str| n.eq_ignore_ascii_case(dir);
    VENDOR_EFI_DIRS.iter().any(is)
        || crate::osrel::SUPPORTED
            .iter()
            .any(|(id, ..)| *id != "aurora" && is(id))
}

/// Of FOUND (directories under EFI/, each with its shim or GRUB files, as
/// `Builder::esp_loader_dirs` gives them), those whose files the fallback
/// loader FALLBACK is a byte copy of one of (`esp_entries_same`).
fn copied_by_fallback<'a, 'v>(
    found: &'a [(String, Vec<&'v Value>)],
    fallback: Option<&Value>,
) -> Vec<&'a (String, Vec<&'v Value>)> {
    found
        .iter()
        .filter(|(_, fs)| fallback.is_some_and(|fb| fs.iter().any(|f| esp_entries_same(f, fb))))
        .collect()
}

/// `Builder::esp_loader_dirs`'s answer: the directories under EFI/ holding
/// the shim or GRUB image, each with those files; the fallback loader; and
/// the file list of the ESP they are on.
type EspLoaders<'v> = (
    Vec<(String, Vec<&'v Value>)>,
    Option<&'v Value>,
    Vec<&'v Value>,
);

/// Calamares's bootloader module's `efi_label`: the --bootloader-id it
/// makes of a name, space, '/', '(' and ')' each made '_', '-', '_' and
/// '_', char by char (docs/design/openmandriva.md).
fn calamares_efi_label(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            ' ' | '(' | ')' => '_',
            '/' => '-',
            c => c,
        })
        .collect()
}

impl Builder<'_> {
    /// The source machine's boot names (`crate::arch)`: grubx64.efi or
    /// grubaa64.efi, x86_64-efi or arm64-efi, BOOTX64.EFI or BOOTAA64.EFI.
    pub(crate) fn boot_names(&self) -> &'static crate::arch::Names {
        crate::arch::names_of_dump(&self.layout.v)
    }

    /// The index in boot.esps of the ESP GRUB's boot stage installs on:
    /// the one at /boot/efi when the source mounted one there (its
    /// grub-install's default --efi-directory, which the distribution's
    /// package hooks run it with), else the first that isn't a D9 copy
    /// under `TREE_ESP_DIR`.  The dump lists ESPs in
    /// the source's mount order, which its boot decides: a second ESP (a
    /// copy at /boot/efi2, for the other disk) may come first.
    pub(crate) fn grub_esp(&self) -> String {
        let esps = self.layout.arr(&["boot", "esps"]);
        // Not an ESP copy under TREE_ESP_DIR (D9): the boot stage unmounts
        // and removes those first.  With only those, none (as a running
        // dump of the same system, which lists no ESP).
        esps.iter()
            .position(|e| s(e, "mounted_at").as_deref() == Some("/boot/efi"))
            .or_else(|| {
                esps.iter().position(|e| {
                    !s(e, "mounted_at").is_some_and(|m| crate::load::espdir::is_tree_esp_path(&m))
                })
            })
            .unwrap_or(if esps.is_empty() { 0 } else { esps.len() })
            .to_string()
    }

    /// The files of GRUB's ESP (`grub_esp`), as the dump listed them.
    pub(super) fn grub_esp_files(&self) -> &[Value] {
        self.layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
    }

    /// The path on GRUB's ESP (`grub_esp`), as the dump listed it, of the
    /// file whose name ends in `suffix` (any case), outside EFI/BOOT.
    pub(super) fn esp_file(&self, suffix: &str) -> Option<String> {
        self.grub_esp_files()
            .iter()
            .filter_map(|f| s(f, "path"))
            .find(|p| {
                p.to_ascii_lowercase().ends_with(suffix)
                    && !p.to_ascii_lowercase().starts_with("efi/boot/")
            })
    }

    /// Whether the source is Linux Mint Debian Edition: Mint's ID, but
    /// Debian's GRUB, in EFI/debian (its grub.d/50_lmde.cfg says
    /// `GRUB_DISTRIBUTOR="Debian"`; docs/design/lmde.md).
    pub(super) fn is_lmde(&self) -> bool {
        let os = |k| self.layout.str_at(&["os", k]).unwrap_or("");
        crate::osrel::is_lmde(os("id"), os("version_id"))
    }

    /// Whether EFI/debian on GRUB's ESP is positively not this system's: its
    /// grub.cfg names a filesystem that is neither this one's /boot nor its
    /// /.  Else it may be, on MX or antiX too: a plain grub-install puts GRUB
    /// there where `GRUB_DISTRIBUTOR` says Debian.
    pub(super) fn debian_dir_is_anothers(&self) -> bool {
        let on: Vec<&str> = self
            .layout
            .arr(&[
                "boot",
                "esps",
                &self.grub_esp(),
                "contents",
                "debian_grub_stub",
                "search_uuids",
            ])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let leaves = self.leaves();
        let own: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| matches!(s(e, "file").as_deref(), Some("/" | "/boot")))
            .filter_map(|e| s(e, "resolves_to"))
            .filter_map(|d| s(&leaves.iter().find(|(n, _)| *n == d)?.1, "uuid"))
            .collect();
        !on.is_empty()
            && !own.is_empty()
            && !on
                .iter()
                .any(|x| own.iter().any(|u| u.eq_ignore_ascii_case(x)))
    }

    /// This system's own directories under EFI/ on GRUB's ESP, to pass over
    /// a boot entry's that is another system's (`others_vendor_dir`), and,
    /// for a source whose GRUB is Ubuntu's, to tell its fallback from
    /// another system's (`others_fallback`).  The first is ID, the one
    /// `bootloader_id` picked, unless it is none of this system's names and
    /// the directory of one of them is there with a shim or GRUB: then that
    /// one (of several, the one a boot entry names, in `entry_efi_dirs`'s
    /// order, else in the names' order), and ID is not among them.  ID can
    /// be another system's: the boot entry that started the source can be
    /// the other's, whose GRUB menu lists this one, and with no entry the
    /// fallback's directory is picked when no name tells (elementary's,
    /// `esp_bootloader_id`).  The names, in its order: Calamares's label,
    /// the os-release ID (for LMDE "debian" ahead of it: its GRUB doesn't
    /// work from a stale EFI/linuxmint, `esp_bootloader_id`),
    /// `GRUB_DISTRIBUTOR`'s first word; and "ubuntu" for `EFI_UBUNTU_IDS`
    /// but LMDE.  After it, the names themselves, there or not: the
    /// installer's directory and the one grub-install makes of
    /// `GRUB_DISTRIBUTOR` can differ (elementary's EFI/ubuntu and
    /// EFI/elementary, Linux Lite's EFI/Linux_Lite and EFI/linux), and the
    /// fallback can be a copy of either's loader.  `VitruvianOS`'s is its
    /// own alone, not the ID's "debian" (`vitruvian_efi_dir`).  Nor is
    /// "debian" MX's or antiX's beside another system: its own goes before
    /// one that is another's, and one of the user's choosing stays
    /// (`gazelle_efi_dir`).
    pub(super) fn own_efi_dirs(&self, id: &str) -> Vec<String> {
        if let Some(own) = self.vitruvian_efi_dir() {
            return vec![own];
        }
        let os = self.layout.str_at(&["os", "id"]);
        let distributor = self
            .layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']));
        let lmde = self.is_lmde();
        let mut names: Vec<String> = [
            distributor
                .filter(|d| d.contains([' ', '/', '(', ')']))
                .map(calamares_efi_label),
            lmde.then(|| "debian".to_string()),
            os.map(str::to_string),
            distributor
                .and_then(|d| d.split_whitespace().next())
                .map(str::to_string),
            os.filter(|i| EFI_UBUNTU_IDS.contains(i) && !lmde)
                .map(|_| "ubuntu".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();
        if let Some(own) = self.gazelle_efi_dir() {
            names.retain(|n| !self.others_vendor_dir(n));
            if self.others_vendor_dir(id) {
                return std::iter::once(own).chain(names).collect();
            }
            if own.eq_ignore_ascii_case(id) {
                names.push(own);
            }
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(id)) {
            return std::iter::once(id.to_string()).chain(names).collect();
        }
        let n = self.boot_names();
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let dirs: Vec<String> = self
            .layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
            .iter()
            .filter_map(|f| s(f, "path"))
            .filter(|p| {
                let low = p.to_ascii_lowercase();
                low.ends_with(&shim) || low.ends_with(&grub)
            })
            .filter_map(|p| efi_dir_of(&p))
            .collect();
        let named = |d: &String| names.iter().any(|n| n.eq_ignore_ascii_case(d));
        let own = self
            .entry_efi_dirs()
            .iter()
            .filter(|d| named(d))
            .chain(&names)
            .find_map(|n| dirs.iter().find(|d| d.eq_ignore_ascii_case(n)))
            .cloned();
        match own {
            Some(d) => std::iter::once(d).chain(names).collect(),
            None => vec![id.to_string()],
        }
    }

    /// Whether DIR, a directory under EFI/ by none of this system's names
    /// (`own_efi_dirs`), is positively another system's: an installer's name
    /// for its own system (Debian's EFI/debian, Windows's EFI/Microsoft).  A
    /// neutral or chosen name isn't (Arch in its live EFI/GRUB beside a
    /// stale EFI/arch).  Nor is the directory of this system's parent
    /// distribution: some derivatives install there, so a directory by
    /// their own name beside it can be a stale one (and securebootfix's
    /// EFI/debian on `SparkyLinux` is a copy of Sparky's own).  Nor is
    /// EFI/aurora, though `SUPPORTED` has Aurora: its image has Fedora's
    /// shim and GRUB, in EFI/fedora, so no installer of its own makes that
    /// directory, and one by that name is a chosen one.  For `VitruvianOS`
    /// any but its own counts as one (`vitruvian_efi_dir`, `whose_dir`).
    /// For MX and antiX beside another system EFI/debian does too
    /// (`gazelle_efi_dir`).
    pub(super) fn others_vendor_dir(&self, dir: &str) -> bool {
        if let Some(own) = self.vitruvian_efi_dir() {
            return !own.eq_ignore_ascii_case(dir);
        }
        if let Some(name) = self.gazelle().filter(|_| self.gazelle_efi_dir().is_some()) {
            return not_gazelles(name, dir);
        }
        let parents: &[&str] = match self.layout.str_at(&["os", "id"]) {
            Some("biglinux") => &["arch", "manjaro"],
            Some("artix" | "cachyos" | "endeavouros" | "garuda" | "manjaro") => &["arch"],
            _ if self.grub_install_is_ubuntus() => &["ubuntu"],
            _ if self.grub_install_is_debians() => &["debian"],
            _ => &[],
        };
        !parents.iter().any(|n| n.eq_ignore_ascii_case(dir)) && installers_efi_dir(dir)
    }

    /// What the plan calls EFI/DIR, a directory for which `others_vendor_dir`
    /// holds.  Beside `VitruvianOS` one by no installer's name may be of its
    /// user's making (EFI/vos), its GRUB V\OS's own.  Beside MX and antiX
    /// EFI/debian may be theirs (`debian_dir_is_anothers`).
    pub(super) fn whose_dir(&self, dir: &str) -> &'static str {
        let vos = self.is_vitruvian() && !installers_efi_dir(dir);
        let may_be_gazelles = dir.eq_ignore_ascii_case("debian")
            && self.gazelle().is_some()
            && !self.debian_dir_is_anothers();
        if vos || may_be_gazelles {
            "which may be another system's"
        } else {
            "another system's"
        }
    }

    /// GRUB's ESP, where it is a partition of the layout's disks, and its disk.
    pub(super) fn grub_esp_part(&self) -> Option<(&Disk, &Part)> {
        let esps = self.layout.arr(&["boot", "esps"]);
        let dev = s(esps.get(self.grub_esp().parse::<usize>().ok()?)?, "device")?;
        let disks = self.layout.disks.iter();
        disks
            .flat_map(|d| d.parts.iter().map(move |p| (d, p)))
            .find(|(_, p)| p.name == dev)
    }

    /// Whether the source's ESP (GRUB's, `grub_esp`) held A and B (paths on
    /// it, any case) as byte copies of each other, as the dump's ESP
    /// inventory says (its `same_as`: either way round, or both naming a
    /// third).
    pub(super) fn esp_files_same(&self, a: &str, b: &str) -> bool {
        let esp = self.grub_esp();
        let files = self
            .layout
            .arr(&["boot", "esps", &esp, "contents", "files"]);
        let find = |p: &str| {
            files
                .iter()
                .find(|f| s(f, "path").is_some_and(|x| x.eq_ignore_ascii_case(p)))
        };
        let (Some(fa), Some(fb)) = (find(a), find(b)) else {
            return false;
        };
        esp_entries_same(fa, fb)
    }

    /// The directory under EFI/ the source's loader lives in ("debian"):
    /// the one a boot entry names (`entry_bootloader_id`), else the ESP
    /// scan's (`esp_bootloader_id`).  The generic GRUB step passes over an
    /// entry's that is another system's (`others_vendor_dir`).
    pub(crate) fn bootloader_id(&self) -> String {
        self.entry_bootloader_id()
            .unwrap_or_else(|| self.esp_bootloader_id())
    }

    /// The directory under EFI/ a boot entry names: `entry_efi_dirs`'s
    /// first.
    pub(super) fn entry_bootloader_id(&self) -> Option<String> {
        self.entry_efi_dirs().into_iter().next()
    }

    /// The directories under EFI/ the boot entries name.  Only an entry on
    /// the layout's own disks can say: NVRAM outlives reinstalls, and can
    /// list other disks' loaders and long-gone systems'.  The entry that
    /// booted comes first, then `BootOrder`, then the rest.  Spelled as the
    /// entry spells it.
    fn entry_efi_dirs(&self) -> Vec<String> {
        let mut wanted: Vec<String> = self
            .layout
            .str_at(&["boot", "efi", "boot_current"])
            .map(str::to_string)
            .into_iter()
            .collect();
        wanted.extend(self.boot_order());
        let rank = |e: &Value| {
            s(e, "number")
                .and_then(|n| wanted.iter().position(|w| *w == n))
                .unwrap_or(usize::MAX)
        };
        let mut entries = self.layout_entries();
        entries.sort_by_key(|e| rank(e));
        entries
            .iter()
            .filter_map(|e| e.get("file").and_then(Value::as_str).and_then(efi_dir_of))
            .collect()
    }

    /// The directories under EFI/ holding the shim or GRUB image, in the
    /// dump's order, each with those files, on the first ESP that has any,
    /// GRUB's own (`grub_esp`, the one --efi-directory names) first; that
    /// ESP's fallback loader (EFI/BOOT/BOOTX64.EFI), when it has one; and
    /// its file list.  With none on any ESP, GRUB's own ESP's fallback and
    /// file list.  A directory is spelled as the dump first lists it, and
    /// matched without case (FAT's EFI/debian and EFI/Debian are one).
    fn esp_loader_dirs(&self) -> EspLoaders<'_> {
        let n = self.boot_names();
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let esps = self.layout.arr(&["boot", "esps"]);
        let first = self.grub_esp().parse().unwrap_or(0);
        let ordered = esps.get(first).into_iter().chain(
            esps.iter()
                .enumerate()
                .filter(|&(i, _)| i != first)
                .map(|(_, e)| e),
        );
        fn files_of(esp: Option<&Value>) -> Vec<&Value> {
            esp.and_then(|e| e.at(&["contents", "files"]))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .collect()
        }
        fn fallback_in<'v>(on_esp: &[&'v Value], fallback: &str) -> Option<&'v Value> {
            on_esp
                .iter()
                .find(|f| s(f, "path").is_some_and(|p| p.eq_ignore_ascii_case(fallback)))
                .copied()
        }
        let mut found: Vec<(String, Vec<&Value>)> = Vec::new();
        for esp in ordered {
            let on_esp = files_of(Some(esp));
            for &f in &on_esp {
                let Some(path) = f.get("path").and_then(Value::as_str) else {
                    continue;
                };
                let low = path.to_ascii_lowercase();
                if !(low.ends_with(&shim) || low.ends_with(&grub)) {
                    continue;
                }
                if let Some(id) = efi_dir_of(path) {
                    match found.iter_mut().find(|(d, _)| d.eq_ignore_ascii_case(&id)) {
                        Some((_, fs)) => fs.push(f),
                        None => found.push((id, vec![f])),
                    }
                }
            }
            if !found.is_empty() {
                let fallback = fallback_in(&on_esp, n.fallback);
                return (found, fallback, on_esp);
            }
        }
        let on_esp = files_of(esps.get(first));
        (found, fallback_in(&on_esp, n.fallback), on_esp)
    }

    /// With no boot entry (`entry_bootloader_id`), the directory the ESP
    /// says: `VitruvianOS`'s own ahead of all, since its ID names a real
    /// Debian's; `found_bootloader_id`'s, but MX's or antiX's own where that
    /// is another system's (`gazelle_efi_dir`).
    fn esp_bootloader_id(&self) -> String {
        if let Some(own) = self.vitruvian_efi_dir() {
            return own;
        }
        let found = self.found_bootloader_id();
        match self.gazelle_efi_dir() {
            Some(own) if self.others_vendor_dir(&found) => own,
            _ => found,
        }
    }

    /// The directory the ESP says (`esp_loader_dirs`): the one holding the
    /// shim or GRUB image; of several, by the steps below, never another
    /// system's directory when the source's is named (user, 2026-12-13).
    /// Spelled as the ESP spells it.
    pub(super) fn found_bootloader_id(&self) -> String {
        let (found, fallback, _) = self.esp_loader_dirs();
        let Some((first_found, _)) = found.first() else {
            return "debian".into();
        };
        if found.len() == 1 {
            return first_found.clone();
        }
        // Several: SparkyLinux's Calamares-made EFI/sparky and
        // securebootfix's copy of it in EFI/debian (Debian's signed GRUB
        // reads EFI/debian/grub.cfg), the dump listing EFI/debian first
        // (Sys::list is case-sensitive); a stale directory beside the live
        // one; or another system's loader on a shared ESP.  Nothing on the
        // ESP says which is the source's for certain.  The rule (user,
        // 2026-12-13): never another system's directory, even at the cost
        // of a stale one of the source's own.  In this order:
        let named = |among: &[&(String, Vec<&Value>)], name: &str| {
            among
                .iter()
                .find(|(id, _)| id.eq_ignore_ascii_case(name))
                .map(|(id, _)| id.clone())
        };
        let all: Vec<&(String, Vec<&Value>)> = found.iter().collect();
        // GRUB_DISTRIBUTOR, when it is literal (no $ or backtick: Debian's
        // own is `lsb_release ...`, Kali's and Fedora's run the shell, not
        // known without running them).
        let distributor = self
            .layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']));
        // 1. Calamares's: its grubcfg module writes its branding name
        //    (bootloaderEntryName) as GRUB_DISTRIBUTOR, and its bootloader
        //    module, unless its efiBootloaderId says another (KDE neon's
        //    "neon", OpenMandriva's), passes the same name through
        //    efi_label (`calamares_efi_label`: space, '/', '(' and ')'
        //    made '_', '-', '_', '_', char by char) as --bootloader-id
        //    (pearOS NiceC0re's 'pearOS NiceC0re' and EFI/pearOS_NiceC0re,
        //    docs/design/pearos.md), so the directory spelled so is the
        //    source's own, ahead of the one the os-release ID names
        //    (pearOS's ID is "arch", and a real Arch's EFI/arch beside it
        //    is another system's).  Matched without case.  Only a value
        //    with one of those characters in it: a one-word value
        //    (EndeavourOS's 'Arch') is step 4's.  A miss (an
        //    efiBootloaderId of its own, a value grubcfg changed) falls
        //    through to the steps below.  The os-release PRETTY_NAME is
        //    not matched: where it would name the directory (pearOS's),
        //    GRUB_DISTRIBUTOR does too.
        if let Some(id) = distributor
            .filter(|d| d.contains([' ', '/', '(', ')']))
            .and_then(|d| named(&all, &calamares_efi_label(d)))
        {
            return id;
        }
        // 2. The one the os-release ID names (sparky, debian, kali, arch,
        //    endeavouros), matched without case, of all of them: installers
        //    name the directory after the system, so it is the source's
        //    own.  A Debian's EFI/debian is never passed over for a
        //    derivative's beside it holding Debian's signed shim (Kali's),
        //    whatever the fallback loader is a copy of; nor for
        //    GRUB_DISTRIBUTOR's first word, which can be the parent
        //    distribution's (EndeavourOS's is 'Arch', its directory
        //    EFI/endeavouros).  The cost: Arch installed with
        //    --bootloader-id=GRUB, its GRUB also copied to EFI/BOOT, beside
        //    a leftover EFI/arch gets the stale "arch", and its booting
        //    fallback, a copy of EFI/GRUB's image, is not renewed: the
        //    plan says so (`unrenewed_fallback`).
        //    LMDE's ID is Mint's, its directory EFI/debian: the signed GRUB
        //    looks for its menu there only (its 50_lmde.cfg says so and
        //    sets GRUB_DISTRIBUTOR="Debian"), so an EFI/linuxmint beside it
        //    is stale, and an EFI/ubuntu another system's, with that file
        //    or without.
        if let Some(id) = named(&all, "debian").filter(|_| self.is_lmde()) {
            return id;
        }
        if let Some(id) = self
            .layout
            .str_at(&["os", "id"])
            .and_then(|i| named(&all, i))
        {
            return id;
        }
        // 3. With no NVRAM entry, the firmware boots the fallback loader
        //    (EFI/BOOT/BOOTX64.EFI): when it is a byte copy (esp_inventory's
        //    same_as) of some directories' shim or GRUB, only those are
        //    considered by steps 5 and 6.  That says what booted, not whose
        //    it is (on a shared ESP it can be the other system's), so it
        //    does not hide the directory step 4 names.
        let mut cands = copied_by_fallback(&found, fallback);
        if cands.is_empty() {
            cands = all.clone();
        }
        // 4. The one GRUB_DISTRIBUTOR's first word names (of a value
        //    without $ or backtick), of all of them: grub-install's default
        //    bootloader id is its first word, lower-cased, so it is the
        //    source's own too.
        if let Some(id) = distributor
            .and_then(|d| d.split_whitespace().next())
            .and_then(|d| named(&all, d))
        {
            return id;
        }
        // Nothing names the source's directory from here on, and steps 5
        // and 6 are guesses that can be another system's on a shared ESP
        // (docs/design/sparky.md says which).
        //
        // 5. Not "debian" when another directory holds the same image as
        //    EFI/debian (a copy of the installer's, as securebootfix's is).
        //    Never reached by a source whose ID is "debian" while there is
        //    an EFI/debian: step 2 took it.
        if let Some((_, deb)) = cands
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case("debian"))
        {
            if let Some((id, _)) = cands.iter().find(|(id, fs)| {
                !id.eq_ignore_ascii_case("debian")
                    && fs
                        .iter()
                        .any(|f| deb.iter().any(|g| esp_entries_same(f, g)))
            }) {
                return id.clone();
            }
        }
        // 6. The first, in the dump's (case-sensitive) order.
        //
        // Spelled, as with one directory, as the ESP spells it, not as
        // GRUB_DISTRIBUTOR or the os-release ID does: it is the name
        // already on the disk.  FAT ignores case, so grub-install
        // --bootloader-id and the fallback copy reach the same directory
        // either way (Sparky's \EFI\Sparky\ entry and its EFI/sparky).
        cands[0].0.clone()
    }

    /// With no boot entry (`entry_bootloader_id`), the directory, as the
    /// ESP spells it, whose shim or GRUB the fallback loader (which is what
    /// boots) is a byte copy of, when that is another of `esp_loader_dirs`
    /// than ID's, and whether what it copies there is the GRUB image (not
    /// only the shim; a directory whose GRUB it copies first): load writes
    /// GRUB into EFI/ID and leaves the fallback as restored, since on a
    /// shared ESP it can be another system's (docs/design/sparky.md).
    /// Ubuntu's grub-install, which would overwrite it, is told not to
    /// (`others_fallback`, which finds it too), but for a copy of a loader
    /// in another directory by one of this system's names (`own_efi_dirs`).
    pub(super) fn unrenewed_fallback(&self, id: &str) -> Option<(String, bool)> {
        if self.entry_bootloader_id().is_some() {
            return None;
        }
        let (found, fallback, _) = self.esp_loader_dirs();
        let fb = fallback?;
        let copies = copied_by_fallback(&found, Some(fb));
        if copies.iter().any(|(d, _)| d.eq_ignore_ascii_case(id)) {
            return None;
        }
        let grub = format!("/{}", self.boot_names().grub);
        let copies_grub = |fs: &[&Value]| {
            fs.iter().any(|f| {
                esp_entries_same(f, fb)
                    && s(f, "path").is_some_and(|p| p.to_ascii_lowercase().ends_with(&grub))
            })
        };
        copies
            .iter()
            .find(|(_, fs)| copies_grub(fs))
            .or_else(|| copies.first())
            .map(|(d, fs)| (d.clone(), copies_grub(fs)))
    }

    /// With no boot entry (`entry_bootloader_id`), whether the ESP's
    /// fallback loader is there and a byte copy of no shim or GRUB under
    /// EFI/ (`esp_loader_dirs`, EFI/ID's among them when it has one) nor
    /// of anything under EFI/Microsoft (Windows's bootmgfw.efi): a source
    /// whose GRUB lived only at the fallback path (grub-install
    /// --removable), beside a stale directory or none.  Neither
    /// `fallback_is_grub_copy` nor `renew`'s compare finds it a copy of
    /// EFI/ID's GRUB, so it is left as restored, but by Ubuntu's
    /// grub-install, which writes it (`grub_install_writes_fallback`).
    pub(super) fn fallback_left_alone(&self) -> bool {
        if self.entry_bootloader_id().is_some() {
            return false;
        }
        let (found, fallback, files) = self.esp_loader_dirs();
        let Some(fb) = fallback else {
            return false;
        };
        let windows = |p: &str| p.to_ascii_lowercase().starts_with("efi/microsoft/");
        copied_by_fallback(&found, Some(fb)).is_empty()
            && !s(fb, "same_as").is_some_and(|p| windows(&p))
            && !files
                .iter()
                .any(|f| s(f, "path").is_some_and(|p| windows(&p)) && esp_entries_same(f, fb))
    }
}
