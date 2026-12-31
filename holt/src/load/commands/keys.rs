//! The keys that open LUKS containers when the restored system starts: key
//! files, crypttab's and the kernel command line's, the temporary key they
//! are added with, and what the boot stage does for each.

use super::Builder;
use super::cmd::{Cmd, safe_target_subpath};
use super::keyslots::key_file_keyslot_cost;
use super::names::{num, s};
use crate::json::Value;
use crate::keylink;
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::crypttab_options;
use crate::load::lukskeys::{Untabbed, UntabbedKey};
use crate::load::{RUN_DIR, shell_quote};
use std::collections::BTreeSet;

/// Whether crypttab's key field names a file the restore brings back: an
/// absolute path in the restored tree, not systemd's path:device form, a
/// raw key device or a USB stick under /dev, or /proc, /sys or /run.
pub(crate) fn restorable_key_file(k: &str) -> bool {
    !k.contains(':')
        && safe_target_subpath(k)
        && !["/dev/", "/proc/", "/sys/", "/run/"]
            .iter()
            .any(|d| k.starts_with(d))
}

/// The plan problem for a LUKS container whose key file the restore can't
/// bring back and no --key-file covers.
pub(super) fn needs_key_file(open_as: &str, k: &str) -> Problem {
    let text = format!(
        "{open_as}: crypttab's key {k:?} isn't a file the restore brings back (it's on another device, or not a path in the restored tree): give --key-file {open_as}=FILE"
    );
    Problem::new(ProblemCode::KeyFileUnrestorable, text)
        .with("name", open_as)
        .with("key_file", k)
}

/// The plan problem for a LUKS container whose crypttab key file K the dump
/// found behind a link the restore can't make a keyslot of (WHY:
/// `keylink::Link::refusal`) and no --key-file covers.
pub(super) fn needs_key_file_link(open_as: &str, k: &str, why: &str) -> Problem {
    let text = format!(
        "{open_as}: crypttab's key file {why}: the restore can't add a keyslot of it: give --key-file {open_as}=FILE"
    );
    Problem::new(ProblemCode::KeyFileUnrestorable, text)
        .with("name", open_as)
        .with("key_file", k)
}

/// Why crypttab's entry E's key file K, a path the restore brings back,
/// still can't get a keyslot: the dump found a link on its path to
/// something that isn't a regular file it restores (`crate::keylink`).
/// None for any other entry, and for a dump made before the record
/// existed (2026-12-20): the boot stage's step checks it then.
pub(crate) fn key_file_link_refusal(e: &Value, k: &str) -> Option<String> {
    if !restorable_key_file(k) {
        return None;
    }
    keylink::Link::recorded(e).and_then(|l| l.refusal(k))
}

/// The boot stage's removal of `OPEN_AS`'s temporary key TMP from UNDER,
/// which can run again (a boot stage tried again before its key steps all
/// ran): while TMP still opens UNDER, its keyslot is removed.  With TMP
/// gone (a reboot cleared `RUN_DIR` before the stage ran again) nothing is
/// removed, as before, and the exit status is still 0, but a `warning:`
/// on stderr (the step `warns`, so the terminal has it) says a keyslot of
/// a key nobody has may be left, and how to find and remove it by hand
/// without removing the restored key file K's keyslot (under the target
/// T, read with SLICE, crypttab's keyfile-offset/size as cryptsetup
/// options), a token's, or the last keyslot a key the user has opens.
pub(super) fn temp_key_removal(
    tmp: &str,
    open_as: &str,
    under: &str,
    t: &str,
    k: &str,
    slice: &str,
) -> String {
    // autoreviewed: original kept
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let gone = shell_quote(&temp_key_gone_text(tmp, open_as, under, t, k, slice));
    format!(
        "if [ -e {x} ]; then {{ {}; }}; else echo {gone} >&2; fi",
        luks_key_test(&x, &u, &format!("cryptsetup luksRemoveKey {u} {x}"), ":"),
    )
}

/// What follows `||` after the luksAddKey of a boot key step with
/// --key-file GIVEN (the restored key file K's keyslot, for `OPEN_AS` on
/// UNDER): the step ends with luksAddKey's status, nothing after it
/// running on a keyslot that isn't there.  GIVEN's key not opening UNDER
/// (the plain mixed case: a format stage without --key-file, its
/// temporary key TMP the only keyslot) is said in words, not by
/// cryptsetup's "No key available" alone: which key, that no keyslot
/// changed, TMP's keyslot kept while the run has it, what to do.  A
/// luksAddKey failing for another reason (crypttab's keyslot N taken):
/// cryptsetup's own word alone.
pub(crate) fn given_add_failed(
    given: &str,
    under: &str,
    open_as: &str,
    k: &str,
    tmp: Option<&str>,
) -> String {
    // autoreviewed: original kept
    let (g, u) = (shell_quote(given), shell_quote(under));
    let no_open = shell_quote(&format!(
        "{open_as}: --key-file's key does not open {under}, so no keyslot of the restored key file {k} was added and none removed. Give --key-file {open_as}=FILE with a key that opens {under}, or run the boot stage again without --key-file, before rebooting"
    ));
    let still_tmp = match tmp {
        Some(x) => format!(
            "[ -e {} ] && echo {} >&2; ",
            shell_quote(x),
            shell_quote(&format!(
                "{open_as}: the temporary key {x}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays, and opens it while this run has the key: the boot stage without --key-file adds the restored key file's keyslot with it"
            ))
        ),
        None => String::new(),
    };
    format!(
        "{{ ak=$?; cryptsetup open --test-passphrase --key-file={g} {u} 2>/dev/null || {{ echo {no_open} >&2; {still_tmp}}}; exit \"$ak\"; }}"
    )
}

