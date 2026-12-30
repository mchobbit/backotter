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
/// something that isn't a regular file it restores (crate::keylink).
/// None for any other entry, and for a dump made before the record
/// existed (2026-12-20): the boot stage's step checks it then.
pub(crate) fn key_file_link_refusal(e: &Value, k: &str) -> Option<String> {
    if !restorable_key_file(k) {
        return None;
    }
    keylink::Link::recorded(e).and_then(|l| l.refusal(k))
}

/// The boot stage's removal of OPEN_AS's temporary key TMP from UNDER,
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
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let gone = shell_quote(&temp_key_gone_text(tmp, open_as, under, t, k, slice));
    format!(
        "if [ -e {x} ]; then {{ {}; }}; else echo {gone} >&2; fi",
        luks_key_test(&x, &u, &format!("cryptsetup luksRemoveKey {u} {x}"), ":"),
    )
}

/// What follows `||` after the luksAddKey of a boot key step with
/// --key-file GIVEN (the restored key file K's keyslot, for OPEN_AS on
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
/// without --key-file made OPEN_AS with (luks), once the step has shown
/// that KEEP (what KEEP_TEST, a `cryptsetup open --test-passphrase`
/// command, tests: the restored key file it has just put in place, or
/// --key-file's key) opens UNDER.  Without it the restored container kept
/// one keyslot more than the source's, of a random key nobody has.
///
/// Only while TMP is there and still opens UNDER: a format stage with
/// --key-file made none (HoltTest1, BackShot1), and with TMP gone (a
/// reboot cleared `RUN_DIR`, and every mark of the format stage with it)
/// nothing knowable says one was made, so a missing TMP is silent, unlike
/// `temp_key_removal`'s, and no cryptsetup command runs then (the step's
/// plan text says to check luksDump after a reboot).  Only when GIVEN
/// (--key-file, shell-quoted) does not hold TMP's bytes, as `cmp -s` says
/// by its exit 1: with TMP's bytes (the temporary key given back as
/// --key-file) that keyslot is --key-file's key's too, and KEEP_TEST
/// (--key-file's key, when it is KEEP) would pass through that very
/// keyslot.  Any other cmp status (no cmp, a file it can't read) proves
/// nothing: the keyslot stays, and a `warning:` says so.
/// KEEP_TEST runs right before luksRemoveKey, so the removal never
/// rests on a step before it having worked (a luksAddKey that failed):
/// with KEEP not opening UNDER then, TMP's keyslot stays and, with
/// FAIL_UNPROVEN, the step fails, saying no keyslot was removed; without
/// it (a key file the step refused, where only --key-file's key is
/// tested), a `warning:` says so and the step goes on.  A random key
/// shares no keyslot with another key, and luksRemoveKey removes only the
/// keyslot TMP opens; after it, KEEP must still open UNDER, and with
/// GIVEN_TOO so must GIVEN if it did before, else the step fails, saying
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
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let lost = |what: &str| {
        shell_quote(&format!(
            "{open_as}: the temporary key {tmp}'s keyslot on {under} was removed (a format stage without --key-file made {under} with it), but then {what} no longer opened {under}. Before rebooting, see which keys open it: cryptsetup luksDump {under} lists the keyslots, and cryptsetup open --test-passphrase --key-slot=N --key-file=FILE {under} shows whether FILE opens keyslot N"
        ))
    };
    let unproven = if fail_unproven {
        format!(
            "echo {} >&2; exit 1",
            shell_quote(&format!(
                "{open_as}: {keep} does not open {under}, so no keyslot was removed: the temporary key {tmp}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays. See which keys open it: cryptsetup luksDump {under} lists the keyslots, and cryptsetup open --test-passphrase --key-slot=N --key-file=FILE {under} shows whether FILE opens keyslot N"
            ))
        )
    } else {
        format!(
            "echo {} >&2",
            shell_quote(&format!(
                "warning: {open_as}: {keep} does not open {under}, so the temporary key {tmp}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays, and holds a random key nobody has. Once a key you have opens {under}, remove it: cryptsetup luksRemoveKey {under} {tmp} while this run has the key, else (a reboot since) find its keyslot with cryptsetup luksDump {under} and remove it with cryptsetup luksKillSlot {under} N"
            ))
        )
    };
    let (before, after) = if given_too {
        (
            format!(
                "if cryptsetup open --test-passphrase --key-file={given} {u} 2>/dev/null; then g=1; else g=; fi; "
            ),
            format!(
                "; [ -z \"$g\" ] || cryptsetup open --test-passphrase --key-file={given} {u} 2>/dev/null || {{ echo {} >&2; exit 1; }}",
                lost("--key-file's key")
            ),
        )
    } else {
        (String::new(), String::new())
    };
    let remove = format!(
        "{before}if {keep_test} 2>/dev/null; then cryptsetup luksRemoveKey {u} {x} || exit; {keep_test} 2>/dev/null || {{ echo {} >&2; exit 1; }}{after}; else {unproven}; fi",
        lost(keep)
    );
    // cmp's 1 alone says the two differ: 0 is the temporary key given back,
    // and any other status (no cmp, a file it can't read) proves nothing,
    // so the keyslot stays, with a `warning:` (KEEP_TEST would pass
    // through that very keyslot, and luksRemoveKey remove it).
    let (no_cmp, no_cmp_end) = (
        shell_quote(&format!(
            "warning: {open_as}: cmp could not compare --key-file's key with the temporary key {tmp} (exit "
        )),
        shell_quote(&format!(
            "), so the temporary key's keyslot on {under} (a format stage without --key-file made {under} with it) stays: it may be --key-file's key's keyslot too. If --key-file's key is not a copy of {tmp}, remove it: cryptsetup luksRemoveKey {under} {tmp} while this run has the key, else (a reboot since) find its keyslot with cryptsetup luksDump {under} and remove it with cryptsetup luksKillSlot {under} N. Never remove the last keyslot a key you have opens."
        )),
    );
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
    format!(
        "cryptsetup open --test-passphrase --key-file={key} {u} 2>/dev/null; s=$?; case $s in 0) {opens} ;; 2) {not} ;; *) echo \"cryptsetup open --test-passphrase on {}: exit $s\" >&2; exit $s ;; esac",
        u.replace(['"', '\\', '`', '$', '\''], "")
    )
}

