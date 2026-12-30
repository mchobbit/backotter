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
use crate::load::layout::Disk;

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
    GAZELLE_EFI_DIRS.into_iter().find(|n| {
        let (head, rest) = (text.get(..n.len()), text.get(n.len()..));
        head.is_some_and(|h| h.eq_ignore_ascii_case(n))
            && !rest.is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric()))
    })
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

impl Builder<'_> {
    /// The source's `GRUB_DISTRIBUTOR`, where it is literal: no $ or
    /// backtick, which only the shell can tell the value of.
    fn literal_distributor(&self) -> Option<&str> {
        self.layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']))
    }

    /// Whether the source is `VitruvianOS` (V\OS), whose os-release is a
    /// Debian's verbatim: by "Vitruvian", the first word of
    /// `GRUB_DISTRIBUTOR` in its own /etc/default/grub, which its installer
    /// writes, and which its GRUB menu's names come from
    /// (docs/design/vitruvian.md).  Never by the ESP, which a real Debian may
    /// share.  On a V\OS whose user gave it another name this is false, and
    /// load goes by the ID, as for a Debian (`maybe_vitruvian` says so).
    pub(super) fn is_vitruvian(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("debian")
            && self
                .literal_distributor()
                .and_then(|d| d.split_whitespace().next())
                .is_some_and(|d| d.eq_ignore_ascii_case(VITRUVIAN_EFI_DIR))
    }

    /// `VitruvianOS`'s own directory under EFI/, where it is one, spelled as
    /// GRUB's ESP spells it, there or not: its installer knows no other, so
    /// any other may be another system's, EFI/debian too, whatever the
    /// os-release ID and the boot entries say.
    pub(super) fn vitruvian_efi_dir(&self) -> Option<String> {
        self.is_vitruvian().then(|| {
            self.grub_esp_dir(VITRUVIAN_EFI_DIR)
                .unwrap_or_else(|| VITRUVIAN_EFI_DIR.into())
        })
    }

    /// The WARNING for a source that says it is Debian, with a GRUB in
    /// EFI/debian and in EFI/Vitruvian on GRUB's ESP, and with a name of the
    /// user's own as `GRUB_DISTRIBUTOR`: it may be a `VitruvianOS`, whose
    /// GRUB then goes to EFI/ID, a real Debian's.  Not where EFI/ID is
    /// EFI/Vitruvian already, nor for the name of a system known not to be
    /// one, nor for a sure MX Linux or antiX (`gazelle`).
    pub(super) fn maybe_vitruvian(&self, id: &str) -> Option<String> {
        if self.gazelle().is_some() {
            return None;
        }
        let name = self.literal_distributor()?;
        let first = name.split_whitespace().next()?;
        let grub = format!("/{}", self.boot_names().grub);
        let has = |d| dir_has(self.grub_esp_files(), d, &grub);
        // (MX's and antiX's os-release has Debian's ID too.)
        let known = ["debian", VITRUVIAN_EFI_DIR, "MX", "antiX"];
        (self.layout.str_at(&["os", "id"]) == Some("debian")
            && !id.eq_ignore_ascii_case(VITRUVIAN_EFI_DIR)
            && !known.iter().any(|k| first.eq_ignore_ascii_case(k))
            && has("debian")
            && has(VITRUVIAN_EFI_DIR))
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
        if self.layout.str_at(&["os", "id"]) != Some("debian") || self.is_vitruvian() {
            return None;
        }
        let menu = self.gazelle_menu();
        let literal = self.literal_distributor().filter(|d| !d.trim().is_empty());
        if let Some(d) = self.layout.str_at(&["os", "distrib_id"]) {
            let name = GAZELLE_EFI_DIRS
                .into_iter()
                .find(|n| n.eq_ignore_ascii_case(d))?;
            let debians = literal
                .and_then(|l| l.split_whitespace().next())
                .is_some_and(|w| w.eq_ignore_ascii_case("debian"));
            let another = |n: Option<&str>| n.is_some_and(|n| n != name);
            return (!debians && !another(menu) && !another(literal.and_then(gazelle_named)))
                .then_some(name);
        }
        let name = menu?;
        (self.distributor_reads_lsb_release() || literal.and_then(gazelle_named) == Some(name))
            .then_some(name)
    }

    /// The one of `GAZELLE_EFI_DIRS` that the first entry of the source's
    /// GRUB menu names.  Not an os-prober's entry, for a system elsewhere.
    fn gazelle_menu(&self) -> Option<&'static str> {
        self.layout
            .arr(&["boot", "grub", "grub_cfg", "entries"])
            .first()
            .and_then(Value::as_str)
            .filter(|t| !t.contains("(on /dev/"))
            .and_then(gazelle_named)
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
        self.grub_esp_files()
            .iter()
            .filter_map(|f| efi_dir_of(&s(f, "path")?))
            .find(|d| d.eq_ignore_ascii_case(name))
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
        let name = self.gazelle().filter(|n| self.esp_dir_has_loader(n))?;
        let shared = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .filter_map(|e| e.at(&["contents", "files"])?.as_array())
            .flatten()
            .filter_map(|f| s(f, "path"))
            .filter(|p| p.to_ascii_lowercase().ends_with(".efi"))
            .filter_map(|p| efi_dir_of(&p))
            .any(|d| not_gazelles(name, &d));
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
        let called = gazelle_called(name);
        (!self.esp_dir_has_loader(name) && not_gazelles(name, id) && self.esp_dir_has_loader(id))
            .then(|| format!("WARNING: GRUB is written to EFI/{id}, over the loader that is there, but this system is {called}, whose installer uses EFI/{name}, and the dump lists no loader in that directory on the ESP: whose the one in EFI/{id} is can't be told. If it is another system's, run grub-install --bootloader-id={name} on the source, then dump and back up again before you restore; or copy EFI/{id} back from the backup after the restore"))
    }

    /// For MX and antiX beside another system, with --reformat of the
    /// filesystem GRUB reads: a WARNING where the first entry in the source's
    /// boot order that starts anything (`loader_of`, OWNS and WRITTEN as
    /// there) starts EFI/debian's GRUB, not through a shim, and that GRUB may
    /// be this system's own (`debian_dir_is_anothers`).  Nothing where this
    /// system's own entry goes first.
    pub(super) fn gazelle_old_grub(&self, owns: &[String], written: bool) -> Option<String> {
        self.gazelle_efi_dir()?;
        if self.opts.reformats.is_empty()
            || !self.reformat_reaches_grub()
            || self.own_first.is_some()
            || self.debian_dir_is_anothers()
        {
            return None;
        }
        let entries = self.layout_entries();
        let order = self.boot_order();
        let (file, l) = order
            .iter()
            .filter_map(|n| entries.iter().find(|e| s(e, "number").as_ref() == Some(n)))
            .find_map(|e| Some((s(e, "file")?, self.loader_of(e, owns, written)?)))?;
        let shim = file.to_ascii_lowercase().ends_with(self.boot_names().shim);
        let debians = matches!(l, Loader::Other(d, _) if d.eq_ignore_ascii_case("debian"));
        let own = &owns[0];
        (debians && !shim).then(|| format!("WARNING: --reformat: the first entry in the boot order that starts anything starts {file}, left as restored. If that is this system's own GRUB (a plain grub-install puts it in EFI/debian where GRUB_DISTRIBUTOR says Debian), it reads /boot only as the old filesystem type and stops in grub rescue, and the firmware doesn't go on to EFI/{own}'s. After the restore, {}", own_first_fix(own)))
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
        self.gazelle_efi_dir()?;
        let esp = self.grub_esp_value()?;
        let (why, _) = self
            .menu_not_restored("debian", esp)
            .filter(|(_, known)| *known)?;
        let on = esp
            .at(&["contents", "debian_grub_stub", "search_uuids"])?
            .as_array()?;
        let named = |c: &Value| {
            s(c, "uuid").is_some_and(|u| {
                on.iter()
                    .filter_map(Value::as_str)
                    .any(|x| x.eq_ignore_ascii_case(&u))
            })
        };
        let raw = self
            .leaves()
            .iter()
            .any(|(n, c)| named(c) && self.is_raw_volume(n));
        (!raw).then_some(why)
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
        if !self.may_correct_stub(id) {
            return None;
        }
        let mut args = vec![format!("{t}{esp}"), id.to_string()];
        for (n, c) in self.leaves() {
            let ty = s(&c, "type").unwrap_or_default();
            let closed = self.is_closed_luks(&n, &c);
            let filled = MADE_BY_ASSEMBLE.contains(&ty.as_str()) || self.has_files(&n, &c);
            if filled && !closed || self.is_raw_volume(&n) {
                continue;
            }
            let uuid = s(&c, "uuid").map(|u| u.to_ascii_lowercase());
            if let (Some(u), Some(dev)) = (uuid.filter(|u| is_plain_uuid(u)), self.names.dev(&n)) {
                args.extend([u, if closed { "-".into() } else { dev }]);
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
        s(c, "type").as_deref() == Some("crypto_LUKS")
            && !dms
                .filter_map(|d| s(d, "name"))
                .any(|d| self.sits_on(&d, n, 0))
    }

    /// Whether the source had an `is_closed_luks` on a volume or an array, whose
    /// start the partition stage doesn't zero as a partition's: on the source's
    /// own disk it may be there whole after the restore.
    fn closed_luks_may_stay(&self) -> bool {
        self.leaves().iter().any(|(n, c)| {
            let on_disk = |d: &Disk| d.name == *n || d.parts.iter().any(|p| p.name == *n);
            self.is_closed_luks(n, c)
                && !self.is_raw_volume(n)
                && !self.layout.disks.iter().any(on_disk)
        })
    }

    /// Whether `gazelle_stub`'s step for ID corrects EFI/debian/grub.cfg by
    /// what the dump shows: then why.  (What the file says after all, and
    /// another disk of the machine, can still keep it as it is.)
    fn stub_corrected(&self, id: &str) -> Option<String> {
        let why = self
            .debians_menu_lost()
            .filter(|_| self.may_correct_stub(id))?;
        let stub = self
            .grub_esp_value()?
            .at(&["contents", "debian_grub_stub"])?;
        let on = stub.get("search_uuids")?.as_array()?;
        let understood = on.iter().all(|u| u.as_str().is_some_and(is_plain_uuid))
            && s(stub, "configfile").is_some();
        understood.then_some(why)
    }

    /// The note for `stub_corrected`.
    pub(super) fn gazelle_stub_note(&self, id: &str) -> Option<String> {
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
        self.gazelle_efi_dir()?;
        let (own, n) = (&owns[0], self.boot_names());
        let norm = crate::load::efidedupe::norm_path;
        let entries = self.layout_entries();
        let order = self.boot_order();
        let start = if self.opts.no_nvram {
            None
        } else if let Some((e, _)) = &self.own_first {
            s(e, "file")
        } else {
            order
                .iter()
                .filter_map(|x| entries.iter().find(|e| s(e, "number").as_ref() == Some(x)))
                .find(|e| self.loader_of(e, owns, written).is_some())
                .and_then(|e| s(e, "file"))
        };
        let files = self.grub_esp_files();
        let has = |p: &str| {
            files
                .iter()
                .any(|f| s(f, "path").is_some_and(|x| x.eq_ignore_ascii_case(p)))
        };
        let copies = |d: &str, f: &str| self.esp_files_same(n.fallback, &format!("EFI/{d}/{f}"));
        let by_fallback = start.as_ref().is_none_or(|f| norm(f) == norm(n.fallback));
        let mine = written || owns.iter().any(|d| copies(d, n.shim) || copies(d, n.grub));
        // (grub-install uses the packages that are installed.)
        let package = |p: &str| self.layout.str_at(&["boot", "packages", p]);
        let own_shim =
            dir_has(files, own, &format!("/{}", n.shim)) || package("shim-signed").is_some();
        let shim = if written || !by_fallback {
            own_shim
        } else {
            owns.iter().any(|d| copies(d, n.shim))
        };
        let version = package(&format!("grub-efi-{}-signed", n.debian));
        let signed = shim || version.is_some();
        let corrected = self.stub_corrected(own).is_some();
        let lost = self.debians_menu_lost().filter(|_| signed && !corrected);

        let starts_own = start
            .as_ref()
            .and_then(|f| efi_dir_of(&norm(f)))
            .is_some_and(|d| d.eq_ignore_ascii_case(own));
        if !version.is_some_and(signed_grub_reads_own_dir) && (starts_own || by_fallback && mine) {
            let why = lost?;
            let which = version.map_or("of a version that the dump doesn't have".into(), |v| {
                format!("version {v}")
            });
            return Some(format!(
                "WARNING: this system may not start by itself on the restored machine: its signed GRUB, {which}, may read only EFI/debian/grub.cfg, even when it is started from EFI/{own} (2.12 and later look in their own directory first). That file is left as restored, and {why}. After the restore, copy EFI/{own}/grub.cfg over it, on the ESP, as this system's installer does"
            ));
        }
        if !by_fallback || has("EFI/BOOT/grub.cfg") {
            return None;
        }
        if !mine {
            // (An entry for another system's is `put_own_first`'s.)
            let Loader::Other(d, esp) = self.fallback_loader(owns, written)? else {
                return None;
            };
            self.menu_not_restored(&d, esp)?;
            if corrected && d.eq_ignore_ascii_case("debian") && copies(&d, n.shim) {
                return None;
            }
            return start
                .is_none()
                .then(|| self.may_not_start(owns, &self.fallback_kept(owns)));
        }
        let why = lost?;
        let (fb, fbx) = (n.fallback, format!("fb{}.efi", n.efi));
        let csv = format!("BOOT{}.CSV", n.efi.to_ascii_uppercase());
        let stops = if !shim || !has(&format!("EFI/BOOT/{fbx}")) {
            format!(
                "the fallback {fb} is this system's signed GRUB, which is Debian's: with no grub.cfg in EFI/BOOT it reads EFI/debian/grub.cfg, left as restored, and {why}"
            )
        } else if has(&format!("EFI/debian/{csv}")) {
            format!(
                "the fallback {fb} starts EFI/BOOT/{fbx}, which makes a boot entry for each directory that has a {csv}, and starts the first in the ESP's order: it may be EFI/debian's loader, and {why}"
            )
        } else {
            return None;
        };
        Some(if start.is_some() {
            format!(
                "WARNING: this system may not start by itself on the restored machine: the first entry in the boot order that starts anything is for EFI/BOOT, and {stops}. After the restore, {}",
                own_first_fix(own)
            )
        } else {
            self.may_not_start(owns, &stops)
        })
    }

    /// `gazelle_warning`'s, for a source that says it is Debian and that
    /// `gazelle` doesn't take for MX Linux or antiX, though something in the
    /// dump speaks for it, or, in a dump with no `DISTRIB_ID`, GRUB has a name
    /// of the user's own.
    fn maybe_gazelle(&self, id: &str) -> Option<String> {
        if self.layout.str_at(&["os", "id"]) != Some("debian") || self.is_vitruvian() {
            return None;
        }
        let distrib = self.layout.str_at(&["os", "distrib_id"]);
        let first = self
            .literal_distributor()
            .and_then(|d| d.split_whitespace().next());
        let named = self.literal_distributor().and_then(gazelle_named);
        let users_own = first.is_some_and(|w| !w.eq_ignore_ascii_case("debian")) && named.is_none();
        let speaks = |n: &str| {
            distrib.is_some_and(|d| d.eq_ignore_ascii_case(n))
                || self.gazelle_menu() == Some(n)
                || named == Some(n)
                || (distrib.is_none() && (self.distributor_reads_lsb_release() || users_own))
        };
        let name = GAZELLE_EFI_DIRS.into_iter().find(|n| {
            not_gazelles(n, id)
                && self.esp_dir_has_loader(id)
                && self.esp_dir_has_loader(n)
                && speaks(n)
        })?;
        let called = gazelle_called(name);
        Some(format!(
            "WARNING: GRUB is written to EFI/{id}, but this system may be {called}, whose os-release is Debian's too: the ESP has a loader in EFI/{id} and in EFI/{name}, and the dump's DISTRIB_ID, GRUB_DISTRIBUTOR and GRUB menu, by which load tells the two apart, don't settle it. If it is {called}, EFI/{id} is another system's: see that its /etc/lsb-release has DISTRIB_ID={name} and that its /etc/default/grub names no other system, then dump and back up again with this version of bko-holt"
        ))
    }

    /// `loader_of` for `vitruvian_start`, which counts as this system's own
    /// only a loader on GRUB's ESP that load writes or the dump lists: one
    /// in EFI/OWNS[0] that is neither starts nothing, and on another ESP it
    /// may be an old GRUB, which a --reformat of its filesystem
    /// (REFORMAT_GRUB) breaks.
    fn vitruvian_loader(
        &self,
        e: &Value,
        owns: &[String],
        written: bool,
        reformat_grub: bool,
    ) -> Option<Loader<'_>> {
        let l = self.loader_of(e, owns, written)?;
        if !matches!(l, Loader::Own) {
            return Some(l);
        }
        let on = e.at(&["partition", "device"]).and_then(Value::as_str);
        if self
            .grub_esp_part()
            .is_some_and(|(_, p)| on != Some(p.name.as_str()))
        {
            return Some(if reformat_grub { Loader::Unknown } else { l });
        }
        let norm = crate::load::efidedupe::norm_path;
        let path = norm(&s(e, "file")?);
        let n = self.boot_names();
        let there = path == norm(&format!("EFI/{}/{}", owns[0], n.grub))
            || (written && path == norm(n.fallback))
            || self
                .grub_esp_files()
                .iter()
                .any(|f| s(f, "path").is_some_and(|p| norm(&p) == path));
        there.then_some(l)
    }

    /// Whether --reformat makes again the filesystem that EFI/OTHER's menu,
    /// its loader on ESP, is on: EFI/debian's, by its grub.cfg there
    /// (`debian_grub_stub`).  None: the dump doesn't say which one it is.
    fn reformat_reaches_menu(&self, other: &str, esp: &Value) -> Option<bool> {
        if self.opts.reformats.is_empty() {
            return Some(false);
        }
        if !other.eq_ignore_ascii_case("debian") {
            return None;
        }
        let on: Vec<&str> = esp
            .at(&["contents", "debian_grub_stub", "search_uuids"])?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if on.is_empty() {
            return None;
        }
        let (fstab, leaves) = (self.layout.arr(&["storage", "fstab"]), self.leaves());
        Some(self.opts.reformats.iter().any(|(m, _)| {
            let line = fstab.iter().find(|e| s(e, "file").as_ref() == Some(m));
            let dev = line.and_then(|e| s(e, "resolves_to"));
            let leaf = dev.and_then(|d| leaves.iter().find(|(n, _)| *n == d));
            // (One that isn't found may be it.)
            leaf.and_then(|(_, c)| s(c, "uuid"))
                .is_none_or(|u| on.iter().any(|x| x.eq_ignore_ascii_case(&u)))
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
        let unmapped = |d: &Disk| d.used && self.names.mapping.target_of(&d.name).is_none();
        if self.layout.disks.iter().any(unmapped) {
            return None;
        }
        let own = &owns[0];
        let fix = self.own_entry_fix(own);
        let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
        let entries = self.layout_entries();
        let order = self.boot_order();
        let starts = |e: &Value| {
            let l = self.vitruvian_loader(e, owns, written, reformat_grub)?;
            Some((s(e, "number"), s(e, "file")?, l))
        };
        let sources: Vec<_> = order
            .iter()
            .filter_map(|n| entries.iter().find(|e| s(e, "number").as_ref() == Some(n)))
            .filter_map(|e| starts(e))
            .collect();
        let nothing_in_order = sources.is_empty();
        // Why the entry (its number, file and loader), first of those that
        // start anything, may stop there: another system's, its menu gone.
        let stops = |(_, by, l): &(Option<String>, String, Loader<'_>)| {
            let Loader::Other(d, esp) = l else {
                return None;
            };
            let why = match self.menu_not_restored(d, esp) {
                Some((why, _)) => why,
                None if self.reformat_reaches_menu(d, esp) == Some(true) => {
                    "its menu may be on a filesystem that --reformat makes again".into()
                }
                None => return None,
            };
            Some(format!(
                "EFI/{d}'s loader is the first in the boot order that starts anything, by the entry for {by}, and {why}: it can stop there with nothing to start, and not go on to this system's. After the restore, {fix}"
            ))
        };
        let made: Vec<_> = if self.opts.no_nvram {
            // On the source's machine its entries may be there still, ahead
            // of the fallback.  (With that not WRITTEN, the WARNING below.)
            if let Some(why) = sources.first().filter(|_| written).and_then(stops) {
                return Some(format!(
                    "WARNING: --no-nvram: if the firmware still has the source's entries, {why}"
                ));
            }
            Vec::new()
        } else {
            let first = self.own_first.as_ref().and_then(|(e, _)| starts(e));
            first.into_iter().chain(sources).collect()
        };
        if let Some((_, _, Loader::Own)) = made.first() {
            return None;
        }
        if let Some(why) = made.first().and_then(stops) {
            return Some(format!("WARNING: {why}"));
        }
        if let Some((_, by, l)) = made.first().filter(|_| reformat_grub) {
            if !matches!(l, Loader::Other(d, _) if installers_efi_dir(d)) {
                return Some(format!(
                    "WARNING: --reformat: the first entry in the boot order that starts anything starts {by}, left as restored. If that is this system's own GRUB, it reads /boot only as the old filesystem type and stops in grub rescue, and the firmware doesn't go on to EFI/{own}'s. After the restore, {fix}"
                ));
            }
        }
        if written || made.iter().any(|(_, _, l)| matches!(l, Loader::Own)) {
            return None;
        }
        // What started the source: an entry that is made again, or, where
        // `BootCurrent` names no loader file and nothing in the order starts
        // anything, the fallback.
        let current = self.layout.str_at(&["boot", "efi", "boot_current"]);
        let all = self.layout.arr(&["boot", "efi", "entries"]);
        let names_file = all
            .iter()
            .any(|e| s(e, "number").as_deref() == current && s(e, "file").is_some());
        let by_fallback = current.is_some() && !names_file && nothing_in_order;
        let fb = self.boot_names().fallback;
        let started = if reformat_grub {
            None
        } else if by_fallback {
            self.fallback_loader(owns, written)
                .map(|l| (fb.to_string(), l))
        } else {
            let again = made
                .into_iter()
                .find(|(n, ..)| n.is_some() && n.as_deref() == current);
            again.map(|(_, by, l)| (by, l))
        };
        let same = "is left as restored, so it should start the restored machine the same way";
        match started {
            Some((_, Loader::Own)) => return None,
            Some((by, Loader::Other(d, esp))) if self.menu_not_restored(&d, esp).is_none() => {
                if by_fallback && !installers_efi_dir(&d) {
                    return Some(format!(
                        "the loader that started the source, {by}, {same}. It is a copy of EFI/{d}'s, {}; to start this system from EFI/{own}, {fix}",
                        self.whose_dir(&d)
                    ));
                }
                match self.reformat_reaches_menu(&d, esp) {
                    Some(true) => {}
                    Some(false) => return None,
                    None => {
                        return Some(format!(
                            "--reformat: the loader that started the source, {by}, is EFI/{d}'s and is left as restored; the dump doesn't say which filesystem its menu is on. If --reformat makes that one again, {fix}"
                        ));
                    }
                }
            }
            Some((by, Loader::Unknown)) => {
                return Some(format!(
                    "the loader that started the source, {by}, {same}. Whose it is isn't known (this system's old GRUB, or another system's); to start this system from EFI/{own}, {fix}"
                ));
            }
            _ => {}
        }
        Some(self.may_not_start(owns, &self.fallback_kept(owns)))
    }
}