/// The boot stage's --key-file key step (`keylink::Kept::Given`): removal
/// of the temporary key TMP (`RUN_DIR/keys/NAME`) that a format stage run
/// without --key-file made `OPEN_AS` with (luks), once the step has shown
/// that KEEP (what `KEEP_TEST`, a `cryptsetup open --test-passphrase`
/// command, tests: the restored key file it has just put in place, or
/// --key-file's key) opens UNDER.  Without it the restored container kept
/// one keyslot more than the source's, of a random key nobody has.
///
/// Only while TMP is there and still opens UNDER: a format stage with
/// --key-file made none (`HoltTest1`, `BackShot1`), and with TMP gone (a
/// reboot cleared `RUN_DIR`, and every mark of the format stage with it)
/// nothing knowable says one was made, so a missing TMP is silent, unlike
/// `temp_key_removal`'s, and no cryptsetup command runs then (the step's
/// plan text says to check luksDump after a reboot).  Only when GIVEN
/// (--key-file, shell-quoted) does not hold TMP's bytes, as `cmp -s` says
/// by its exit 1: with TMP's bytes (the temporary key given back as
/// --key-file) that keyslot is --key-file's key's too, and `KEEP_TEST`
/// (--key-file's key, when it is KEEP) would pass through that very
/// keyslot.  Any other cmp status (no cmp, a file it can't read) proves
/// nothing: the keyslot stays, and a `warning:` says so.
/// `KEEP_TEST` runs right before luksRemoveKey, so the removal never
/// rests on a step before it having worked (a luksAddKey that failed):
/// with KEEP not opening UNDER then, TMP's keyslot stays and, with
/// `FAIL_UNPROVEN`, the step fails, saying no keyslot was removed; without
/// it (a key file the step refused, where only --key-file's key is
/// tested), a `warning:` says so and the step goes on.  A random key
/// shares no keyslot with another key, and luksRemoveKey removes only the
/// keyslot TMP opens; after it, KEEP must still open UNDER, and with
/// `GIVEN_TOO` so must GIVEN if it did before, else the step fails, saying
/// so.
#[allow(clippy::too_many_arguments)]
pub(crate) fn given_temp_key_removal(
    tmp: &str,
    given: &str,
    under: &str,
    open_as: &str,
    keep: &str,
    keep_test: &str,
    given_too: bool,
    fail_unproven: bool,
) -> String {
    // autorewritten
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let made = format!("(a format stage without --key-file made {under} with it)");
    let which_keys = format!(
        "which keys open it: cryptsetup luksDump {under} lists the keyslots, and cryptsetup open --test-passphrase --key-slot=N --key-file=FILE {under} shows whether FILE opens keyslot N"
    );
    let by_hand = format!(
        "remove it: cryptsetup luksRemoveKey {under} {tmp} while this run has the key, else (a reboot since) find its keyslot with cryptsetup luksDump {under} and remove it with cryptsetup luksKillSlot {under} N"
    );
    let or_lost = |what: &str| {
        let lost = shell_quote(&format!(
            "{open_as}: the temporary key {tmp}'s keyslot on {under} was removed {made}, but then {what} no longer opened {under}. Before rebooting, see {which_keys}"
        ));
        format!("2>/dev/null || {{ echo {lost} >&2; exit 1; }}")
    };
    let unproven = if fail_unproven {
        let text = shell_quote(&format!(
            "{open_as}: {keep} does not open {under}, so no keyslot was removed: the temporary key {tmp}'s keyslot on {under} {made} stays. See {which_keys}"
        ));
        format!("echo {text} >&2; exit 1")
    } else {
        let text = shell_quote(&format!(
            "warning: {open_as}: {keep} does not open {under}, so the temporary key {tmp}'s keyslot on {under} {made} stays, and holds a random key nobody has. Once a key you have opens {under}, {by_hand}"
        ));
        format!("echo {text} >&2")
    };
    let given_test = format!("cryptsetup open --test-passphrase --key-file={given} {u}");
    let (before, after) = if given_too {
        (
            format!("if {given_test} 2>/dev/null; then g=1; else g=; fi; "),
            format!(
                "; [ -z \"$g\" ] || {given_test} {}",
                or_lost("--key-file's key")
            ),
        )
    } else {
        (String::new(), String::new())
    };
    let remove = format!(
        "{before}if {keep_test} 2>/dev/null; then cryptsetup luksRemoveKey {u} {x} || exit; {keep_test} {}{after}; else {unproven}; fi",
        or_lost(keep)
    );
    let no_cmp = shell_quote(&format!(
        "warning: {open_as}: cmp could not compare --key-file's key with the temporary key {tmp} (exit "
    ));
    let no_cmp_end = shell_quote(&format!(
        "), so the temporary key's keyslot on {under} {made} stays: it may be --key-file's key's keyslot too. If --key-file's key is not a copy of {tmp}, {by_hand}. Never remove the last keyslot a key you have opens."
    ));
    format!(
        "if [ -e {x} ]; then cmp -s {given} {x}; cs=$?; if [ \"$cs\" -eq 1 ]; then {}; elif [ \"$cs\" -ne 0 ]; then echo {no_cmp}\"$cs\"{no_cmp_end} >&2; fi; fi",
        luks_key_test(&x, &u, &remove, ":")
    )
}

/// `temp_key_removal`'s warning when the temporary key TMP is gone: one
/// line, so the terminal shows it whole.  It names the restored key file
/// K (T/K from the rescue system, with crypttab's slice SLICE) and says
/// to keep its keyslot: the restored boot unlocks UNDER with it (GRUB's
/// cryptodisk and the encrypt hook too), and a test with the passphrase
/// alone would take it for the leftover one.  Keyslots a LUKS2 token
/// names (systemd-cryptenroll's TPM2 or FIDO2, clevis), enrolled after
/// the restore, no such test opens: kept too.
pub(crate) fn temp_key_gone_text(
    tmp: &str,
    open_as: &str,
    under: &str,
    t: &str,
    k: &str,
    slice: &str,
) -> String {
    // autoreviewed: original kept
    let at = shell_quote(&format!("{}{k}", t.trim_end_matches('/')));
    format!(
        "warning: {open_as}: the temporary key {tmp} is gone (most likely a reboot cleared {RUN_DIR} before the boot stage ran again), so its keyslot on {under}, if one is left, was not removed, and holds a random key nobody has. To find it: cryptsetup luksDump {under} lists the keyslots; cryptsetup open --test-passphrase --key-slot=N {under} shows whether your passphrase opens keyslot N, and cryptsetup open --test-passphrase --key-slot=N --key-file={at}{slice} {under} whether the restored key file {k} does ({at} from the rescue system while the restored system is mounted at {t}; {k} in the restored system itself). Keep the keyslot of the restored key file: the restored system unlocks {under} with it. Keep, too, every keyslot the Tokens section of luksDump names (systemd-tpm2, systemd-fido2, clevis), which neither test opens. Remove a keyslot that none of these opens with cryptsetup luksKillSlot {under} N, giving a key that opens another keyslot (the passphrase it asks for, or --key-file=FILE). Never remove the last keyslot a key you have opens."
    )
}

/// A boot key step's test of KEY (a shell-quoted key file, its slice
/// options after it) on the LUKS device U, then by cryptsetup's exit
/// status: 0 (a keyslot takes KEY) runs OPENS, 2 (none does: "No key
/// available") runs NOT, and anything else (no memory for argon2, a lock,
/// a key file that can't be read) fails the step with that status, so no
/// keyslot is added twice and none is left behind without a word.
pub(crate) fn luks_key_test(key: &str, u: &str, opens: &str, not: &str) -> String {
    key_test(None, key, u, opens, not)
}

