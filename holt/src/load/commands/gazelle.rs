//! Systems whose os-release is Debian's word for word, MX Linux, antiX and
//! `VitruvianOS`: told from Debian by their own names, and their loaders.

use super::Builder;
use super::cmd::Cmd;
use super::efidirs::{dir_has, efi_dir_of, installers_efi_dir};
use super::efistart::{Loader, own_first_fix};
use super::format::MADE_BY_ASSEMBLE;
use super::names::s;
use super::scripts::GRUB_DEBIAN_STUB;
use crate::json::Value;
use crate::load::efidedupe::norm_path;
use crate::load::layout::{Disk, Part};

/// The directory under EFI/ that `VitruvianOS`'s installer puts its GRUB in,
/// and the name it gives it in `GRUB_DISTRIBUTOR` (`Builder::is_vitruvian`).
const VITRUVIAN_EFI_DIR: &str = "Vitruvian";

/// The systems by gazelle-installer whose os-release is a Debian's verbatim,
/// MX Linux and antiX (`Builder::gazelle`): the installer's `ShortName`,
/// which is the directory under EFI/ that it puts their loader in, the
/// `DISTRIB_ID` of their /etc/lsb-release and the first word of their GRUB
/// menu's names (docs/design/mx.md, antix.md).
const GAZELLE_EFI_DIRS: [&str; 2] = ["MX", "antiX"];

/// The one of `GAZELLE_EFI_DIRS` that TEXT, a menu entry's title or a name,
/// starts with, as a word: "MX 25.4 Infinity", "antiX-26.1 Stephen Kapos".
fn gazelle_named(text: &str) -> Option<&'static str> {
    let starts = |name: &&str| {
        let word = text.get(..name.len());
        let rest = text.get(name.len()..).unwrap_or_default();
        word.is_some_and(|w| w.eq_ignore_ascii_case(name))
            && !rest.starts_with(char::is_alphanumeric)
    };
    GAZELLE_EFI_DIRS.into_iter().find(starts)
}

/// Whether EFI/DIR is positively another system's beside NAME, one of
/// `GAZELLE_EFI_DIRS`: an installer's name for its own, EFI/debian too.
pub(super) fn not_gazelles(name: &str, dir: &str) -> bool {
    let twins = GAZELLE_EFI_DIRS.iter().chain([&VITRUVIAN_EFI_DIR]);
    installers_efi_dir(dir)
        || twins
            .filter(|t| **t != name)
            .any(|t| t.eq_ignore_ascii_case(dir))
}

/// What people call NAME, one of `GAZELLE_EFI_DIRS`.
fn gazelle_called(name: &str) -> &str {
    if name == "MX" { "MX Linux" } else { name }
}

/// The form of UUID that `GRUB_DEBIAN_STUB` looks for.
fn is_plain_uuid(u: &str) -> bool {
    let lens: Vec<usize> = u.split('-').map(str::len).collect();
    lens == [8, 4, 4, 4, 12] && u.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
}

/// Whether Debian's signed GRUB of package version V ("1+2.12+9+deb13u4":
/// the packaging's, then GRUB's) reads the grub.cfg of the directory that it
/// was started from: 2.12 does, 2.06 (Debian 12's) reads EFI/debian's alone.
fn signed_grub_reads_own_dir(v: &str) -> bool {
    v.split_once('+')
        .and_then(|(_, grub)| crate::load::reformat::package_version(grub))
        .is_some_and(|v| v >= (2, 12))
}

/// Whether FILES, an ESP's file list in the dump, has one at PATH.
fn has_file(files: &[Value], path: &str) -> bool {
    let mut paths = files.iter().filter_map(|f| f.get_str("path"));
    paths.any(|p| p.eq_ignore_ascii_case(path))
}

/// The WARNING of `Builder::gazelle_start` for a signed GRUB, of VERSION, that
/// may not read the grub.cfg in EFI/OWN: WHY is what became of Debian's.
fn old_signed_grub(own: &str, version: Option<&str>, why: &str) -> String {
    let which = version.map_or_else(
        || "of a version that the dump doesn't have".into(),
        |v| format!("version {v}"),
    );
    format!(
        "WARNING: this system may not start by itself on the restored machine: its signed GRUB, {which}, may read only EFI/debian/grub.cfg, even when it is started from EFI/{own} (2.12 and later look in their own directory first). That file is left as restored, and {why}. After the restore, copy EFI/{own}/grub.cfg over it, on the ESP, as this system's installer does"
    )
}

/// What a boot entry, or the fallback, starts.
struct Start<'a> {
    /// The entry's.
    number: Option<String>,
    file: String,
    loader: Loader<'a>,
}

/// Whether the restored machine starts by what started the source.
enum AsBefore {
    Yes,
    /// It should, but for what this note says.
    Unsure(String),
    No,
}