/// `luks_key_test` asking keyslot SLOT alone (crypttab's `key-slot=`):
/// cryptsetup exits 1 ("No usable keyslot is available") when that keyslot
/// is empty and 2 when it holds another key, and either runs NOT: a key
/// that opens only another keyslot still gets one in SLOT.
pub(crate) fn luks_key_test_slot(key: &str, slot: u64, u: &str, opens: &str, not: &str) -> String {
    format!(
        "cryptsetup open --test-passphrase --key-slot={slot} --key-file={key} {u} 2>/dev/null; s=$?; case $s in 0) {opens} ;; 1|2) {not} ;; *) echo \"cryptsetup open --test-passphrase --key-slot={slot} on {}: exit $s\" >&2; exit $s ;; esac",
        u.replace(['"', '\\', '`', '$', '\''], "")
    )
}

/// crypttab's `key-slot=N` (or Debian's spelling, `keyslot=N`) in the line
/// E: cryptsetup then tries keyslot N alone at boot, so the key crypttab
/// opens the container with must be made in that keyslot (crypto-5).
/// Ok(None) when E has none; Err(N) when N isn't a keyslot a LUKS VERSION
/// header has (8 in LUKS1, 32 in LUKS2), which load leaves as it was.
pub(crate) fn crypttab_key_slot(e: &Value, version: &str) -> Result<Option<u64>, String> {
    let opts: Vec<&str> = match e.get("options") {
        Some(Value::Arr(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::Str(o)) => o.split(',').collect(),
        _ => Vec::new(),
    };
    let Some(v) = opts.iter().find_map(|o| {
        o.trim()
            .split_once('=')
            .filter(|(n, _)| matches!(*n, "key-slot" | "keyslot"))
            .map(|(_, v)| v)
    }) else {
        return Ok(None);
    };
    let max = if version == "1" { 8 } else { 32 };
    match v.parse::<u64>() {
        Ok(n) if n < max => Ok(Some(n)),
        _ => Err(v.to_string()),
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

impl Builder<'_> {
    /// The key group of the LUKS container `OPEN_AS` (holt-json.md, the
    /// plan's keys): the source asked once at boot for every container
    /// whose crypttab line has `keyscript=decrypt_keyctl` and the same key
    /// name, so they're one group, named by the first of them met; any
    /// other container is a group of its own.
    pub(crate) fn key_group(&self, open_as: &str, uuid: Option<&str>) -> String {
        let Some(mine) = self
            .layout
            .crypttab_entry(open_as, uuid)
            .and_then(Self::keyctl_key)
        else {
            return open_as.to_string();
        };
        for k in self.key_asks.iter().filter(|k| k.kind == "luks") {
            let Some(name) = k.names.first() else {
                continue;
            };
            if self
                .layout
                .crypttab_entry(name, None)
                .and_then(Self::keyctl_key)
                .as_deref()
                == Some(mine.as_str())
            {
                return k.group.clone();
            }
        }
        open_as.to_string()
    }

    /// What load does with the key file mkinitcpio's encrypt hook opens
    /// the LUKS device NAME (opened as OPEN_AS) with by itself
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
    /// Calamares: crypttab's key field `none`, /crypto_keyfile.bin in
    /// `install_items` and in the LUKS1 root's second keyslot), but for
    /// which containers and on what evidence: each container under / an
    /// `rd.luks.uuid=` names (dracut opens them all, so no one-container
    /// rule), and only one the key file opened when the dump tried it
    /// (`dracut_key.opens`), never by a keyslot count; a dump that didn't
    /// try (older, or without root) gives a note and no keyslot, and one
    /// that tried, where the file didn't open it or the answer isn't known
    /// (null), `Refused`.
    pub(crate) fn encrypt_hook_key(&self, name: &str, open_as: &str) -> Option<HookKey> {
        // dracut's key file: only on the systems approved for it (`dracut_key_restored`).
        if !self.dracut_key_restored() {
            return None;
        }
        let dm = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(name));
        let dm_name = dm
            .and_then(|d| d.at(&["dm", "dm_name"]))
            .and_then(Value::as_str)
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
        let root = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
            .and_then(|m| s(m, "device"));
        let mut named: Vec<(String, String)> = values
            .iter()
            .filter_map(|c| self.cryptdevice_target(c).map(|n| (n, c.clone())))
            .filter(|(n, _)| root.clone().is_some_and(|r| self.reaches(r, n)))
            .collect();
        if !named.iter().any(|(n, _)| n == name) {
            return None;
        }
        named.sort();
        named.dedup_by(|a, b| a.0 == b.0);
        // dracut opens every rd.luks.uuid= container, and the dump says of
        // each whether the key file opens it: no one-container rule there.
        if named.len() > 1 && !dracut {
            let mut list: Vec<String> = named
                .iter()
                .map(|(_, c)| format!("cryptdevice={c}"))
                .collect();
            list.sort();
            return Some(HookKey::Note(format!(
                "{open_as}: the boot entries name more than one container under / ({}), and mkinitcpio's encrypt hook opens one: no keyslot of its key file {file} (FILES=) is added",
                list.join(", ")
            )));
        }
        if !present {
            if dracut {
                return Some(HookKey::Note(format!(
                    "{open_as}: dracut's install_items names {file}, but there was no such file when the dump was made: no keyslot of it is added"
                )));
            }
            return Some(HookKey::Note(format!(
                "{open_as}: mkinitcpio's FILES= names {file} for its encrypt hook, but there was no such file when the dump was made: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did"
            )));
        }
        if !restorable_key_file(&file) {
            if dracut {
                return Some(HookKey::Note(format!(
                    "{open_as}: dracut's install_items carries {file:?}, which isn't a file the restore brings back: no keyslot of it is added"
                )));
            }
            return Some(HookKey::Note(format!(
                "{open_as}: mkinitcpio's encrypt hook opens it with {file:?} (FILES=), which isn't a file the restore brings back: no keyslot of it is added, and the restored initramfs asks for the passphrase"
            )));
        }
        if dracut {
            // Evidence, not a keyslot count: the dump tried the key file
            // on the source's container (`dracut_key.opens`).
            let uuid = named
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, c)| c.trim_start_matches("UUID=").to_string())?;
            return Some(match self.layout.dracut_key_opens(&uuid) {
                Some(Some(true)) => HookKey::Add(file),
                Some(Some(false)) => {
                    let note = format!(
                        "{open_as}: dracut's install_items carries {file}, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added"
                    );
                    HookKey::Refused(file, note)
                }
                Some(None) => {
                    let note = format!(
                        "{open_as}: dracut's install_items carries {file}, and the dump tried whether it opens the source's container (cryptsetup open --test-passphrase), but the answer isn't known (the dump's warnings say why): no keyslot of it is added, as the source may have had none"
                    );
                    HookKey::Refused(file, note)
                }
                // Tried elsewhere, not here: the dump didn't find the
                // container's device (it leaves out only that, and one
                // crypttab gives a key, which returned above).
                None if self
                    .layout
                    .v
                    .at(&["boot", "initramfs", "dracut_key", "opens"])
                    .is_some() =>
                {
                    HookKey::Note(format!(
                        "{open_as}: dracut's install_items carries {file}, but the dump didn't try whether it opens the source's container (it didn't find the container's device): no keyslot of it is added, as the source may have had none"
                    ))
                }
                None => HookKey::Note(format!(
                    "{open_as}: dracut's install_items carries {file}, but the dump didn't try whether it opens the source's container (a dump made before it did, or without root or cryptsetup): no keyslot of it is added, as the source may have had none"
                )),
            });
        }
        match self.source_open_keyslots(name) {
            Some(n) if n >= 2 => Some(HookKey::Add(file)),
            n => Some(HookKey::Note(format!(
                "{open_as}: mkinitcpio's FILES= carries {file} for its encrypt hook, but the source's LUKS header had {} keyslot{} no token holds, so the key file had none of its own there: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did",
                n.map_or_else(|| "no record of the".to_string(), |n| n.to_string()),
                if n == Some(1) { "" } else { "s" },
            ))),
        }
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
        self.layout
            .slaves(name)
            .first()
            .and_then(|u| self.layout.content(u))
            .and_then(|c| s(c, "uuid"))
            .or_else(|| {
                self.layout
                    .arr(&["storage", "dm_devices"])
                    .iter()
                    .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
                    .and_then(|d| d.at(&["dm", "luks_uuid"]))
                    .and_then(Value::as_str)
                    .map(str::to_string)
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
        if !self.hook_by_dracut()
            || !self.dracut_key_restored()
            || self
                .layout
                .v
                .at(&["boot", "initramfs", "dracut_key"])
                .is_some()
        {
            return None;
        }
        let root = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
            .and_then(|m| s(m, "device"))?;
        if !self.reaches(root, name) {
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
        let c = self
            .layout
            .slaves(name)
            .first()
            .and_then(|u| self.layout.content(u))?;
        if s(c, "version").as_deref() == Some("1") {
            return num(c, "keyslots_active");
        }
        let held: BTreeSet<String> = c
            .get("tokens")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.get("keyslots").and_then(Value::as_array))
            .flatten()
            .filter_map(|k| {
                k.as_str()
                    .map(str::to_string)
                    .or_else(|| k.as_u64().map(|n| n.to_string()))
            })
            .collect();
        let slots = c.get("keyslots").and_then(Value::as_array)?;
        Some(
            slots
                .iter()
                .filter_map(|k| s(k, "id"))
                .filter(|id| !held.contains(id))
                .count() as u64,
        )
    }

    /// The crypt dm device (its source kernel name) whose LUKS device a
    /// `cryptdevice=DEVICE:NAME[:OPTIONS]` value's DEVICE names: `UUID=`
    /// or /dev/disk/by-uuid/ its LUKS UUID, `PARTUUID=` its partition's
    /// GPT UUID, `LABEL=` its LUKS2 label, or a /dev path the dump records
    /// for the device (its path or one of its links).  NAME isn't looked
    /// at.
    fn cryptdevice_target(&self, value: &str) -> Option<String> {
        let dev = value.split(':').next().unwrap_or("");
        if dev.is_empty() {
            return None;
        }
        let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt"))
            .filter_map(|d| s(d, "name"))
            .find(|n| {
                let Some(u) = self.layout.slaves(n).first().cloned() else {
                    return false;
                };
                let d = self.layout.device(&u);
                let c = self.layout.content(&u);
                let links: Vec<&str> = d
                    .and_then(|d| d.get("links"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if let Some(x) = dev
                    .strip_prefix("UUID=")
                    .or_else(|| dev.strip_prefix("/dev/disk/by-uuid/"))
                {
                    c.and_then(|c| s(c, "uuid")).is_some_and(|v| eq(&v, x))
                } else if let Some(x) = dev.strip_prefix("PARTUUID=") {
                    d.and_then(|d| s(d, "uuid")).is_some_and(|v| eq(&v, x))
                        || links.iter().any(|l| {
                            l.strip_prefix("/dev/disk/by-partuuid/")
                                .is_some_and(|v| eq(v, x))
                        })
                } else if let Some(x) = dev.strip_prefix("LABEL=") {
                    c.and_then(|c| s(c, "label")).is_some_and(|v| v == x)
                        || links.contains(&format!("/dev/disk/by-label/{x}").as_str())
                } else if dev.starts_with("/dev/") {
                    d.and_then(|d| s(d, "path")).is_some_and(|p| p == dev) || links.contains(&dev)
                } else {
                    false
                }
            })
    }

    /// crypttab line E's key field when it has `keyscript=decrypt_keyctl`
    /// (the name the key is kept under at boot), else None.
    pub(crate) fn keyctl_key(e: &Value) -> Option<String> {
        let opts: Vec<&str> = match e.get("options") {
            Some(Value::Arr(a)) => a.iter().filter_map(Value::as_str).collect(),
            Some(Value::Str(o)) => o.split(',').collect(),
            _ => Vec::new(),
        };
        opts.iter()
            .any(|o| o.trim() == "keyscript=decrypt_keyctl")
            .then(|| s(e, "key_file").unwrap_or_default())
    }

    /// The keyslot crypttab's `key-slot=` names for its key file of the
    /// LUKS2 container opened as OPEN_AS (its LUKS content C).  None where
    /// crypttab gives no key file (keyctl's key name is a passphrase's):
    /// the keyslot isn't the typed passphrase's for that, as systemd tries
    /// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian a
    /// keyscript's key.
    pub(super) fn crypttab_key_file_slot(&self, open_as: &str, c: &Value) -> Option<u64> {
        let e = self
            .layout
            .crypttab_entry(open_as, s(c, "uuid").as_deref())?;
        let file = Self::keyctl_key(e).is_none()
            && s(e, "key_file").is_some_and(|k| !matches!(k.as_str(), "none" | "-" | ""));
        if file {
            crypttab_key_slot(e, "2").ok().flatten()
        } else {
            None
        }
    }

    /// Where the restored system finds each ZFS encryption root's key, as the
    /// source did: they were made with --key-file's files, which only this
    /// system has.
    pub(crate) fn key_locations(&self) -> Vec<Cmd> {
        let mut out = Vec::new();
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            let pool = name.split('/').next().unwrap_or("");
            if s(&ds, "encryptionroot").as_deref() != Some(name.as_str())
                || !self.pools.contains(&self.zname(pool))
            {
                continue;
            }
            let loc = s(&ds, "keylocation").unwrap_or("prompt".into());
            out.push(
                Cmd::new(&[
                    "zfs",
                    "set",
                    &format!("keylocation={loc}"),
                    &self.zname(&name),
                ])
                .why(format!("{name}: unlocks as the source did")),
            );
        }
        out
    }

    /// Keys: the restored key files (crypttab's) replace the temporary ones
    /// LUKS was made with, or join the key --key-file gave.
    pub(crate) fn restored_key_files(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        for dm in self.layout.arr(&["storage", "dm_devices"]).to_vec() {
            if dm.at(&["dm", "target"]).and_then(Value::as_str) != Some("crypt") {
                continue;
            }
            let name = s(&dm, "name").unwrap_or_default();
            // Its key is random at every boot: no keyslot, nothing to add.
            if self.layout.random_key_crypt(&name).is_some() {
                continue;
            }
            let dm_name = dm
                .at(&["dm", "dm_name"])
                .and_then(Value::as_str)
                .unwrap_or(&name)
                .to_string();
            let tab = self
                .layout
                .crypttab_entry(
                    &dm_name,
                    dm.at(&["dm", "luks_uuid"]).and_then(Value::as_str),
                )
                .cloned();
            let open_as = tab.as_ref().and_then(|e| s(e, "name")).unwrap_or(dm_name);
            // crypttab's key file, else the one mkinitcpio's encrypt hook
            // opens it with (`hook`: pearOS's /crypto_keyfile.bin in FILES,
            // crypttab's key field `none`), as the format stage found it
            // (luks: there when the dump was made, a file in the restored
            // tree, a name a temporary key can be kept under).
            // Or one the source's dump found opening it though crypttab
            // doesn't name it (`content.key_files`, load/lukskeys.rs), back
            // in the source's key slot at its cost.
            let (k, hook, untabbed): (String, bool, Option<UntabbedKey>) = match tab
                .as_ref()
                .and_then(|e| s(e, "key_file"))
                .filter(|k| !matches!(k.as_str(), "none" | "-" | ""))
            {
                Some(k) => (k, false, None),
                None if tab.as_ref().is_some_and(|e| Self::keyctl_key(e).is_some())
                    || temp_key_name(&open_as).is_none() =>
                {
                    continue;
                }
                None => match self.untabbed_key(&name, &open_as) {
                    Some(Untabbed::Add(u)) => (u.path.clone(), true, Some(u)),
                    _ => continue,
                },
            };
            let under = self
                .layout
                .slaves(&name)
                .first()
                .and_then(|u| self.names.dev(u))
                .unwrap_or_default();
            // The recorded slot and cost (none for crypttab's key file, or
            // a hook's the dump didn't record: as before).
            let slot_opts = untabbed
                .as_ref()
                .map(UntabbedKey::add_options)
                .unwrap_or_default();
            // The key file is read as the restored system reads it: every
            // link on its path followed inside T, as a chroot at T would
            // (crate::keylink: `bko-holt key-path`), never in the rescue
            // system, whose own file cryptsetup would otherwise make a
            // keyslot of.  `$k` is the file that names.  One it can't read
            // fails the step before any keyslot changes (keylink::or_fail),
            // as a missing key file always did; with --key-file, one
            // refused with a link on its path gets no keyslot instead, once
            // --key-file's key opens the container, keyslot N with
            // crypttab's key-slot=N (`Kept::Given`).
            // A recorded key file is the one the dump tried: a regular
            // file in the restored tree, reached through no link
            // (`--expect` itself).  Anything else gets no key slot, and a
            // warning the terminal sees; the step goes on (the temporary
            // key is still removed, the new passphrase's slot stays):
            // crypttab doesn't name the file, and nothing at boot needs it.
            // So too dracut's install_items file, whose keyslot only the
            // dump's test gives (`dracut_key.opens`); mkinitcpio's FILES=
            // file the dump didn't record is the hook's, as before.
            let dracut_hook = self.hook_by_dracut();
            let recorded = untabbed
                .as_ref()
                .is_some_and(|u| u.recorded || (u.hook && dracut_hook));
            let skipped = format!(
                "{open_as}: the restored {k} is not a regular file in the restored tree reached through no link (above): no key slot of it is added"
            );
            let e = tab.unwrap_or(Value::Null);
            // A kept header (luks_keep_header) has the source's keyslots,
            // its key file's among them: nothing to add.
            if self
                .layout
                .slaves(&name)
                .first()
                .is_some_and(|u| crate::luksheader::kept(&self.layout.v, u).is_some())
            {
                continue;
            }
            // Made with --key-file's key: that keyslot stays (it's how the
            // restore was opened, and BackShot1's typed passphrase), and the
            // restored key file gets one beside it, as the source had (Manjaro's
            // Calamares: the passphrase, and /crypto_keyfile.bin, which its
            // initramfs carries and opens / with).  Not when it already opens
            // the container (--key-file's bytes are the key file's): no second
            // keyslot of the same key.  A key in systemd's path:device form
            // (BackShot1's drive unlock) is on another device, and one under
            // /dev (a raw key device, a USB stick's by-id name), /proc, /sys
            // or /run isn't in the restored tree: nothing to add, as before.
            // crypttab's keyfile-offset= and keyfile-size= say which bytes of
            // the file are the key: the keyslot is made of those.
            let slice: Vec<(&str, String)> = e
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|o| o.split_once('='))
                .filter(|(n, _)| matches!(*n, "keyfile-offset" | "keyfile-size"))
                .map(|(n, v)| (n, v.to_string()))
                .collect();
            // crypttab's key-slot=N names the key file's keyslot (luks left
            // it free): made there, and tested there alone, since one in
            // another keyslot doesn't open it at boot.  Not the encrypt
            // hook's file, which crypttab doesn't name.
            let header = self
                .layout
                .slaves(&name)
                .first()
                .and_then(|u| self.layout.content(u))
                .cloned()
                .unwrap_or(Value::Null);
            let version = s(&header, "version").unwrap_or_else(|| "2".into());
            let pin = crypttab_key_slot(&e, &version)
                .ok()
                .flatten()
                .filter(|_| !hook);
            // The keyslot costs what the source's did (key_file_keyslot_cost),
            // not what cryptsetup benchmarks here.  A key file the dump
            // found in its own keyslot has that keyslot's cost already
            // (`slot_opts`, load/lukskeys.rs): that one, not a guess; so
            // crypttab's, with its number, where the dump recorded it.
            let tabbed = if hook {
                None
            } else {
                self.tabbed_key(&name, &k, pin, self.opts.key_file(&open_as).is_some())
            };
            let recorded_cost = untabbed.as_ref().is_some_and(|u| !u.cost.is_empty());
            let mut new_slice: String = (if recorded_cost {
                Vec::new()
            } else if let Some((_, cost)) = &tabbed {
                cost.clone()
            } else {
                key_file_keyslot_cost(&header, &version, pin)
            })
            .iter()
            .map(|a| format!(" {}", shell_quote(a)))
            .collect();
            new_slice.extend(
                slice
                    .iter()
                    .map(|(n, v)| format!(" --new-{n}={}", shell_quote(v))),
            );
            if let Some(n) = pin.or(tabbed.and_then(|(n, _)| n)) {
                new_slice.push_str(&format!(" --key-slot={n}"));
            }
            let key_test = |key: &str, u: &str, opens: &str, not: &str| match pin {
                Some(n) => luks_key_test_slot(key, n, u, opens, not),
                None => luks_key_test(key, u, opens, not),
            };
            let test_slice: String = slice
                .iter()
                .map(|(n, v)| format!(" --{n}={}", shell_quote(v)))
                .collect();
            let of_hook = match &untabbed {
                Some(u) => format!(" ({})", self.untabbed_origin(u)),
                None => String::new(),
            };
            if let Some(given) = self.opts.key_file(&open_as) {
                // Not a file in the restored tree (Debian's keyscript=
                // takes a name in the key field, decrypt_derived's or
                // decrypt_keyctl's): --key-file's keyslot is the one.
                if k.contains(':')
                    || !k.starts_with('/')
                    || ["/dev/", "/proc/", "/sys/", "/run/"]
                        .iter()
                        .any(|d| k.starts_with(d))
                {
                    continue;
                }
                if !safe_target_subpath(&k) {
                    self.problem_once(format!(
                        "{open_as}: crypttab key file {k:?} isn't a path under the target"
                    ));
                    continue;
                }
                // crypttab's key file behind a link the dump found the
                // restored boot can't read: no keyslot of it, as the plan's
                // note says (luks); --key-file's opens it.
                if untabbed.is_none() && key_file_link_refusal(&e, &k).is_some() {
                    continue;
                }
                self.key_files_added.insert(name.clone(), k.clone());
                let (r, g, u) = (keylink::VAR, shell_quote(given), shell_quote(&under));
                let tmp = temp_key_name(&open_as).map(|n| format!("{RUN_DIR}/keys/{n}"));
                // A luksAddKey that fails ends the step there, with its
                // status: nothing after it (the temporary key's removal)
                // runs on a keyslot that isn't there (given_add_failed).
                let add_failed = given_add_failed(given, &under, &open_as, &k, tmp.as_deref());
                let add = key_test(
                    &format!("{r}{test_slice}"),
                    &u,
                    ":",
                    &format!(
                        "cryptsetup luksAddKey --key-file={g}{new_slice}{slot_opts} {u} {r} || {add_failed}"
                    ),
                );
                // A format stage without --key-file made the container
                // with a temporary key (luks): once the key file's keyslot
                // is in place (it opens UNDER, in keyslot N with crypttab's
                // key-slot=N), that key's keyslot is removed, as the
                // boot stage without --key-file does, so the restored
                // container has the source's keyslots, not one more of a
                // random key nobody has (given_temp_key_removal: only
                // while the key is there; none at all after a format
                // stage with --key-file).  A recorded key file's keyslot
                // is the dump's, not crypttab's N: any keyslot it opens.
                let keep_slot = pin
                    .filter(|_| untabbed.is_none())
                    .map(|n| format!(" --key-slot={n}"))
                    .unwrap_or_default();
                let keep_test = format!(
                    "cryptsetup open --test-passphrase{keep_slot} --key-file={r}{test_slice} {u}"
                );
                let body = match &tmp {
                    Some(x) => format!(
                        "{add}; {}",
                        given_temp_key_removal(
                            x,
                            &g,
                            &under,
                            &open_as,
                            &format!("the restored key file {k}"),
                            &keep_test,
                            true,
                            true
                        )
                    ),
                    None => add,
                };
                // A recorded key file refused (no keyslot of it): the
                // temporary key goes once --key-file's key opens UNDER
                // (any keyslot: a recorded key's isn't crypttab's N), as
                // with crypttab's key file refused for a link (or_fail);
                // --key-file's key not opening it, a `warning:` that the
                // temporary key's keyslot stays.  Only while the run has
                // the temporary key: no cryptsetup command else.
                let refused = tmp
                    .as_ref()
                    .map(|x| {
                        given_temp_key_removal(
                            x,
                            &g,
                            &under,
                            &open_as,
                            "--key-file's key",
                            &format!("cryptsetup open --test-passphrase --key-file={g} {u}"),
                            false,
                            false,
                        )
                    })
                    .unwrap_or_default();
                // A recorded key file it can't read: no keyslot, a
                // warning (another keyslot opens it: --key-file's, or with
                // the temporary key the new passphrase the format stage
                // asked for beside it, luks's `ask`).  Crypttab's or the
                // hook's: the step fails, as a missing key file always
                // did, before any keyslot changes; one behind a link
                // instead warns and adds none, once --key-file's key opens
                // it (keylink::Kept::Given), as the plan's note does for a
                // link the dump found.  With crypttab's key-slot=N it must
                // open keyslot N, the only one the restored boot tries: the
                // format stage, which saw no link, left N free for the key
                // file and put --key-file's key elsewhere, so the step
                // fails instead, nothing changed.
                // The temporary key goes once a key the user keeps is
                // shown to open UNDER: after the key file's keyslot, or,
                // the key file refused with a link, once --key-file's key
                // opens it (or_fail), or, a recorded key file refused,
                // once --key-file's key opens it (`refused`).
                let step = if recorded {
                    Cmd::new(&[
                        "sh",
                        "-c",
                        &keylink::or_warn_else(t, &k, &open_as, true, &skipped, &body, &refused),
                    ])
                    .warns()
                } else {
                    Cmd::new(&[
                        "sh",
                        "-c",
                        &keylink::or_fail(
                            t,
                            &k,
                            &open_as,
                            &under,
                            keylink::Kept::Given(&g, pin, tmp.as_deref()),
                            &body,
                        ),
                    ])
                    .warns()
                };
                out.push(
                    step.why(format!("{open_as}: the restored key file {k}{of_hook}, a keyslot beside --key-file's, unless it opens {under} already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump {under} for a keyslot of it left)"))
                        .key_step()
                        // (given_temp_key_removal warns.)
                        .may_lack(&["cmp"]),
                );
                continue;
            }
            // The format stage made the container with a temporary key and
            // refused these already (luks): said again in case its crypttab
            // lookup differs, never skipped with the temporary key the only one.
            if !restorable_key_file(&k) {
                self.problem_once_coded(needs_key_file(&open_as, &k));
                continue;
            }
            if let Some(why) = untabbed
                .is_none()
                .then(|| key_file_link_refusal(&e, &k))
                .flatten()
            {
                self.problem_once_coded(needs_key_file_link(&open_as, &k, &why));
                continue;
            }
            let Some(safe_open) = temp_key_name(&open_as) else {
                self.problem_once_coded(Problem::new(ProblemCode::KeyNameUnusable, format!("{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE")).with("name", &open_as));
                continue;
            };
            self.key_files_added.insert(name.clone(), k.clone());
            let tmp = format!("{RUN_DIR}/keys/{safe_open}");
            // GRUB reads /boot through it, or the key file is the encrypt
            // hook's: assemble gave it a passphrase of its own beside the
            // temporary key (luks).  Should the temporary key be gone by
            // now (a reboot cleared RUN_DIR, and the container was opened
            // with that passphrase), cryptsetup asks for the passphrase
            // instead of failing without it.
            if hook || (Self::keyctl_key(&e).is_none() && self.grub_reads_boot_through(&name)) {
                let beside = if hook {
                    "the new passphrase"
                } else {
                    "the passphrase GRUB asks for"
                };
                let (r, x, u) = (keylink::VAR, shell_quote(&tmp), shell_quote(&under));
                // Run again (a boot stage tried again before its key
                // steps all ran) it adds no second keyslot of the same key
                // and removes the temporary one only while it still opens.
                let add = key_test(
                    &format!("{r}{test_slice}"),
                    &u,
                    ":",
                    &format!(
                        "if [ -e {x} ]; then cryptsetup luksAddKey --key-file={x}{new_slice}{slot_opts} {u} {r}; else cryptsetup luksAddKey{new_slice}{slot_opts} {u} {r}; fi || exit"
                    ),
                );
                // With the temporary key gone, a `warning:` that a
                // keyslot of it may be left (temp_key_removal): the step
                // `warns` for it.
                let remove = temp_key_removal(&tmp, &open_as, &under, t, &k, &test_slice);
                // A recorded key file it can't read: no keyslot, a
                // warning, the temporary key removed still.  Crypttab's
                // (GRUB's cryptodisk) or the hook's: the step fails before
                // the temporary key is removed.
                let script = if recorded {
                    format!(
                        "{}; {remove}",
                        keylink::or_warn(t, &k, &open_as, true, &skipped, &add)
                    )
                } else {
                    keylink::or_fail(
                        t,
                        &k,
                        &open_as,
                        &under,
                        keylink::Kept::TempOr(beside, pin),
                        &format!("{add}; {remove}"),
                    )
                };
                let step = Cmd::new(&["sh", "-c", &script])
                    .why(format!("{open_as}: the restored key file {k}{of_hook}, a keyslot beside {beside} (unless it opens {under} already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)"))
                    .key_step();
                out.push(step.warns());
                continue;
            }
            // Each step can run again (a boot stage tried again before its
            // key steps all ran): no second keyslot of the same key, and
            // the temporary key removed only while it still opens.
            // The first fails, before any keyslot is added, on a key file
            // the restored system couldn't read (crate::keylink): the
            // second then never runs, and the temporary key stays.
            let (r, x, u) = (keylink::VAR, shell_quote(&tmp), shell_quote(&under));
            out.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &keylink::or_fail(
                        t,
                        &k,
                        &open_as,
                        &under,
                        keylink::Kept::Temp(pin),
                        &key_test(
                            &format!("{r}{test_slice}"),
                            &u,
                            ":",
                            &format!("cryptsetup luksAddKey --key-file={x}{new_slice} {u} {r}"),
                        ),
                    ),
                ])
                .why(format!(
                    "{open_as}: the restored key file {k}, unless it opens {under} already"
                ))
                .key_step(),
            );
            // With the temporary key gone (the step before added no
            // keyslot of it then: the restored key file opened UNDER
            // already), a `warning:` that a keyslot of it may be left
            // (temp_key_removal).
            out.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &temp_key_removal(&tmp, &open_as, &under, t, &k, &test_slice),
                ])
                .why(format!(
                    "{open_as}: the temporary key, removed while it still opens {under}"
                ))
                .key_step()
                .warns(),
            );
        }
        out
    }
}
