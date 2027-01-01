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
/// those called by an os-release ID of `osrel::SUPPORTED`, but Aurora's and
/// Lilidog's (`Builder::others_vendor_dir`).  Not MX's and antiX's: their own
/// os-release says debian, so EFI/MX can be such a "debian"'s own
/// (`GAZELLE_EFI_DIRS`).  Older Lilidogs say so too.
const VENDOR_EFI_DIRS: [&str; 3] = ["microsoft", "opensuse", "redhat"];

/// Whether two entries of a dump's ESP file list (`esp_inventory`) are byte
/// copies of each other, as its `same_as` says (the first copy found):
/// either names the other, or both name a third; paths matched without
/// case, as FAT does.
pub(super) fn esp_entries_same(a: &Value, b: &Value) -> bool {
    let [a_path, b_path] = [a, b].map(|f| f.get_str("path"));
    let [a_first, b_first] = [a, b].map(|f| f.get_str("same_as"));
    let pairs = [(a_first, b_path), (b_first, a_path), (a_first, b_first)];
    pairs
        .iter()
        .any(|(x, y)| matches!((x, y), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y)))
}

/// The directory under EFI/ (not EFI/BOOT) a loader's path F names
/// ("debian" of `\EFI\debian\shimx64.efi`), as the source spells it
/// (`BigLinux`'s EFI/BigLinux): FAT ignores case, but the plan says what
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
    let mut paths = files.iter().filter_map(|f| f.get_str("path"));
    paths.any(|p| {
        p.to_ascii_lowercase().ends_with(end)
            && efi_dir_of(p).is_some_and(|d| d.eq_ignore_ascii_case(dir))
    })
}

/// Whether an installer names its own system's directory under EFI/ DIR
/// (`Builder::others_vendor_dir`).
pub(super) fn installers_efi_dir(dir: &str) -> bool {
    let supported = crate::osrel::SUPPORTED.iter().map(|(id, ..)| *id);
    supported
        .filter(|id| *id != "aurora" && !crate::osrel::is_lilidog(id))
        .chain(VENDOR_EFI_DIRS)
        .any(|name| name.eq_ignore_ascii_case(dir))
}

/// A directory under EFI/ with a loader in it.
struct LoaderDir<'v> {
    /// As the dump first lists it.
    name: String,
    /// Its shim and GRUB files.
    loaders: Vec<&'v Value>,
}

impl LoaderDir<'_> {
    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// Whether FILE is a byte copy of one of its loaders.
    fn has_copy_of(&self, file: &Value) -> bool {
        self.loaders.iter().any(|f| esp_entries_same(f, file))
    }
}

/// What an ESP has to start (`Builder::esp_loaders`).
struct EspLoaders<'v> {
    dirs: Vec<LoaderDir<'v>>,
    /// The fallback loader (EFI/BOOT/BOOTX64.EFI), when it has one.
    fallback: Option<&'v Value>,
    /// All it lists.
    files: &'v [Value],
}

/// Whether FILE of an ESP's list is at PATH (any case).
fn is_at(file: &Value, path: &str) -> bool {
    let its = file.get_str("path");
    its.is_some_and(|p| p.eq_ignore_ascii_case(path))
}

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

