//! LUKS containers: made anew, or given back the header the dump kept.

use super::cmd::{Cmd, settled_unless_gone};
use super::keys::{
    crypttab_key_slot, key_file_link_refusal, needs_key_file, needs_key_file_link,
    restorable_key_file, temp_key_name,
};
use super::keyslots::{
    KEY_FILES, WEAK_PASSPHRASE_ITERATIONS, grub_passphrase_keyslots, inline_integrity,
    inline_integrity_refused, kept_header_requirements, keyslots_called, keyslots_of,
    luks_grub_keyslot_past_key_file, luks_grub_passphrase_keyslot, luks_passphrase_keyslot,
    luks2_key_bits, luks2_keyslot_cost, opal_key_too_big, other_keyslots,
};
use super::names::{num, s};
use super::{Builder, KeyAsk};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::lukskeys::Untabbed;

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
    let flags = match c.get("config_flags") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Arr(f)) => f,
        Some(v) => return Err(format!("config_flags {} isn't a list", v.compact())),
    };
    let mut opts: Vec<String> = Vec::new();
    let mut bad = Vec::new();
    for f in flags {
        match f
            .as_str()
            .and_then(|f| LUKS2_PERSISTENT_FLAGS.iter().find(|(n, _)| *n == f))
        {
            Some((_, o)) => {
                if !opts.iter().any(|x| x == o) {
                    opts.push((*o).to_string());
                }
            }
            None => bad.push(f.compact()),
        }
    }
    if !bad.is_empty() {
        return Err(format!(
            "persistent flag{} {} bko-holt can't set (it sets {})",
            if bad.len() == 1 { "" } else { "s" },
            bad.join(", "),
            LUKS2_PERSISTENT_FLAGS
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !opts.is_empty() {
        opts.insert(0, "--persistent".into());
    }
    Ok(opts)
}

/// What a dump that couldn't read a LUKS2 header's metadata doesn't know of
/// the container (`luks_unread`'s and `luks_defaults`' words).  Its UUID,
/// label and subsystem are in the binary header, which was read; its data
/// offset and sector size come from the opened container
/// (luksunread.rs, `geometry`), or it isn't made.
const LUKS2_UNREAD_LOST: &str = "cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards)";

impl Builder<'_> {
    /// The LUKS2 container on UNDER (DEV here; content C) load makes anew,
    /// whose header metadata the dump couldn't read (ERR,
    /// `luksunread::unread`): a problem (the user's decision, 2026-12-22),
    /// or with --accept-luks-defaults a note of what isn't kept.  That needs
    /// where its data starts and its sector size, returned: without them
    /// what was in it can't be shown to fit, so the flag is no help and the
    /// problem stays.
    /// Nor is it any for a container its system opens with sealed keys
    /// (`luksunread::sealed_system`).  OPEN is the opened device's name and
    /// the name it is opened as.
    fn luks_defaults(
        &mut self,
        under: &str,
        dev: &str,
        open: (&str, &str),
        c: &Value,
        err: &str,
    ) -> Option<(u64, u64)> {
        let n = self.luks_called(under);
        self.luks_unread.push((n.clone(), under.to_string()));
        let given = &self.opts.accept_luks_defaults;
        let given = given.contains(&n) || given.iter().any(|g| g == under);
        // The layout has them already (`luksunread::completed`), and a fit
        // moved the sizes with them; else they are worked out here.
        let geometry = match c
            .at(&["segments", "0"])
            .and_then(|s| Some((num(s, "offset")?, num(s, "sector_size")?)))
        {
            Some(g) => Ok(g),
            None => crate::load::luksunread::geometry(&self.layout.v, under),
        };
        let kept_unread = c.get_str(crate::load::luksunread::KEPT_UNREAD);
        let kept = kept_unread
            .map(|e| format!("; the dump kept its header, but that can't be read either ({e}), so the old contents its volume key would bring back can't be cleared: it isn't written back"))
            .unwrap_or_default();
        // Keeping it again would keep it as it is.
        let advice = if kept_unread.is_some() {
            "put a good backup of that header back on the source (cryptsetup luksHeaderRestore), or make the container anew there, then dump and back up again: kept as it is now, it can't be read then either".to_string()
        } else {
            format!(
                "check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header {n} its own header is written back) and back up again"
            )
        };
        let cannot = match (
            crate::load::luksunread::sealed_system(&self.layout.v, under),
            &geometry,
        ) {
            (Some(os), _) => Some(format!(
                "one made anew on {dev} would have a new volume key, which neither the TPM-sealed keys nor the recovery key of {os} open, so --accept-luks-defaults can't make it"
            )),
            (None, Err(why)) => Some(format!(
                "nor can its data offset and sector size be worked out ({why}), so what was in it can't be shown to fit in one made anew on {dev}, and --accept-luks-defaults can't make it"
            )),
            (None, Ok(_)) => None,
        };
        if let Some(cannot) = cannot {
            self.coded(
                Problem::new(
                    ProblemCode::LuksUnread,
                    format!("{n}: the dump couldn't read its LUKS2 header's metadata ({err}), so what it was made with isn't known: its {LUKS2_UNREAD_LOST}{kept}; {cannot}; {advice}"),
                )
                .with("dev", n.as_str())
                .with("json_error", err)
                .with("accept", false),
            );
            return geometry.ok();
        }
        let (off, ss) = geometry.ok()?;
        // DECISION(unread-luks-header): a LUKS2 container whose metadata the dump couldn't read is
        // refused until --accept-luks-defaults. Alternative: make it with cryptsetup's defaults,
        // with a note. User, 2026-12-22.
        if given {
            let size = num(c, "header_size")
                .filter(|&h| !crate::load::luksunread::header_size_ok(h))
                .map(|h| {
                    format!(
                        ", nor its header's size (recorded as {h}, which cryptsetup makes none of)"
                    )
                })
                .unwrap_or_default();
            let grub = if self.grub_reads_boot_through(open.0) {
                "; its passphrase's keyslot is PBKDF2, not cryptsetup's default argon2id: GRUB reads /boot from it, and GRUB before 2.14 opens no other"
            } else {
                ""
            };
            // systemd's crypttab options that unlock with a token.
            let tab: Vec<String> = self
                .layout
                .crypttab_entry(open.1, s(c, "uuid").as_deref())
                .and_then(|e| e.get("options").and_then(Value::as_array))
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|o| {
                    ["tpm2-device=", "fido2-device=", "pkcs11-uri="]
                        .iter()
                        .any(|k| o.starts_with(k))
                })
                .map(str::to_string)
                .collect();
            let tab = if tab.is_empty() {
                String::new()
            } else {
                format!(
                    "; crypttab's {} finds no token on it until then",
                    tab.join(", ")
                )
            };
            self.coded_note(
                Note::new(
                    NoteCode::LuksDefaults,
                    format!("--accept-luks-defaults: {n} ({dev}): the dump couldn't read its LUKS2 header's metadata ({err}), so it is made with cryptsetup's defaults: the source's {LUKS2_UNREAD_LOST} aren't kept{size}{kept}; its data offset ({off} bytes) and sector size ({ss}) are worked out from the opened container's{grub}; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis){tab}"),
                )
                .with("dev", n.as_str()),
            );
            return Some((off, ss));
        }
        self.coded(
            Problem::new(
                ProblemCode::LuksUnread,
                format!("{n}: the dump couldn't read its LUKS2 header's metadata ({err}), so what it was made with isn't known: its {LUKS2_UNREAD_LOST}{kept}; load would make it anew on {dev} with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); {advice}, or give --accept-luks-defaults {n} to restore with cryptsetup's defaults"),
            )
            .with("dev", n.as_str())
            .with("json_error", err)
            .with("accept", true),
        );
        Some((off, ss))
    }

    /// What the kept LUKS2 header of UNDER (content C) requires of the
    /// cryptsetup that restores it (config.requirements): luksHeaderRestore
    /// refuses one it can't meet, after the wipe.  `offline-reencrypt` and
    /// `opal` every version refuses (`LUKS2_hdr_restore`: tried on 2.7.5,
    /// read in 2.8.4 and later): a problem.  `online-reencrypt-v2` they
    /// restore (a real one's tried on 2.7.5).  Another depends on the
    /// version (2.7.5 refuses `inline-hw-tags`, 2.8.4 takes it; one of a
    /// later cryptsetup's): a note.
    fn kept_requirements(&mut self, under: &str, c: &Value) {
        let n = self.luks_called(under);
        let (never, perhaps) = kept_header_requirements(c);
        if !never.is_empty() {
            let r = never.join(", ");
            let mut steps = String::new();
            if never.iter().any(|r| r == "offline-reencrypt") {
                steps.push_str(": finish the reencryption on the source (cryptsetup reencrypt), then dump and back up again");
            }
            if never.iter().any(|r| r == "opal") {
                // Without the kept header `luks` makes a software-encrypted
                // container of it, but for a hw-opal-crypt one whose key
                // luksFormat refuses (`opal_key_too_big`).
                let made = match c.at(&["segments", "0"]).and_then(|s| s.get_str("type")) {
                    Some("hw-opal") => true,
                    Some("hw-opal-crypt") => {
                        opal_key_too_big(c, &luks_passphrase_keyslot(c)).is_none()
                    }
                    _ => false,
                };
                steps.push_str(if made && crate::load::luksunread::sealed_system(&self.layout.v, under).is_none() {
                    "; opal is the drive's own encryption, which load doesn't set up: dump again without --keep-luks-header for it, and load makes a software-encrypted container instead, with a new volume key"
                } else {
                    "; opal is the drive's own encryption, which load doesn't set up, with the kept header or without: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"
                });
            }
            self.coded(
                Problem::new(
                    ProblemCode::KeptHeaderRequirement,
                    format!("{n}: its kept LUKS2 header has the requirement {r}, and cryptsetup luksHeaderRestore refuses such a header (it would after the disk is wiped), so it can't be written back{steps}"),
                )
                .with("dev", n.as_str())
                .with("requirements", never),
            );
        } else if !perhaps.is_empty() {
            self.coded_note(
                Note::new(
                    NoteCode::KeptHeaderRequirement,
                    format!("{n}: its kept LUKS2 header has the requirement {}, which not every cryptsetup restores (luksHeaderRestore refuses what it doesn't know, after the disk is wiped; 2.7.5 refuses inline-hw-tags): be sure the one here is no older than the source's (cryptsetup --version)", perhaps.join(", ")),
                )
                .with("dev", n.as_str())
                .with("requirements", perhaps),
            );
        }
    }

    /// What messages call the container on UNDER: an LV's `VG/LV`.
    fn luks_called(&self, under: &str) -> String {
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| s(d, "name").as_deref() == Some(under))
            .map_or_else(
                || under.to_string(),
                |d| crate::load::unrecognised::called(d, under),
            )
    }

    /// A problem for each --accept-luks-defaults that answers nothing: no
    /// container of `luks_unread`, by either name.
    pub(super) fn luks_defaults_unknown(&mut self) {
        for g in &self.opts.accept_luks_defaults {
            if self.luks_unread.iter().any(|(n, u)| n == g || u == g) {
                continue;
            }
            let names: Vec<&str> = self.luks_unread.iter().map(|(n, _)| n.as_str()).collect();
            let those = if names.is_empty() {
                "this layout has none".to_string()
            } else {
                format!("those are {}", names.join(", "))
            };
            self.problems.push(format!(
                "--accept-luks-defaults {g}: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; {those}"
            ));
        }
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

    pub(super) fn luks(&mut self, v: &Value, out: &mut Vec<Cmd>) {
        let name = s(v, "name").unwrap_or_default();
        let Some(under) = self.layout.slaves(&name).first().cloned() else {
            self.problems.push(format!(
                "LUKS device {name}: what it sits on isn't recorded"
            ));
            return;
        };
        let dev = self.names.node(&under);
        let open_as = self.luks_open_as(v);
        let c = self.layout.content(&under).cloned().unwrap_or(Value::Null);
        if c.get("type").and_then(Value::as_str) != Some("crypto_LUKS") {
            if let Some(p) = self.on_integrity(&name, &under) {
                self.problems.push(p);
                return;
            }
            self.problems.push(format!("{name}: {under} doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"));
            return;
        }
        // Said here, not by cryptsetup after the wipe.
        if !crate::sys::safe_luks_name(&open_as) {
            self.problems.push(format!(
                "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper: cryptsetup refuses a name that is too long with its special characters written as \\xNN, or has only some of them written so"
            ));
            return;
        }
        // The dump kept this header (crate::luksheader): written back, not
        // made anew.
        if let Some(h) = crate::luksheader::kept(&self.layout.v, &under).cloned() {
            // Its file couldn't be read for what the dump lacks, though it
            // is the one the dump kept: refused, or with
            // --accept-luks-defaults made anew, `luks_headers` without it
            // (luksunread.rs, `completed`).
            if c.get(crate::load::luksunread::KEPT_UNREAD).is_some() {
                let e = crate::load::luksunread::unread(&c).unwrap_or_default();
                self.luks_defaults(&under, &dev, (&name, &open_as), &c, &e);
                return;
            }
            self.luks_keep_header(&name, &under, &dev, &open_as, &c, &h, out);
            return;
        }
        let version = s(&c, "version").unwrap_or("2".into());
        // The dump couldn't read what the container was made with: refused,
        // or made with cryptsetup's defaults (--accept-luks-defaults).
        let unread = crate::load::luksunread::unread(&c);
        let geometry = unread
            .as_ref()
            .and_then(|e| self.luks_defaults(&under, &dev, (&name, &open_as), &c, e));
        // LUKS2's persistent flags (the header's config.flags: Anaconda's
        // allow-discards), written once by `open --persistent` below, as
        // the installer's `refresh/open --persistent` did (alma1: one more
        // header write, so the source's sequence_id too).  A flag
        // bko-holt can't set is refused, before anything is written.
        // LUKS1 has none.
        let persistent = if version == "1" {
            vec![]
        } else {
            match luks2_persistent_options(&c) {
                Ok(o) => o,
                Err(e) => {
                    self.problems
                        .push(format!("LUKS2 on {dev}: its header's {e}"));
                    return;
                }
            }
        };
        let mut a = vec![
            "cryptsetup".to_string(),
            "luksFormat".into(),
            "--batch-mode".into(),
            format!("--type=luks{version}"),
        ];
        // LUKS1's volume key digest iterations, as the source's: luksFormat
        // sets its own (1000 when the keyslot's count is forced, below), so
        // load gives it a volume key of its own and then sets the count and
        // the digest to match (`bko-holt luks1-digest`, load/luks1digest.rs),
        // for SHA-256 headers.  (path, key bytes, iterations.)  A count
        // past `luks1digest::ITERATIONS_MAX` is refused here, not left to
        // take hours in the assemble stage after luksFormat (ext-audit 013).
        let mut vk: Option<(String, u64, u64)> = None;
        if version == "1" {
            let mk = num(&c, "mk_iterations").filter(|&m| m >= 1000);
            let bytes = num(&c, "key_bits")
                .filter(|&k| k > 0 && k % 8 == 0 && k <= 4096)
                .map(|k| k / 8);
            let sha256 = s(&c, "hash").as_deref() == Some("sha256");
            let max = crate::load::luks1digest::ITERATIONS_MAX;
            match (mk, bytes, temp_key_name(&open_as)) {
                (Some(m), _, _) if sha256 && m > u64::from(max) => self.problems.push(format!(
                    "LUKS1 on {dev}: the dump gives its volume key digest {m} PBKDF2 iterations, more than the {max} bko-holt makes one with (cryptsetup's own are about 100000 to 1000000): a damaged or crafted dump"
                )),
                (Some(m), Some(n), Some(t)) if sha256 => {
                    let path = format!("{RUN_DIR}/keys/{t}.volume-key");
                    out.push(Cmd::new(&["mkdir", "-p", "-m", "700", &format!("{RUN_DIR}/keys")]));
                    out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={path}"), &format!("bs={n}"), "count=1", "status=none"]).why(format!(
                        "LUKS1 on {dev}: a volume key for luksFormat, so that its digest can be made with the source's {m} iterations; removed once it is"
                    )));
                    a.push(format!("--volume-key-file={path}"));
                    vk = Some((path, n, m));
                }
                (Some(m), _, _) => self.notes.push(format!(
                    "LUKS1 on {dev}: its volume key digest gets cryptsetup's iterations, not the source's {m} (bko-holt sets them for a sha256 header only; this one's hash is {})",
                    s(&c, "hash").unwrap_or("not recorded".into())
                )),
                _ => {}
            }
        }
        // OpenRC's dmcrypt opens it with a key file whose slot the dump
        // found: never the passphrase's cost.
        let dmcrypt_key = self.dmcrypt_key(&name, &open_as, s(&c, "uuid").as_deref());
        // Likewise the slot of the key file crypttab opens it with: never
        // the passphrase's cost, where that slot is the first.  Only where a
        // passphrase stays, --key-file's or the one GRUB asks for: the
        // temporary key alone, which boot removes, takes the first's still.
        let grub = self.grub_reads_boot_through(&name);
        let pin = self.crypttab_key_file_slot(&open_as, &c);
        let tab_file = self
            .crypttab_key(&name, &open_as, s(&c, "uuid").as_deref(), pin)
            .filter(|_| grub || self.opts.key_file(&open_as).is_some());
        if version == "1" {
            if let Some(ci) = s(&c, "cipher") {
                a.push(format!("--cipher={ci}"));
            }
            if let Some(k) = num(&c, "key_bits") {
                a.push(format!("--key-size={k}"));
            }
            if let Some(h) = s(&c, "hash") {
                a.push(format!("--hash={h}"));
            }
            if let Some(o) = num(&c, "data_offset_bytes") {
                a.push(format!("--offset={}", o / 512));
            }
            // The passphrase's keyslot costs what the source's first did
            // (no benchmark), as LUKS2's below: GRUB's cryptomount (Guix,
            // whose installer makes LUKS1) takes as long to open it as it
            // did there.  Where the dump found the first to be dmcrypt's
            // or crypttab's key file's, the passphrase's own, as far as it
            // could tell.
            let own = dmcrypt_key.or(tab_file).and_then(|(_, other)| other);
            if let Some(t) = own
                .or_else(|| num(&c, "keyslot_iterations"))
                .filter(|&t| t > 0)
            {
                a.push(format!("--pbkdf-force-iterations={t}"));
            }
        } else {
            let seg = c.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
            // The PBKDF the new passphrase's keyslot takes: the first source
            // keyslot no token names (deepin: below).  A token's
            // (systemd-cryptenroll's TPM2, FIDO2 or recovery key: Aeon's
            // two) has its minimal PBKDF
            // (PBKDF2, 1000 iterations), meant for a high-entropy key, which
            // on a typed passphrase would cost an attacker nothing; with no
            // other, cryptsetup's own (benchmarked) instead.  deepin's
            // usec-full-crypt token marks its typed passphrase's slot, so
            // that slot's is copied, before any other's (the user's
            // decision, 2026-12-14).
            // A keyslot the dump found a key file opening
            // (`content.key_files`) isn't the passphrase's: left out of
            // the choice while another is left (load/lukskeys.rs).  So too
            // crypttab's key file's, where it is the first
            // (`past_key_file`).
            // When GRUB reads /boot through it, GRUB's cryptomount asks for
            // the passphrase first, and GRUB before 2.14 opens PBKDF2
            // keyslots only: the keyslot is PBKDF2 always, at the cost
            // `luks_grub_passphrase_keyslot` copies (crypto-3, the user's
            // decision, 2026-12-21), or benchmarked here where the dump
            // leaves that in doubt, and a note says why.
            let view = self.passphrase_cost_view(
                &name,
                &c,
                pin.filter(|_| grub),
                dmcrypt_key.map(|(n, _)| n),
            );
            let past = tab_file.and_then(|(n, _)| Self::past_key_file(&view, n, grub));
            let argon2 = if grub { self.grub_opens_argon2() } else { None };
            // DECISION(luks-passphrase-cost): a new passphrase's keyslot costs what the source's
            // did, and is PBKDF2 where GRUB opens it. Alternative: let cryptsetup measure this PC.
            // User, 2026-12-21.
            let (ks, doubt) = if grub {
                let chosen = match &past {
                    Some(p) => luks_grub_keyslot_past_key_file(p, argon2.as_deref()),
                    None => luks_grub_passphrase_keyslot(&c, &view, argon2.as_deref()),
                };
                match chosen {
                    Ok(k) => (k, None),
                    Err(d) => (Value::Null, Some(d)),
                }
            } else {
                (
                    luks_passphrase_keyslot(past.as_ref().unwrap_or(&view)),
                    None,
                )
            };
            // Whose recorded key size is the volume key's.  With nothing
            // copied, a keyslot that may be the passphrase's still, which
            // opens the container: the dump's first may be an unbound one
            // (cryptsetup's --unbound), its key of another size.
            let sized = doubt.as_ref().map_or(&ks, |d| &d.first);
            if let Some((bits, max, cipher)) = opal_key_too_big(&c, sized) {
                let n = self.luks_called(&under);
                self.coded(
                    Problem::new(
                        ProblemCode::OpalKeySize,
                        format!("{n}: its LUKS2 container is encrypted by {cipher} and by the drive itself (OPAL: a hw-opal-crypt segment), and its recorded key, {bits} bits, is both keys together, more than the {max} that cipher takes: cryptsetup luksFormat would refuse to make it anew on {dev} (it would after the disk is wiped), and luksHeaderRestore a header the dump kept: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"),
                    )
                    .with("dev", n.as_str())
                    .with("key_bits", bits),
                );
                return;
            }
            if let Some(why) = inline_integrity_refused(&c, sized) {
                let n = self.luks_called(&under);
                self.coded(
                    Problem::new(
                        ProblemCode::LuksInlineIntegrity,
                        format!("{n}: its LUKS2 container has inline integrity (the requirement inline-hw-tags: a tag for each sector in the drive's own metadata), which load doesn't set up, and {why}: cryptsetup luksFormat would refuse to make it anew on {dev} without integrity (it would after the disk is wiped): on the source, copy its files elsewhere, make the container anew without integrity (cryptsetup luksFormat without --integrity) and put them back, then dump and back up again"),
                    )
                    .with("dev", n.as_str()),
                );
                return;
            }
            // One luksFormat takes, its key all the cipher's: made, but
            // without the integrity.
            if inline_integrity(&c) {
                let n = self.luks_called(&under);
                let by = s(&seg, "integrity").map_or(String::new(), |i| format!("{i}, "));
                self.coded_note(
                    Note::new(
                        NoteCode::LuksIntegrityDropped,
                        format!("{n}: the source's LUKS2 container has inline integrity ({by}the requirement inline-hw-tags: a tag for each sector in the drive's own metadata) and comes back without it: load doesn't set integrity up (it makes the container without luksFormat's --integrity). It is still encrypted, but data changed on the disk, by a fault or by someone, is no longer noticed when it is read"),
                    )
                    .with("dev", n.as_str()),
                );
            }
            // (With no keyslot, no more than the hash, of the new keyslot and
            // the volume key's digest alike: the source's digest's, unless
            // its PBKDF2 keyslots say another.)
            let cost = match doubt.as_ref().and_then(|d| d.hash.as_ref()) {
                Some(h) => vec![format!("--hash={h}")],
                None => luks2_keyslot_cost(&c, &ks),
            };
            // Unread, the keyslots aren't known: the unread branch below adds
            // the PBKDF2 alone, with no note here.
            if let Some(d) = doubt.as_ref().filter(|_| unread.is_none()) {
                a.push("--pbkdf=pbkdf2".into());
                let why = d.why.join("; and ");
                let hash = cost.iter().find_map(|o| o.strip_prefix("--hash=")).map_or(String::new(), |h| format!(" with {h}"));
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and {why}: the new passphrase's keyslot gets PBKDF2{hash}, which GRUB opens, with cryptsetup's iterations benchmarked here, not the source's (GRUB may take longer to open it than the source's did, and on a machine slower than the source there may be fewer of them than the source had)")).with("dev", dev.as_str()));
            } else if let Some((n, may)) = argon2.as_deref().and_then(|g| {
                // (The commands stay: only a note.)
                let n = num(&ks, "kdf_iterations").filter(|&n| n < WEAK_PASSPHRASE_ITERATIONS)?;
                let kept = keyslots_of(&grub_passphrase_keyslots(&c, &view).1, "argon2");
                (!kept.is_empty()).then(|| (n, format!("{} (argon2), {KEY_FILES}, may be the one it opened: the source's GRUB ({g}) may open argon2 ones too (2.14 and later do), and the key file may hold the typed passphrase itself", keyslots_called(&kept))))
            }) {
                let k = keyslots_called(std::slice::from_ref(&ks));
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and the new passphrase's keyslot gets the cost of the source's {k}, {n} iterations of PBKDF2, which is little for a typed passphrase (cryptsetup's own benchmark gives far more than {WEAK_PASSPHRASE_ITERATIONS}) and may not be what the source's had: {may}. If {k} wasn't the passphrase's, have cryptsetup benchmark the new one's iterations once the system is restored (cryptsetup luksConvertKey --pbkdf=pbkdf2, with the passphrase)")).with("dev", dev.as_str()));
            } else if ks.is_null()
                && c.get("keyslots")
                    .and_then(Value::as_array)
                    .is_some_and(|k| !k.is_empty())
            {
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: every keyslot of the source is a token's (systemd-tpm2, systemd-recovery and the like: high-entropy keys with systemd-cryptenroll's minimal PBKDF), so the new passphrase's keyslot gets cryptsetup's default PBKDF, benchmarked here, not their cost")).with("dev", dev.as_str()));
            }
            if let Some(e) = s(&seg, "encryption") {
                a.push(format!("--cipher={e}"));
            }
            if let Some(k) = luks2_key_bits(&c, sized) {
                a.push(format!("--key-size={k}"));
            }
            if let Some(ss) = num(&seg, "sector_size").or(geometry.map(|g| g.1)) {
                a.push(format!("--sector-size={ss}"));
            }
            if let Some(o) = num(&seg, "offset").or(geometry.map(|g| g.0)) {
                a.push(format!("--offset={}", o / 512));
            }
            a.extend(cost);
            // Unread, the source's PBKDF isn't known: GRUB before 2.14 opens
            // a LUKS2 container by a PBKDF2 keyslot only, never by
            // cryptsetup's default, argon2id.
            if unread.is_some() && self.grub_reads_boot_through(&name) {
                a.push("--pbkdf=pbkdf2".into());
            }
            // (With no metadata read, a size cryptsetup makes no header of
            // would only fail luksFormat, after the wipe.)
            if let Some(h) = num(&c, "header_size")
                .filter(|&h| unread.is_none() || crate::load::luksunread::header_size_ok(h))
            {
                a.push(format!("--luks2-metadata-size={h}"));
            }
            if let Some(k) = num(&c, "keyslots_size") {
                a.push(format!("--luks2-keyslots-size={k}"));
            }
            if let Some(x) = s(&c, "subsystem") {
                a.push(format!("--subsystem={x}"));
            }
            if let Some(l) = s(&c, "label") {
                a.push(format!("--label={l}"));
            }
        }
        if let Some(u) = s(&c, "uuid") {
            // Raw text from the source's header: cryptsetup checks a UUID
            // when it writes one, not when it opens the container.
            if crate::stick::is_uuid(&u) {
                a.push(format!("--uuid={u}"));
            } else {
                let n = self.luks_called(&under);
                let source = if version == "1" {
                    "give the container a valid one (cryptsetup luksUUID --uuid), name that in crypttab and the boot configuration and remake the initramfs, then dump and back up again".to_string()
                } else {
                    format!(
                        "dump with --keep-luks-header {n} (its own header is then written back as it is) and back up again"
                    )
                };
                self.coded(
                    Problem::new(
                        ProblemCode::LayoutInconsistent,
                        format!("{n}: the dump gives its LUKS container the UUID {u:?}, which isn't one (8-4-4-4-12 hex digits): cryptsetup luksFormat would refuse it on {dev}, after the disk is wiped: on the source, {source}; without the source, load a copy of the layout with a valid UUID in its place: the restored crypttab and boot files still name the old one then, and need mending by hand"),
                    )
                    .with("dev", n.as_str()),
                );
            }
        }
        // The key: --key-file, else a temporary random one when the source
        // unlocked it with a key file of its own (replaced in boot), else a
        // prompt for a new passphrase.  Either way the boot stage adds the
        // restored key file, when it's in the restored tree
        // (restored_key_files).  When GRUB reads /boot through it
        // (`cryptodisk`, below), the temporary key and a prompt for a new
        // passphrase too, which stays beside the key file.
        let tab_key = self
            .layout
            .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
            .and_then(|e| s(e, "key_file"))
            .filter(|k| !matches!(k.as_str(), "none" | "-" | ""));
        // A key file behind a link the restored boot can't read (into
        // /dev, /proc, /sys or /run, dangling, a loop, not a regular file;
        // crate::keylink): no keyslot of it can be made, as one on another
        // device.
        let tab_link = tab_key.as_deref().and_then(|k| {
            self.layout
                .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
                .and_then(|e| key_file_link_refusal(e, k))
        });
        let tab_restorable = |k: &str| restorable_key_file(k) && tab_link.is_none();
        // The question this container is (holt-json.md, the plan's keys):
        // what unlocks it, given a --key-file or not.
        // A passphrase the source asked for once at boot for a group
        // (keyscript=decrypt_keyctl: the key field is the key's name, not a
        // file) is a passphrase still, given by --key-file.
        let group = self.key_group(&open_as, s(&c, "uuid").as_deref());
        let keyctl = group != open_as
            || self
                .layout
                .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
                .is_some_and(|e| Self::keyctl_key(e).is_some());
        // GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y: Manjaro's
        // Calamares, openSUSE) and asks for a passphrase before any
        // initramfs, while crypttab's key file is inside: the source had a
        // passphrase's keyslot beside the key file's, and the restore needs
        // one too, or GRUB's prompt is one nothing answers.  The temporary
        // key still makes it, and a new passphrase (--key-file's, else asked
        // for in assemble) gets a keyslot of its own.
        let cryptodisk = tab_key.as_deref().is_some_and(|k| {
            !keyctl
                && tab_restorable(k)
                && temp_key_name(&open_as).is_some()
                && self.grub_reads_boot_through(&name)
        });
        // mkinitcpio's encrypt hook opens it with a key file of its own,
        // which crypttab doesn't name (pearOS's Calamares: crypttab's key
        // field `none`, /crypto_keyfile.bin in FILES): the source had that
        // keyslot beside the passphrase's.  Made as a crypttab key file
        // GRUB reads /boot past is (`cryptodisk`): the temporary key, and
        // a new passphrase (--key-file's, else asked for in assemble); the
        // boot stage adds the restored key file (restored_key_files).  The
        // key is a passphrase still (plan.json's `unlock`), as crypttab
        // says.
        // Likewise a key file the source's dump found opening it though
        // crypttab doesn't name it (`content.key_files`: Calamares's
        // luksbootkeyfile, Linux Lite's /crypto_keyfile.bin in slot 1;
        // load/lukskeys.rs), put back in the source's slot.
        let untabbed = if tab_key.is_none() && !keyctl && temp_key_name(&open_as).is_some() {
            let u = match self.untabbed_key(&name, &open_as) {
                Some(Untabbed::Add(u)) => Some(u),
                Some(Untabbed::Note(n)) => {
                    self.notes.push(n);
                    None
                }
                None => None,
            };
            let notes =
                self.recorded_key_notes(&name, &open_as, u.as_ref().map(|u| u.path.as_str()));
            self.notes.extend(notes);
            u
        } else {
            // The dump found a key file opening it, which load can't give
            // its slot back here: said, not skipped silently.
            if tab_key.is_none() && self.has_recorded_key_files(&name) {
                self.notes.push(format!(
                    "{open_as}: the dump found a key file opening it (content.key_files), but {}: no keyslot of it is added",
                    if keyctl {
                        "its passphrase is a key group's (crypttab's keyscript)"
                    } else {
                        "its name is one bko-holt can't keep a temporary key under"
                    }
                ));
            }
            None
        };
        let hook_key = untabbed.as_ref().map(|u| u.path.clone());
        // A note here says already which keyslots don't come back.
        let mut keyslots_said = false;
        // A dracut dump with no record of its key file, on the systems
        // that would get its keyslot back (`dracut_key_unrecorded_note`).
        if tab_key.is_none() && !keyctl && hook_key.is_none() {
            let uuid = s(&c, "uuid");
            if let Some(n) = self.dracut_key_unrecorded_note(&name, &open_as, uuid.as_deref()) {
                self.notes.push(n);
                keyslots_said = true;
            }
        }
        let unlock = match &tab_key {
            None => "passphrase",
            Some(_) if keyctl => "passphrase",
            Some(k) if !tab_restorable(k) || temp_key_name(&open_as).is_none() => {
                "key_file_elsewhere"
            }
            Some(_) if cryptodisk => "passphrase",
            Some(_) => "temporary",
        };
        let given = self.opts.key_file(&open_as).is_some();
        // Made with the temporary key, which the boot stage swaps for the
        // restored key file: that is the one keyslot it gets.  The
        // source's header had more (the install's passphrase beside the
        // key file, the usual way): said, with the way to keep one
        // (crypto-2).
        if unlock == "temporary" && !given {
            if let Some(n) = self.source_open_keyslots(&name).filter(|&n| n >= 2) {
                let whose = if self
                    .layout
                    .dmcrypt_entry(&open_as, s(&c, "uuid").as_deref())
                    .is_some()
                {
                    "/etc/conf.d/dmcrypt's"
                } else {
                    "crypttab's"
                };
                self.notes.push(format!(
                    "{open_as}: the source's LUKS header had {n} keyslots a passphrase or key file opens, but only {whose} key file {} gets one again (the boot stage adds it, then removes the temporary key {dev} is made with): any other way in, such as a passphrase typed when the key file isn't at hand, doesn't come back; to keep a passphrase beside the key file, give it with --key-file {open_as}=FILE",
                    tab_key.as_deref().unwrap_or_default()
                ));
                keyslots_said = true;
            }
        }
        self.key_asks.push(KeyAsk {
            kind: "luks",
            group: group.clone(),
            names: vec![open_as.clone()],
            devices: vec![under.clone()],
            provides: vec![name.clone()],
            unlock,
            given,
            min_bytes: 1,
            max_bytes: 512,
        });
        // Under --json nothing prompts: a new passphrase nobody gives is a
        // problem instead (holt-json.md, "What differs under --json" 3).
        // A keyctl name in crypttab's key field asks for --key-file already
        // (key_file_unrestorable).
        if self.opts.json && tab_key.is_none() && !given {
            self.coded(
                Problem::new(
                    ProblemCode::KeyNeeded,
                    format!("{open_as}: give its new passphrase with --key-file {open_as}=FILE"),
                )
                .with("name", &open_as)
                .with("group", &group)
                .with("kind", "luks"),
            );
        }
        if self.opts.json && cryptodisk && !given {
            let k = tab_key.clone().unwrap_or_default();
            self.coded(
                Problem::new(
                    ProblemCode::KeyNeeded,
                    format!("{open_as}: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {k} can be read: give its new passphrase with --key-file {open_as}=FILE"),
                )
                .with("name", &open_as)
                .with("group", &group)
                .with("kind", "luks"),
            );
        }
        if let (Some(why), true) = (&tab_link, given) {
            self.notes.push(format!(
                "{open_as}: crypttab's key file {why}: the restore can't add a keyslot of it, so none is added; {open_as} opens with --key-file's key"
            ));
        }
        let key = match (self.opts.key_file(&open_as), &tab_key) {
            (Some(f), _) => Some(f.to_string()),
            (None, Some(k)) if restorable_key_file(k) && tab_link.is_some() => {
                self.problem_once_coded(needs_key_file_link(&open_as, k, tab_link.as_deref().unwrap_or_default()));
                None
            }
            // A key the restore doesn't bring back (on another device, or
            // not a path in the restored tree): the temporary key would be
            // the container's only one, lost when the rescue system stops.
            (None, Some(k)) if !restorable_key_file(k) => {
                self.problem_once_coded(needs_key_file(&open_as, k));
                None
            }
            (None, Some(_)) if temp_key_name(&open_as).is_none() => {
                self.problem_once_coded(Problem::new(ProblemCode::KeyNameUnusable, format!("{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE")).with("name", &open_as));
                None
            }
            (None, Some(k)) => {
                let tmp = format!(
                    "{RUN_DIR}/keys/{}",
                    temp_key_name(&open_as).unwrap_or_default()
                );
                out.push(Cmd::new(&[
                    "mkdir",
                    "-p",
                    "-m",
                    "700",
                    &format!("{RUN_DIR}/keys"),
                ]));
                out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={tmp}"), "bs=64", "count=1", "status=none"]).why(format!(
                    "{open_as} unlocks with the key file {k} on the restored system; until that's restored, a temporary key"
                )));
                Some(tmp)
            }
            (None, None) => untabbed.as_ref().map(|u| {
                let k = &u.path;
                let tmp = format!(
                    "{RUN_DIR}/keys/{}",
                    temp_key_name(&open_as).unwrap_or_default()
                );
                out.push(Cmd::new(&[
                    "mkdir",
                    "-p",
                    "-m",
                    "700",
                    &format!("{RUN_DIR}/keys"),
                ]));
                let why = if u.hook && self.hook_by_dracut() {
                    format!("{open_as}: the source had a keyslot of the key file {k}, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it")
                } else if u.hook {
                    format!("{open_as}: mkinitcpio's encrypt hook unlocks it with the key file {k} (FILES=) on the restored system; until that's restored, a temporary key, and a new passphrase beside it")
                } else {
                    format!("{open_as}: the key file {k} ({}) gets its key slot back once it's restored; until then a temporary key, and a new passphrase beside it", u.origin())
                };
                out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={tmp}"), "bs=64", "count=1", "status=none"]).why(why));
                tmp
            }),
        };
        // For `lost_keyslot_notes`, once the boot stage has said which key
        // files it adds.  Not where the keyslots aren't known (unread), nor
        // where this is refused anyway: a key load can't bring back and no
        // --key-file, or a container its system opens by sealed keys.
        if unread.is_none()
            && !keyslots_said
            && (key.is_some() || tab_key.is_none())
            && crate::load::luksunread::sealed_system(&self.layout.v, &under).is_none()
        {
            let passphrase = if given {
                Some("--key-file's key")
            } else {
                (tab_key.is_none() || cryptodisk).then_some("the new passphrase")
            };
            let made = crate::load::lukskeys::MadeAnew {
                name: name.clone(),
                open_as: open_as.clone(),
                called: self.luks_called(&under),
                passphrase,
                grub: self.grub_reads_boot_through(&name),
                link_said: given && tab_link.is_some(),
                tabbed: tab_key.is_some(),
                slot: untabbed.as_ref().and_then(|u| u.slot),
            };
            self.luks_anew.push(made);
        }
        // The recorded key file's slot is the source's: luksFormat's key
        // and the new passphrase keep out of it (load/lukskeys.rs,
        // `slots_around`).
        // A recorded one whose slot the dump's cryptsetup didn't say: the
        // temporary key out of the way still, so the passphrase and the
        // key file take the lowest slots, as they did there.
        let recorded_slot = untabbed
            .as_ref()
            .filter(|u| u.recorded)
            .and_then(|u| u.slot);
        // So too crypttab's key file, where the dump found its slot.
        let around = match (&untabbed, &tab_key) {
            (Some(u), _) => u.recorded.then_some(u.slot),
            (None, Some(k)) if tab_restorable(k) => self
                .tabbed_key(&name, k, None, given)
                .and_then(|(n, _)| n)
                .map(Some),
            _ => None,
        };
        let (mut format_slot, mut ask_slot) = match around {
            Some(slot) if key.is_some() => crate::load::lukskeys::slots_around(
                slot,
                crate::lukskeys::slots_of(&version),
                given,
            ),
            _ => (None, None),
        };
        let mut why = if key.is_none() {
            format!("LUKS{version} on {dev}: asks for the new passphrase")
        } else {
            format!("LUKS{version} on {dev}")
        };
        // crypttab's key-slot=N (crypto-5): cryptsetup tries keyslot N
        // alone at boot, so crypttab's key is made in it.  The restored key
        // file's is added in boot (restored_key_files, luksAddKey's
        // --key-slot, which names the new key's keyslot when there is no
        // --new-key-slot: cryptsetup before 2.5 has none):
        // luksFormat's key (the temporary one, or --key-file's) and a new
        // passphrase take other keyslots, so N is free for it.  Else the
        // passphrase crypttab asks for is luksFormat's (typed, or
        // --key-file's), or with mkinitcpio's encrypt hook the new one
        // asked for beside the temporary key.  A key file the dump found
        // in a keyslot crypttab doesn't name (`recorded_slot`) keeps it:
        // the other keys keep out of it, and should crypttab's key-slot=
        // name that same keyslot (which the source's key file held, so the
        // passphrase never opened it there), the dump's keyslots stand and
        // a note says so.
        let tab_entry = self
            .layout
            .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
            .cloned();
        match tab_entry.as_ref().map(|e| crypttab_key_slot(e, &version)) {
            Some(Ok(Some(n))) if recorded_slot == Some(n) => self.notes.push(format!(
                "{open_as}: crypttab's key-slot={n} names the keyslot the dump found {} opening: the key file goes back in it, and the other keys take the keyslots they'd take without key-slot=",
                untabbed.as_ref().map(|u| u.path.as_str()).unwrap_or_default()
            )),
            Some(Ok(Some(n))) => {
                let file_added = tab_key.as_deref().is_some_and(tab_restorable)
                    && (given || temp_key_name(&open_as).is_some());
                let mut others = other_keyslots(n).filter(|&i| Some(i) != recorded_slot);
                if file_added {
                    format_slot = others.next();
                    ask_slot = others.next();
                    why = format!(
                        "{why}; keyslot {n} is left for the restored key file {}, as crypttab's key-slot={n} asks",
                        tab_key.as_deref().unwrap_or_default()
                    );
                } else if hook_key.is_some() && !given {
                    format_slot = others.next();
                    ask_slot = Some(n);
                } else {
                    format_slot = Some(n);
                    why = format!("{why}, in keyslot {n}, as crypttab's key-slot={n} asks");
                }
            }
            Some(Err(v)) => self.notes.push(format!(
                "{open_as}: crypttab's key-slot={v} isn't a keyslot a LUKS{version} header has: left as it is, and keys take the keyslots cryptsetup gives them"
            )),
            _ => {}
        }
        // The new passphrase's keyslot, at the cost luksFormat gave the
        // temporary key's (the source's first keyslot's): cryptsetup asks
        // for it on the terminal, twice.  The temporary key opens the
        // container until boot replaces it with the restored key file.
        let ask = ((cryptodisk || hook_key.is_some()) && !given)
            .then(|| key.clone())
            .flatten()
            .map(|tmp| {
                let mut add = vec![
                    "cryptsetup".to_string(),
                    "luksAddKey".into(),
                    format!("--key-file={tmp}"),
                ];
                add.extend(ask_slot.map(|p| format!("--key-slot={p}")));
                add.extend(
                    a.iter()
                        .filter(|x| {
                            x.starts_with("--pbkdf")
                                || (version != "1" && x.starts_with("--hash="))
                        })
                        .cloned(),
                );
                add.push(dev.clone());
                let why = match &untabbed {
                    Some(u) if u.hook && self.hook_by_dracut() => format!(
                        "{open_as}: crypttab gives it no key file, and dracut's install_items carries {}, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path
                    ),
                    Some(u) if u.hook => format!(
                        "{open_as}: crypttab gives it no key file, and mkinitcpio's encrypt hook opens it with {} (FILES=): asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path
                    ),
                    Some(u) => format!(
                        "{open_as}: crypttab gives it no key file, and {} ({}) has a key slot of its own: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path,
                        u.origin()
                    ),
                    None => format!(
                        "{open_as}: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {} can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        tab_key.as_deref().unwrap_or_default()
                    ),
                };
                Cmd {
                    argv: add,
                    why: Some(why),
                    ..Cmd::default()
                }
            });
        if let Some(n) = format_slot {
            a.push(format!("--key-slot={n}"));
        }
        if let Some(k) = &key {
            a.push(format!("--key-file={k}"));
        }
        a.push(dev.clone());
        out.push(Cmd {
            argv: a,
            why: Some(why),
            ..Cmd::default()
        });
        if let Some((path, _, m)) = &vk {
            let exe = std::env::current_exe()
                .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
            out.push(Cmd::new(&[exe.as_str(), "luks1-digest", dev.as_str(), path.as_str(), m.to_string().as_str()]).why(format!("LUKS1 on {dev}: the volume key digest with the source's {m} iterations (luksFormat's own count is 1000)")));
            out.push(Cmd::new(&["rm", "-f", path]));
        }
        out.extend(ask);
        let mut o = vec!["cryptsetup".to_string(), "open".into()];
        if let Some(k) = &key {
            o.push(format!("--key-file={k}"));
        }
        // The source's persistent flags, into the new header (one write)
        // and onto this mapping too (allow-discards: the restore's own
        // writes may discard through it).
        let why = (!persistent.is_empty()).then(|| {
            format!(
                "LUKS2 on {dev}: opened as {open_as}, and its header given the source's persistent flags ({}), as the source's header had them",
                c.get("config_flags")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        let flagged = !persistent.is_empty();
        o.extend(persistent);
        o.push(dev.clone());
        o.push(open_as.clone());
        out.push(Cmd {
            argv: o,
            why,
            ..Cmd::default()
        });
        // cryptsetup's open exits 0 when it can't write the flags ("Device
        // activated but cannot make flags persistent.") and writes only
        // those the kernel reports active: the header is read back, its
        // config.flags held to exactly the source's (readback.rs,
        // `luks2_flags`).  Only after a flagged open: a flagless or LUKS1
        // source's steps are as they were.
        if flagged {
            let want = crate::load::readback::luks2_flags_want(
                c.get("config_flags").unwrap_or(&Value::Null),
            );
            out.push(Cmd::read_back(&dev, &want).why(format!(
                "LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent"
            )));
        }
        self.closers.push(settled_unless_gone(
            &["cryptsetup", "status", &open_as],
            &format!("{open_as}: not open, nothing to close"),
            &["cryptsetup", "close", &open_as],
        ));
        self.open_luks(&under, &dev, &open_as, key.as_deref());
    }

    /// `keep_header` (docs/design/ubuntu-core.md, Decision 2): the LUKS2
    /// header the dump kept, written back with luksHeaderRestore and opened
    /// with --key-file (by the container's name, its LUKS label or the
    /// device): the source's volume key, keyslots and tokens, so whatever
    /// opened it there (a TPM-sealed key, a recovery key) opens it here.  No
    /// luksFormat, no luksAddKey, no token change.  NAME is the opened
    /// container's source device.
    #[allow(clippy::too_many_arguments)]
    fn luks_keep_header(
        &mut self,
        name: &str,
        under: &str,
        dev: &str,
        open_as: &str,
        c: &Value,
        h: &Value,
        out: &mut Vec<Cmd>,
    ) {
        let label = s(c, "label");
        if s(c, "version").as_deref() != Some("2") {
            self.problems.push(format!("{under}: the dump kept its LUKS header, which is LUKS{}: load keeps LUKS2 headers only", s(c, "version").unwrap_or("?".into())));
            return;
        }
        if self.opts.new_uuids {
            self.problems.push(format!("{under}: --new-uuids, and the dump kept its LUKS2 header, which carries the source's UUID"));
        }
        let file = crate::luksheader::path_at_load(
            self.opts.luks_header_dir.as_deref(),
            &self.opts.layout,
            &s(h, "file").unwrap_or_default(),
        );
        let bad_file = crate::luksheader::check_file(&file, h);
        if let Some(e) = &bad_file {
            self.problems.push(format!("{under}: the LUKS2 header the dump kept: {e} (dump wrote it to {}; give its directory with --luks-header-dir, where `bko-holt luks-headers` fetches it from the backup)", s(h, "written_to").unwrap_or_default()));
        }
        // The data segment must fit the partition it's restored to.
        // A segment of a fixed size must fit whole; a `dynamic` one (Ubuntu
        // Core's) takes what follows its offset, so only that is checked.
        let seg = c.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
        let offset = num(&seg, "offset").unwrap_or(0);
        if let Some(have) = self.layout.device(under).and_then(|v| num(v, "size_bytes")) {
            match num(&seg, "size") {
                Some(size) if have < offset.saturating_add(size) => {
                    self.problems.push(format!("{under}: its kept LUKS2 header's data segment needs {} bytes, and the partition here has {have}", offset.saturating_add(size)));
                }
                None if have <= offset => {
                    self.problems.push(format!("{under}: its kept LUKS2 header's data segment starts at {offset} bytes, past the partition here ({have} bytes)"));
                }
                _ => {}
            }
        }
        self.kept_requirements(under, c);
        // Metadata the dump couldn't read is read from that file
        // (luksunread.rs): without it, its problem alone is said.
        let wipe = if bad_file.is_some() && crate::load::luksunread::unread(c).is_some() {
            self.luks_unread
                .push((self.luks_called(under), under.to_string()));
            vec![]
        } else {
            self.kept_wipe(name, under, dev, c)
        };
        let key = self
            .opts
            .key_file(open_as)
            .or_else(|| label.as_deref().and_then(|l| self.opts.key_file(l)))
            .or_else(|| self.opts.key_file(under))
            .map(str::to_string);
        // The question it is: a key it already has (holt-json.md, the plan's
        // keys: old_passphrase, no new one).  --key-file takes any of its
        // three names; the messages name its label first.
        let first = label.clone().unwrap_or_else(|| open_as.to_string());
        let mut names = vec![first.clone()];
        for n in [open_as, under] {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
            }
        }
        let node_name = crate::sys::dm_escaped(open_as);
        let provides = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| {
                let n = d.at(&["dm", "dm_name"]).and_then(Value::as_str);
                n == Some(open_as) || n == Some(&node_name)
            })
            .filter_map(|d| s(d, "name"))
            .collect();
        self.key_asks.push(KeyAsk {
            kind: "luks_kept_header",
            group: first,
            names,
            devices: vec![under.to_string()],
            provides,
            unlock: "old_passphrase",
            given: key.is_some(),
            min_bytes: 1,
            max_bytes: 512,
        });
        let Some(key) = key else {
            let name = label.clone().unwrap_or_else(|| open_as.to_string());
            let how = if crate::load::gnomeos::of(&self.layout.v).is_some() {
                "GNOME OS: its recovery key as text, the dashed groups exactly with no newline, as `printf %s KEY > FILE` writes them"
            } else if crate::load::deepin::of(&self.layout.v).is_some() {
                crate::load::deepin::KEY_HOW
            } else {
                "Ubuntu Core: its recovery key, made into FILE by `bko-holt recovery-key-file FILE`"
            };
            let text = format!(
                "{under}: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file {name}=FILE ({how})"
            );
            self.coded(Problem::new(ProblemCode::KeptHeaderKeyNeeded, text).with("name", &name));
            return;
        };
        if !wipe.is_empty() {
            self.kept.push(crate::load::keptwipe::KeptWipe {
                under: under.to_string(),
                dev: dev.to_string(),
                disks: self.disks_under(under),
            });
        }
        out.extend(wipe);
        let restore = Cmd::new(&["cryptsetup", "luksHeaderRestore", "--batch-mode", dev, "--header-backup-file", &file]).why(format!(
            "LUKS2 on {dev}: the source's header{}, kept byte for byte (its volume key, keyslots and tokens); no luksFormat, no luksAddKey",
            label.map(|l| format!(" ({l})")).unwrap_or_default()
        ));
        // J20's hash takes the header by the SHA-256 the dump kept, which
        // its file was checked against above, not by the file's path: that
        // is where this rescue system keeps it (--luks-header-dir: a
        // bko-rescue session's directory, a test's temp tree; or beside the
        // layout), and the same plan has the same hash wherever that is.
        let kept_sha = format!("sha256:{}", s(h, "sha256").unwrap_or_default());
        out.push(Cmd {
            planned_argv: Some(
                [
                    "cryptsetup",
                    "luksHeaderRestore",
                    "--batch-mode",
                    dev,
                    "--header-backup-file",
                    kept_sha.as_str(),
                ]
                .map(str::to_string)
                .to_vec(),
            ),
            ..restore
        });
        out.push(Cmd::new(&[
            "cryptsetup",
            "open",
            &format!("--key-file={key}"),
            dev,
            open_as,
        ]));
        self.closers.push(settled_unless_gone(
            &["cryptsetup", "status", open_as],
            &format!("{open_as}: not open, nothing to close"),
            &["cryptsetup", "close", open_as],
        ));
        self.open_luks(under, dev, open_as, Some(&key));
    }
}
