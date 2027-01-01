//! LUKS containers: made anew, or given back the header the dump kept.

use super::cmd::{Cmd, settled_unless_gone};
use super::keys::{
    crypttab_key_slot, key_file_link_refusal, needs_key_file, needs_key_file_link,
    restorable_key_file, temp_key_name,
};
use super::keyslots::{
    KEY_FILES, KeyslotDoubt, WEAK_PASSPHRASE_ITERATIONS, grub_passphrase_keyslots,
    inline_integrity, inline_integrity_refused, kept_header_requirements, keyslots_called,
    keyslots_of, luks_grub_keyslot_past_key_file, luks_grub_passphrase_keyslot,
    luks_passphrase_keyslot, luks2_key_bits, luks2_keyslot_cost, opal_key_too_big, other_keyslots,
};
use super::names::{num, s};
use super::{Builder, KeyAsk};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::layout::crypttab_options;
use crate::load::lukskeys::{MadeAnew, Untabbed, UntabbedKey};

/// LUKS2's persistent activation flags (the header's `config.flags`, as
/// cryptsetup's `persistent_flags` table spells them) and the `cryptsetup
/// open` option that asks for each.  `no-journal` (dm-integrity's) isn't
/// here: load makes no integrity device, and refuses it.
pub(crate) const LUKS2_PERSISTENT_FLAGS: &[(&str, &str)] = &[
    ("allow-discards", "--allow-discards"),
    ("same-cpu-crypt", "--perf-same_cpu_crypt"),
    ("submit-from-crypt-cpus", "--perf-submit_from_crypt_cpus"),
    ("no-read-workqueue", "--perf-no_read_workqueue"),
    ("no-write-workqueue", "--perf-no_write_workqueue"),
    ("high_priority", "--perf-high_priority"),
];

/// The `cryptsetup open` options that make a restored LUKS2 header carry
/// the LUKS2 content C's persistent flags (`config_flags`): `--persistent`
/// and one option per flag, in the dump's order; empty when it has none
/// (or none is recorded).  Err names each flag bko-holt can't set (one it
/// doesn't know, or not a string), so that nothing is silently dropped.
pub(crate) fn luks2_persistent_options(c: &Value) -> Result<Vec<String>, String> {
    // autorewritten
    let flags = match c.get("config_flags") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Arr(flags)) => flags,
        Some(v) => return Err(format!("config_flags {} isn't a list", v.compact())),
    };
    let mut options = vec!["--persistent".to_string()];
    let mut unknown = Vec::new();
    for flag in flags {
        let known = LUKS2_PERSISTENT_FLAGS
            .iter()
            .find(|(name, _)| flag.as_str() == Some(name));
        match known {
            Some((_, o)) if options.iter().any(|x| x == o) => {}
            Some((_, o)) => options.push((*o).to_string()),
            None => unknown.push(flag.compact()),
        }
    }
    if !unknown.is_empty() {
        let known: Vec<&str> = LUKS2_PERSISTENT_FLAGS.iter().map(|(n, _)| *n).collect();
        return Err(format!(
            "persistent flag{} {} bko-holt can't set (it sets {})",
            if unknown.len() == 1 { "" } else { "s" },
            unknown.join(", "),
            known.join(", ")
        ));
    }
    if flags.is_empty() {
        options.clear();
    }
    Ok(options)
}

/// What a dump that couldn't read a LUKS2 header's metadata doesn't know of
/// the container (`luks_unread`'s and `luks_defaults`' words).  Its UUID,
/// label and subsystem are in the binary header, which was read; its data
/// offset and sector size come from the opened container
/// (luksunread.rs, `geometry`), or it isn't made.
const LUKS2_UNREAD_LOST: &str = "cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards)";

/// A step that makes a random key of BYTES bytes in the file PATH, in
/// `RUN_DIR/keys`; WHY it is made.
fn random_key(path: &str, bytes: u64, why: String) -> [Cmd; 2] {
    let of = format!("of={path}");
    let bs = format!("bs={bytes}");
    let dd = ["dd", "if=/dev/urandom", &of, &bs, "count=1", "status=none"];
    [
        Cmd::new(&["mkdir", "-p", "-m", "700", &format!("{RUN_DIR}/keys")]),
        Cmd::new(&dd).why(why),
    ]
}

/// A LUKS container that load makes, or gives its kept header back.
struct Container<'a> {
    /// The source name of the opened device (dm-0), and the name it is
    /// opened as.
    name: String,
    open_as: String,
    /// The source device it is on, and that device's node here.
    under: String,
    dev: String,
    /// Its content in the dump, and of that its UUID and LUKS version.
    c: &'a Value,
    uuid: Option<&'a str>,
    version: &'a str,
    /// Crypttab's entry for it.
    tab: Option<&'a Value>,
    /// Whether GRUB reads /boot through it.
    grub: bool,
    /// Why the dump couldn't read its header's metadata, where it couldn't.
    unread: Option<String>,
}

impl Container<'_> {
    /// Its data segment.
    fn segment(&self) -> &Value {
        self.c.at(&["segments", "0"]).unwrap_or(&Value::Null)
    }
}

/// Which keys a container made anew gets.
struct Keys {
    /// Crypttab's key file (or a key's name, with a keyscript).
    tabbed: Option<String>,
    /// Why the restored boot can't read that file: it is behind a link into
    /// /dev, /proc, /sys or /run, dangling, a loop, or no regular file
    /// (`crate::keylink`).  No keyslot of it can be made, as of one on another
    /// device.
    link: Option<String>,
    /// The question this container is (holt-json.md, the plan's keys).
    group: String,
    /// Crypttab's key is a passphrase that the source asked for once at boot
    /// for a group (`keyscript=decrypt_keyctl`: the key field is the key's name,
    /// not a file): a passphrase still, given by --key-file.
    keyctl: bool,
    /// --key-file's.
    given: Option<String>,
    /// The temporary key's file; None where the container's name can't be in
    /// a file's.
    temp: Option<String>,
    /// GRUB reads /boot through it (`GRUB_ENABLE_CRYPTODISK=y`: Manjaro's
    /// Calamares, openSUSE) and asks for a passphrase before any initramfs,
    /// while crypttab's key file is inside: the source had a passphrase's
    /// keyslot beside the key file's, and the restore needs one too, or
    /// GRUB's prompt is one nothing answers.  The temporary key still makes
    /// it, and a new passphrase (--key-file's, else asked for in assemble)
    /// gets a keyslot of its own.
    cryptodisk: bool,
    /// A key file that opens it and that crypttab doesn't name: mkinitcpio's
    /// encrypt hook's (pearOS's Calamares: crypttab's key field `none`,
    /// `/crypto_keyfile.bin` in FILES), or one the dump found
    /// (`content.key_files`: Calamares's luksbootkeyfile, Linux Lite's
    /// `/crypto_keyfile.bin` in slot 1; load/lukskeys.rs).  The source had
    /// that keyslot beside the passphrase's: made as with `cryptodisk`, and
    /// the boot stage adds the restored key file (`restored_key_files`), a
    /// recorded one in the source's slot.  The container's key is a
    /// passphrase still (plan.json's `unlock`), as crypttab says.
    untabbed: Option<UntabbedKey>,
    /// A note says already which keyslots don't come back.
    keyslots_said: bool,
}

impl Keys {
    /// Whether the restore brings crypttab's key file back where the boot can
    /// read it.
    fn is_restorable(&self) -> bool {
        self.link.is_none() && self.tabbed.as_deref().is_some_and(restorable_key_file)
    }

    /// Crypttab's key file, in a message's words.
    fn tab_file(&self) -> &str {
        self.tabbed.as_deref().unwrap_or_default()
    }

    /// Whether the new passphrase gets a keyslot beside a key file's.
    fn is_beside_key_file(&self) -> bool {
        self.cryptodisk || self.untabbed.is_some()
    }

    /// plan.json's `unlock`.
    fn unlock(&self) -> &'static str {
        // autorewritten
        if self.tabbed.is_none() || self.keyctl {
            "passphrase"
        } else if !self.is_restorable() || self.temp.is_none() {
            "key_file_elsewhere"
        } else if self.cryptodisk {
            "passphrase"
        } else {
            "temporary"
        }
    }
}