impl<'a> Builder<'a> {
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
        // autorewritten
        let esps = self.layout.arr(&["boot", "esps"]);
        let mounted_at = |e: &Value| e.get_str("mounted_at").map(str::to_string);
        let at_boot_efi = |e: &Value| mounted_at(e).as_deref() == Some("/boot/efi");
        // Not an ESP copy under TREE_ESP_DIR (D9): the boot stage unmounts
        // and removes those first.  With only those, none (as a running
        // dump of the same system, which lists no ESP).
        let is_mounted_one =
            |e: &Value| !mounted_at(e).is_some_and(|m| crate::load::espdir::is_tree_esp_path(&m));
        let index = esps.iter().position(at_boot_efi);
        let index = index.or_else(|| esps.iter().position(is_mounted_one));
        index.unwrap_or(esps.len()).to_string()
    }

    /// The files of GRUB's ESP (`grub_esp`), as the dump listed them.
    pub(super) fn grub_esp_files(&self) -> &[Value] {
        self.layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
    }

    /// The path on GRUB's ESP (`grub_esp`), as the dump listed it, of the
    /// file whose name ends in `suffix` (any case), outside EFI/BOOT.
    pub(super) fn esp_file(&self, suffix: &str) -> Option<String> {
        let mut paths = self.grub_esp_files().iter().filter_map(|f| s(f, "path"));
        paths.find(|p| {
            let low = p.to_ascii_lowercase();
            low.ends_with(suffix) && !low.starts_with("efi/boot/")
        })
    }

    /// Whether the source is Linux Mint Debian Edition: Mint's ID, but
    /// Debian's GRUB, in EFI/debian (its `grub.d/50_lmde.cfg` says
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
        // autorewritten
        let stub = ["contents", "debian_grub_stub", "search_uuids"];
        let esp = self.grub_esp();
        let named = self
            .layout
            .arr(&[&["boot", "esps", &esp], &stub[..]].concat());
        let named: Vec<&str> = named.iter().filter_map(Value::as_str).collect();
        let leaves = self.leaves();
        let lines = self.layout.arr(&["storage", "fstab"]).iter();
        let own: Vec<&str> = lines
            .filter(|e| matches!(e.get_str("file"), Some("/" | "/boot")))
            .filter_map(|e| e.get_str("resolves_to"))
            .filter_map(|dev| leaves.iter().find(|(n, _)| *n == dev))
            .filter_map(|(_, c)| c.get_str("uuid"))
            .collect();
        let is_own = |uuid: &&str| own.iter().any(|u| u.eq_ignore_ascii_case(uuid));
        !named.is_empty() && !own.is_empty() && !named.iter().any(is_own)
    }

    /// The names that this system's own directory under EFI/ can have, the
    /// likeliest first, whether there is one or not.  Installers and grub-install
    /// name it after the system:
    ///
    /// 1. Calamares's label.  Its grubcfg module writes its branding name
    ///    (bootloaderEntryName) as `GRUB_DISTRIBUTOR`, and its bootloader module,
    ///    unless its efiBootloaderId says another (KDE neon's "neon",
    ///    `OpenMandriva`'s), passes the same name through `efi_label`
    ///    (`calamares_efi_label`) as --bootloader-id (pearOS `NiceC0re`'s
    ///    'pearOS `NiceC0re`' and `EFI/pearOS_NiceC0re`, docs/design/pearos.md).
    ///    So it goes ahead of the os-release ID (pearOS's is "arch", and a real
    ///    Arch's EFI/arch beside it is another system's).  Only of a value with
    ///    one of those characters in it: a one-word value (`EndeavourOS`'s 'Arch')
    ///    is the last's.  The os-release `PRETTY_NAME` isn't used: where it would
    ///    name the directory (pearOS's), `GRUB_DISTRIBUTOR` does too.
    /// 2. For LMDE "debian": its ID is Mint's, but the signed GRUB looks for its
    ///    menu in EFI/debian only (its `50_lmde.cfg` says so and sets
    ///    `GRUB_DISTRIBUTOR="Debian"`), so an EFI/linuxmint beside it is stale, and
    ///    an EFI/ubuntu another system's, with that file or without.
    /// 3. The os-release ID (sparky, debian, kali, arch, endeavouros).  It goes
    ///    ahead of `GRUB_DISTRIBUTOR`'s first word, which can be the parent
    ///    distribution's (`EndeavourOS`'s is 'Arch').
    /// 4. `GRUB_DISTRIBUTOR`'s first word: grub-install's default bootloader id is
    ///    that, lower-cased.
    ///
    /// A name with no directory (Calamares's label, where there is an
    /// efiBootloaderId of its own or grubcfg changed the value) falls through to
    /// the next.  `GRUB_DISTRIBUTOR` only when it is literal, with no $ or backtick: Debian's
    /// own is `lsb_release ...`, Kali's and Fedora's run the shell, not known
    /// without running them.
    fn efi_dir_names(&self) -> Vec<String> {
        // autorewritten
        let distributor = ["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"];
        let distributor = self.layout.str_at(&distributor);
        let distributor = distributor.filter(|d| !d.contains(['$', '`']));
        let label = distributor.filter(|d| d.contains([' ', '/', '(', ')']));
        let first_word = distributor.and_then(|d| d.split_whitespace().next());
        let names = [
            label.map(calamares_efi_label),
            self.is_lmde().then(|| "debian".to_string()),
            self.layout.str_at(&["os", "id"]).map(str::to_string),
            first_word.map(str::to_string),
        ];
        names.into_iter().flatten().collect()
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
    /// `esp_bootloader_id`).  The names: `efi_dir_names`, and "ubuntu" for
    /// `EFI_UBUNTU_IDS` but LMDE.  After it, the names themselves, there or not: the
    /// installer's directory and the one grub-install makes of
    /// `GRUB_DISTRIBUTOR` can differ (elementary's EFI/ubuntu and
    /// EFI/elementary, Linux Lite's `EFI/Linux_Lite` and EFI/linux), and the
    /// fallback can be a copy of either's loader.  `VitruvianOS`'s is its
    /// own alone, not the ID's "debian" (`vitruvian_efi_dir`).  Nor is
    /// "debian" MX's or antiX's beside another system: its own goes before
    /// one that is another's, and one of the user's choosing stays
    /// (`gazelle_efi_dir`).
    pub(super) fn own_efi_dirs(&self, id: &str) -> Vec<String> {
        // autorewritten
        if let Some(own) = self.vitruvian_efi_dir() {
            return vec![own];
        }
        let mut names = self.efi_dir_names();
        let os = self.layout.str_at(&["os", "id"]);
        if os.is_some_and(|id| EFI_UBUNTU_IDS.contains(&id)) && !self.is_lmde() {
            names.push("ubuntu".into());
        }
        if let Some(own) = self.gazelle_efi_dir() {
            names.retain(|n| !self.others_vendor_dir(n));
            if self.others_vendor_dir(id) {
                names.insert(0, own);
                return names;
            }
            if own.eq_ignore_ascii_case(id) {
                names.push(own);
            }
        }
        let is_named = |dir: &str| names.iter().any(|n| n.eq_ignore_ascii_case(dir));
        if is_named(id) {
            names.insert(0, id.to_string());
            return names;
        }
        let dirs = self.loader_dirs(self.grub_esp_files());
        let mut by_entry = self.entry_efi_dirs();
        by_entry.retain(|d| is_named(d));
        let mut likeliest = by_entry.iter().chain(&names);
        match likeliest.find_map(|n| dirs.iter().find(|d| d.is(n))) {
            Some(own) => {
                names.insert(0, own.name.clone());
                names
            }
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
    /// directory, and one by that name is a chosen one.  Nor are
    /// EFI/lilidog, EFI/beardog and EFI/waydog: an older Lilidog's
    /// os-release says debian, so its own directory can be the one beside a
    /// stale EFI/debian (docs/design/lilidog.md).  But for a source whose ID
    /// says which of Lilidog's editions it is, the other editions'
    /// directories are other systems', and so is EFI/debian: its GRUB's own
    /// is NAME's first word (so on installs of every edition).  For
    /// `VitruvianOS` any but its own counts as one (`vitruvian_efi_dir`,
    /// `whose_dir`).  For MX and antiX beside another system EFI/debian does
    /// too (`gazelle_efi_dir`).
    pub(super) fn others_vendor_dir(&self, dir: &str) -> bool {
        // autorewritten
        if let Some(own) = self.vitruvian_efi_dir() {
            return !own.eq_ignore_ascii_case(dir);
        }
        if let (Some(name), Some(_)) = (self.gazelle(), self.gazelle_efi_dir()) {
            return not_gazelles(name, dir);
        }
        let lilidog = self.is_lilidog();
        let parents: &[&str] = match self.layout.str_at(&["os", "id"]) {
            Some("biglinux") => &["arch", "manjaro"],
            Some("artix" | "cachyos" | "endeavouros" | "garuda" | "manjaro") => &["arch"],
            _ if lilidog => &[],
            _ if self.grub_install_is_ubuntus() => &["ubuntu"],
            _ if self.grub_install_is_debians() => &["debian"],
            _ => &[],
        };
        let is_parents = parents.iter().any(|n| n.eq_ignore_ascii_case(dir));
        !is_parents && (installers_efi_dir(dir) || (lilidog && crate::osrel::is_lilidog(dir)))
    }

    /// What the plan calls EFI/DIR, a directory for which `others_vendor_dir`
    /// holds.  Beside `VitruvianOS` one by no installer's name may be of its
    /// user's making (EFI/vos), its GRUB V\OS's own.  Beside MX and antiX
    /// EFI/debian may be theirs (`debian_dir_is_anothers`).
    pub(super) fn whose_dir(&self, dir: &str) -> &'static str {
        // autorewritten
        let may_be_vitruvians = self.is_vitruvian() && !installers_efi_dir(dir);
        let may_be_gazelles = dir.eq_ignore_ascii_case("debian")
            && self.gazelle().is_some()
            && !self.debian_dir_is_anothers();
        if may_be_vitruvians || may_be_gazelles {
            "which may be another system's"
        } else {
            "another system's"
        }
    }

    /// GRUB's ESP, where it is a partition of the layout's disks, and its disk.
    pub(super) fn grub_esp_part(&self) -> Option<(&Disk, &Part)> {
        let device = ["boot", "esps", &self.grub_esp(), "device"];
        let device = self.layout.str_at(&device)?;
        let disks = self.layout.disks.iter();
        disks
            .flat_map(|d| d.parts.iter().map(move |p| (d, p)))
            .find(|(_, p)| p.name == device)
    }

    /// Whether the source's ESP (GRUB's, `grub_esp`) held A and B (paths on
    /// it, any case) as byte copies of each other, as the dump's ESP
    /// inventory says (its `same_as`: either way round, or both naming a
    /// third).
    pub(super) fn esp_files_same(&self, a: &str, b: &str) -> bool {
        let files = self.grub_esp_files();
        let find = |path: &str| files.iter().find(|f| is_at(f, path));
        match (find(a), find(b)) {
            (Some(a), Some(b)) => esp_entries_same(a, b),
            _ => false,
        }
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
        // autorewritten
        let booted = self.layout.str_at(&["boot", "efi", "boot_current"]);
        let mut wanted: Vec<String> = booted.map(str::to_string).into_iter().collect();
        wanted.extend(self.boot_order());
        let rank = |e: &Value| {
            let number = e.get_str("number");
            let place = number.and_then(|n| wanted.iter().position(|w| w == n));
            place.unwrap_or(usize::MAX)
        };
        let mut entries = self.layout_entries();
        entries.sort_by_key(|e| rank(e));
        let files = entries.iter().filter_map(|e| e.get_str("file"));
        files.filter_map(efi_dir_of).collect()
    }

    /// The directories under EFI/ that hold the shim or GRUB image in FILES, an
    /// ESP's list, in its order.  They are matched without case (FAT's EFI/debian
    /// and EFI/Debian are one).
    fn loader_dirs<'v>(&self, files: &'v [Value]) -> Vec<LoaderDir<'v>> {
        // autorewritten
        let names = self.boot_names();
        let loaders = [format!("/{}", names.shim), format!("/{}", names.grub)];
        let mut dirs: Vec<LoaderDir<'_>> = Vec::new();
        for file in files {
            let path = file.get_str("path").unwrap_or_default();
            let low = path.to_ascii_lowercase();
            if !loaders.iter().any(|l| low.ends_with(l)) {
                continue;
            }
            let Some(name) = efi_dir_of(path) else {
                continue;
            };
            match dirs.iter_mut().find(|d| d.is(&name)) {
                Some(dir) => dir.loaders.push(file),
                None => dirs.push(LoaderDir {
                    name,
                    loaders: vec![file],
                }),
            }
        }
        dirs
    }

    /// The loaders of the first ESP that has any in a directory of its own,
    /// GRUB's (`grub_esp`, the one --efi-directory names) first.  With none on
    /// any ESP, GRUB's own ESP's fallback and file list.
    fn esp_loaders(&self) -> EspLoaders<'a> {
        // autorewritten
        let esps = self.layout.arr(&["boot", "esps"]);
        let grubs = esps.get(self.grub_esp().parse::<usize>().unwrap_or(0));
        let loaders_on = |esp: Option<&'a Value>| {
            let files = esp.map_or(&[][..], |e| e.arr_at(&["contents", "files"]));
            EspLoaders {
                dirs: self.loader_dirs(files),
                fallback: files.iter().find(|f| is_at(f, self.boot_names().fallback)),
                files,
            }
        };
        let mut all = grubs.into_iter().chain(esps).map(|e| loaders_on(Some(e)));
        all.find(|on| !on.dirs.is_empty())
            .unwrap_or_else(|| loaders_on(grubs))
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

    /// The directory the ESP says (`esp_loaders`): the one holding the shim or
    /// GRUB image; of several, `likeliest_own_dir`.  Spelled as the ESP spells
    /// it, not as `GRUB_DISTRIBUTOR` or the os-release ID does: it is the name
    /// already on the disk.  FAT ignores case, so grub-install --bootloader-id and
    /// the fallback copy reach the same directory either way (Sparky's
    /// `\EFI\Sparky\` entry and its EFI/sparky).
    pub(super) fn found_bootloader_id(&self) -> String {
        // autorewritten
        let on_esp = self.esp_loaders();
        match &on_esp.dirs[..] {
            [] => "debian".into(),
            [only] => only.name.clone(),
            several => self
                .likeliest_own_dir(several, on_esp.fallback)
                .name
                .clone(),
        }
    }

    /// Which of DIRS is this system's: `SparkyLinux`'s Calamares-made EFI/sparky
    /// and securebootfix's copy of it in EFI/debian (Debian's signed GRUB reads
    /// EFI/debian/grub.cfg), the dump listing EFI/debian first (`Sys::list` is
    /// case-sensitive); a stale directory beside the live one; or another system's
    /// loader on a shared ESP.  Nothing on the ESP says which is the source's for
    /// certain.  The rule (user, 2026-12-13): never another system's directory when
    /// the source's is named, even at the cost of a stale one of the source's own.
    ///
    /// So one by this system's names (`efi_dir_names`) goes first, whatever the
    /// FALLBACK loader is a copy of: a Debian's EFI/debian is never passed over for
    /// a derivative's beside it holding Debian's signed shim (Kali's).  The cost:
    /// Arch installed with --bootloader-id=GRUB, its GRUB also copied to EFI/BOOT,
    /// beside a leftover EFI/arch gets the stale "arch", and its booting fallback,
    /// a copy of EFI/GRUB's image, is not renewed: the plan says so
    /// (`unrenewed_fallback`).
    ///
    /// The rest are guesses that can be another system's on a shared ESP
    /// (docs/design/sparky.md says which).  With no NVRAM entry, the firmware boots
    /// the fallback loader: when it is a byte copy of some directories' shim or
    /// GRUB, only those count.  (That says what booted, not whose it is: on a shared
    /// ESP it can be the other system's, so it never hides a directory that a name
    /// gives.)  Not "debian" when another directory holds the same
    /// image (a copy of the installer's, as securebootfix's is); never so for a
    /// source whose ID is "debian", which its name took.  Else the first, in the
    /// dump's (case-sensitive) order.
    fn likeliest_own_dir<'d, 'v>(
        &self,
        dirs: &'d [LoaderDir<'v>],
        fallback: Option<&Value>,
    ) -> &'d LoaderDir<'v> {
        // autorewritten
        let names = self.efi_dir_names();
        if let Some(own) = names.iter().find_map(|n| dirs.iter().find(|d| d.is(n))) {
            return own;
        }
        let is_booted = |d: &&LoaderDir<'_>| fallback.is_some_and(|f| d.has_copy_of(f));
        let mut may_be: Vec<&LoaderDir<'_>> = dirs.iter().filter(is_booted).collect();
        if may_be.is_empty() {
            may_be = dirs.iter().collect();
        }
        if let Some(debian) = may_be.iter().find(|d| d.is("debian")) {
            let is_twin = |d: &LoaderDir<'_>| d.loaders.iter().any(|f| debian.has_copy_of(f));
            let twin = may_be.iter().find(|d| !d.is("debian") && is_twin(d));
            if let Some(twin) = twin {
                return twin;
            }
        }
        may_be[0]
    }

    /// With no boot entry (`entry_bootloader_id`), the directory, as the
    /// ESP spells it, whose shim or GRUB the fallback loader (which is what
    /// boots) is a byte copy of, when that is another of `esp_loaders`'
    /// than ID's, and whether what it copies there is the GRUB image (not
    /// only the shim; a directory whose GRUB it copies first): load writes
    /// GRUB into EFI/ID and leaves the fallback as restored, since on a
    /// shared ESP it can be another system's (docs/design/sparky.md).
    /// Ubuntu's grub-install, which would overwrite it, is told not to
    /// (`others_fallback`, which finds it too), but for a copy of a loader
    /// in another directory by one of this system's names (`own_efi_dirs`).
    pub(super) fn unrenewed_fallback(&self, id: &str) -> Option<(String, bool)> {
        // autorewritten
        if self.entry_bootloader_id().is_some() {
            return None;
        }
        let on_esp = self.esp_loaders();
        let fallback = on_esp.fallback?;
        let copied = || on_esp.dirs.iter().filter(|d| d.has_copy_of(fallback));
        if copied().any(|d| d.is(id)) {
            return None;
        }
        let grub = format!("/{}", self.boot_names().grub);
        let is_grub = |f: &Value| {
            let path = f.get_str("path").unwrap_or_default();
            path.to_ascii_lowercase().ends_with(&grub)
        };
        let copies_grub = |d: &LoaderDir<'_>| {
            let mut grubs = d.loaders.iter().filter(|f| is_grub(f));
            grubs.any(|f| esp_entries_same(f, fallback))
        };
        let of_grub = copied().find(|d| copies_grub(d));
        let is_of_grub = of_grub.is_some();
        let dir = of_grub.or_else(|| copied().next())?;
        Some((dir.name.clone(), is_of_grub))
    }

    /// With no boot entry (`entry_bootloader_id`), whether the ESP's
    /// fallback loader is there and a byte copy of no shim or GRUB under
    /// EFI/ (`esp_loaders`, EFI/ID's among them when it has one) nor
    /// of anything under EFI/Microsoft (Windows's bootmgfw.efi): a source
    /// whose GRUB lived only at the fallback path (grub-install
    /// --removable), beside a stale directory or none.  Neither
    /// `fallback_is_grub_copy` nor `renew`'s compare finds it a copy of
    /// EFI/ID's GRUB, so it is left as restored, but by Ubuntu's
    /// grub-install, which writes it (`grub_install_writes_fallback`).
    pub(super) fn fallback_left_alone(&self) -> bool {
        // autorewritten
        if self.entry_bootloader_id().is_some() {
            return false;
        }
        let on_esp = self.esp_loaders();
        let Some(fallback) = on_esp.fallback else {
            return false;
        };
        let is_windows = |f: &Value, key: &str| {
            let path = f.get_str(key).unwrap_or_default();
            path.to_ascii_lowercase().starts_with("efi/microsoft/")
        };
        let mut windows = on_esp.files.iter().filter(|f| is_windows(f, "path"));
        !on_esp.dirs.iter().any(|d| d.has_copy_of(fallback))
            && !is_windows(fallback, "same_as")
            && !windows.any(|f| esp_entries_same(f, fallback))
    }
}