/// `luks_key_test` asking keyslot SLOT alone (crypttab's `key-slot=`):
/// cryptsetup exits 1 ("No usable keyslot is available") when that keyslot
/// is empty and 2 when it holds another key, and either runs NOT: a key
/// that opens only another keyslot still gets one in SLOT.
pub(crate) fn luks_key_test_slot(key: &str, slot: u64, u: &str, opens: &str, not: &str) -> String {
    key_test(Some(slot), key, u, opens, not)
}

/// `luks_key_test_slot` of a SLOT, `luks_key_test` of none.
fn key_test(slot: Option<u64>, key: &str, u: &str, opens: &str, not: &str) -> String {
    let (only, no_key) = match slot {
        Some(n) => (format!(" --key-slot={n}"), "1|2"),
        None => (String::new(), "2"),
    };
    let shown = u.replace(['"', '\\', '`', '$', '\''], "");
    format!(
        "cryptsetup open --test-passphrase{only} --key-file={key} {u} 2>/dev/null; s=$?; case $s in 0) {opens} ;; {no_key}) {not} ;; *) echo \"cryptsetup open --test-passphrase{only} on {shown}: exit $s\" >&2; exit $s ;; esac"
    )
}

/// The options of the crypttab line E that have a value, as (name, value).  With
/// them, for an entry of `OpenRC`'s dmcrypt, what its options= (cryptsetup's own)
/// say of the key, by crypttab's names.
fn key_options(e: &Value) -> Vec<(&str, &str)> {
    let options = crypttab_options(e).into_iter();
    let cryptsetups = e.get_str("cryptsetup_options").unwrap_or_default();
    options
        .filter_map(|o| o.split_once('='))
        .chain(cryptsetup_key_options(cryptsetups))
        .collect()
}

/// The key's keyslot and the bytes of its file in OPTIONS, cryptsetup's command
/// line options, by crypttab's names for them.
fn cryptsetup_key_options(options: &str) -> Vec<(&'static str, &str)> {
    // autorewritten
    const NAMES: [(&str, &str); 5] = [
        ("-l", "keyfile-size"),
        ("--keyfile-size", "keyfile-size"),
        ("--keyfile-offset", "keyfile-offset"),
        ("-S", "key-slot"),
        ("--key-slot", "key-slot"),
    ];
    let mut found = Vec::new();
    let mut words = options.split_whitespace();
    while let Some(word) = words.next() {
        let known = |(option, name)| Some((name, word.strip_prefix(option)?));
        let Some((name, rest)) = NAMES.into_iter().find_map(known) else {
            continue;
        };
        // `-l32`, `--keyfile-size=32`, or the next word.
        let value = match rest {
            "" => words.next(),
            _ => Some(rest.trim_start_matches('=')),
        };
        found.extend(value.map(|v| (name, v)));
    }
    found
}

/// crypttab's `key-slot=N` (or Debian's spelling, `keyslot=N`) in the line
/// E, or dmcrypt's (`key_options`): cryptsetup then tries keyslot N alone at
/// boot, so the key crypttab opens the container with must be made in that
/// keyslot (crypto-5).  Ok(None) when E has none; Err(N) when N isn't a
/// keyslot a LUKS VERSION header has (8 in LUKS1, 32 in LUKS2), which load
/// leaves as it was.
pub(crate) fn crypttab_key_slot(e: &Value, version: &str) -> Result<Option<u64>, String> {
    // autorewritten
    let slot = key_options(e)
        .into_iter()
        .find(|(name, _)| matches!(*name, "key-slot" | "keyslot"));
    let Some((_, n)) = slot else {
        return Ok(None);
    };
    let keyslots = if version == "1" { 8 } else { 32 };
    match n.parse::<u64>() {
        Ok(n) if n < keyslots => Ok(Some(n)),
        _ => Err(n.to_string()),
    }
}

/// What load does with the key file mkinitcpio's encrypt hook opens a
/// container with (`Builder::encrypt_hook_key`).
pub(crate) enum HookKey {
    /// Its keyslot is added (the file's path in the restored tree).
    Add(String),
    /// None is, and the plan says why.
    Note(String),
    /// None is for the file (its path in the restored tree), and the plan
    /// says why: the dump tried dracut's key file on the container and it
    /// didn't open it, or the answer isn't known.  No record of key files
    /// (`content.key_files`) stands in for that answer
    /// (`Builder::untabbed_key`).
    Refused(String, String),
}

/// The file name of a container's temporary key under `RUN_DIR/keys`, the
/// same in the format and the boot stage; None for a name that can't be one.
pub(crate) fn temp_key_name(open_as: &str) -> Option<String> {
    let n = open_as.replace('/', "_");
    (!n.is_empty() && !matches!(n.as_str(), "." | "..") && !n.contains('\0')).then_some(n)
}

/// The key file crypttab's line E names, if its key field names any.
fn named_key_file(e: &Value) -> Option<&str> {
    e.get_str("key_file")
        .filter(|k| !matches!(*k, "none" | "-" | ""))
}

/// A key file the restore brings back, and the container it opens.
struct KeyFile<'a> {
    /// The container's source name (a dm device), what it's opened as, and
    /// the LUKS device it is on here.
    container: String,
    open_as: String,
    under: String,
    /// The file, in the restored tree at `target`.
    path: String,
    target: &'a str,
    /// crypttab's line for the container (null for none).
    tab: Value,
    /// The file where crypttab doesn't name it: the one an initramfs hook
    /// opens the container with (pearOS's /`crypto_keyfile.bin` in
    /// mkinitcpio's FILES=, crypttab's key field `none`), or one the
    /// source's dump found opening it (`content.key_files`,
    /// load/lukskeys.rs), back in the source's keyslot at its cost.
    untabbed: Option<UntabbedKey>,
    /// Where an untabbed file comes from, for the plan (` (...)`).
    origin: String,
    /// Whether it gets its keyslot only as the regular file the dump tried,
    /// reached through no link, and a warning otherwise: the step goes on
    /// then, as crypttab doesn't name the file and nothing at boot needs
    /// it.  So for a recorded file, and for dracut's `install_items` file,
    /// whose keyslot only the dump's test gives (`dracut_key.opens`); not
    /// for mkinitcpio's FILES= file that the dump didn't record.
    recorded: bool,
    /// The keyslot crypttab's key-slot=N names for it (luks left it free;
    /// None for an untabbed file, which that isn't about):
    /// made there, and tested there alone, since one in another keyslot
    /// doesn't open the container at boot.
    pin: Option<u64>,
    /// crypttab's keyfile-offset= and keyfile-size= (`key_options`), which say
    /// what bytes of the file are the key, as cryptsetup's options for a test.
    slice: String,
    /// luksAddKey's options: the keyslot's cost, that slice, its number.
    add_options: String,
}