/// The keyslots of the keys that assemble gives a container: luksFormat's and
/// the new passphrase's; None: cryptsetup's own choice.  SAID: why, after
/// luksFormat's words.
#[derive(Default)]
struct Slots {
    format: Option<u64>,
    ask: Option<u64>,
    said: String,
}

/// What a LUKS2 container's new passphrase's keyslot costs.
struct Cost {
    /// The content without what isn't the passphrase's
    /// (`Builder::passphrase_cost_view`).
    view: Value,
    /// The source's GRUB, where it reads /boot through the container and may
    /// open argon2 keyslots.
    argon2: Option<String>,
    /// The source keyslot whose cost it takes, or Null; with GRUB, why none.
    keyslot: Value,
    doubt: Option<KeyslotDoubt>,
}

impl Cost {
    /// The keyslot whose recorded key size is the volume key's.  With nothing
    /// copied, one that may be the passphrase's still, which opens the
    /// container: the dump's first may be an unbound one (cryptsetup's
    /// --unbound), its key of another size.
    fn sized(&self) -> &Value {
        self.doubt.as_ref().map_or(&self.keyslot, |d| &d.first)
    }
}

impl<'a> Builder<'a> {
    /// What messages call the container on UNDER: an LV's `VG/LV`.
    fn luks_called(&self, under: &str) -> String {
        let all = self.layout.arr(&["storage", "dm_devices"]);
        all.iter()
            .find(|d| d.get_str("name") == Some(under))
            .map_or_else(
                || under.to_string(),
                |d| crate::load::unrecognised::called(d, under),
            )
    }

    /// The refusal of WHAT when ON, which it sits on, is a dm-integrity
    /// device.
    pub(super) fn on_integrity(&self, what: &str, on: &str) -> Option<String> {
        let d = crate::load::layout::device_in(&self.layout.v, on)
            .filter(|d| crate::lukscopy::dm_integrity(d))?;
        let name = d
            .str_at(&["dm", "dm_name"])
            .map_or(String::new(), |n| format!(" ({n})"));
        Some(format!(
            "{what} sits on {on}{name}, a dm-integrity device (cryptsetup luksFormat --integrity makes one under a LUKS2 container, integritysetup one by itself), which bko-holt load doesn't make: on the source, copy the files elsewhere, make {what} anew without integrity and put them back, then dump and back up again"
        ))
    }

    /// Makes the LUKS container whose opened device is V, and opens it.
    pub(super) fn luks(&mut self, v: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let ct = match self.container(v) {
            Ok(ct) => ct,
            Err(why) => {
                self.problems.push(why);
                return;
            }
        };
        match crate::luksheader::kept(&self.layout.v, &ct.under) {
            // The kept header's file couldn't be read for what the dump
            // lacks, though it is the one the dump kept: refused, or with
            // --accept-luks-defaults made anew, `luks_headers` without it
            // (luksunread.rs, `completed`).
            Some(_) if ct.c.get(crate::load::luksunread::KEPT_UNREAD).is_some() => {
                self.luks_defaults(&ct, ct.unread.as_deref().unwrap_or_default());
            }
            Some(header) => self.luks_keep_header(&ct, header, out),
            None => self.luks_make(&ct, out),
        }
    }