impl Builder<'_> {
    /// The source's `GRUB_DISTRIBUTOR`, where it is literal: no $ or
    /// backtick, which only the shell can tell the value of.
    fn literal_distributor(&self) -> Option<&str> {
        self.layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']))
    }

    /// Whether the first word of a literal `GRUB_DISTRIBUTOR` is WORD.
    fn distributor_starts_with(&self, word: &str) -> bool {
        self.literal_distributor()
            .and_then(|d| d.split_whitespace().next())
            .is_some_and(|w| w.eq_ignore_ascii_case(word))
    }

    /// Whether the os-release ID is Debian's: `VitruvianOS`'s, MX's and
    /// antiX's are too.
    fn says_debian(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("debian")
    }

    /// Whether the source is `VitruvianOS` (V\OS), whose os-release is a
    /// Debian's verbatim: by "Vitruvian", the first word of
    /// `GRUB_DISTRIBUTOR` in its own /etc/default/grub, which its installer
    /// writes, and which its GRUB menu's names come from
    /// (docs/design/vitruvian.md).  Never by the ESP, which a real Debian may
    /// share.  On a V\OS whose user gave it another name this is false, and
    /// load goes by the ID, as for a Debian (`maybe_vitruvian` says so).
    pub(super) fn is_vitruvian(&self) -> bool {
        self.says_debian() && self.distributor_starts_with(VITRUVIAN_EFI_DIR)
    }

    /// `VitruvianOS`'s own directory under EFI/, where it is one, spelled as
    /// GRUB's ESP spells it, there or not: its installer knows no other, so
    /// any other may be another system's, EFI/debian too, whatever the
    /// os-release ID and the boot entries say.
    pub(super) fn vitruvian_efi_dir(&self) -> Option<String> {
        if !self.is_vitruvian() {
            return None;
        }
        let there = self.grub_esp_dir(VITRUVIAN_EFI_DIR);
        Some(there.unwrap_or_else(|| VITRUVIAN_EFI_DIR.into()))
    }

    /// The WARNING for a source that says it is Debian, with a GRUB in
    /// EFI/debian and in EFI/Vitruvian on GRUB's ESP, and with a name of the
    /// user's own as `GRUB_DISTRIBUTOR`: it may be a `VitruvianOS`, whose
    /// GRUB then goes to EFI/ID, a real Debian's.  Not where EFI/ID is
    /// EFI/Vitruvian already, nor for the name of a system known not to be
    /// one, nor for a sure MX Linux or antiX (`gazelle`).
    pub(super) fn maybe_vitruvian(&self, id: &str) -> Option<String> {
        // autorewritten
        let name = self.literal_distributor()?;
        name.split_whitespace().next()?;
        let mut known = ["debian", VITRUVIAN_EFI_DIR, "MX", "antiX"].into_iter();
        if !self.says_debian()
            || self.gazelle().is_some()
            || id.eq_ignore_ascii_case(VITRUVIAN_EFI_DIR)
            || known.any(|k| self.distributor_starts_with(k))
        {
            return None;
        }
        let grub = format!("/{}", self.boot_names().grub);
        let has_grub = |dir| dir_has(self.grub_esp_files(), dir, &grub);
        (has_grub("debian") && has_grub(VITRUVIAN_EFI_DIR))
            .then(|| format!("WARNING: GRUB is written to EFI/{id}, but this system may be VitruvianOS, whose os-release is Debian's too: the ESP has a GRUB in EFI/debian and in EFI/{VITRUVIAN_EFI_DIR}, and GRUB_DISTRIBUTOR, by which load tells the two apart, is {name:?}. If it is VitruvianOS, EFI/debian is another system's: set GRUB_DISTRIBUTOR=\"{VITRUVIAN_EFI_DIR}\" in its /etc/default/grub, dump and back up again"))
    }

    /// Which of MX Linux and antiX the source is, whose os-release is a
    /// Debian's verbatim: by `DISTRIB_ID` in its /etc/lsb-release, which a
    /// Debian doesn't have (`os.distrib_id`), unless GRUB's menu or a literal
    /// `GRUB_DISTRIBUTOR` names another; in a dump without it (an older
    /// one), by GRUB's menu, whose first entry has its name, together with
    /// `GRUB_DISTRIBUTOR`, which takes that name from /etc/lsb-release or is
    /// it.  Both, since a Debian's menu can have MX's entries (os-prober's,
    /// after its own).  Never by the ESP, which a real Debian may share.
    /// None in doubt: load goes by the ID, as for a Debian
    /// (`gazelle_warning` says so).
    pub(super) fn gazelle(&self) -> Option<&'static str> {
        // autorewritten
        if !self.says_debian() || self.is_vitruvian() {
            return None;
        }
        let menus = self.gazelle_menu();
        let literal = self.literal_distributor().and_then(gazelle_named);
        let Some(distrib) = self.layout.str_at(&["os", "distrib_id"]) else {
            let name = menus?;
            let is_it = self.distributor_reads_lsb_release() || literal == Some(name);
            return is_it.then_some(name);
        };
        let mut names = GAZELLE_EFI_DIRS.into_iter();
        let name = names.find(|n| n.eq_ignore_ascii_case(distrib))?;
        let mut told = [menus, literal].into_iter().flatten();
        let another = self.distributor_starts_with("debian") || told.any(|n| n != name);
        (!another).then_some(name)
    }

    /// The one of `GAZELLE_EFI_DIRS` that the first entry of the source's
    /// GRUB menu names.  Not an os-prober's entry, for a system elsewhere.
    fn gazelle_menu(&self) -> Option<&'static str> {
        let entries = self.layout.arr(&["boot", "grub", "grub_cfg", "entries"]);
        let title = entries.first()?.as_str()?;
        if title.contains("(on /dev/") {
            return None;
        }
        gazelle_named(title)
    }

    /// Whether the source's `GRUB_DISTRIBUTOR` is a command that reads
    /// /etc/lsb-release, as MX's and antiX's /etc/default/grub have it.
    /// (Debian's runs `lsb_release` or reads os-release.)
    fn distributor_reads_lsb_release(&self) -> bool {
        self.layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .is_some_and(|d| d.contains(['$', '`']) && d.contains("/etc/lsb-release"))
    }

    /// Whether GRUB's ESP has a shim or GRUB in EFI/DIR.
    fn esp_dir_has_loader(&self, dir: &str) -> bool {
        let n = self.boot_names();
        [n.shim, n.grub]
            .iter()
            .any(|f| dir_has(self.grub_esp_files(), dir, &format!("/{f}")))
    }

    /// EFI/NAME on GRUB's ESP, spelled as the ESP spells it.
    fn grub_esp_dir(&self, name: &str) -> Option<String> {
        let mut files = self.grub_esp_files().iter();
        files.find_map(|f| efi_dir_of(f.get_str("path")?).filter(|d| d.eq_ignore_ascii_case(name)))
    }

    /// MX's or antiX's own directory under EFI/, spelled as GRUB's ESP
    /// spells it, where the source is one (`gazelle`), its loader is there,
    /// and another system's directory with a loader is on an ESP of the
    /// source's too (`not_gazelles`): EFI/debian is a real Debian's then,
    /// whatever the os-release ID and the boot entries say.  None: load goes
    /// by the ID, the entries and the ESP as for any Debian.  (A lone MX has
    /// an EFI/debian too, but with a grub.cfg alone: its installer puts it
    /// there, for Debian's signed GRUB where EFI/BOOT starts it.)
    pub(super) fn gazelle_efi_dir(&self) -> Option<String> {
        // autorewritten
        let name = self.gazelle().filter(|n| self.esp_dir_has_loader(n))?;
        let is_anothers = |path: &str| {
            path.to_ascii_lowercase().ends_with(".efi")
                && efi_dir_of(path).is_some_and(|d| not_gazelles(name, &d))
        };
        let esps = self.layout.arr(&["boot", "esps"]).iter();
        let mut files = esps.flat_map(|e| e.arr_at(&["contents", "files"]));
        let shared = files.any(|f| f.get_str("path").is_some_and(is_anothers));
        self.grub_esp_dir(name).filter(|_| shared)
    }

    /// The WARNING for a source that is, or may be, MX Linux or antiX, with
    /// GRUB written to EFI/ID, where that can hurt another system or this
    /// one: no loader is in its own directory, so whose the one in EFI/ID is
    /// can't be told; or the dump leaves in doubt whether it is one, and both
    /// directories have a loader.
    pub(super) fn gazelle_warning(&self, id: &str) -> Option<String> {
        let Some(name) = self.gazelle() else {
            return self.maybe_gazelle(id);
        };
        let overwrites =
            !self.esp_dir_has_loader(name) && not_gazelles(name, id) && self.esp_dir_has_loader(id);
        let called = gazelle_called(name);
        overwrites
            .then(|| format!("WARNING: GRUB is written to EFI/{id}, over the loader that is there, but this system is {called}, whose installer uses EFI/{name}, and the dump lists no loader in that directory on the ESP: whose the one in EFI/{id} is can't be told. If it is another system's, run grub-install --bootloader-id={name} on the source, then dump and back up again before you restore; or copy EFI/{id} back from the backup after the restore"))
    }

    /// The source's boot entries on the layout's disks, in its `BootOrder`.
    fn ordered_entries(&self) -> Vec<&Value> {
        let (order, entries) = (self.boot_order(), self.layout_entries());
        let numbered = |n: &String| {
            let mut entries = entries.iter();
            entries.find(|e| e.get_str("number") == Some(n)).copied()
        };
        order.iter().filter_map(numbered).collect()
    }

    /// For MX and antiX beside another system, with --reformat of the
    /// filesystem GRUB reads: a WARNING where the first entry in the source's
    /// boot order that starts anything (`loader_of`, OWNS and WRITTEN as
    /// there) starts EFI/debian's GRUB, not through a shim, and that GRUB may
    /// be this system's own (`debian_dir_is_anothers`).  Nothing where this
    /// system's own entry goes first.
    pub(super) fn gazelle_old_grub(&self, owns: &[String], written: bool) -> Option<String> {
        // autorewritten
        self.gazelle_efi_dir()?;
        if !self.reformat_reaches_grub()
            || self.own_first.is_some()
            || self.debian_dir_is_anothers()
        {
            return None;
        }
        let mut entries = self.ordered_entries().into_iter();
        let (file, loader) =
            entries.find_map(|e| Some((e.get_str("file")?, self.loader_of(e, owns, written)?)))?;
        let through_shim = file.to_ascii_lowercase().ends_with(self.boot_names().shim);
        let is_debians = matches!(loader, Loader::Other(d, _) if d.eq_ignore_ascii_case("debian"));
        let own = &owns[0];
        (is_debians && !through_shim).then(|| format!("WARNING: --reformat: the first entry in the boot order that starts anything starts {file}, left as restored. If that is this system's own GRUB (a plain grub-install puts it in EFI/debian where GRUB_DISTRIBUTOR says Debian), it reads /boot only as the old filesystem type and stops in grub rescue, and the firmware doesn't go on to EFI/{own}'s. After the restore, {}", own_first_fix(own)))
    }

    /// GRUB's ESP, as the dump has it.
    fn grub_esp_value(&self) -> Option<&Value> {
        let i = self.grub_esp().parse::<usize>().ok()?;
        self.layout.arr(&["boot", "esps"]).get(i)
    }

    /// For MX and antiX beside another system: why the menu that EFI/debian's
    /// grub.cfg on GRUB's ESP leads to isn't restored, where the dump shows
    /// that (`menu_not_restored`).  Not one on a raw volume, which comes back.
    fn debians_menu_lost(&self) -> Option<String> {
        // autorewritten
        self.gazelle_efi_dir()?;
        let esp = self.grub_esp_value()?;
        let (why, known) = self.menu_not_restored("debian", esp)?;
        let searched = esp.arr_at(&["contents", "debian_grub_stub", "search_uuids"]);
        let is_searched = |content: &Value| {
            let mut uuids = searched.iter().filter_map(Value::as_str);
            content
                .get_str("uuid")
                .is_some_and(|u| uuids.any(|x| x.eq_ignore_ascii_case(u)))
        };
        let leaves = self.leaves();
        let mut on = leaves.iter().filter(|(_, content)| is_searched(content));
        (known && !on.any(|(device, _)| self.is_raw_volume(device))).then_some(why)
    }

    /// Whether the boot stage may give EFI/debian/grub.cfg the content of
    /// EFI/ID's (`gazelle_stub`): ID, where GRUB goes, is MX's or antiX's own
    /// directory beside another system's.
    fn may_correct_stub(&self, id: &str) -> bool {
        self.gazelle_efi_dir()
            .is_some_and(|d| d.eq_ignore_ascii_case(id))
    }

    /// The step for MX and antiX beside another system, after grub-install:
    /// EFI/debian/grub.cfg on the ESP at ESP leads to this system where the
    /// Debian that it leads to isn't restored (user, 2026-12-28), as after
    /// their installer, which copies EFI/ID/grub.cfg there.  Debian's signed
    /// GRUB, which is theirs, reads it from EFI/BOOT, and before 2.12 from any
    /// directory.  The script decides, by the restored file and the disks that
    /// are there then (`GRUB_DEBIAN_STUB`).
    pub(super) fn gazelle_stub(&self, t: &str, esp: &str, id: &str) -> Option<Cmd> {
        // autorewritten
        if !self.may_correct_stub(id) {
            return None;
        }
        let mut args = vec![format!("{t}{esp}"), id.to_string()];
        for (device, content) in self.leaves() {
            let ty = content.get_str("type").unwrap_or_default();
            let closed = self.is_closed_luks(&device, &content);
            let filled = MADE_BY_ASSEMBLE.contains(&ty) || self.has_files(&device, &content);
            if filled && !closed || self.is_raw_volume(&device) {
                continue;
            }
            let uuid = content.get_str("uuid").filter(|u| is_plain_uuid(u));
            if let (Some(uuid), Some(dev)) = (uuid, self.names.dev(&device)) {
                args.push(uuid.to_ascii_lowercase());
                args.push(if closed { "-".into() } else { dev });
            }
        }
        // DECISION(mx-debian-grub-cfg): on an ESP that MX or antiX shares, EFI/debian/grub.cfg is made
        // to start this system when the Debian that it starts isn't restored, as their installer does.
        // Alternative: leave it as the backup has it. User, 2026-12-28.
        Some(
            Cmd::script(GRUB_DEBIAN_STUB, &args)
                .why(format!("EFI/debian/grub.cfg gets the content of EFI/{id}/grub.cfg, as {}'s installer gives it, if what it leads to isn't restored and is on no other disk of the machine; else it stays as it is", gazelle_called(self.gazelle().unwrap_or(id))))
                .warns()
                .may_lack(&["blkid", "pvs", "lvs"]),
        )
    }

    /// Whether C on the source device N is a LUKS container that nothing was
    /// open on when the dump was made: load makes nothing in it.
    fn is_closed_luks(&self, n: &str, c: &Value) -> bool {
        let dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        let mut names = dms.filter_map(|d| d.get_str("name"));
        c.get_str("type") == Some("crypto_LUKS") && !names.any(|name| self.sits_on(name, n, 0))
    }

    /// Whether the source had an `is_closed_luks` on a volume or an array, whose
    /// start the partition stage doesn't zero as a partition's: on the source's
    /// own disk it may be there whole after the restore.
    fn closed_luks_may_stay(&self) -> bool {
        let is_disk_or_part = |n: &str| {
            let mut disks = self.layout.disks.iter();
            disks.any(|d| d.name == n || d.parts.iter().any(|p| p.name == n))
        };
        self.leaves().iter().any(|(n, c)| {
            self.is_closed_luks(n, c) && !self.is_raw_volume(n) && !is_disk_or_part(n)
        })
    }

    /// Whether `gazelle_stub`'s step for ID corrects EFI/debian/grub.cfg by
    /// what the dump shows: then why.  (What the file says after all, and
    /// another disk of the machine, can still keep it as it is.)
    fn stub_corrected(&self, id: &str) -> Option<String> {
        // autorewritten
        if !self.may_correct_stub(id) {
            return None;
        }
        let why = self.debians_menu_lost()?;
        let contents = self.grub_esp_value()?.get("contents")?;
        let stub = contents.get("debian_grub_stub")?;
        let mut searched = stub.arr_at(&["search_uuids"]).iter();
        let understood = searched.all(|u| u.as_str().is_some_and(is_plain_uuid))
            && stub.get_str("configfile").is_some();
        understood.then_some(why)
    }

    /// The note for `stub_corrected`.
    pub(super) fn gazelle_stub_note(&self, id: &str) -> Option<String> {
        // autoreviewed: original kept
        let why = self.stub_corrected(id)?;
        let kept = if self.closed_luks_may_stay() {
            ". It also stays, with that warning, if it leads into a LUKS container that was closed when the dump was made and that is still on its volume or array here"
        } else {
            ""
        };
        Some(format!(
            "EFI/debian/grub.cfg: {why}. After grub-install it gets the content of EFI/{id}/grub.cfg, as {}'s installer gives it, so that a GRUB that reads it starts this system; not if another disk of the machine has that filesystem then, such as the source's old disk, still attached: the file then stays as restored, and, where load made that filesystem empty here, a warning gives the command that corrects it{kept}. Everything else in EFI/debian stays as restored",
            gazelle_called(self.gazelle()?)
        ))
    }

    /// For MX and antiX beside another system, their directories OWNS: a
    /// WARNING where what the restored machine starts may stop with no menu.
    ///
    /// Debian's signed GRUB 2.12 reads the grub.cfg of the directory it was
    /// started from, and only with none there EFI/debian/grub.cfg; 2.06
    /// (Debian 12's) reads that one alone (all booted: docs/design/mx.md).  In
    /// EFI/OWNS[0] grub-install writes it with the signed GRUB (an unsigned one
    /// has its menu's place in itself), so with 2.12 an entry for that
    /// directory needs no EFI/debian.  EFI/BOOT has none, whoever's GRUB it is:
    /// this system's, by WRITTEN or as a copy, or another's
    /// (`menu_not_restored`).  Behind a shim an fbx64.efi there goes before
    /// GRUB: it makes an entry for each directory with a BOOTX64.CSV, in the
    /// ESP's order, and starts the first.
    ///
    /// Not where EFI/debian/grub.cfg is corrected (`stub_corrected`): every one
    /// of these GRUBs then starts this system, but for another system's that
    /// doesn't read it.
    pub(super) fn gazelle_start(&self, owns: &[String], written: bool) -> Option<String> {
        // autorewritten
        self.gazelle_efi_dir()?;
        let (own, names) = (&owns[0], self.boot_names());
        let start = self.first_started(owns, written).map(norm_path);
        let by_fallback = start
            .as_ref()
            .is_none_or(|f| *f == norm_path(names.fallback));
        let copies = |dir: &str, file: &str| {
            self.esp_files_same(names.fallback, &format!("EFI/{dir}/{file}"))
        };
        let copies_shim = owns.iter().any(|d| copies(d, names.shim));
        let is_ours = written || copies_shim || owns.iter().any(|d| copies(d, names.grub));
        // (grub-install uses the packages that are installed.)
        let package = |p: &str| self.layout.str_at(&["boot", "packages", p]);
        let files = self.grub_esp_files();
        let shim = if written || !by_fallback {
            dir_has(files, own, &format!("/{}", names.shim)) || package("shim-signed").is_some()
        } else {
            copies_shim
        };
        let version = package(&format!("grub-efi-{}-signed", names.debian));
        let corrected = self.stub_corrected(own).is_some();
        let lost = self
            .debians_menu_lost()
            .filter(|_| (shim || version.is_some()) && !corrected);

        let started_dir = start.as_deref().and_then(efi_dir_of);
        let starts_own = started_dir.is_some_and(|d| d.eq_ignore_ascii_case(own));
        if !version.is_some_and(signed_grub_reads_own_dir) && (starts_own || by_fallback && is_ours)
        {
            return Some(old_signed_grub(own, version, &lost?));
        }
        if !by_fallback || has_file(files, "EFI/BOOT/grub.cfg") {
            return None;
        }
        if !is_ours {
            // (An entry for another system's is `put_own_first`'s.)
            let Some(Loader::Other(dir, esp)) = self.fallback_loader(owns, written) else {
                return None;
            };
            self.menu_not_restored(&dir, esp)?;
            let starts_us =
                corrected && dir.eq_ignore_ascii_case("debian") && copies(&dir, names.shim);
            return (start.is_none() && !starts_us)
                .then(|| self.may_not_start(owns, &self.fallback_kept(owns)));
        }
        let stops = self.own_fallback_stops(shim, &lost?)?;
        Some(if start.is_some() {
            format!(
                "WARNING: this system may not start by itself on the restored machine: the first entry in the boot order that starts anything is for EFI/BOOT, and {stops}. After the restore, {}",
                own_first_fix(own)
            )
        } else {
            self.may_not_start(owns, &stops)
        })
    }

    /// The loader of the first boot entry that starts anything on the
    /// restored machine (`loader_of`, OWNS and WRITTEN as there).
    fn first_started(&self, owns: &[String], written: bool) -> Option<&str> {
        // autorewritten
        if self.opts.no_nvram {
            return None;
        }
        if let Some((entry, _)) = &self.own_first {
            return entry.get_str("file");
        }
        let mut entries = self.ordered_entries().into_iter();
        let first = entries.find(|e| self.loader_of(e, owns, written).is_some())?;
        first.get_str("file")
    }

    /// How the fallback loader, this system's own (behind a shim, with SHIM),
    /// may stop with no menu: WHY is what became of Debian's.
    fn own_fallback_stops(&self, shim: bool, why: &str) -> Option<String> {
        // autorewritten
        let (names, files) = (self.boot_names(), self.grub_esp_files());
        let fallback = names.fallback;
        let fbx = format!("fb{}.efi", names.efi);
        let csv = format!("BOOT{}.CSV", names.efi.to_ascii_uppercase());
        if !shim || !has_file(files, &format!("EFI/BOOT/{fbx}")) {
            return Some(format!(
                "the fallback {fallback} is this system's signed GRUB, which is Debian's: with no grub.cfg in EFI/BOOT it reads EFI/debian/grub.cfg, left as restored, and {why}"
            ));
        }
        has_file(files, &format!("EFI/debian/{csv}")).then(|| format!(
            "the fallback {fallback} starts EFI/BOOT/{fbx}, which makes a boot entry for each directory that has a {csv}, and starts the first in the ESP's order: it may be EFI/debian's loader, and {why}"
        ))
    }

    /// `gazelle_warning`'s, for a source that says it is Debian and that
    /// `gazelle` doesn't take for MX Linux or antiX, though something in the
    /// dump speaks for it, or, in a dump with no `DISTRIB_ID`, GRUB has a name
    /// of the user's own.
    fn maybe_gazelle(&self, id: &str) -> Option<String> {
        // autorewritten
        if !self.says_debian() || self.is_vitruvian() || !self.esp_dir_has_loader(id) {
            return None;
        }
        let distrib = self.layout.str_at(&["os", "distrib_id"]);
        let literal = self.literal_distributor();
        let named = literal.and_then(gazelle_named);
        let users_own = literal.is_some_and(|d| !d.trim().is_empty())
            && !self.distributor_starts_with("debian")
            && named.is_none();
        let may_be_either =
            distrib.is_none() && (self.distributor_reads_lsb_release() || users_own);
        let speaks_for = |name: &str| {
            may_be_either
                || distrib.is_some_and(|d| d.eq_ignore_ascii_case(name))
                || self.gazelle_menu() == Some(name)
                || named == Some(name)
        };
        let name = GAZELLE_EFI_DIRS
            .into_iter()
            .find(|n| not_gazelles(n, id) && self.esp_dir_has_loader(n) && speaks_for(n))?;
        let called = gazelle_called(name);
        Some(format!(
            "WARNING: GRUB is written to EFI/{id}, but this system may be {called}, whose os-release is Debian's too: the ESP has a loader in EFI/{id} and in EFI/{name}, and the dump's DISTRIB_ID, GRUB_DISTRIBUTOR and GRUB menu, by which load tells the two apart, don't settle it. If it is {called}, EFI/{id} is another system's: see that its /etc/lsb-release has DISTRIB_ID={name} and that its /etc/default/grub names no other system, then dump and back up again with this version of bko-holt"
        ))
    }

    /// `loader_of` for `vitruvian_start`, which counts as this system's own
    /// only a loader on GRUB's ESP that load writes or the dump lists: one
    /// in EFI/OWNS[0] that is neither starts nothing, and on another ESP it
    /// may be an old GRUB, which a --reformat of its filesystem breaks.
    fn vitruvian_loader(&self, e: &Value, owns: &[String], written: bool) -> Option<Loader<'_>> {
        // autorewritten
        let loader = self.loader_of(e, owns, written)?;
        if !matches!(loader, Loader::Own) {
            return Some(loader);
        }
        let device = e.str_at(&["partition", "device"]);
        let on_another = |(_, part): (&Disk, &Part)| device != Some(&part.name);
        if self.grub_esp_part().is_some_and(on_another) {
            return Some(if self.reformat_reaches_grub() {
                Loader::Unknown
            } else {
                loader
            });
        }
        let path = norm_path(e.get_str("file")?);
        let names = self.boot_names();
        let is_there = path == norm_path(&format!("EFI/{}/{}", owns[0], names.grub))
            || (written && path == norm_path(names.fallback))
            || self
                .grub_esp_files()
                .iter()
                .any(|f| f.get_str("path").is_some_and(|p| norm_path(p) == path));
        is_there.then_some(loader)
    }

    /// What the boot entry E starts (`vitruvian_loader`), if anything.
    fn vitruvian_entry(&self, e: &Value, owns: &[String], written: bool) -> Option<Start<'_>> {
        let loader = self.vitruvian_loader(e, owns, written)?;
        Some(Start {
            number: s(e, "number"),
            file: s(e, "file")?,
            loader,
        })
    }

    /// Whether --reformat makes again the filesystem that EFI/OTHER's menu,
    /// its loader on ESP, is on: EFI/debian's, by its grub.cfg there
    /// (`debian_grub_stub`).  None: the dump doesn't say which one it is.
    fn reformat_reaches_menu(&self, other: &str, esp: &Value) -> Option<bool> {
        // autorewritten
        if self.opts.reformats.is_empty() {
            return Some(false);
        }
        if !other.eq_ignore_ascii_case("debian") {
            return None;
        }
        let searched = esp.arr_at(&["contents", "debian_grub_stub", "search_uuids"]);
        let searched: Vec<&str> = searched.iter().filter_map(Value::as_str).collect();
        if searched.is_empty() {
            return None;
        }
        let leaves = self.leaves();
        let uuid_at = |dir: &str| {
            let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
            let line = lines.find(|e| e.get_str("file") == Some(dir))?;
            let device = line.get_str("resolves_to")?;
            let (_, content) = leaves.iter().find(|(name, _)| *name == device)?;
            content.get_str("uuid")
        };
        let mut reformats = self.opts.reformats.iter();
        // (One that isn't found may be it.)
        Some(reformats.any(|(dir, _)| {
            uuid_at(dir).is_none_or(|u| searched.iter().any(|x| x.eq_ignore_ascii_case(u)))
        }))
    }

    /// For `VitruvianOS`, whose installer makes no boot entry, its
    /// directories OWNS: a WARNING where nothing is known to start it by
    /// itself on the restored machine, with the command that makes an entry.
    /// The first entry made that starts anything decides (`put_own_first`'s,
    /// then the source's order), since a GRUB without its menu stops there
    /// and the firmware doesn't go on: another system's whose menu may be
    /// gone, or, with --reformat of the filesystem its GRUB reads, one that
    /// may be an old GRUB of its own (EFI/vos).  Then the known ways: an
    /// entry for its GRUB, the fallback, if WRITTEN with it, and what started
    /// the source, an entry or the fallback, where that is as it was.  Of
    /// what started the source only a note, where the dump doesn't say
    /// whose it is, or where its menu is.  Nothing where a disk that holds
    /// something has no target: the plan is refused.
    pub(super) fn vitruvian_start(&self, owns: &[String], written: bool) -> Option<String> {
        // autorewritten
        let unmapped = |d: &Disk| d.used && self.names.mapping.target_of(&d.name).is_none();
        if self.layout.disks.iter().any(unmapped) {
            return None;
        }
        let own = &owns[0];
        let fix = self.own_entry_fix(own);
        let start = |e: &Value| self.vitruvian_entry(e, owns, written);
        let sources = self.ordered_entries().into_iter();
        let sources: Vec<Start<'_>> = sources.filter_map(start).collect();
        let nothing_in_order = sources.is_empty();
        let made: Vec<Start<'_>> = if self.opts.no_nvram {
            // On the source's machine its entries may be there still, ahead
            // of the fallback.  (With that not WRITTEN, the WARNING below.)
            let first = sources.first().filter(|_| written);
            if let Some(why) = first.and_then(|first| self.may_stop(first, &fix)) {
                return Some(format!(
                    "WARNING: --no-nvram: if the firmware still has the source's entries, {why}"
                ));
            }
            Vec::new()
        } else {
            let first = self.own_first.as_ref().and_then(|(e, _)| start(e));
            first.into_iter().chain(sources).collect()
        };
        let reformat_grub = self.reformat_reaches_grub();
        if let Some(first) = made.first() {
            if matches!(first.loader, Loader::Own) {
                return None;
            }
            if let Some(why) = self.may_stop(first, &fix) {
                return Some(format!("WARNING: {why}"));
            }
            let is_installers =
                matches!(&first.loader, Loader::Other(dir, _) if installers_efi_dir(dir));
            if reformat_grub && !is_installers {
                return Some(format!(
                    "WARNING: --reformat: the first entry in the boot order that starts anything starts {}, left as restored. If that is this system's own GRUB, it reads /boot only as the old filesystem type and stops in grub rescue, and the firmware doesn't go on to EFI/{own}'s. After the restore, {fix}",
                    first.file
                ));
            }
        }
        if written || made.iter().any(|m| matches!(m.loader, Loader::Own)) {
            return None;
        }
        let by_fallback = nothing_in_order && self.current_names_no_file();
        let started = if reformat_grub {
            None
        } else if by_fallback {
            self.fallback_loader(owns, written).map(|loader| Start {
                number: None,
                file: self.boot_names().fallback.to_string(),
                loader,
            })
        } else {
            let current = self.layout.str_at(&["boot", "efi", "boot_current"]);
            let mut made = made.into_iter();
            made.find(|m| m.number.is_some() && m.number.as_deref() == current)
        };
        let as_before = started.map_or(AsBefore::No, |started| {
            self.starts_as_before(&started, by_fallback, own, &fix)
        });
        match as_before {
            AsBefore::Yes => None,
            AsBefore::Unsure(note) => Some(note),
            AsBefore::No => Some(self.may_not_start(owns, &self.fallback_kept(owns))),
        }
    }

    /// Why FIRST, which goes before all else that starts anything, may stop
    /// there: it is another system's, its menu gone.  FIX: what to do then.
    fn may_stop(&self, first: &Start<'_>, fix: &str) -> Option<String> {
        // autorewritten
        let Loader::Other(dir, esp) = &first.loader else {
            return None;
        };
        let why = if let Some((why, _)) = self.menu_not_restored(dir, esp) {
            why
        } else if self.reformat_reaches_menu(dir, esp) == Some(true) {
            "its menu may be on a filesystem that --reformat makes again".into()
        } else {
            return None;
        };
        Some(format!(
            "EFI/{dir}'s loader is the first in the boot order that starts anything, by the entry for {}, and {why}: it can stop there with nothing to start, and not go on to this system's. After the restore, {fix}",
            first.file
        ))
    }

    /// Whether `BootCurrent` is an entry that names no loader file, as the
    /// one for the disk is: that starts the fallback.
    fn current_names_no_file(&self) -> bool {
        let Some(current) = self.layout.str_at(&["boot", "efi", "boot_current"]) else {
            return false;
        };
        let mut entries = self.layout.arr(&["boot", "efi", "entries"]).iter();
        !entries.any(|e| e.get_str("number") == Some(current) && e.get_str("file").is_some())
    }

    /// Whether STARTED, what started the source (`BY_FALLBACK`: the fallback),
    /// starts the restored machine too.  FIX: what makes OWN start.
    fn starts_as_before(
        &self,
        started: &Start<'_>,
        by_fallback: bool,
        own: &str,
        fix: &str,
    ) -> AsBefore {
        // autorewritten
        let by = &started.file;
        let same = "is left as restored, so it should start the restored machine the same way";
        let (dir, esp) = match &started.loader {
            Loader::Own => return AsBefore::Yes,
            Loader::Unknown => {
                return AsBefore::Unsure(format!(
                    "the loader that started the source, {by}, {same}. Whose it is isn't known (this system's old GRUB, or another system's); to start this system from EFI/{own}, {fix}"
                ));
            }
            Loader::Other(dir, esp) => (dir, esp),
        };
        if self.menu_not_restored(dir, esp).is_some() {
            return AsBefore::No;
        }
        if by_fallback && !installers_efi_dir(dir) {
            return AsBefore::Unsure(format!(
                "the loader that started the source, {by}, {same}. It is a copy of EFI/{dir}'s, {}; to start this system from EFI/{own}, {fix}",
                self.whose_dir(dir)
            ));
        }
        match self.reformat_reaches_menu(dir, esp) {
            Some(true) => AsBefore::No,
            Some(false) => AsBefore::Yes,
            None => AsBefore::Unsure(format!(
                "--reformat: the loader that started the source, {by}, is EFI/{dir}'s and is left as restored; the dump doesn't say which filesystem its menu is on. If --reformat makes that one again, {fix}"
            )),
        }
    }
}