impl KeyFile<'_> {
    /// Adds the file's keyslot with ADD (a shell command), unless the file
    /// opens the container already: --key-file's bytes may be the key
    /// file's, and a boot stage tried again before its key steps all ran
    /// adds no second keyslot of the same key.
    fn unless_open(&self, add: &str) -> String {
        let key = format!("{}{}", keylink::VAR, self.slice);
        key_test(self.pin, &key, &shell_quote(&self.under), ":", add)
    }

    /// The warning that a `recorded` file gets no keyslot.  Another keyslot
    /// opens the container then: --key-file's, or with the temporary key the
    /// new passphrase that the format stage asked for beside it (luks).
    fn skipped(&self) -> String {
        format!(
            "{}: the restored {} is not a regular file in the restored tree reached through no link (above): no key slot of it is added",
            self.open_as, self.path
        )
    }

    /// BODY, where the restored system can read the key file; else the step
    /// fails before any keyslot changes, as a missing key file always made
    /// it do (KEPT: what opens the container then).
    ///
    /// The file is read as the restored system reads it: every link on its
    /// path followed inside the target, as a chroot there would
    /// (`crate::keylink`: `bko-holt key-path`), never in the rescue system,
    /// whose own file cryptsetup would otherwise make a keyslot of.
    /// `keylink::VAR` is the file that names.
    fn or_fail(&self, kept: keylink::Kept<'_>, body: &str) -> String {
        keylink::or_fail(
            self.target,
            &self.path,
            &self.open_as,
            &self.under,
            kept,
            body,
        )
    }

    /// The boot stage's step where --key-file GIVEN's key opens the
    /// container: that keyslot stays (it's how the restore was opened, and
    /// `BackShot1`'s typed passphrase), and the restored key file gets one
    /// beside it, as the source had (Manjaro's Calamares: the passphrase,
    /// and /`crypto_keyfile.bin`, which its initramfs carries and opens /
    /// with).
    ///
    /// A format stage without --key-file made the container with a temporary
    /// key.  Its keyslot goes once a key the user keeps is shown to open the
    /// container, as the boot stage without --key-file does, so that it has
    /// the source's keyslots, not one more of a random key nobody has: once
    /// the key file does (in keyslot N with crypttab's key-slot=N; a recorded
    /// file's keyslot is the dump's, not crypttab's N, so in any), or, with
    /// the key file refused, once GIVEN does.  Only while this run has the
    /// temporary key (`given_temp_key_removal`).
    ///
    /// A file refused for a link gets no keyslot, once GIVEN's key opens the
    /// container (`Kept::Given`), as the plan's note does for a link the dump
    /// found.  With crypttab's key-slot=N GIVEN must open keyslot N, the only
    /// one the restored boot tries: the format stage, which saw no link, left
    /// N free for the key file and put GIVEN's key elsewhere, so the step
    /// fails instead, nothing changed.
    fn step_beside_given(&self, given: &str) -> Cmd {
        // autorewritten
        let (k, under, open_as) = (&self.path, &self.under, &self.open_as);
        let (r, g, u) = (keylink::VAR, shell_quote(given), shell_quote(under));
        let tmp = temp_key_name(open_as).map(|n| format!("{RUN_DIR}/keys/{n}"));
        let temp_removal = |keep: &str, keep_test: &str, strict: bool| {
            let tmp = tmp.as_deref()?;
            Some(given_temp_key_removal(
                tmp, &g, under, open_as, keep, keep_test, strict, strict,
            ))
        };
        let mut body = self.unless_open(&format!(
            "cryptsetup luksAddKey --key-file={g}{} {u} {r} || {}",
            self.add_options,
            given_add_failed(given, under, open_as, k, tmp.as_deref())
        ));
        let keep_slot = self
            .pin
            .map(|n| format!(" --key-slot={n}"))
            .unwrap_or_default();
        let key_file_test = format!(
            "cryptsetup open --test-passphrase{keep_slot} --key-file={r}{} {u}",
            self.slice
        );
        let key_file = format!("the restored key file {k}");
        if let Some(removal) = temp_removal(&key_file, &key_file_test, true) {
            body = format!("{body}; {removal}");
        }
        let script = if self.recorded {
            let given_test = format!("cryptsetup open --test-passphrase --key-file={g} {u}");
            let refused = temp_removal("--key-file's key", &given_test, false).unwrap_or_default();
            keylink::or_warn_else(
                self.target,
                k,
                open_as,
                true,
                &self.skipped(),
                &body,
                &refused,
            )
        } else {
            self.or_fail(keylink::Kept::Given(&g, self.pin, tmp.as_deref()), &body)
        };
        key_step(&script)
            .warns()
            .why(format!("{open_as}: the restored key file {k}{}, a keyslot beside --key-file's, unless it opens {under} already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump {under} for a keyslot of it left)", self.origin))
            // (given_temp_key_removal warns.)
            .may_lack(&["cmp"])
    }

    /// The boot stage's step where assemble gave the container a passphrase
    /// of its own beside the temporary key TMP (luks), which BESIDE names:
    /// the key file's keyslot added, and the temporary key's removed.
    /// Should TMP be gone by now (a reboot cleared `RUN_DIR`, and the
    /// container was opened with that passphrase), cryptsetup asks for the
    /// passphrase instead of failing without it, and a `warning:` says that
    /// a keyslot of TMP may be left (`temp_key_removal`).
    fn step_beside_passphrase(&self, tmp: &str, beside: &str) -> Cmd {
        // autorewritten
        let (k, under, open_as) = (&self.path, &self.under, &self.open_as);
        let (r, x, u) = (keylink::VAR, shell_quote(tmp), shell_quote(under));
        let options = &self.add_options;
        let add = self.unless_open(&format!(
            "if [ -e {x} ]; then cryptsetup luksAddKey --key-file={x}{options} {u} {r}; else cryptsetup luksAddKey{options} {u} {r}; fi || exit"
        ));
        let remove = temp_key_removal(tmp, open_as, under, self.target, k, &self.slice);
        let script = if self.recorded {
            let add = keylink::or_warn(self.target, k, open_as, true, &self.skipped(), &add);
            format!("{add}; {remove}")
        } else {
            self.or_fail(
                keylink::Kept::TempOr(beside, self.pin),
                &format!("{add}; {remove}"),
            )
        };
        key_step(&script)
            .warns()
            .why(format!("{open_as}: the restored key file {k}{}, a keyslot beside {beside} (unless it opens {under} already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)", self.origin))
    }

    /// The boot stage's steps where the temporary key TMP opens the
    /// container alone: the key file's keyslot added, then TMP's removed.
    /// The first fails, before any keyslot is added, on a key file the
    /// restored system couldn't read: the second then never runs, and the
    /// temporary key stays.
    fn steps_instead_of_temp(&self, tmp: &str) -> Vec<Cmd> {
        // autorewritten
        let (k, under, open_as) = (&self.path, &self.under, &self.open_as);
        let add = self.unless_open(&format!(
            "cryptsetup luksAddKey --key-file={}{} {} {}",
            shell_quote(tmp),
            self.add_options,
            shell_quote(under),
            keylink::VAR
        ));
        let remove = temp_key_removal(tmp, open_as, under, self.target, k, &self.slice);
        vec![
            key_step(&self.or_fail(keylink::Kept::Temp(self.pin), &add)).why(format!(
                "{open_as}: the restored key file {k}, unless it opens {under} already"
            )),
            key_step(&remove)
                .why(format!(
                    "{open_as}: the temporary key, removed while it still opens {under}"
                ))
                .warns(),
        ]
    }
}