    /// The LUKS container whose opened device is V, or why load makes none.
    fn container(&self, v: &Value) -> Result<Container<'a>, String> {
        // autorewritten
        let layout = self.layout;
        let name = s(v, "name").unwrap_or_default();
        let Some(under) = layout.slaves(&name).first().cloned() else {
            return Err(format!(
                "LUKS device {name}: what it sits on isn't recorded"
            ));
        };
        let dev = self.names.node(&under);
        let open_as = self.luks_open_as(v);
        let is_luks = |c: &&Value| c.get_str("type") == Some("crypto_LUKS");
        let Some(c) = layout.content(&under).filter(is_luks) else {
            return Err(self.on_integrity(&name, &under).unwrap_or_else(|| {
                format!("{name}: {under} doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)")
            }));
        };
        // Said here, not by cryptsetup after the wipe.
        if !crate::sys::safe_luks_name(&open_as) {
            return Err(format!(
                "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper: cryptsetup refuses a name that is too long with its special characters written as \\xNN, or has only some of them written so"
            ));
        }
        let uuid = c.get_str("uuid");
        Ok(Container {
            grub: self.grub_reads_boot_through(&name),
            tab: layout.crypttab_entry(&open_as, uuid),
            unread: crate::load::luksunread::unread(c),
            version: c.get_str("version").unwrap_or("2"),
            c,
            uuid,
            name,
            open_as,
            under,
            dev,
        })
    }

    /// LUKS2's persistent flags (the header's config.flags: Anaconda's
    /// allow-discards), written once by `open --persistent` (`luks_open`), as
    /// the installer's `refresh/open --persistent` did (alma1: one more
    /// header write, so the source's `sequence_id` too).  A flag bko-holt
    /// can't set is refused, before anything is written.  LUKS1 has none.
    fn luks_persistent_options(&mut self, ct: &Container<'_>) -> Option<Vec<String>> {
        // autorewritten
        if ct.version == "1" {
            return Some(Vec::new());
        }
        match luks2_persistent_options(ct.c) {
            Ok(options) => Some(options),
            Err(e) => {
                let dev = &ct.dev;
                self.problems
                    .push(format!("LUKS2 on {dev}: its header's {e}"));
                None
            }
        }
    }

    /// Makes container CT anew, and opens it.
    fn luks_make(&mut self, ct: &Container<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let dev = &ct.dev;
        // The dump couldn't read what the container was made with: refused,
        // or made with cryptsetup's defaults (--accept-luks-defaults).
        let unread = ct.unread.as_ref();
        let geometry = unread.and_then(|err| self.luks_defaults(ct, err));
        let is_luks1 = ct.version == "1";
        let Some(persistent) = self.luks_persistent_options(ct) else {
            return;
        };
        let mut argv = vec![
            "cryptsetup".to_string(),
            "luksFormat".into(),
            "--batch-mode".into(),
            format!("--type=luks{}", ct.version),
        ];
        let volume_key = if is_luks1 {
            self.luks1_volume_key(ct, out)
        } else {
            None
        };
        argv.extend(
            volume_key
                .iter()
                .map(|(path, _)| format!("--volume-key-file={path}")),
        );
        let options = if is_luks1 {
            self.luks1_options(ct)
        } else {
            match self.luks2_options(ct, geometry) {
                Some(options) => options,
                None => return,
            }
        };
        argv.extend(options.iter().cloned());
        argv.extend(self.luks_uuid_option(ct));

        let keys = self.luks_keys(ct);
        self.ask_for_keys(ct, &keys);
        let key = self.luks_key(ct, &keys, out);
        self.note_made_anew(ct, &keys, key.is_some());
        let slots = self.luks_slots(ct, &keys, key.is_some());
        argv.extend(slots.format.map(|n| format!("--key-slot={n}")));
        argv.extend(key.iter().map(|k| format!("--key-file={k}")));
        argv.push(dev.clone());
        let asks = if key.is_none() {
            ": asks for the new passphrase"
        } else {
            ""
        };
        out.push(Cmd::new(&argv).why(format!("LUKS{} on {dev}{asks}{}", ct.version, slots.said)));
        if let Some((path, iterations)) = &volume_key {
            out.extend(luks1_digest(dev, path, *iterations));
        }
        if let Some(key) = key
            .as_ref()
            .filter(|_| keys.is_beside_key_file() && keys.given.is_none())
        {
            out.push(self.add_passphrase(ct, &keys, key, slots.ask, &options));
        }
        luks_open(ct, key.as_deref(), persistent, out);
        self.luks_opened(ct, key.as_deref());
    }

    /// CT's close, and its opening (with KEY) when the stages run again.
    fn luks_opened(&mut self, ct: &Container<'_>, key: Option<&str>) {
        let open_as = &ct.open_as;
        self.closers.push(settled_unless_gone(
            &["cryptsetup", "status", open_as],
            &format!("{open_as}: not open, nothing to close"),
            &["cryptsetup", "close", open_as],
        ));
        self.open_luks(&ct.under, &ct.dev, open_as, key);
    }

    /// LUKS1's volume key digest iterations, as the source's: luksFormat sets
    /// its own (1000 when the keyslot's count is forced, `luks1_options`), so
    /// load gives it a volume key of its own and then sets the count and the
    /// digest to match (`bko-holt luks1-digest`, load/luks1digest.rs), for
    /// SHA-256 headers.  That key's file, which this makes, and the
    /// iterations.
    fn luks1_volume_key(
        &mut self,
        ct: &Container<'_>,
        out: &mut Vec<Cmd>,
    ) -> Option<(String, u64)> {
        // autorewritten
        let dev = &ct.dev;
        let iterations = num(ct.c, "mk_iterations").filter(|&n| n >= 1000)?;
        let hash = ct.c.get_str("hash");
        let is_sha256 = hash == Some("sha256");
        // Refused here, not left to take hours in the assemble stage after
        // luksFormat (ext-audit 013).
        let max = crate::load::luks1digest::ITERATIONS_MAX;
        if is_sha256 && iterations > u64::from(max) {
            self.problems.push(format!(
                "LUKS1 on {dev}: the dump gives its volume key digest {iterations} PBKDF2 iterations, more than the {max} bko-holt makes one with (cryptsetup's own are about 100000 to 1000000): a damaged or crafted dump"
            ));
            return None;
        }
        let bits = num(ct.c, "key_bits").filter(|&k| k > 0 && k % 8 == 0 && k <= 4096);
        let (true, Some(bits), Some(temp)) = (is_sha256, bits, temp_key_name(&ct.open_as)) else {
            self.notes.push(format!(
                "LUKS1 on {dev}: its volume key digest gets cryptsetup's iterations, not the source's {iterations} (bko-holt sets them for a sha256 header only; this one's hash is {})",
                hash.unwrap_or("not recorded")
            ));
            return None;
        };
        let path = format!("{RUN_DIR}/keys/{temp}.volume-key");
        out.extend(random_key(&path, bits / 8, format!(
            "LUKS1 on {dev}: a volume key for luksFormat, so that its digest can be made with the source's {iterations} iterations; removed once it is"
        )));
        Some((path, iterations))
    }

    /// The keyslot of the key file crypttab opens CT with, as the dump found,
    /// and the cost of another (`crypttab_key`).  Its cost is never the
    /// passphrase's, where that slot is the first.  Only where a passphrase
    /// stays, --key-file's or the one GRUB asks for: the temporary key alone,
    /// which boot removes, takes the first's still.
    fn tab_file_slot(&self, ct: &Container<'_>, pin: Option<u64>) -> Option<(u64, Option<u64>)> {
        let stays = ct.grub || self.opts.key_file(&ct.open_as).is_some();
        self.crypttab_key(&ct.name, &ct.open_as, ct.uuid, pin)
            .filter(|_| stays)
    }

    /// luksFormat's options for the LUKS1 container CT.
    fn luks1_options(&self, ct: &Container<'_>) -> Vec<String> {
        // autorewritten
        let c = ct.c;
        // The passphrase's keyslot costs what the source's first did (no
        // benchmark), as LUKS2's: GRUB's cryptomount (Guix, whose installer
        // makes LUKS1) takes as long to open it as it did there.  Where the
        // dump found the first to be a key file's, OpenRC's dmcrypt's or
        // crypttab's: the passphrase's own, as far as it could tell.
        let pin = self.crypttab_key_file_slot(&ct.open_as, c);
        let cost = self
            .dmcrypt_key(&ct.name, &ct.open_as, ct.uuid)
            .or_else(|| self.tab_file_slot(ct, pin))
            .and_then(|(_, other)| other)
            .or_else(|| num(c, "keyslot_iterations"))
            .filter(|&n| n > 0);
        [
            s(c, "cipher").map(|x| format!("--cipher={x}")),
            num(c, "key_bits").map(|k| format!("--key-size={k}")),
            s(c, "hash").map(|h| format!("--hash={h}")),
            num(c, "data_offset_bytes").map(|o| format!("--offset={}", o / 512)),
            cost.map(|n| format!("--pbkdf-force-iterations={n}")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// luksFormat's options for the LUKS2 container CT, GEOMETRY its data's
    /// offset and sector size where its metadata wasn't read; None where it
    /// is refused.
    fn luks2_options(
        &mut self,
        ct: &Container<'_>,
        geometry: Option<(u64, u64)>,
    ) -> Option<Vec<String>> {
        // autorewritten
        let c = ct.c;
        let cost = self.luks2_cost(ct);
        if let Some(refusal) = self.luks2_refusal(ct, cost.sized()) {
            self.coded(refusal);
            return None;
        }
        if inline_integrity(c) {
            self.integrity_dropped_note(ct);
        }
        // (With no keyslot, no more than the hash, of the new keyslot and
        // the volume key's digest alike: the source's digest's, unless its
        // PBKDF2 keyslots say another.)
        let cost_options = match cost.doubt.as_ref().and_then(|d| d.hash.as_ref()) {
            Some(h) => vec![format!("--hash={h}")],
            None => luks2_keyslot_cost(c, &cost.keyslot),
        };
        if let Some(text) = pbkdf_note(ct, &cost, &cost_options) {
            self.coded_note(Note::new(NoteCode::LuksPbkdf, text).with("dev", ct.dev.as_str()));
        }
        let is_read = ct.unread.is_none();
        let pbkdf2 = |when: bool| when.then(|| "--pbkdf=pbkdf2".to_string());
        let seg = ct.segment();
        let (offset, sector) = geometry.unzip();
        let mut options: Vec<String> = [
            pbkdf2(is_read && cost.doubt.is_some()),
            s(seg, "encryption").map(|x| format!("--cipher={x}")),
            luks2_key_bits(c, cost.sized()).map(|k| format!("--key-size={k}")),
            num(seg, "sector_size")
                .or(sector)
                .map(|n| format!("--sector-size={n}")),
            num(seg, "offset")
                .or(offset)
                .map(|o| format!("--offset={}", o / 512)),
        ]
        .into_iter()
        .flatten()
        .collect();
        options.extend(cost_options);
        // (With no metadata read, a size cryptsetup makes no header of would
        // only fail luksFormat, after the wipe.)
        let header_size = num(c, "header_size")
            .filter(|&h| is_read || crate::load::luksunread::header_size_ok(h));
        options.extend(
            [
                // Unread, the source's PBKDF isn't known: GRUB before 2.14
                // opens a LUKS2 container by a PBKDF2 keyslot only, never by
                // cryptsetup's default, argon2id.
                pbkdf2(!is_read && ct.grub),
                header_size.map(|h| format!("--luks2-metadata-size={h}")),
                num(c, "keyslots_size").map(|k| format!("--luks2-keyslots-size={k}")),
                s(c, "subsystem").map(|x| format!("--subsystem={x}")),
                s(c, "label").map(|l| format!("--label={l}")),
            ]
            .into_iter()
            .flatten(),
        );
        Some(options)
    }

    /// The cost that the new passphrase's keyslot of the LUKS2 container CT
    /// gets: of the first source keyslot no token names.
    /// - A token's (systemd-cryptenroll's TPM2, FIDO2 or recovery key: Aeon's
    ///   two) has its minimal PBKDF (PBKDF2, 1000 iterations), meant for a
    ///   high-entropy key, which on a typed passphrase would cost an attacker
    ///   nothing; with no other, cryptsetup's own (benchmarked) instead.
    ///   deepin's usec-full-crypt token marks its typed passphrase's slot, so
    ///   that slot's is copied, before any other's (the user's decision,
    ///   2026-12-14).
    /// - A keyslot the dump found a key file opening (`content.key_files`)
    ///   isn't the passphrase's: left out of the choice while another is left
    ///   (load/lukskeys.rs).  So too crypttab's key file's, where it is the
    ///   first (`past_key_file`).
    /// - When GRUB reads /boot through it, GRUB's cryptomount asks for the
    ///   passphrase first, and GRUB before 2.14 opens PBKDF2 keyslots only:
    ///   the keyslot is PBKDF2 always, at the cost
    ///   `luks_grub_passphrase_keyslot` copies (crypto-3, the user's decision,
    ///   2026-12-21), or benchmarked here where the dump leaves that in doubt,
    ///   and a note says why.
    fn luks2_cost(&self, ct: &Container<'_>) -> Cost {
        // autorewritten
        let pin = self.crypttab_key_file_slot(&ct.open_as, ct.c);
        let dmcrypt = self.dmcrypt_key(&ct.name, &ct.open_as, ct.uuid);
        let view = self.passphrase_cost_view(
            &ct.name,
            ct.c,
            pin.filter(|_| ct.grub),
            dmcrypt.map(|(n, _)| n),
        );
        let past = self
            .tab_file_slot(ct, pin)
            .and_then(|(n, _)| Self::past_key_file(&view, n, ct.grub));
        // DECISION(luks-passphrase-cost): a new passphrase's keyslot costs what the source's
        // did, and is PBKDF2 where GRUB opens it. Alternative: let cryptsetup measure this PC.
        // User, 2026-12-21.
        if !ct.grub {
            return Cost {
                keyslot: luks_passphrase_keyslot(past.as_ref().unwrap_or(&view)),
                view,
                argon2: None,
                doubt: None,
            };
        }
        let argon2 = self.grub_opens_argon2();
        let chosen = match &past {
            Some(past) => luks_grub_keyslot_past_key_file(past, argon2.as_deref()),
            None => luks_grub_passphrase_keyslot(ct.c, &view, argon2.as_deref()),
        };
        let (keyslot, doubt) = match chosen {
            Ok(keyslot) => (keyslot, None),
            Err(doubt) => (Value::Null, Some(doubt)),
        };
        Cost {
            view,
            argon2,
            keyslot,
            doubt,
        }
    }

    /// The refusal of the LUKS2 container CT where luksFormat would refuse to
    /// make it, its key's size SIZED's (`Cost::sized`).
    fn luks2_refusal(&self, ct: &Container<'_>, sized: &Value) -> Option<Problem> {
        // autorewritten
        let (n, dev) = (self.luks_called(&ct.under), &ct.dev);
        if let Some((bits, max, cipher)) = opal_key_too_big(ct.c, sized) {
            let text = format!(
                "{n}: its LUKS2 container is encrypted by {cipher} and by the drive itself (OPAL: a hw-opal-crypt segment), and its recorded key, {bits} bits, is both keys together, more than the {max} that cipher takes: cryptsetup luksFormat would refuse to make it anew on {dev} (it would after the disk is wiped), and luksHeaderRestore a header the dump kept: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"
            );
            return Some(
                Problem::new(ProblemCode::OpalKeySize, text)
                    .with("dev", n.as_str())
                    .with("key_bits", bits),
            );
        }
        let why = inline_integrity_refused(ct.c, sized)?;
        let text = format!(
            "{n}: its LUKS2 container has inline integrity (the requirement inline-hw-tags: a tag for each sector in the drive's own metadata), which load doesn't set up, and {why}: cryptsetup luksFormat would refuse to make it anew on {dev} without integrity (it would after the disk is wiped): on the source, copy its files elsewhere, make the container anew without integrity (cryptsetup luksFormat without --integrity) and put them back, then dump and back up again"
        );
        Some(Problem::new(ProblemCode::LuksInlineIntegrity, text).with("dev", n.as_str()))
    }

    /// The note that CT, with inline integrity that luksFormat can leave out
    /// (its key is all the cipher's), is made without it.
    fn integrity_dropped_note(&mut self, ct: &Container<'_>) {
        let n = self.luks_called(&ct.under);
        let by = s(ct.segment(), "integrity").map_or(String::new(), |i| format!("{i}, "));
        let text = format!(
            "{n}: the source's LUKS2 container has inline integrity ({by}the requirement inline-hw-tags: a tag for each sector in the drive's own metadata) and comes back without it: load doesn't set integrity up (it makes the container without luksFormat's --integrity). It is still encrypted, but data changed on the disk, by a fault or by someone, is no longer noticed when it is read"
        );
        self.coded_note(Note::new(NoteCode::LuksIntegrityDropped, text).with("dev", n.as_str()));
    }

    /// luksFormat's `--uuid`, the source's; one it would refuse is a problem.
    fn luks_uuid_option(&mut self, ct: &Container<'_>) -> Option<String> {
        // autorewritten
        // Raw text from the source's header: cryptsetup checks a UUID when it
        // writes one, not when it opens the container.
        let u = ct.uuid?;
        if crate::stick::is_uuid(u) {
            return Some(format!("--uuid={u}"));
        }
        let n = self.luks_called(&ct.under);
        let source = if ct.version == "1" {
            "give the container a valid one (cryptsetup luksUUID --uuid), name that in crypttab and the boot configuration and remake the initramfs, then dump and back up again".to_string()
        } else {
            format!(
                "dump with --keep-luks-header {n} (its own header is then written back as it is) and back up again"
            )
        };
        let text = format!(
            "{n}: the dump gives its LUKS container the UUID {u:?}, which isn't one (8-4-4-4-12 hex digits): cryptsetup luksFormat would refuse it on {}, after the disk is wiped: on the source, {source}; without the source, load a copy of the layout with a valid UUID in its place: the restored crypttab and boot files still name the old one then, and need mending by hand",
            ct.dev
        );
        self.coded(Problem::new(ProblemCode::LayoutInconsistent, text).with("dev", n.as_str()));
        None
    }

    /// The keys container CT gets.
    fn luks_keys(&mut self, ct: &Container<'_>) -> Keys {
        // autorewritten
        let open_as = &ct.open_as;
        let tabbed = ct
            .tab
            .and_then(|e| s(e, "key_file"))
            .filter(|k| !matches!(k.as_str(), "none" | "-" | ""));
        let link = ct
            .tab
            .and_then(|e| key_file_link_refusal(e, tabbed.as_deref()?));
        let group = self.key_group(open_as, ct.uuid);
        let mut keys = Keys {
            keyctl: group != *open_as || ct.tab.is_some_and(|e| Self::keyctl_key(e).is_some()),
            tabbed,
            link,
            group,
            given: self.opts.key_file(open_as).map(str::to_string),
            temp: temp_key_name(open_as).map(|t| format!("{RUN_DIR}/keys/{t}")),
            cryptodisk: false,
            untabbed: None,
            keyslots_said: false,
        };
        keys.cryptodisk = ct.grub && !keys.keyctl && keys.is_restorable() && keys.temp.is_some();
        if keys.tabbed.is_none() {
            self.untabbed_keys(ct, &mut keys);
        } else {
            self.lost_passphrase_note(ct, &mut keys);
        }
        keys
    }

    /// Finds the key file of KEYS (container CT's) that crypttab doesn't
    /// name, and notes those whose keyslots don't come back.
    fn untabbed_keys(&mut self, ct: &Container<'_>, keys: &mut Keys) {
        // autorewritten
        let (name, open_as) = (&ct.name, &ct.open_as);
        if !keys.keyctl && keys.temp.is_some() {
            match self.untabbed_key(name, open_as) {
                Some(Untabbed::Add(key)) => keys.untabbed = Some(key),
                Some(Untabbed::Note(n)) => self.notes.push(n),
                None => {}
            }
            let added = keys.untabbed.as_ref().map(|u| u.path.as_str());
            let notes = self.recorded_key_notes(name, open_as, added);
            self.notes.extend(notes);
        } else if self.has_recorded_key_files(name) {
            // Said, not skipped silently.
            self.notes.push(format!(
                "{open_as}: the dump found a key file opening it (content.key_files), but {}: no keyslot of it is added",
                if keys.keyctl {
                    "its passphrase is a key group's (crypttab's keyscript)"
                } else {
                    "its name is one bko-holt can't keep a temporary key under"
                }
            ));
        }
        // A dracut dump with no record of its key file, on the systems that
        // would get its keyslot back.
        if !keys.keyctl && keys.untabbed.is_none() {
            if let Some(n) = self.dracut_key_unrecorded_note(name, open_as, ct.uuid) {
                self.notes.push(n);
                keys.keyslots_said = true;
            }
        }
    }

    /// The file with container CT's crypttab line: `OpenRC`'s dmcrypt has its
    /// own.
    fn tab_called(&self, ct: &Container<'_>) -> &'static str {
        match self.layout.dmcrypt_entry(&ct.open_as, ct.uuid) {
            Some(_) => "/etc/conf.d/dmcrypt",
            None => "crypttab",
        }
    }

    /// The note that the restored key file of KEYS is the one keyslot that
    /// container CT gets: it is made with the temporary key, which the boot
    /// stage swaps for it.  The source's header had more (the install's
    /// passphrase beside the key file, the usual way): said, with the way to
    /// keep one (crypto-2).
    fn lost_passphrase_note(&mut self, ct: &Container<'_>, keys: &mut Keys) {
        // autorewritten
        if keys.unlock() != "temporary" || keys.given.is_some() {
            return;
        }
        let Some(n) = self.source_open_keyslots(&ct.name).filter(|&n| n >= 2) else {
            return;
        };
        let (open_as, dev) = (&ct.open_as, &ct.dev);
        let tab = self.tab_called(ct);
        self.notes.push(format!(
            "{open_as}: the source's LUKS header had {n} keyslots a passphrase or key file opens, but only {tab}'s key file {} gets one again (the boot stage adds it, then removes the temporary key {dev} is made with): any other way in, such as a passphrase typed when the key file isn't at hand, doesn't come back; to keep a passphrase beside the key file, give it with --key-file {open_as}=FILE",
            keys.tab_file()
        ));
        keys.keyslots_said = true;
    }

    /// Asks for the KEYS of container CT that the user gives: the plan's
    /// `keys`, and a problem for each that --json, under which nothing
    /// prompts, lacks (holt-json.md, "What differs under --json" 3).
    fn ask_for_keys(&mut self, ct: &Container<'_>, keys: &Keys) {
        // autorewritten
        let open_as = &ct.open_as;
        let given = keys.given.is_some();
        self.key_asks.push(KeyAsk {
            kind: "luks",
            group: keys.group.clone(),
            names: vec![open_as.clone()],
            devices: vec![ct.under.clone()],
            provides: vec![ct.name.clone()],
            unlock: keys.unlock(),
            given,
            min_bytes: 1,
            max_bytes: 512,
        });
        // (A keyctl name in crypttab's key field asks for --key-file already,
        // key_file_unrestorable.)
        let needed = if keys.tabbed.is_none() {
            Some(format!(
                "{open_as}: give its new passphrase with --key-file {open_as}=FILE"
            ))
        } else if keys.cryptodisk {
            Some(format!(
                "{open_as}: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {} can be read: give its new passphrase with --key-file {open_as}=FILE",
                keys.tab_file()
            ))
        } else {
            None
        };
        if let Some(text) = needed.filter(|_| self.opts.json && !given) {
            self.coded(
                Problem::new(ProblemCode::KeyNeeded, text)
                    .with("name", open_as)
                    .with("group", &keys.group)
                    .with("kind", "luks"),
            );
        }
        if let Some(why) = keys.link.as_ref().filter(|_| given) {
            self.notes.push(format!(
                "{open_as}: crypttab's key file {why}: the restore can't add a keyslot of it, so none is added; {open_as} opens with --key-file's key"
            ));
        }
    }

    /// The file of the key that luksFormat gives container CT, of its KEYS:
    /// - --key-file's;
    /// - else a temporary random one, where the source unlocked it with a key
    ///   file of its own, which the boot stage puts in its place once it's in
    ///   the restored tree (`restored_key_files`);
    /// - else None: cryptsetup asks for a new passphrase.  So too where
    ///   crypttab's key is one the restore doesn't bring back (on another
    ///   device, or not a path in the restored tree), a problem: the temporary
    ///   key would be the container's only one, lost when the rescue system
    ///   stops.
    fn luks_key(&mut self, ct: &Container<'_>, keys: &Keys, out: &mut Vec<Cmd>) -> Option<String> {
        // autorewritten
        let open_as = &ct.open_as;
        if keys.given.is_some() {
            return keys.given.clone();
        }
        let why = if let Some(k) = &keys.tabbed {
            let refusal = if !restorable_key_file(k) {
                Some(needs_key_file(open_as, k))
            } else if let Some(link) = &keys.link {
                Some(needs_key_file_link(open_as, k, link))
            } else if keys.temp.is_none() {
                let text = format!(
                    "{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE"
                );
                Some(Problem::new(ProblemCode::KeyNameUnusable, text).with("name", open_as))
            } else {
                None
            };
            if let Some(refusal) = refusal {
                self.problem_once_coded(refusal);
                return None;
            }
            format!(
                "{open_as} unlocks with the key file {k} on the restored system; until that's restored, a temporary key"
            )
        } else {
            let u = keys.untabbed.as_ref()?;
            let k = &u.path;
            if !u.hook {
                format!(
                    "{open_as}: the key file {k} ({}) gets its key slot back once it's restored; until then a temporary key, and a new passphrase beside it",
                    u.origin()
                )
            } else if self.hook_by_dracut() {
                format!(
                    "{open_as}: the source had a keyslot of the key file {k}, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it"
                )
            } else {
                format!(
                    "{open_as}: mkinitcpio's encrypt hook unlocks it with the key file {k} (FILES=) on the restored system; until that's restored, a temporary key, and a new passphrase beside it"
                )
            }
        };
        let temp = keys.temp.clone()?;
        out.extend(random_key(&temp, 64, why));
        Some(temp)
    }

    /// Keeps container CT for `lost_keyslot_notes`, once the boot stage has
    /// said which key files it adds.  Not where the keyslots aren't known
    /// (unread), nor where this is refused anyway: a key load can't bring back
    /// and no --key-file (`HAS_KEY`: luksFormat is given one), or a container
    /// its system opens by sealed keys.
    fn note_made_anew(&mut self, ct: &Container<'_>, keys: &Keys, has_key: bool) {
        // autorewritten
        let is_refused = !has_key && keys.tabbed.is_some();
        if ct.unread.is_some()
            || keys.keyslots_said
            || is_refused
            || crate::load::luksunread::sealed_system(&self.layout.v, &ct.under).is_some()
        {
            return;
        }
        let given = keys.given.is_some();
        let passphrase = if given {
            Some("--key-file's key")
        } else {
            (keys.tabbed.is_none() || keys.cryptodisk).then_some("the new passphrase")
        };
        self.luks_anew.push(MadeAnew {
            name: ct.name.clone(),
            open_as: ct.open_as.clone(),
            called: self.luks_called(&ct.under),
            passphrase,
            grub: ct.grub,
            link_said: given && keys.link.is_some(),
            tabbed: keys.tabbed.is_some(),
            slot: keys.untabbed.as_ref().and_then(|u| u.slot),
        });
    }

    /// The keyslots of container CT's KEYS (`HAS_KEY`: luksFormat is given one),
    /// out of the way of the restored key file's.
    ///
    /// crypttab's key-slot=N (crypto-5): cryptsetup tries keyslot N alone at
    /// boot, so crypttab's key is made in it.  The restored key file's is added
    /// in boot (`restored_key_files`, luksAddKey's --key-slot, which names the
    /// new key's keyslot when there is no --new-key-slot: cryptsetup before
    /// 2.5 has none): luksFormat's key (the temporary one, or --key-file's)
    /// and a new passphrase take other keyslots, so N is free for it.  Else
    /// the passphrase crypttab asks for is luksFormat's (typed, or
    /// --key-file's), or with a key file beside it that crypttab doesn't name
    /// (mkinitcpio's encrypt hook's) the new one asked for beside the
    /// temporary key.
    fn luks_slots(&mut self, ct: &Container<'_>, keys: &Keys, has_key: bool) -> Slots {
        // autorewritten
        let (open_as, tab) = (&ct.open_as, self.tab_called(ct));
        let mut slots = self.slots_around_key_file(ct, keys, has_key);
        let n = match ct.tab.map(|e| crypttab_key_slot(e, ct.version)) {
            Some(Ok(Some(n))) => n,
            Some(Err(v)) => {
                self.notes.push(format!(
                    "{open_as}: {tab}'s key-slot={v} isn't a keyslot a LUKS{} header has: left as it is, and keys take the keyslots cryptsetup gives them",
                    ct.version
                ));
                return slots;
            }
            _ => return slots,
        };
        // A key file the dump found in a keyslot crypttab doesn't name keeps
        // it.  Should key-slot= name that same keyslot (which the source's key
        // file held, so the passphrase never opened it there), the dump's
        // keyslots stand.
        let recorded = keys.untabbed.as_ref().filter(|u| u.recorded);
        let recorded_slot = recorded.and_then(|u| u.slot);
        if let Some(u) = recorded.filter(|u| u.slot == Some(n)) {
            self.notes.push(format!(
                "{open_as}: {tab}'s key-slot={n} names the keyslot the dump found {} opening: the key file goes back in it, and the other keys take the keyslots they'd take without key-slot=",
                u.path
            ));
            return slots;
        }
        let given = keys.given.is_some();
        let mut others = other_keyslots(n).filter(|&i| Some(i) != recorded_slot);
        if keys.is_restorable() && (given || keys.temp.is_some()) {
            slots.format = others.next();
            slots.ask = others.next();
            slots.said = format!(
                "; keyslot {n} is left for the restored key file {}, as {tab}'s key-slot={n} asks",
                keys.tab_file()
            );
        } else if keys.untabbed.is_some() && !given {
            slots.format = others.next();
            slots.ask = Some(n);
        } else {
            slots.format = Some(n);
            slots.said = format!(", in keyslot {n}, as {tab}'s key-slot={n} asks");
        }
        slots
    }

    /// The keyslots of container CT's KEYS where the dump found its key file's
    /// slot, crypttab's or another: the key file goes back in it, and the
    /// other keys keep out of it (`slots_around`).  Where it found the key
    /// file, but the dump's cryptsetup didn't say its slot, the temporary key
    /// is out of the way still, so the passphrase and the key file take the
    /// lowest slots, as they did there.
    fn slots_around_key_file(&self, ct: &Container<'_>, keys: &Keys, has_key: bool) -> Slots {
        // autorewritten
        let given = keys.given.is_some();
        // (Found, and then its slot, where known.)
        let found: Option<Option<u64>> = match (&keys.untabbed, &keys.tabbed) {
            (Some(u), _) => u.recorded.then_some(u.slot),
            (None, Some(k)) if keys.is_restorable() => self
                .tabbed_key(&ct.name, k, None, given)
                .and_then(|(slot, _)| slot)
                .map(Some),
            _ => None,
        };
        let Some(slot) = found.filter(|_| has_key) else {
            return Slots::default();
        };
        let max = crate::lukskeys::slots_of(ct.version);
        let (format, ask) = crate::load::lukskeys::slots_around(slot, max, given);
        Slots {
            format,
            ask,
            said: String::new(),
        }
    }

    /// The new passphrase's keyslot (SLOT) of container CT, beside a key
    /// file's of KEYS, at the cost luksFormat gave the temporary key's
    /// (FORMAT: its options; the source's first keyslot's): cryptsetup asks
    /// for it on the terminal, twice.  The temporary key KEY opens the
    /// container until boot replaces it with the restored key file.
    fn add_passphrase(
        &self,
        ct: &Container<'_>,
        keys: &Keys,
        key: &str,
        slot: Option<u64>,
        format: &[String],
    ) -> Cmd {
        // autorewritten
        let mut argv = vec![
            "cryptsetup".to_string(),
            "luksAddKey".into(),
            format!("--key-file={key}"),
        ];
        argv.extend(slot.map(|n| format!("--key-slot={n}")));
        let is_cost = |o: &&String| {
            o.starts_with("--pbkdf") || (ct.version != "1" && o.starts_with("--hash="))
        };
        argv.extend(format.iter().filter(is_cost).cloned());
        argv.push(ct.dev.clone());
        let reason = match &keys.untabbed {
            Some(u) if !u.hook => format!(
                "crypttab gives it no key file, and {} ({}) has a key slot of its own",
                u.path,
                u.origin()
            ),
            Some(u) if self.hook_by_dracut() => format!(
                "crypttab gives it no key file, and dracut's install_items carries {}, whose keyslot the source had",
                u.path
            ),
            Some(u) => format!(
                "crypttab gives it no key file, and mkinitcpio's encrypt hook opens it with {} (FILES=)",
                u.path
            ),
            None => format!(
                "GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {} can be read",
                keys.tab_file()
            ),
        };
        Cmd::new(&argv).why(format!(
            "{}: {reason}: asks for the new passphrase, a keyslot beside the key file's, as the source had",
            ct.open_as
        ))
    }
}

/// Where GRUB asks for the new passphrase of the LUKS2 container CT, or every
/// source keyslot is a token's: what its COST (OPTIONS, luksFormat's) comes to.
fn pbkdf_note(ct: &Container<'_>, cost: &Cost, options: &[String]) -> Option<String> {
    // autorewritten
    let dev = &ct.dev;
    // (Unread, the keyslots aren't known: PBKDF2 alone, with no note here.)
    if let Some(doubt) = cost.doubt.as_ref().filter(|_| ct.unread.is_none()) {
        let why = doubt.why.join("; and ");
        let hash = options.iter().find_map(|o| o.strip_prefix("--hash="));
        let hash = hash.map_or(String::new(), |h| format!(" with {h}"));
        return Some(format!(
            "LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and {why}: the new passphrase's keyslot gets PBKDF2{hash}, which GRUB opens, with cryptsetup's iterations benchmarked here, not the source's (GRUB may take longer to open it than the source's did, and on a machine slower than the source there may be fewer of them than the source had)"
        ));
    }
    // (The commands stay: only a note.)
    let iterations = num(&cost.keyslot, "kdf_iterations");
    if let (Some(grub), Some(n)) = (
        &cost.argon2,
        iterations.filter(|&n| n < WEAK_PASSPHRASE_ITERATIONS),
    ) {
        let key_files = grub_passphrase_keyslots(ct.c, &cost.view).1;
        let argon2 = keyslots_of(&key_files, "argon2");
        if !argon2.is_empty() {
            let k = keyslots_called(std::slice::from_ref(&cost.keyslot));
            return Some(format!(
                "LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and the new passphrase's keyslot gets the cost of the source's {k}, {n} iterations of PBKDF2, which is little for a typed passphrase (cryptsetup's own benchmark gives far more than {WEAK_PASSPHRASE_ITERATIONS}) and may not be what the source's had: {} (argon2), {KEY_FILES}, may be the one it opened: the source's GRUB ({grub}) may open argon2 ones too (2.14 and later do), and the key file may hold the typed passphrase itself. If {k} wasn't the passphrase's, have cryptsetup benchmark the new one's iterations once the system is restored (cryptsetup luksConvertKey --pbkdf=pbkdf2, with the passphrase)",
                keyslots_called(&argon2)
            ));
        }
    }
    if cost.keyslot.is_null() && !ct.c.arr_at(&["keyslots"]).is_empty() {
        return Some(format!(
            "LUKS2 on {dev}: every keyslot of the source is a token's (systemd-tpm2, systemd-recovery and the like: high-entropy keys with systemd-cryptenroll's minimal PBKDF), so the new passphrase's keyslot gets cryptsetup's default PBKDF, benchmarked here, not their cost"
        ));
    }
    None
}

/// The steps that give the LUKS1 header on DEV the source's volume key digest
/// ITERATIONS, with its volume key in the file PATH, which they remove.
fn luks1_digest(dev: &str, path: &str, iterations: u64) -> [Cmd; 2] {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    [
        Cmd::new(&[exe.as_str(), "luks1-digest", dev, path, &iterations.to_string()]).why(format!("LUKS1 on {dev}: the volume key digest with the source's {iterations} iterations (luksFormat's own count is 1000)")),
        Cmd::new(&["rm", "-f", path]),
    ]
}

/// Opens container CT, just made, with KEY.  PERSISTENT: the options for the
/// source's persistent flags, into the new header (one write) and onto this
/// mapping too (allow-discards: the restore's own writes may discard through
/// it).
fn luks_open(ct: &Container<'_>, key: Option<&str>, persistent: Vec<String>, out: &mut Vec<Cmd>) {
    // autorewritten
    let (dev, open_as) = (&ct.dev, &ct.open_as);
    let has_flags = !persistent.is_empty();
    let mut argv = vec!["cryptsetup".to_string(), "open".into()];
    argv.extend(key.map(|k| format!("--key-file={k}")));
    argv.extend(persistent);
    argv.extend([dev.clone(), open_as.clone()]);
    let open = Cmd::new(&argv);
    if !has_flags {
        out.push(open);
        return;
    }
    let flags = ct.c.arr_at(&["config_flags"]).iter();
    let flags: Vec<&str> = flags.filter_map(Value::as_str).collect();
    out.push(open.why(format!(
        "LUKS2 on {dev}: opened as {open_as}, and its header given the source's persistent flags ({}), as the source's header had them",
        flags.join(", ")
    )));
    // cryptsetup's open exits 0 when it can't write the flags ("Device
    // activated but cannot make flags persistent.") and writes only those the
    // kernel reports active: the header is read back, its config.flags held
    // to exactly the source's (readback.rs, `luks2_flags`).  Only after a
    // flagged open: a flagless or LUKS1 source's steps are as they were.
    let want = ct.c.get("config_flags").unwrap_or(&Value::Null);
    let want = crate::load::readback::luks2_flags_want(want);
    out.push(Cmd::read_back(dev, &want).why(format!(
        "LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent"
    )));
}

/// Containers whose header's metadata the dump couldn't read.
impl Builder<'_> {
    /// The LUKS2 container CT that load makes anew, whose header metadata the
    /// dump couldn't read (ERR, `luksunread::unread`): a problem (the user's
    /// decision, 2026-12-22), or with --accept-luks-defaults a note of what
    /// isn't kept.  That needs where its data starts and its sector size,
    /// returned: without them what was in it can't be shown to fit, so the
    /// flag is no help and the problem stays.  Nor is it any for a container
    /// its system opens with sealed keys (`luksunread::sealed_system`).
    fn luks_defaults(&mut self, ct: &Container<'_>, err: &str) -> Option<(u64, u64)> {
        // autorewritten
        let (under, dev) = (&ct.under, &ct.dev);
        let n = self.luks_called(under);
        self.luks_unread.push((n.clone(), under.clone()));
        // The layout has them already (`luksunread::completed`), and a fit
        // moved the sizes with them; else they are worked out here.
        let seg = ct.segment();
        let geometry = match (num(seg, "offset"), num(seg, "sector_size")) {
            (Some(offset), Some(sector)) => Ok((offset, sector)),
            _ => crate::load::luksunread::geometry(&self.layout.v, under),
        };
        let kept_unread = ct.c.get_str(crate::load::luksunread::KEPT_UNREAD);
        let kept = kept_unread
            .map(|e| format!("; the dump kept its header, but that can't be read either ({e}), so the old contents its volume key would bring back can't be cleared: it isn't written back"))
            .unwrap_or_default();
        let sealed = crate::load::luksunread::sealed_system(&self.layout.v, under);
        let cannot = match (sealed, &geometry) {
            (Some(os), _) => Some(format!(
                "one made anew on {dev} would have a new volume key, which neither the TPM-sealed keys nor the recovery key of {os} open, so --accept-luks-defaults can't make it"
            )),
            (None, Err(why)) => Some(format!(
                "nor can its data offset and sector size be worked out ({why}), so what was in it can't be shown to fit in one made anew on {dev}, and --accept-luks-defaults can't make it"
            )),
            (None, Ok(_)) => None,
        };
        let geometry = geometry.ok();
        let accept = cannot.is_none();
        // DECISION(unread-luks-header): a LUKS2 container whose metadata the dump couldn't read is
        // refused until --accept-luks-defaults. Alternative: make it with cryptsetup's defaults,
        // with a note. User, 2026-12-22.
        let accepted = &self.opts.accept_luks_defaults;
        let is_accepted = accepted.contains(&n) || accepted.contains(under);
        if let Some(geometry) = geometry.filter(|_| accept && is_accepted) {
            self.defaults_note(ct, &n, err, &kept, geometry);
            return Some(geometry);
        }
        let advice = if kept_unread.is_some() {
            // Keeping it again would keep it as it is.
            "put a good backup of that header back on the source (cryptsetup luksHeaderRestore), or make the container anew there, then dump and back up again: kept as it is now, it can't be read then either".to_string()
        } else {
            format!(
                "check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header {n} its own header is written back) and back up again"
            )
        };
        let what_then = match cannot {
            Some(cannot) => format!("{cannot}; {advice}"),
            None => format!(
                "load would make it anew on {dev} with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); {advice}, or give --accept-luks-defaults {n} to restore with cryptsetup's defaults"
            ),
        };
        let text = format!(
            "{n}: the dump couldn't read its LUKS2 header's metadata ({err}), so what it was made with isn't known: its {LUKS2_UNREAD_LOST}{kept}; {what_then}"
        );
        self.coded(
            Problem::new(ProblemCode::LuksUnread, text)
                .with("dev", n.as_str())
                .with("json_error", err)
                .with("accept", accept),
        );
        geometry
    }

    /// `luks_defaults`' note of what container CT, called N, loses when it is
    /// made with cryptsetup's defaults; KEPT: what of a kept header.
    fn defaults_note(
        &mut self,
        ct: &Container<'_>,
        n: &str,
        err: &str,
        kept: &str,
        (offset, sector): (u64, u64),
    ) {
        // autorewritten
        let size = num(ct.c, "header_size")
            .filter(|&h| !crate::load::luksunread::header_size_ok(h))
            .map(|h| {
                format!(", nor its header's size (recorded as {h}, which cryptsetup makes none of)")
            })
            .unwrap_or_default();
        let grub = if ct.grub {
            "; its passphrase's keyslot is PBKDF2, not cryptsetup's default argon2id: GRUB reads /boot from it, and GRUB before 2.14 opens no other"
        } else {
            ""
        };
        // systemd's crypttab options that unlock with a token.
        let is_token = |o: &&str| {
            ["tpm2-device=", "fido2-device=", "pkcs11-uri="]
                .iter()
                .any(|k| o.starts_with(k))
        };
        let options = ct.tab.map(crypttab_options).unwrap_or_default();
        let tokens: Vec<&str> = options.into_iter().filter(is_token).collect();
        let tab = if tokens.is_empty() {
            String::new()
        } else {
            format!(
                "; crypttab's {} finds no token on it until then",
                tokens.join(", ")
            )
        };
        let text = format!(
            "--accept-luks-defaults: {n} ({}): the dump couldn't read its LUKS2 header's metadata ({err}), so it is made with cryptsetup's defaults: the source's {LUKS2_UNREAD_LOST} aren't kept{size}{kept}; its data offset ({offset} bytes) and sector size ({sector}) are worked out from the opened container's{grub}; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis){tab}",
            ct.dev
        );
        self.coded_note(Note::new(NoteCode::LuksDefaults, text).with("dev", n));
    }

    /// A problem for each --accept-luks-defaults that answers nothing: no
    /// container of `luks_unread`, by either name.
    pub(super) fn luks_defaults_unknown(&mut self) {
        // autorewritten
        for given in &self.opts.accept_luks_defaults {
            if self
                .luks_unread
                .iter()
                .any(|(n, under)| n == given || under == given)
            {
                continue;
            }
            let names: Vec<&str> = self.luks_unread.iter().map(|(n, _)| n.as_str()).collect();
            let those = if names.is_empty() {
                "this layout has none".to_string()
            } else {
                format!("those are {}", names.join(", "))
            };
            self.problems.push(format!(
                "--accept-luks-defaults {given}: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; {those}"
            ));
        }
    }
}

/// Containers whose header the dump kept.
impl Builder<'_> {
    /// `keep_header` (docs/design/ubuntu-core.md, Decision 2): the LUKS2
    /// header H of container CT that the dump kept, written back with
    /// luksHeaderRestore and opened with --key-file (by the container's name,
    /// its LUKS label or the device): the source's volume key, keyslots and
    /// tokens, so whatever opened it there (a TPM-sealed key, a recovery key)
    /// opens it here.  No luksFormat, no luksAddKey, no token change.
    fn luks_keep_header(&mut self, ct: &Container<'_>, h: &Value, out: &mut Vec<Cmd>) {
        // autorewritten
        let (under, dev, open_as) = (&ct.under, &ct.dev, &ct.open_as);
        if ct.c.get_str("version") != Some("2") {
            self.problems.push(format!("{under}: the dump kept its LUKS header, which is LUKS{}: load keeps LUKS2 headers only", ct.c.get_str("version").unwrap_or("?")));
            return;
        }
        if self.opts.new_uuids {
            self.problems.push(format!("{under}: --new-uuids, and the dump kept its LUKS2 header, which carries the source's UUID"));
        }
        let file = crate::luksheader::path_at_load(
            self.opts.luks_header_dir.as_deref(),
            &self.opts.layout,
            h.get_str("file").unwrap_or_default(),
        );
        let bad_file = crate::luksheader::check_file(&file, h);
        if let Some(e) = &bad_file {
            self.problems.push(format!("{under}: the LUKS2 header the dump kept: {e} (dump wrote it to {}; give its directory with --luks-header-dir, where `bko-holt luks-headers` fetches it from the backup)", h.get_str("written_to").unwrap_or_default()));
        }
        self.problems.extend(self.kept_segment_problem(ct));
        self.kept_requirements(ct);
        // Metadata the dump couldn't read is read from that file
        // (luksunread.rs): without it, its problem alone is said.
        let wipe = if bad_file.is_some() && ct.unread.is_some() {
            self.luks_unread
                .push((self.luks_called(under), under.clone()));
            vec![]
        } else {
            self.kept_wipe(&ct.name, under, dev, ct.c)
        };
        let Some(key) = self.kept_header_key(ct) else {
            return;
        };
        if !wipe.is_empty() {
            self.kept.push(crate::load::keptwipe::KeptWipe {
                under: under.clone(),
                dev: dev.clone(),
                disks: self.disks_under(under),
            });
        }
        out.extend(wipe);
        out.push(restore_header(ct, h, &file));
        let key_file = format!("--key-file={key}");
        out.push(Cmd::new(&["cryptsetup", "open", &key_file, dev, open_as]));
        self.luks_opened(ct, Some(&key));
    }

    /// The problem where the data segment of CT's kept header doesn't fit the
    /// partition it's restored to: one of a fixed size must fit whole; a
    /// `dynamic` one (Ubuntu Core's) takes what follows its offset, so only
    /// that is checked.
    fn kept_segment_problem(&self, ct: &Container<'_>) -> Option<String> {
        // autorewritten
        let (under, seg) = (&ct.under, ct.segment());
        let have = num(self.layout.device(under)?, "size_bytes")?;
        let offset = num(seg, "offset").unwrap_or(0);
        match num(seg, "size").map(|size| offset.saturating_add(size)) {
            Some(needs) if have < needs => Some(format!(
                "{under}: its kept LUKS2 header's data segment needs {needs} bytes, and the partition here has {have}"
            )),
            None if have <= offset => Some(format!(
                "{under}: its kept LUKS2 header's data segment starts at {offset} bytes, past the partition here ({have} bytes)"
            )),
            _ => None,
        }
    }

    /// What the kept LUKS2 header of CT requires of the cryptsetup that
    /// restores it (config.requirements): luksHeaderRestore refuses one it
    /// can't meet, after the wipe.  `offline-reencrypt` and `opal` every
    /// version refuses (`LUKS2_hdr_restore`: tried on 2.7.5, read in 2.8.4 and
    /// later): a problem.  `online-reencrypt-v2` they restore (a real one's
    /// tried on 2.7.5).  Another depends on the version (2.7.5 refuses
    /// `inline-hw-tags`, 2.8.4 takes it; one of a later cryptsetup's): a note.
    fn kept_requirements(&mut self, ct: &Container<'_>) {
        // autorewritten
        let n = self.luks_called(&ct.under);
        let (never, perhaps) = kept_header_requirements(ct.c);
        if !never.is_empty() {
            let has = |r: &str| never.iter().any(|x| x == r);
            let finish = if has("offline-reencrypt") {
                ": finish the reencryption on the source (cryptsetup reencrypt), then dump and back up again"
            } else {
                ""
            };
            let anew = if has("opal") { self.opal_steps(ct) } else { "" };
            let text = format!(
                "{n}: its kept LUKS2 header has the requirement {}, and cryptsetup luksHeaderRestore refuses such a header (it would after the disk is wiped), so it can't be written back{finish}{anew}",
                never.join(", ")
            );
            self.coded(
                Problem::new(ProblemCode::KeptHeaderRequirement, text)
                    .with("dev", n.as_str())
                    .with("requirements", never),
            );
        } else if !perhaps.is_empty() {
            let text = format!(
                "{n}: its kept LUKS2 header has the requirement {}, which not every cryptsetup restores (luksHeaderRestore refuses what it doesn't know, after the disk is wiped; 2.7.5 refuses inline-hw-tags): be sure the one here is no older than the source's (cryptsetup --version)",
                perhaps.join(", ")
            );
            self.coded_note(
                Note::new(NoteCode::KeptHeaderRequirement, text)
                    .with("dev", n.as_str())
                    .with("requirements", perhaps),
            );
        }
    }

    /// What to do about CT's kept header with the requirement `opal`.  Without
    /// it `luks` makes a software-encrypted container of it, but for a
    /// hw-opal-crypt one whose key luksFormat refuses (`opal_key_too_big`).
    fn opal_steps(&self, ct: &Container<'_>) -> &'static str {
        // autorewritten
        let is_made = match ct.segment().get_str("type") {
            Some("hw-opal") => true,
            Some("hw-opal-crypt") => {
                opal_key_too_big(ct.c, &luks_passphrase_keyslot(ct.c)).is_none()
            }
            _ => false,
        };
        let sealed = crate::load::luksunread::sealed_system(&self.layout.v, &ct.under);
        if is_made && sealed.is_none() {
            "; opal is the drive's own encryption, which load doesn't set up: dump again without --keep-luks-header for it, and load makes a software-encrypted container instead, with a new volume key"
        } else {
            "; opal is the drive's own encryption, which load doesn't set up, with the kept header or without: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"
        }
    }

    /// The file of a key that opens CT, whose header is kept: one it already
    /// has (holt-json.md, the plan's keys: `old_passphrase`, no new one).
    /// --key-file takes any of its three names; the messages name its label
    /// first.
    fn kept_header_key(&mut self, ct: &Container<'_>) -> Option<String> {
        // autorewritten
        let (under, open_as) = (ct.under.as_str(), ct.open_as.as_str());
        let label = ct.c.get_str("label");
        let key = [Some(open_as), label, Some(under)]
            .into_iter()
            .flatten()
            .find_map(|name| self.opts.key_file(name))
            .map(str::to_string);
        let first = label.unwrap_or(open_as).to_string();
        let mut names = vec![first.clone()];
        for n in [open_as, under] {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
            }
        }
        let node_name = crate::sys::dm_escaped(open_as);
        let is_it = |d: &&Value| {
            let n = d.str_at(&["dm", "dm_name"]);
            n == Some(open_as) || n == Some(node_name.as_str())
        };
        let all = self.layout.arr(&["storage", "dm_devices"]).iter();
        self.key_asks.push(KeyAsk {
            kind: "luks_kept_header",
            group: first.clone(),
            names,
            devices: vec![under.to_string()],
            provides: all.filter(is_it).filter_map(|d| s(d, "name")).collect(),
            unlock: "old_passphrase",
            given: key.is_some(),
            min_bytes: 1,
            max_bytes: 512,
        });
        if key.is_none() {
            let how = if crate::load::gnomeos::of(&self.layout.v).is_some() {
                "GNOME OS: its recovery key as text, the dashed groups exactly with no newline, as `printf %s KEY > FILE` writes them"
            } else if crate::load::deepin::of(&self.layout.v).is_some() {
                crate::load::deepin::KEY_HOW
            } else {
                "Ubuntu Core: its recovery key, made into FILE by `bko-holt recovery-key-file FILE`"
            };
            let text = format!(
                "{under}: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file {first}=FILE ({how})"
            );
            self.coded(Problem::new(ProblemCode::KeptHeaderKeyNeeded, text).with("name", &first));
        }
        key
    }
}

/// The step that writes CT's kept header H, in FILE, back.
fn restore_header(ct: &Container<'_>, h: &Value, file: &str) -> Cmd {
    // autorewritten
    let dev = &ct.dev;
    let argv = |backup: &str| {
        let restore = ["cryptsetup", "luksHeaderRestore", "--batch-mode", dev];
        let words = restore.into_iter().chain(["--header-backup-file", backup]);
        words.map(str::to_string).collect::<Vec<_>>()
    };
    let label = ct.c.get_str("label");
    let mut cmd = Cmd::new(&argv(file)).why(format!(
        "LUKS2 on {dev}: the source's header{}, kept byte for byte (its volume key, keyslots and tokens); no luksFormat, no luksAddKey",
        label.map(|l| format!(" ({l})")).unwrap_or_default()
    ));
    // J20's hash takes the header by the SHA-256 the dump kept, which its file
    // was checked against, not by the file's path: that is where this rescue
    // system keeps it (--luks-header-dir: a bko-rescue session's directory, a
    // test's temp tree; or beside the layout), and the same plan has the same
    // hash wherever that is.
    let kept = format!("sha256:{}", h.get_str("sha256").unwrap_or_default());
    cmd.planned_argv = Some(argv(&kept));
    cmd
}