/// One of the boot stage's key steps, run by sh.
fn key_step(script: &str) -> Cmd {
    Cmd::new(&["sh", "-c", script]).key_step()
}

impl Builder<'_> {
    /// The key group of the LUKS container `OPEN_AS` (holt-json.md, the
    /// plan's keys): the source asked once at boot for every container
    /// whose crypttab line has `keyscript=decrypt_keyctl` and the same key
    /// name, so they're one group, named by the first of them met; any
    /// other container is a group of its own.
    pub(crate) fn key_group(&self, open_as: &str, uuid: Option<&str>) -> String {
        // autorewritten
        let key_name = |name: &str, uuid: Option<&str>| {
            let line = self.layout.crypttab_entry(name, uuid)?;
            Self::keyctl_key(line)
        };
        let first = key_name(open_as, uuid).and_then(|mine| {
            self.key_asks.iter().find(|k| {
                let name = k.names.first().filter(|_| k.kind == "luks");
                name.is_some_and(|n| key_name(n, None).as_ref() == Some(&mine))
            })
        });
        first.map_or_else(|| open_as.to_string(), |k| k.group.clone())
    }

    /// What load does with the key file mkinitcpio's encrypt hook opens
    /// the LUKS device NAME (opened as `OPEN_AS`) with by itself
    /// (`Layout::encrypt_hook_key`), when crypttab gives it none: None when
    /// it isn't the hook's container (or crypttab names a key file: that
    /// one is crypttab's, `restored_key_files`), else `Add` the file's
    /// keyslot or a `Note` saying why not.  The format and the boot stage
    /// ask the same, so they agree.
    ///
    /// The hook's container: a `cryptdevice=` value whose device part
    /// names the container's LUKS device (by `UUID=`, `PARTUUID=`,
    /// `LABEL=` or a /dev path the dump records for it; the mapper name
    /// after it isn't trusted: a stale or foreign entry could carry it),
    /// and the container under / (the hook opens the one root= is on).
    /// The stock hook honours one `cryptdevice=`: should the boot entries
    /// name two containers under /, neither gets a keyslot (a note says
    /// so); entries naming no container, or one not under /, are stale or
    /// another's and are left out.  Its keyslot only when the source's
    /// header had two keyslots or more that no token holds (LUKS1's active
    /// ones): the passphrase's and the key file's, as pearOS's Calamares
    /// makes them; with one, the key file had none of its own there.
    ///
    /// dracut's the same way (`boot.initramfs.dracut_key`, `MocaccinoOS`'s
    /// Calamares: crypttab's key field `none`, /`crypto_keyfile.bin` in
    /// `install_items` and in the LUKS1 root's second keyslot), but for
    /// which containers and on what evidence: each container under / an
    /// `rd.luks.uuid=` names (dracut opens them all, so no one-container
    /// rule), and only one the key file opened when the dump tried it
    /// (`dracut_key.opens`), never by a keyslot count; a dump that didn't
    /// try (older, or without root) gives a note and no keyslot, and one
    /// that tried, where the file didn't open it or the answer isn't known
    /// (null), `Refused`.
    pub(crate) fn encrypt_hook_key(&self, name: &str, open_as: &str) -> Option<HookKey> {
        // autorewritten
        // dracut's key file: only on the systems approved for it.
        if !self.dracut_key_restored() {
            return None;
        }
        let dm_name = self
            .dm_device(name)
            .and_then(|d| d.str_at(&["dm", "dm_name"]))
            .unwrap_or(open_as);
        let uuid = self.luks_uuid_of(name);
        let tab = self
            .layout
            .crypttab_entry(dm_name, uuid.as_deref())
            .or_else(|| self.layout.crypttab_entry(open_as, uuid.as_deref()));
        // The dump's `dracut_key.opens` leaves out the container this
        // finds a key for, by the same rule (`layout::crypttab_line`).
        if tab.is_some_and(crate::load::layout::crypttab_gives_key) {
            return None;
        }
        let (file, present, values, dracut) = self.layout.encrypt_hook_key()?;
        let named = self.containers_under_root(&values);
        let (_, value) = named.iter().find(|(n, _)| n == name)?;
        Some(if dracut {
            let uuid = value.trim_start_matches("UUID=");
            self.dracut_hook_key(open_as, file, present, uuid)
        } else {
            self.mkinitcpio_hook_key(name, open_as, file, present, &named)
        })
    }

    /// The containers under / that the boot entries' VALUES name
    /// (`cryptdevice_target`), each with the first value that does.
    fn containers_under_root(&self, values: &[String]) -> Vec<(String, String)> {
        // autorewritten
        let Some(root) = self.root_device() else {
            return Vec::new();
        };
        let mut named: Vec<(String, String)> = values
            .iter()
            .filter_map(|v| Some((self.cryptdevice_target(v)?, v.clone())))
            .filter(|(container, _)| self.reaches(root.clone(), container))
            .collect();
        named.sort();
        named.dedup_by(|a, b| a.0 == b.0);
        named
    }

    /// `encrypt_hook_key` for mkinitcpio's FILE, of the containers NAMED.
    fn mkinitcpio_hook_key(
        &self,
        name: &str,
        open_as: &str,
        file: String,
        present: bool,
        named: &[(String, String)],
    ) -> HookKey {
        // autorewritten
        if named.len() > 1 {
            let mut list: Vec<String> = named
                .iter()
                .map(|(_, value)| format!("cryptdevice={value}"))
                .collect();
            list.sort();
            return HookKey::Note(format!(
                "{open_as}: the boot entries name more than one container under / ({}), and mkinitcpio's encrypt hook opens one: no keyslot of its key file {file} (FILES=) is added",
                list.join(", ")
            ));
        }
        if !present {
            return HookKey::Note(format!(
                "{open_as}: mkinitcpio's FILES= names {file} for its encrypt hook, but there was no such file when the dump was made: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"
            ));
        }
        if !restorable_key_file(&file) {
            return HookKey::Note(format!(
                "{open_as}: mkinitcpio's encrypt hook opens it with {file:?} (FILES=), which isn't a file the restore brings back: no keyslot of it is added, and the restored initramfs asks for the passphrase"
            ));
        }
        let had = match self.source_open_keyslots(name) {
            Some(n) if n >= 2 => return HookKey::Add(file),
            Some(1) => "1 keyslot".to_string(),
            Some(n) => format!("{n} keyslots"),
            None => "no record of the keyslots".to_string(),
        };
        HookKey::Note(format!(
            "{open_as}: mkinitcpio's FILES= carries {file} for its encrypt hook, but the source's LUKS header had {had} no token holds, so the key file had none of its own there: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"
        ))
    }

    /// `encrypt_hook_key` for dracut's FILE and the container with this LUKS
    /// UUID, by what the dump found when it tried the file on it.
    fn dracut_hook_key(&self, open_as: &str, file: String, present: bool, uuid: &str) -> HookKey {
        // autorewritten
        if !present {
            return HookKey::Note(format!(
                "{open_as}: dracut's install_items names {file}, but there was no such file when the dump was made: no keyslot of it is added"
            ));
        }
        if !restorable_key_file(&file) {
            return HookKey::Note(format!(
                "{open_as}: dracut's install_items carries {file:?}, which isn't a file the restore brings back: no keyslot of it is added"
            ));
        }
        let carries = format!("{open_as}: dracut's install_items carries {file}");
        match self.layout.dracut_key_opens(uuid) {
            Some(Some(true)) => HookKey::Add(file),
            Some(Some(false)) => HookKey::Refused(
                file,
                format!(
                    "{carries}, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added"
                ),
            ),
            Some(None) => HookKey::Refused(
                file,
                format!(
                    "{carries}, and the dump tried whether it opens the source's container (cryptsetup open --test-passphrase), but the answer isn't known (the dump's warnings say why): no keyslot of it is added, as the source may have had none"
                ),
            ),
            None => {
                let opens = ["boot", "initramfs", "dracut_key", "opens"];
                let untried = if self.layout.v.at(&opens).is_some() {
                    // Tried elsewhere, not here: the dump leaves out only a
                    // container whose device it didn't find, and one that
                    // crypttab gives a key (`encrypt_hook_key` passes that).
                    "it didn't find the container's device"
                } else {
                    "a dump made before it did, or without root or cryptsetup"
                };
                HookKey::Note(format!(
                    "{carries}, but the dump didn't try whether it opens the source's container ({untried}): no keyslot of it is added, as the source may have had none"
                ))
            }
        }
    }

    /// The source device mounted at /.
    fn root_device(&self) -> Option<String> {
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let root = mounts.iter().find(|m| m.get_str("target") == Some("/"))?;
        s(root, "device")
    }

    /// The device-mapper device NAME (its source kernel name).
    fn dm_device(&self, name: &str) -> Option<&Value> {
        let dms = self.layout.arr(&["storage", "dm_devices"]);
        dms.iter().find(|d| d.get_str("name") == Some(name))
    }

    /// The LUKS header's content under the container NAME.
    fn luks_header(&self, name: &str) -> Option<&Value> {
        self.layout.content(self.layout.slaves(name).first()?)
    }

    /// Whether a hook key file (`encrypt_hook_key`) is dracut's
    /// `install_items`' (`MocaccinoOS`), not mkinitcpio's FILES=: the plan's
    /// words for it.
    pub(crate) fn hook_by_dracut(&self) -> bool {
        self.layout.str_at(&["boot", "initramfs", "generator"]) == Some("dracut")
    }

    /// The LUKS UUID of the container dm device NAME: its header's, else
    /// the dm's.
    fn luks_uuid_of(&self, name: &str) -> Option<String> {
        self.luks_header(name)
            .and_then(|c| s(c, "uuid"))
            .or_else(|| {
                let uuid = self.dm_device(name)?.str_at(&["dm", "luks_uuid"])?;
                Some(uuid.to_string())
            })
    }

    /// Whether `encrypt_hook_key` may give dracut's `install_items` key
    /// file (`boot.initramfs.dracut_key`) its keyslot back: on openmamba
    /// (docs/design/openmamba.md, "What bko-holt has") and `MocaccinoOS`
    /// (os/mocaccino's, docs/design/mocaccino.md), the systems whose
    /// restore output the user approved it for, whose Calamares puts
    /// `/crypto_keyfile.bin` into the LUKS1 root's second keyslot and
    /// calamares-luks.conf's `install_items`.  Any other dracut system gets
    /// no keyslot of it and no note of it, as before the field: its steps are
    /// unchanged (`lost_keyslot_notes` counts what doesn't come back).
    /// mkinitcpio's key file (pearOS) isn't gated here.
    fn dracut_key_restored(&self) -> bool {
        // DECISION(key-file-slot-by-system): with dracut, the keyslot of a key file that only the
        // initramfs names is made again on openmamba and MocaccinoOS alone. Alternative: on every
        // dracut system. User, 2026-12-20.
        self.layout.str_at(&["boot", "initramfs", "generator"]) != Some("dracut")
            || self
                .layout
                .str_at(&["os", "id"])
                .is_some_and(|id| crate::keyboard::DRACUT_KEY_SYSTEMS.contains(&id))
    }

    /// The plan's note for the root's container on a system
    /// `dracut_key_restored` approves (openmamba, `MocaccinoOS`) whose
    /// dracut dump has no `boot.initramfs.dracut_key` (made by a build
    /// before the field, or whose dump found no key file in
    /// `install_items`): `encrypt_hook_key` then has nothing to go by, and
    /// load makes the new passphrase's keyslot alone.  For the container
    /// NAME (opened as `open_as`, its LUKS UUID `uuid`) when crypttab gives it
    /// no key file (the caller's test), it's under / (`reaches`: the
    /// installer's luksbootkeyfile keys the root's container only), and
    /// the source's header had two keyslots or more no token holds
    /// (`source_open_keyslots`): the other may have been the installer's
    /// `/crypto_keyfile.bin`.  None elsewhere, and wherever the dump has the
    /// field (`encrypt_hook_key` adds the keyslot or says why not).
    pub(super) fn dracut_key_unrecorded_note(
        &self,
        name: &str,
        open_as: &str,
        uuid: Option<&str>,
    ) -> Option<String> {
        // autorewritten
        let field = self.layout.v.at(&["boot", "initramfs", "dracut_key"]);
        if !self.hook_by_dracut() || !self.dracut_key_restored() || field.is_some() {
            return None;
        }
        if !self.reaches(self.root_device()?, name) {
            return None;
        }
        let n = self.source_open_keyslots(name).filter(|n| *n >= 2)?;
        let dev = uuid.map_or_else(
            || "DEVICE".to_string(),
            |u| format!("/dev/disk/by-uuid/{u}"),
        );
        Some(format!(
            "{open_as}: the source's LUKS header had {n} keyslots, and the dump recorded no key file for them (no boot.initramfs.dracut_key: a dump from an older bko-holt, or none found in dracut's install_items), so load makes only the new passphrase's: a key file the source opened it with, such as the installer's /crypto_keyfile.bin, opens nothing until its keyslot is added again (on the restored system: cryptsetup luksAddKey {dev} /crypto_keyfile.bin)"
        ))
    }

    /// The keyslots of the source's LUKS header under the container NAME
    /// that a passphrase or key file opens: LUKS1's active ones, LUKS2's
    /// that no token holds (systemd-tpm2's, -fido2's, -recovery's are
    /// another key).  None when the dump doesn't say.
    pub(crate) fn source_open_keyslots(&self, name: &str) -> Option<u64> {
        // autorewritten
        let c = self.luks_header(name)?;
        if c.get_str("version") == Some("1") {
            return num(c, "keyslots_active");
        }
        let id = |k: &Value| {
            let text = k.as_str().map(str::to_string);
            text.or_else(|| k.as_u64().map(|n| n.to_string()))
        };
        let held: BTreeSet<String> = c
            .arr_at(&["tokens"])
            .iter()
            .flat_map(|t| t.arr_at(&["keyslots"]))
            .filter_map(id)
            .collect();
        let slots = c.get_arr("keyslots")?;
        let open = slots.iter().filter_map(|k| k.get_str("id"));
        Some(open.filter(|id| !held.contains(*id)).count() as u64)
    }

    /// The crypt dm device (its source kernel name) whose LUKS device a
    /// `cryptdevice=DEVICE:NAME[:OPTIONS]` value's DEVICE names: `UUID=`
    /// or /dev/disk/by-uuid/ its LUKS UUID, `PARTUUID=` its partition's
    /// GPT UUID, `LABEL=` its LUKS2 label, or a /dev path the dump records
    /// for the device (its path or one of its links).  NAME isn't looked
    /// at.
    fn cryptdevice_target(&self, value: &str) -> Option<String> {
        // autorewritten
        let dev = value.split(':').next().filter(|dev| !dev.is_empty())?;
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| d.str_at(&["dm", "target"]) == Some("crypt"))
            .filter_map(|d| s(d, "name"))
            .find(|n| {
                let under = self.layout.slaves(n);
                under.first().is_some_and(|u| self.is_called(u, dev))
            })
    }

    /// Whether SPEC, the DEVICE of `cryptdevice_target`, names the source
    /// device U.
    fn is_called(&self, u: &str, spec: &str) -> bool {
        // autorewritten
        let (device, header) = (self.layout.device(u), self.layout.content(u));
        let is = |of: Option<&Value>, key: &str, want: &str| {
            of.and_then(|v| v.get_str(key)) == Some(want)
        };
        let has_uuid = |of: Option<&Value>, want: &str| {
            of.and_then(|v| v.get_str("uuid"))
                .is_some_and(|v| v.eq_ignore_ascii_case(want))
        };
        let links = device.map_or(&[][..], |d| d.arr_at(&["links"]));
        let linked = |want: &str| links.iter().any(|l| l.as_str() == Some(want));
        if let Some(uuid) = spec
            .strip_prefix("UUID=")
            .or_else(|| spec.strip_prefix("/dev/disk/by-uuid/"))
        {
            return has_uuid(header, uuid);
        }
        if let Some(uuid) = spec.strip_prefix("PARTUUID=") {
            let partuuids = links
                .iter()
                .filter_map(|l| l.as_str()?.strip_prefix("/dev/disk/by-partuuid/"));
            return has_uuid(device, uuid)
                || partuuids.into_iter().any(|v| v.eq_ignore_ascii_case(uuid));
        }
        if let Some(label) = spec.strip_prefix("LABEL=") {
            return is(header, "label", label) || linked(&format!("/dev/disk/by-label/{label}"));
        }
        spec.starts_with("/dev/") && (is(device, "path", spec) || linked(spec))
    }

    /// crypttab line E's key field when it has `keyscript=decrypt_keyctl`
    /// (the name the key is kept under at boot), else None.
    pub(crate) fn keyctl_key(e: &Value) -> Option<String> {
        crypttab_options(e)
            .contains(&"keyscript=decrypt_keyctl")
            .then(|| s(e, "key_file").unwrap_or_default())
    }

    /// The keyslot crypttab's `key-slot=` names for its key file of the
    /// LUKS2 container opened as `OPEN_AS` (its LUKS content C).  None where
    /// crypttab gives no key file (keyctl's key name is a passphrase's):
    /// the keyslot isn't the typed passphrase's for that, as systemd tries
    /// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian a
    /// keyscript's key.
    pub(super) fn crypttab_key_file_slot(&self, open_as: &str, c: &Value) -> Option<u64> {
        let e = self.layout.crypttab_entry(open_as, c.get_str("uuid"))?;
        named_key_file(e).filter(|_| Self::keyctl_key(e).is_none())?;
        crypttab_key_slot(e, "2").ok().flatten()
    }

    /// Where the restored system finds each ZFS encryption root's key, as the
    /// source did: they were made with --key-file's files, which only this
    /// system has.
    pub(crate) fn key_locations(&self) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for ds in self.layout.arr(&["storage", "zfs", "tools", "datasets"]) {
            let name = s(ds, "name").unwrap_or_default();
            let pool = name.split('/').next().unwrap_or("");
            let is_root = ds.get_str("encryptionroot") == Some(name.as_str());
            if !is_root || !self.pools.contains(&self.zname(pool)) {
                continue;
            }
            let location = ds.get_str("keylocation").unwrap_or("prompt");
            let set = format!("keylocation={location}");
            out.push(
                Cmd::new(&["zfs", "set", &set, &self.zname(&name)])
                    .why(format!("{name}: unlocks as the source did")),
            );
        }
        out
    }

    /// Keys: the restored key files (crypttab's) replace the temporary ones
    /// LUKS was made with, or join the key --key-file gave.
    pub(crate) fn restored_key_files(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        for dm in self.layout.arr(&["storage", "dm_devices"]) {
            let Some(key) = self.key_file_of(dm, t) else {
                continue;
            };
            if let Some(given) = self.opts.key_file(&key.open_as) {
                if self.joins_given_key(&key) {
                    out.push(key.step_beside_given(given));
                }
            } else if let Some(tmp) = self.replaces_temp_key(&key) {
                let grub_asks = Self::keyctl_key(&key.tab).is_none()
                    && self.grub_reads_boot_through(&key.container);
                if key.untabbed.is_some() {
                    out.push(key.step_beside_passphrase(&tmp, "the new passphrase"));
                } else if grub_asks {
                    out.push(key.step_beside_passphrase(&tmp, "the passphrase GRUB asks for"));
                } else {
                    out.extend(key.steps_instead_of_temp(&tmp));
                }
            }
        }
        out
    }

    /// The key file that opens device-mapper device DM in the system
    /// restored at T, as the format stage found it (luks): crypttab's, else
    /// one it doesn't name.  None: DM is no container, its key is random at
    /// every boot, no file opens it, or its header was kept
    /// (`luks_keep_header`), with the source's keyslots.
    fn key_file_of<'t>(&self, dm: &Value, t: &'t str) -> Option<KeyFile<'t>> {
        // autorewritten
        if dm.str_at(&["dm", "target"]) != Some("crypt") {
            return None;
        }
        let container = s(dm, "name").unwrap_or_default();
        if self.layout.random_key_crypt(&container).is_some() {
            return None;
        }
        let dm_name = dm.str_at(&["dm", "dm_name"]).unwrap_or(&container);
        let tab = self
            .layout
            .crypttab_entry(dm_name, dm.str_at(&["dm", "luks_uuid"]));
        let open_as = tab
            .and_then(|e| s(e, "name"))
            .unwrap_or_else(|| dm_name.to_string());
        let (path, untabbed) = if let Some(k) = tab.and_then(named_key_file) {
            (k.to_string(), None)
        } else {
            let u = self.key_file_not_in(tab, &container, &open_as)?;
            (u.path.clone(), Some(u))
        };
        let slaves = self.layout.slaves(&container);
        let device = slaves.first();
        if device.is_some_and(|u| crate::luksheader::kept(&self.layout.v, u).is_some()) {
            return None;
        }
        let mut key = KeyFile {
            under: device.and_then(|u| self.names.dev(u)).unwrap_or_default(),
            container,
            open_as,
            path,
            target: t,
            tab: tab.cloned().unwrap_or(Value::Null),
            origin: untabbed
                .as_ref()
                .map(|u| format!(" ({})", self.untabbed_origin(u)))
                .unwrap_or_default(),
            recorded: untabbed
                .as_ref()
                .is_some_and(|u| u.recorded || (u.hook && self.hook_by_dracut())),
            untabbed,
            pin: None,
            slice: String::new(),
            add_options: String::new(),
        };
        self.keyslot_options(&mut key);
        Some(key)
    }

    /// The key file that opens CONTAINER though crypttab's line TAB names
    /// none.  Not where TAB's key is a passphrase's (keyctl), or the name
    /// can't be a temporary key's.
    fn key_file_not_in(
        &self,
        tab: Option<&Value>,
        container: &str,
        open_as: &str,
    ) -> Option<UntabbedKey> {
        // autorewritten
        if tab.is_some_and(|e| Self::keyctl_key(e).is_some()) || temp_key_name(open_as).is_none() {
            return None;
        }
        match self.untabbed_key(container, open_as)? {
            Untabbed::Add(u) => Some(u),
            Untabbed::Note(_) => None,
        }
    }

    /// KEY's keyslot: its number, the bytes of the file it is made of, and
    /// what it costs to open.  That is what the source's keyslot cost, not
    /// what cryptsetup benchmarks here: the cost of the very keyslot, where
    /// the dump recorded which one the file opened, else
    /// `key_file_keyslot_cost`'s guess.
    fn keyslot_options(&self, key: &mut KeyFile<'_>) {
        // autorewritten
        let header = self.luks_header(&key.container).unwrap_or(&Value::Null);
        let version = header.get_str("version").unwrap_or("2");
        let tabbed = if key.untabbed.is_some() {
            None
        } else {
            // (crypttab's key-slot= isn't about a file it doesn't name.)
            key.pin = crypttab_key_slot(&key.tab, version).ok().flatten();
            let given = self.opts.key_file(&key.open_as).is_some();
            self.tabbed_key(&key.container, &key.path, key.pin, given)
        };
        let (number, cost) = match (&key.untabbed, tabbed) {
            (Some(u), _) if !u.cost.is_empty() => (None, vec![]),
            (_, Some((number, cost))) => (number, cost),
            _ => (None, key_file_keyslot_cost(header, version, key.pin)),
        };
        for option in &cost {
            key.add_options += " ";
            key.add_options += &shell_quote(option);
        }
        for (name, value) in key_options(&key.tab) {
            if matches!(name, "keyfile-offset" | "keyfile-size") {
                let value = shell_quote(value);
                key.slice.extend([" --", name, "=", &value]);
                key.add_options.extend([" --new-", name, "=", &value]);
            }
        }
        if let Some(n) = key.pin.or(number) {
            key.add_options.extend([" --key-slot=", &n.to_string()]);
        }
        if let Some(u) = &key.untabbed {
            key.add_options += &u.add_options();
        }
    }

    /// Whether KEY gets a keyslot beside --key-file's (then noted in
    /// `key_files_added`).  Not where it's no file in the restored tree: a
    /// key in systemd's path:device form (`BackShot1`'s drive unlock), one
    /// under /dev (a raw key device, a USB stick's by-id name), /proc, /sys
    /// or /run, or a name in the key field that Debian's keyscript= takes
    /// (`decrypt_derived`'s, `decrypt_keyctl`'s).  Nor crypttab's behind a
    /// link that the dump found the restored boot can't read, as the plan's
    /// note says (luks).
    fn joins_given_key(&mut self, key: &KeyFile<'_>) -> bool {
        // autorewritten
        let k = &key.path;
        let elsewhere = ["/dev/", "/proc/", "/sys/", "/run/"];
        if k.contains(':') || !k.starts_with('/') || elsewhere.iter().any(|d| k.starts_with(d)) {
            return false;
        }
        if !safe_target_subpath(k) {
            self.problem_once(format!(
                "{}: crypttab key file {k:?} isn't a path under the target",
                key.open_as
            ));
            return false;
        }
        if key.untabbed.is_none() && key_file_link_refusal(&key.tab, k).is_some() {
            return false;
        }
        self.key_files_added
            .insert(key.container.clone(), k.clone());
        true
    }

    /// The temporary key that KEY's keyslot takes the place of (KEY is then
    /// noted in `key_files_added`), or None and a problem.  The format stage
    /// refused these already (luks): said again in case its crypttab lookup
    /// differs, never skipped with the temporary key the only one.
    fn replaces_temp_key(&mut self, key: &KeyFile<'_>) -> Option<String> {
        // autorewritten
        let (k, open_as) = (&key.path, &key.open_as);
        if !restorable_key_file(k) {
            self.problem_once_coded(needs_key_file(open_as, k));
            return None;
        }
        if key.untabbed.is_none() {
            if let Some(why) = key_file_link_refusal(&key.tab, k) {
                self.problem_once_coded(needs_key_file_link(open_as, k, &why));
                return None;
            }
        }
        let Some(file) = temp_key_name(open_as) else {
            let text = format!(
                "{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE"
            );
            self.problem_once_coded(
                Problem::new(ProblemCode::KeyNameUnusable, text).with("name", open_as),
            );
            return None;
        };
        self.key_files_added
            .insert(key.container.clone(), k.clone());
        Some(format!("{RUN_DIR}/keys/{file}"))
    }
}
