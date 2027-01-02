//! Every word the app's screens say, in one place, for translation later
//! (rescue-tui.md, "The app on top", RT11).  A test checks each passes
//! through `Clean` unchanged.  Text with something from outside in it (a
//! hostname, an address) is made by a function here from the cleaned
//! parts; nothing from outside is ever a format string.

use super::plan::Lack;
use super::repo::Gap;

// ---- Screens' names (the title line's right) ----
pub const SCR_MACHINE: &str = "Machine";
pub const SCR_NETWORK: &str = "Network";
pub const SCR_REPOSITORY: &str = "Repository";
pub const SCR_KEYBOARD: &str = "Keyboard";
pub const SCR_SNAPSHOT: &str = "Snapshot";
pub const SCR_REPORT: &str = "Report";
pub const SCR_DISKS: &str = "Disks";
pub const SCR_START: &str = "Starting";
pub const START_TITLE: &str = "Reading the stick";
pub const CHECK_HOLT_TITLE: &str = "Starting";
pub const CHECKING_HOLT: &str = "Checking this stick's bko-holt.";

// ---- Machine ----
pub const MACHINE_TITLE: &str = "Which machine is this?";
pub const MACHINE_NONE_HERE: &str = "The stick knows these machines.  None of them was backed up from this computer.  Pick the one you are restoring.";
pub const MACHINE_AFTER: &str = "The one you pick is restored onto this computer, so check the name:\nit is the computer's name from when it was backed up.";
pub const MACHINE_PICK_FIRST: &str = "Pick a machine first: move to it with the arrows.";
pub const NO_NAME: &str = "(no name)";
pub const BTN_TYPE_LOCATION: &str = "Type a location";
pub const BTN_KEYBOARD: &str = "Keyboard";
pub fn machine_here(name: &str, when: &str) -> String {
    format!("The stick knows these machines.  {name} was backed up from this computer, newest backup {when}: it is the one chosen.  Check it is the one you are restoring.")
}
pub fn machine_row(name: &str, os: &str, when: &str) -> String {
    format!("{name}{os}newest backup {when}")
}
pub fn machine_row_here(name: &str, os: &str) -> String {
    format!("{name}{os}backed up from this computer")
}
pub fn machine_bad(name: &str, why: &str) -> String {
    format!("{name}   can't be chosen: {why}")
}
pub fn machine_blocked(name: &str, why: &str) -> String {
    format!("{name} can't be chosen: {why}.")
}
pub const STATE_CHECKSUM_BAD: &str = "its settings on the stick fail their checksum";
pub const STATE_CHECKSUM_MISSING: &str = "its settings on the stick have no checksum";
pub const STATE_SCHEMA_UNKNOWN: &str = "its settings are newer than this stick reads";
pub const STATE_UNREADABLE: &str = "its settings on the stick can't be read";
pub const STATE_OTHER: &str = "its settings on the stick aren't usable";
pub const STATE_NO_REPO: &str = "its settings don't say where its backups are";
pub const STATE_BAD_REPO: &str = "its backups' address isn't usable";

// ---- Type a location ----
pub const LOCATION_TITLE: &str = "Where is the backup?";
pub const LOCATION_ASK: &str = "Type the address of your backup, as written on the sheet from when the backups were set up:";
pub const LOCATION_EXAMPLES: &str = "For example:  sftp://nas.local/backotter/lovelace\n              rest:http://10.0.0.5:8000/lovelace";
pub const LOCATION_MISSING: &str = "This stick can't tell which machine to restore: its BACKOTTER partition, which holds its settings, is missing.";
pub const LOCATION_DAMAGED: &str = "This stick can't tell which machine to restore: its BACKOTTER partition, which holds its settings, is damaged.";
pub const LOCATION_UNREADABLE: &str = "This stick can't tell which machine to restore: its BACKOTTER partition, which holds its settings, couldn't be read.";
pub const LOCATION_EMPTY: &str = "This stick has no machines on it yet: none has been backed up to it.";
pub const LOCATION_NO_HOLT: &str = "This stick's bko-holt couldn't say which machines the stick knows.";
pub const LOCATION_EMPTY_FIELD: &str = "Type the address first.";
pub const LOCATION_BAD: &str = "That isn't an address bko-rescue can use.  It starts sftp://, rest:http:// or rest:https://, or it is a folder's path from /; a password goes in the next screen, never in the address.";
pub const KEYBOARD_BEFORE_TYPING: &str = "  Change it before typing: < Keyboard >.";

// ---- Backups found on this computer's disks (scan.rs) ----
pub const SCAN_TITLE: &str = "Looking for backups";
pub const SCANNING: &str = "Looking for backups on this computer's disks.  Each one is read without being changed.";
pub const FOUND_TEXT: &str = "Backups found on this computer's disks:";
pub const FOUND_TYPE: &str = "Or type the address of your backup, as written on the sheet from when the backups were set up:";
pub const FOUND_PICK_FIRST: &str = "Pick one first: move to it with the arrows, or type an address.";
pub const BTN_LOOK_AGAIN: &str = "Look again";
/// The scan gave no answer: that isn't "no backups".
pub fn scan_failed(why: &str) -> String {
    format!("Looking for backups on this computer's disks failed, so there may be some all the same: {why}")
}
/// Nothing found, and the scan couldn't look in these.
pub fn scan_skipped(devices: &[String]) -> String {
    format!("No backups were found here, but these couldn't be searched: {}.", some_of(devices))
}

/// At most three of NAMES: "a, b and c", "a, b, c and 2 more".
fn some_of(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    match (shown.as_slice(), names.len().saturating_sub(3)) {
        ([], _) => String::new(),
        ([a], _) => (*a).to_string(),
        (s, 0) => format!("{} and {}", s[..s.len() - 1].join(", "), s[s.len() - 1]),
        (s, n) => format!("{} and {n} more", s.join(", ")),
    }
}

/// A store's machines on its row: "backups of lovelace and babbage", at
/// most three named.
pub fn found_of(names: &[String]) -> String {
    if names.is_empty() {
        return "backups".to_string();
    }
    format!("backups of {}", some_of(names))
}

/// The password screen for a store, before its machine is known.
pub fn store_kept(disk: &str, top: &str) -> String {
    format!("The backups on {disk} are kept in this folder:\n  {top}\n\nEach machine's backups there have a password of their own: type the one of the machine you are restoring.")
}
pub fn opening_store(name: &str, disk: &str) -> String {
    format!("Trying the password on {name}'s backups on {disk}.")
}
/// Which machine? for a store: the password opened N machines' backups.
pub fn which_store_text(n: usize) -> String {
    format!("The password opens the backups of {n} machines on this disk.  Pick the one you are restoring.")
}
/// Which machine? for a store where the backups of the machines FAILED
/// couldn't be read (audit 2026-12-23 F13): the password opened N others.
pub fn which_store_failed_text(n: usize, failed: &[&str]) -> String {
    let machines = if n == 1 { "1 machine".to_string() } else { format!("{n} machines") };
    let them = if failed.len() == 1 { format!("{}'s backups", failed[0]) } else { format!("the backups of {}", failed.join(", ")) };
    format!("The password opens the backups of {machines} on this disk.  Also here, {them} couldn't be read, marked below: they are there, but can't be chosen until that is put right.  Pick the one you are restoring.")
}
/// Which machine? for a store where the password opened none: the
/// backups of the machines FAILED couldn't be tried (an address that
/// can't be used), and, if WRONG, the others said it isn't theirs (a try
/// counted).  None can be chosen.
pub fn which_store_none_text(wrong: bool, failed: &[&str]) -> String {
    let them = if failed.len() == 1 { format!("{}'s backups", failed[0]) } else { format!("the backups of {}", failed.join(", ")) };
    let first = if wrong { "The password opens none of the backups it could be tried on here.  Also here," } else { "The password couldn't be tried on any of the backups here, as" };
    format!("{first} {them} couldn't be read, marked below: they are there, but can't be chosen until that is put right.  Back, then the password again, tries them again; Shell to look into it.")
}
/// A store's machine whose backups couldn't be read: NAME padded, then
/// bko's name for why (`repo_error`).
pub fn which_failed_row(name: &str, code: &str) -> String {
    format!("{name}couldn't be read ({code})")
}
/// Under the list, a line each: NAME, why in WORDS, CODE.
pub fn which_failed_line(name: &str, words: &str, code: &str) -> String {
    format!("{name}: {words} ({code}).")
}
/// What OK on that row says.
pub fn which_failed_why(name: &str, words: &str, code: &str) -> String {
    format!("{name}'s backups couldn't be read: {words} ({code}).  Back, then the password again, tries them again; Shell to look into it.")
}
pub const STORE_TIMED_OUT: &str = "it took too long to answer";
pub const STORE_UNREACHABLE: &str = "they can't be reached";
pub const STORE_NOT_FOUND: &str = "no repository at their address";
pub const STORE_LOGIN: &str = "the login was refused";
pub const STORE_ERROR: &str = "rustic-bko couldn't read them";
pub const STORE_LIST_UNREAD: &str = "rustic-bko's list of them couldn't be read";
pub const STORE_PLACE: &str = "their address on this disk can't be used";

// ---- A machine's backup drive (drive.rs) ----
pub const DRIVE_TITLE: &str = "The backup drive";
pub fn drive_labelled(label: &str) -> String {
    format!("the drive labelled {label}")
}
pub fn drive_by_uuid(uuid: &str) -> String {
    format!("the drive with file system UUID {uuid}")
}
pub fn drive_serial(serial: &str) -> String {
    format!("serial {serial}")
}
pub const DRIVE_ENCRYPTED: &str = "encrypted";
/// The drive isn't on any disk this computer has, or can't be read.
pub fn drive_missing(name: &str, drive: &str) -> String {
    format!("{name}'s backups are on {drive}, which isn't plugged in, or which this computer can't read.\n\nPlug it in, then choose Look again.  bko-rescue only reads it: nothing on it is changed.")
}
/// After `drive_missing`, for a drive that may be encrypted, its settings not
/// saying so (a backup from before they did).
pub const DRIVE_IF_ENCRYPTED: &str = "\n\nIf it is encrypted, unlock it first: choose Shell, find its DEVICE with lsblk -pf (crypto_LUKS), and type these, then its passphrase or recovery key:\n  blockdev --setro DEVICE\n  cryptsetup open --readonly DEVICE bko-drive";
/// The drive's LUKS container is here, on DEVICE, locked: how to unlock it as
/// MAPPING, read-only (`blockdev` first: cryptsetup writes a mended LUKS2
/// header back even with --readonly).
pub fn drive_locked(name: &str, drive: &str, device: &str, mapping: &str) -> String {
    format!("{name}'s backups are on {drive}.  It is plugged in ({device}), but locked.\n\nTo unlock it, choose Shell and type these, then its passphrase or recovery key:\n  blockdev --setro {device}\n  cryptsetup open --readonly {device} {mapping}\n\nThen type exit, and choose Look again.  bko-rescue only reads the drive: nothing on it is changed.")
}
/// The same, unlocked as MAPPING, its file system still not there: how to
/// start an LVM group in it, read-only.
pub fn drive_unlocked(name: &str, drive: &str, device: &str, mapping: &str) -> String {
    format!("{name}'s backups are on {drive}.  It is plugged in ({device}) and unlocked, but the file system they are on isn't there yet.\n\nIf it is on an LVM volume, start its group: choose Shell and type these, NAME being the group the first shows under VG:\n  pvs /dev/mapper/{mapping}\n  vgchange -ay --config activation/read_only_volume_list=NAME NAME\n\nThen type exit, and choose Look again.  bko-rescue only reads the drive: nothing on it is changed.")
}
/// The drive is here, but not the repository its settings name.
pub fn drive_no_backups(name: &str, drive: &str, disk: &str) -> String {
    format!("{drive} is plugged in ({disk}), but {name}'s backups aren't on it where the stick's settings say: they may have been moved, or this is another drive with the same name.\n\nPlug in the drive that holds them and choose Look again, or type their folder's location.")
}
/// The drive's UUID can't be looked up, and its label and serial fit more
/// than one drive holding the machine's backups.
pub fn drive_several(name: &str, drive: &str, n: usize) -> String {
    format!("{n} drives plugged in look like {drive}, and each holds backups of {name}.\n\nUnplug all but the one to restore from, then choose Look again.")
}
/// The drive's file system is here, on DISK, but couldn't be mounted
/// read-only (bko-store's reason WHY).
pub fn drive_cant_read(name: &str, drive: &str, disk: &str, why: Option<&str>) -> String {
    let why = why.map(|w| format!(" ({w})")).unwrap_or_default();
    format!("{drive} is plugged in ({disk}), but this computer can't read it without changing it{why}, so {name}'s backups on it can't be opened.\n\nType the location of the backups' folder, or open the shell to look at the drive.")
}
/// Two or more file systems here have the drive's UUID (a copy of it
/// plugged in beside it): which holds the newest backups can't be told.
pub fn drive_copies(name: &str, drive: &str, disks: &[String]) -> String {
    let list: Vec<String> = disks.iter().map(|d| format!("  {d}")).collect();
    format!("{} drives plugged in are {drive}, or copies of it (one file system UUID):\n{}\n\nbko-rescue doesn't guess which holds {name}'s newest backups.  Unplug all but the one to restore from, then choose Look again.", disks.len(), list.join("\n"))
}
pub fn drive_cant_look(name: &str, drive: &str) -> String {
    format!("{name}'s backups are on {drive}, but this stick can't look for drives: it has no bko-store.\n\nType the location of the backups' folder on the drive instead.")
}
/// The password screen for a machine whose drive was found.
pub fn kept_on_drive(name: &str, disk: &str, url: &str) -> String {
    format!("{name}'s backups are on {disk}, read without being changed, in this folder:\n  {url}")
}
/// The same, the drive mounted read-write before bko-rescue looked (from
/// the shell): bko-rescue only reads it, but can't say nothing changes it.
pub fn kept_on_drive_rw(name: &str, disk: &str, url: &str) -> String {
    format!("{name}'s backups are on {disk}, in this folder:\n  {url}\n\nThe drive was mounted read-write, not by bko-rescue.  bko-rescue only reads the backups, but whatever mounted it may change it.")
}
/// A drive found by its label and serial, not its UUID.
pub fn drive_guessed(uuid: &str) -> String {
    format!("This drive was found by its label and serial, not by its file system (the stick names UUID {uuid}): it may be a copy, or a drive formatted since.  Go back if it isn't the one to restore from.")
}

// ---- An old stick's folder (scan.rs) ----
/// Disks says where the layout came from: when it was saved, if its
/// name says (layouts/STAMP.json), else its folder's layout.json.
pub fn layout_from_old(when: Option<&str>) -> String {
    match when {
        Some(w) => format!("This backup was made in a stick's old layout and carries no disk layout of its own: the one saved with it on {w} is used."),
        None => "This backup was made in a stick's old layout and carries no disk layout of its own: the one its folder keeps (layout.json, its newest old-layout backup's) is used.".to_string(),
    }
}
pub const LAYOUT_OLD_NONE: &str = "This backup was made in a stick's old layout, and its folder holds no disk layout saved with it (layouts/ or layout.json).";
pub const LAYOUT_OLD_UNREADABLE: &str = "This backup was made in a stick's old layout, and the disk layout saved with it couldn't be read.";
pub const LAYOUT_OLD_HEADERS: &str = "the backup's layout keeps LUKS2 headers, which only a backup of / carries, and this one, made in a stick's old layout, is of /mnt/bko-src";

// ---- Two sticks (illumos) ----
pub const TWO_STICKS_TITLE: &str = "Two BackOtter sticks";
pub const TWO_STICKS: &str = "Two BackOtter sticks made from the same image are plugged in, and this one can't tell which it was started from.  Take out the one you didn't start from, then press Retry.";
pub const BTN_RETRY: &str = "Retry";
/// Linux's two-stick guard (bko-holt stick's `two_sticks`, ro-boot.md "Two
/// sticks"): WHY is bko-holt's.
pub fn two_sticks_linux(why: &str) -> String {
    format!("This system can't be sure it is running from the stick the computer was started from.  bko-holt says: {why}.\n\nTake out every BackOtter stick but the one to use, then press Retry.  If it still says so, start the computer again from that stick.")
}

// ---- bko-holt itself ----
pub const HOLT_TITLE: &str = "Problem: this stick's bko-holt";
pub fn holt_missing(path: &str) -> String {
    format!("bko-rescue needs bko-holt to read this stick and restore, and it isn't here: {path}.")
}
pub const HOLT_TOO_OLD: &str = "This stick's bko-holt is too old for this bko-rescue: it doesn't speak the JSON protocol (bko-holt --version --json).  Use a stick whose bko-holt and bko-rescue were made together.";
pub fn holt_says(what: &str) -> String {
    format!("This stick's bko-holt gave an answer bko-rescue can't use: {what}.")
}
pub const HOLT_NO_LOCK: &str = "This is a dry run, but bko-holt didn't confirm its lock (BKO_HOLT_NO_COMMIT), so bko-rescue stops here: nothing has been run that writes.";
/// A needed api feature missing (holt-json.md's open question 50): what
/// the stick's bko-holt has no part of, in `holt_lacks`' words.
pub fn holt_lacks(what: &str) -> String {
    format!("This stick's bko-holt is older than this bko-rescue: it can't {what}, and every restore here needs that.  bko-rescue stops here: nothing has been written.  Use a stick whose bko-holt and bko-rescue were made together.")
}
/// `only_disk`: load's `--only-disk`.
pub const LACKS_ONLY_DISK: &str = "leave alone every disk but the ones chosen for the restore (--only-disk)";
/// `wipe_secret`: load's `--wipe-secret`.
pub const LACKS_WIPE_SECRET: &str = "wipe the passwords and keys typed here before the restored system runs anything (--wipe-secret)";
/// `ssh_key`: `--ssh-key`.
pub const LACKS_SSH_KEY: &str = "restore from an sftp server (--ssh-key)";
/// `repo_file`: `--repo-file`.
pub const LACKS_REPO_FILE: &str = "restore from a REST server that wants a login (--repo-file)";
/// `fit_per_disk`: load's `--fit`.
pub const LACKS_FIT: &str = "fit the old layout to each new disk's own size (--fit)";
/// `fit_fill_lv`: load's `--fit DISK=fill-lv`.
pub const LACKS_FIT_FILL_LV: &str = "grow a logical volume to fill its new disk (--fit DISK=fill-lv)";
/// Any other feature a command line needs (none yet).
pub const LACKS_OTHER: &str = "take this step's command line";
/// The words for api feature F, as `holt_args::needs` names it.
pub fn lacks_words(f: &str) -> &'static str {
    match f {
        "only_disk" => LACKS_ONLY_DISK,
        "wipe_secret" => LACKS_WIPE_SECRET,
        "ssh_key" => LACKS_SSH_KEY,
        "repo_file" => LACKS_REPO_FILE,
        "fit_per_disk" => LACKS_FIT,
        "fit_fill_lv" => LACKS_FIT_FILL_LV,
        _ => LACKS_OTHER,
    }
}
/// `Problem::holt_lacks`: a step's command line this bko-holt would refuse
/// (the last guard behind Start's and Repository's).
pub const HOLT_LACKS_TITLE: &str = "this stick's bko-holt is older than its bko-rescue";
pub fn holt_lacks_what(what: &str) -> String {
    format!("This step needs bko-holt to {what}, and this stick's bko-holt can't: it is older than its bko-rescue.")
}
pub const HOLT_LACKS_WHY: &str = "bko-rescue didn't run it: an older bko-holt refuses a command line it doesn't know before doing anything.";
pub const HOLT_LACKS_TODO: &str = "Use a stick whose bko-holt and bko-rescue were made together.";
/// `ssh_key`: an sftp repository (holt-json.md's open questions 49 and 50).
pub const HOLT_NO_SFTP_TITLE: &str = "this stick can't restore from an sftp server";
pub fn holt_no_sftp_what(name: &str, url: &str) -> String {
    format!("{name}'s backups are at {url}, an sftp server, and this stick's bko-holt is too old to restore from one.")
}
pub const HOLT_NO_SFTP_WHY: &str = "This stick's bko-holt is older than its bko-rescue: it can't reach an sftp server (--ssh-key), so every restore from one would fail before it began.  Nothing has been written.";
pub const HOLT_NO_SFTP_TODO: &str = "Use a stick whose bko-holt and bko-rescue were made together, or a copy of the backups on a disk or a REST server (type its address).";
/// `repo_file`: a rest-server that wants a login (bko-backup.md, BB12).
pub const HOLT_NO_LOGIN_TITLE: &str = "this stick can't log in to a REST server";
pub fn holt_no_login_what(name: &str, url: &str) -> String {
    format!("{name}'s backups are at {url}, a REST server that wants a login, and this stick's bko-holt is too old to log in to one.")
}
pub const HOLT_NO_LOGIN_WHY: &str = "This stick's bko-holt is older than its bko-rescue: it can't be given a server's login (--repo-file), so every restore from this one would fail before it began.  Nothing has been written.";
pub const HOLT_NO_LOGIN_TODO: &str = "Use a stick whose bko-holt and bko-rescue were made together, or a copy of the backups on a disk or a REST server without a login (type its address).";
pub const STARTING: &str = "Reading this stick's settings.";
/// Every screen's, in a dry run (rescue-tui.md, "Dry run").
pub const DRY_RUN_BANNER: &str = "DRY RUN: nothing will be written";

// ---- Network ----
pub const NETWORK_TITLE: &str = "No network";
pub fn network_text(name: &str, host: &str) -> String {
    format!("{name}'s backups are on {host}, which this computer can't reach.  This stick uses wired networks only: plug a network cable from this computer into your router or network.")
}
pub const NETWORK_PORTS: &str = "Network ports:";
pub const NETWORK_NO_PORTS: &str = "This computer has no wired network port this stick can use.";
pub const NETWORK_CANT_LIST: &str = "This stick can't list the network ports here.";
pub fn port_row(n: usize, state: &str, name: &str) -> String {
    format!("  Port {n}   {state:<43}({name})")
}
pub const PORT_NO_CABLE: &str = "no cable plugged in";
pub const PORT_NO_ADDRESS: &str = "cable in, but no address yet";
pub const PORT_UP: &str = "cable in, with an address";
pub const PORT_UNKNOWN: &str = "can't tell";
// DECISION(wired-network-only): the rescue stick has no Wi-Fi. Alternative: ship the firmware, and
// a screen for the network's password. User, 2026-11-08.
pub const NO_WIFI: &str = "Wi-Fi can't be used from the rescue stick.";
pub const BTN_TRY_AGAIN: &str = "Try again";
pub const BTN_SET_BY_HAND: &str = "Set by hand";
pub const NETWORK_WAITING: &str = "Waiting for the network: plug in the cable if it isn't.";
pub const SET_BY_HAND_TITLE: &str = "Setting the address by hand";
pub const SET_BY_HAND: &str = "This bko-rescue can't set a network address by hand yet.  The shell can (on Linux: ip addr add ADDRESS/PREFIX dev PORT, then ip route add default via GATEWAY), and leaving it comes back here.";

// ---- Repository ----
pub const PASSWORD_TITLE: &str = "The backup password";
pub fn kept_at(name: &str, place: &str, url: &str) -> String {
    format!("{name}'s backups are kept on {place}, at\n  {url}")
}
pub fn kept_in(name: &str, url: &str) -> String {
    format!("{name}'s backups are kept in this folder:\n  {url}")
}
pub const TYPE_PASSWORD: &str = "Type the backup password:";
pub const PASSWORD_NOT_THIS: &str = "It's the password chosen when the backups were set up, not the password for this computer.";
pub const PASSWORD_KEPT: &str = "The password typed before is kept: press Enter in the empty field to use it again.";
pub const TYPE_PASSWORD_PLAIN: &str = "Type the backup password, or press Enter alone for other choices:";
pub const PASSWORD_KEPT_PLAIN: &str = "The password typed before is kept: press Enter alone, then p, to use it again.";
pub const BTN_KEPT: &str = "Use the password typed before";
pub fn wrong_once(keyboard: &str) -> String {
    format!("That password didn't open the backups.  Check Caps Lock, and the keyboard: {keyboard}.")
}
pub fn wrong_again(keyboard: &str) -> String {
    format!("That password didn't open the backups either.  Check Caps Lock, and the keyboard: {keyboard}.")
}
pub fn set_to(name: &str) -> String {
    format!("it is set to {name}")
}
pub const KB_SSH_SHORT: &str = "it is your own computer's";
pub const KB_SERIAL_SHORT: &str = "it is your terminal's";
pub const YZ_SWAPPED: &str = "A layout with Y and Z swapped is a usual cause.";
pub const HINT_HEAD: &str = "Your hint, saved when the backups were set up:";
pub fn hint_line(hint: &str) -> String {
    format!("  \"{hint}\"")
}
pub fn tries(n: u32) -> String {
    format!("Tries so far: {n}")
}
pub const BTN_RECOVERY: &str = "Use recovery key instead";
pub const OPENING_TITLE: &str = "Opening the backups";
pub fn opening(name: &str, place: &str) -> String {
    format!("Opening {name}'s backups on {place}.")
}
pub fn listing(name: &str) -> String {
    format!("Reading the list of {name}'s backups.")
}

// ---- The keyboard line and the offer ----
pub fn keyboard_set(name: &str, from: &str) -> String {
    format!("Keyboard: {name}{from}.")
}
pub const FROM_DEFAULT: &str = "";
pub fn from_backup(machine: &str) -> String {
    format!(", from {machine}'s backup")
}
pub const FROM_CHOSEN: &str = ", chosen by you";
pub const K_CHANGES: &str = "  k changes it.";
pub fn backup_silent(machine: &str) -> String {
    format!("  {machine}'s backup doesn't say which layout it used.")
}
pub fn backup_unknown(machine: &str, layout: &str) -> String {
    format!("  {machine}'s backup names {layout}, which this stick can't load.")
}
pub const KEYBOARD_SSH: &str = "The keyboard layout is your own computer's.";
pub const KEYBOARD_SERIAL: &str = "The keyboard layout is your terminal's.";
pub const KEYBOARD_FIXED: &str = "This stick can't change the keyboard layout here.";
pub fn keyboard_fixed_backup(machine: &str, layout: &str) -> String {
    format!("This stick can't change the keyboard layout here.  {machine}'s backup names {layout}: set it by hand if the keys differ.")
}
pub const OFFER_TITLE: &str = "Keyboard for the password";
pub fn offer(machine: &str, short: &str, xkb: &str, now: &str) -> String {
    format!("{machine} used a {short} keyboard ({xkb}) when it was backed up.  This stick is set to {now}.\n\nSwitch to {short} for the password?")
}
pub fn offer_why(short: &str, now: &str) -> String {
    format!("On a {short} keyboard set to {now}, keys move and most symbols too, so the password would come out wrong.")
}
/// A variant this stick hasn't (rescue-screens.md, "The keyboard offer"):
/// its base layout is offered.  The mock's line names the dead keys; a
/// variant in general may move other keys, so this says only that.
pub fn offer_base(short: &str, variant: &str) -> String {
    format!("This stick has {short}, but not its \"{variant}\" variant: a few keys may differ from the old keyboard's.")
}
pub const OFFER_DESKTOP: &str = "Its desktop also had ";
pub fn btn_switch(short: &str) -> String {
    format!("Switch to {short}")
}
pub fn btn_keep(now: &str) -> String {
    format!("Keep {now}")
}
pub const BTN_ANOTHER_LAYOUT: &str = "Another layout";
pub fn offer_keys(now: &str) -> String {
    format!("Tab: buttons | Enter: press | Esc: keep {now}")
}
pub fn switched(name: &str) -> String {
    format!("Keyboard set to {name}.")
}
pub const LAYOUT_TITLE: &str = "Keyboard layout";
pub const LAYOUT_TEXT: &str = "Which keyboard is this?  Pick the layout printed on its keys.";
pub const TRY_IT: &str = "Try it here:";
pub fn whose(machine: &str) -> String {
    format!("{machine}'s")
}
pub const LAYOUT_FAILED_TITLE: &str = "The layout didn't load";
pub fn layout_failed(name: &str) -> String {
    format!("{name} couldn't be loaded, so the keyboard is as it was.")
}
/// The layout there was couldn't be put back either: NOW is what the
/// keyboard has (`Xkb::unknown`'s name when that isn't known).
pub fn layout_not_back(name: &str, now: &str) -> String {
    format!("{name} couldn't be loaded, and the keyboard isn't as it was: it is set to {now} now.  Pick a layout again, and try its keys, before you type a password.")
}

// ---- Recovery key ----
pub const RECOVERY_TITLE: &str = "Recovery key";
pub const RECOVERY_TEXT: &str = "Type the 12 words printed on the recovery sheet when the backups were set up, in the sheet's order.  After four letters, the rest of a word is filled in for you.";
pub const RECOVERY_PLAIN: &str = "Type the 12 words from the recovery sheet on one line, with spaces.\nThe first four letters of each word are enough.";
pub const RECOVERY_AFTER: &str = "The last word holds a check, so most typing mistakes are caught here.";
pub const RECOVERY_CHECKING: &str = "Checking the recovery key.";
pub const RECOVERY_SUM: &str = "The 12 words don't add up: one is wrong, or two are swapped.  Check each against the sheet.";
pub fn recovery_count(n: u64) -> String {
    format!("That's {n} words, and a recovery key has 12.  Check them against the sheet.")
}
pub fn recovery_unknown(n: u64, suggest: &str) -> String {
    if suggest.is_empty() {
        format!("Word {n} isn't one of the recovery words.")
    } else {
        format!("Word {n} isn't one of the recovery words: {suggest}?")
    }
}
pub const RECOVERY_NOT_IT: &str = "Those 12 words are a recovery key, but not the one for these backups: the password they make didn't open them.";
pub const RECOVERY_PROBLEM_TITLE: &str = "The recovery key";

// ---- Which machine? (a typed location) ----
pub const WHICH_TITLE: &str = "Which machine?";
pub fn which_text(n: usize) -> String {
    format!("These backups are of {n} machines.  Pick the one you are restoring.")
}
pub const WHICH_PICK_FIRST: &str = "Pick a machine first: move to it with the arrows.";
pub fn which_row(name: &str, count: usize, when: &str) -> String {
    format!("{name}{count} backups, newest {when}")
}

// ---- Snapshot ----
pub const SNAPSHOT_TITLE: &str = "Which backup?";
pub fn snapshots_of(name: &str) -> String {
    format!("{name}'s backups, newest first:")
}
pub const NEWEST: &str = "newest";
pub fn zone_named(machine: &str, zone: &str, std: &str, dst: Option<&str>) -> String {
    match dst {
        Some(d) => format!("Times are in {machine}'s own time zone, {zone}: {std} in winter, {d} in summer."),
        None => format!("Times are in {machine}'s own time zone, {zone} ({std})."),
    }
}
pub fn zone_rule(machine: &str, std: &str, dst: Option<&str>) -> String {
    match dst {
        Some(d) => format!("Times are in {machine}'s own time zone: {std} in winter, {d} in summer."),
        None => format!("Times are in {machine}'s own time zone, {std}."),
    }
}
pub fn zone_offsets(machine: &str) -> String {
    format!("Times are {machine}'s offset from UTC, as each backup recorded it.")
}
pub const NEWEST_USUAL: &str = "  The newest is usually the one you want.";
/// The tag column of a snapshot the backup tool tagged `bko-unchecked`
/// (holt-json.md's open question 22), and the line under the list.
pub const UNCHECKED: &str = "unchecked";
pub const UNCHECKED_AFTER: &str = "\"unchecked\": the check after that backup failed.  Its files may still be good, but it may hold no disk layout of its own.";
/// The tag column of a snapshot the backup tool's tags say lacks something
/// (`Snap::mark`), the line under the list, and the question once such a
/// one is chosen.
pub const INCOMPLETE: &str = "incomplete";
pub const DEGRADED: &str = "degraded";
pub const MARKED_AFTER: &str = "\"incomplete\" or \"degraded\": choose that backup to see what it lacks.";
pub const GAPS_TITLE: &str = "This backup isn't whole";
pub const BTN_USE_BACKUP: &str = "Use this backup";
pub const BTN_CHOOSE_ANOTHER: &str = "Choose another";
/// What the backup of WHEN lacks, a line each.
pub fn gaps_text(when: &str, gaps: &[Gap]) -> String {
    let mut t = format!("The backup of {when}:");
    let mut left = Vec::new();
    let mut degraded = Vec::new();
    for g in gaps {
        match g {
            Gap::Partial(n) => {
                let n = n.map_or_else(|| "an unknown number".to_string(), |n| n.to_string());
                t.push_str(&format!("\n- Paths that couldn't be read whole when it was made: {n}.  They are missing, or come back without their owner and permissions."));
            }
            Gap::LeftOut(x) => left.push(x.clone()),
            Gap::Degraded(x) => degraded.push(x.clone()),
            Gap::Refused => t.push_str("\n- Its disk layout said that a restore refuses it as it is.  If so, bko-rescue stops and says why."),
            Gap::Asks => t.push_str("\n- Its disk layout said that a restore needs a decision from you."),
        }
    }
    if !left.is_empty() {
        t.push_str(&format!("\n- Left out of it, so empty after a restore: {}.", some_of(&left)));
    }
    if !degraded.is_empty() {
        t.push_str(&format!("\n- An array or pool with a disk missing or failing when it was made: {}.  Restored here, it may be degraded again, or the restore is refused.  \"Restore this PC\" in the stick's boot menu can make it whole.", some_of(&degraded)));
    }
    t.push_str("\n\nChoosing it erases nothing yet.  Use this backup all the same?");
    t
}
/// The newest unchecked (holt-json.md's open question 28): the first row,
/// which chooses nothing, what OK there says, and the words under the
/// list in place of `NEWEST_USUAL`.
pub const NONE_ROW: &str = "(none: choose a backup)";
pub const NONE_ROW_WHY: &str = "This row chooses no backup.  Pick one of the backups under it.";
pub const SNAPSHOT_NO_PATH: &str = "This backup holds no one folder to restore from (it lists none, or several), so where its system is in it can't be told.  Pick another.";
pub const NEWEST_UNCHECKED: &str = "  The newest is marked unchecked, so none is chosen for you.";
pub const NO_SNAPSHOTS_TITLE: &str = "No backups";
pub fn no_snapshots(name: &str) -> String {
    format!("These backups hold none of {name}.  Its backups may be elsewhere: go back, and pick another machine or type the address.")
}
pub fn some_unread(n: usize) -> String {
    format!("{n} backups in the list couldn't be read, and aren't shown.")
}

// ---- 5. Disks (RT12) ----
pub const SCR_PASSPHRASES: &str = "Passphrases";
pub const SCR_RESUME: &str = "Resume";
pub const SCR_REVIEW: &str = "Review";
pub const SCR_RESTORE: &str = "Restore";
pub const SCR_DONE: &str = "Done";
pub const SCR_FAILURE: &str = "Failure";
pub const BTN_BACK: &str = "Back";
pub const DISKS_TITLE: &str = "Where each disk goes";
pub const DISKS_KEYS: &str = "Arrows: old disk | Enter: change where it goes | Tab: buttons | Esc: back";
pub const PLANNING_TITLE: &str = "Planning";
pub const PLANNING: &str = "bko-holt is working out where each disk goes.  Nothing is written.";
pub const PLANNING_FIT: &str = "bko-holt is working out the new sizes.  Nothing is written.";
pub const PLANNING_REVIEW: &str = "bko-holt is checking the whole plan.  Nothing is written.";
pub const STATUS_TITLE: &str = "Looking at the disks";
pub const STATUS_TEXT: &str = "bko-holt is looking for an earlier restore on these disks.  Nothing is written.";
pub fn had_disks(host: &str, n: usize) -> String {
    if n == 1 {
        format!("{host} had 1 disk.")
    } else {
        format!("{host} had {n} disks.")
    }
}
pub fn had_disks_choose(host: &str, n: usize) -> String {
    if n == 1 {
        format!("{host} had 1 disk.  Choose a disk of this computer for it.")
    } else {
        format!("{host} had {n} disks.  Choose a disk of this computer for each one.")
    }
}
pub fn old_disk(n: usize, name: &str, size: &str, role: &str) -> String {
    format!("Old disk {n}: {name}, {size}, {role}")
}
pub const ROLE_SYSTEM: &str = "the system";
pub const ROLE_SYSTEM_SHORT: &str = "system";
pub const ROLE_NOTHING: &str = "nothing mounted from it";
pub fn goes_to(name: &str, size: &str, serial: Option<&str>) -> String {
    match serial {
        Some(x) => format!("{name}, {size}, serial {x}"),
        None => format!("{name}, {size}, no serial"),
    }
}
pub fn by_serial(serial: &str) -> String {
    format!("its serial {serial}")
}
pub const BY_WWID: &str = "its WWID";
pub const BY_IDENTITY: &str = "its identity";
pub fn same_disk(by: &str) -> String {
    format!("the same disk, found by {by}")
}
pub const WILL_BE_ERASED: &str = "will be ERASED, then filled from the backup";
pub const CHOSEN_BY_YOU: &str = "chosen by you";
pub const NO_TARGET: &str = "no disk chosen yet: Enter on it chooses one";
pub const PLAIN_NO_TARGET: &str = "No disk is chosen for it yet.";
pub fn plain_goes(goes: &str, chosen: bool) -> String {
    if chosen {
        format!("Goes to: {goes}.  Chosen by you.")
    } else {
        format!("Goes to: {goes}.")
    }
}
pub const PLAIN_ERASED: &str = "It will be ERASED, then filled from the backup.";
pub fn plain_own(date: &str) -> String {
    format!("It will be ERASED.  Anything saved on it after {date} is lost.")
}
pub fn own_disk(n: usize, host: &str, role: &str, date: &str) -> String {
    format!("Old disk {n} is {}.  It will be erased and refilled from the {date} backup: anything saved on it after that is lost.", own(host, role))
}
/// A disk of HOST's own by what it held (`disks::role`): `lovelace's own
/// system disk`, `lovelace's own /srv disk`.
fn own(host: &str, role: &str) -> String {
    match role {
        ROLE_SYSTEM => format!("{host}'s own {ROLE_SYSTEM_SHORT} disk"),
        ROLE_NOTHING => format!("{host}'s own disk"),
        _ => format!("{host}'s own {role} disk"),
    }
}
pub const NOT_USED: &str = "Not used:";
pub const NOT_OFFERED: &str = "Not offered:";
pub const ALREADY_USED: &str = "Already used:";
pub fn for_old_disk(n: usize) -> String {
    format!("for old disk {n}")
}
pub const BLANK: &str = "blank: nothing on it";
/// A disk bko-holt met a read error on (its plan's `unread`).
pub const UNREAD: &str = "can't all be read, and may be failing";
pub fn has_data(partitions: usize, what: &str) -> String {
    match partitions {
        0 => format!("has data: {what}"),
        1 => format!("has data: 1 partition, {what}"),
        n => format!("has data: {n} partitions, {what}"),
    }
}
/// "has data: ...", "can't all be read ..." or "blank: ..." as plain mode's
/// sentence: "It has data: ...", "It is blank: ...".
pub fn it(what: &str) -> String {
    if what.starts_with("has ") || what.starts_with("can't ") {
        format!("It {what}")
    } else {
        format!("It is {what}")
    }
}
pub const REFUSED_STICK: &str = "this stick, never a target";
pub const REFUSED_BACKUP: &str = "holds the backup being restored, never a target";
pub const REFUSED_ROOT: &str = "holds the system running now, never a target";
pub const REFUSED_IN_USE: &str = "in use now (mounted, or swap)";
pub const REFUSED_UNKNOWN: &str = "may be in use now: this can't be found out";
pub const REFUSED_READ_ONLY: &str = "read-only";
pub const REFUSED_SECTOR: &str = "its sector size isn't the old disks'";
pub const BTN_OK: &str = "OK";
pub const BTN_THESE_ARE_RIGHT: &str = "These are right";
pub fn change_where(n: usize) -> String {
    format!("change where old disk {n} goes")
}
pub fn missing_target(n: usize) -> String {
    format!("Old disk {n} has no disk to go to yet: Enter on it chooses one.")
}
pub fn disk_problem(text: &str) -> String {
    format!("bko-holt can't take these choices: {text}")
}
pub const PLAN_FAILED_TITLE: &str = "bko-holt couldn't plan the restore";
pub fn plan_failed_what(why: &str) -> String {
    format!("bko-holt was asked for the plan, and said: {why}")
}
pub const PLAN_FAILED_WHY: &str = "It reads the backup's layout of the disks and this computer's disks; one of them isn't as it can use.  Raw output shows what it said.";
pub const PLAN_FAILED_TODO: &str = "Try again; if it fails the same way, make a report.";
pub const NO_LAYOUT_TITLE: &str = "the old disks' layout isn't here";
pub const NO_LAYOUT_WHY: &str = "bko-holt needs the layout the backup recorded (its system.json) to know the old disks.";
pub const NO_LAYOUT_TODO: &str = "Choose the machine on the first screen, with the stick it was set up on.  The shell can look at the BACKOTTER partition.";
pub const NO_LAYOUT_ON_STICK_WHY: &str = "Each backup records the old disks' layout, and bko-holt needs it to know the old disks.  This stick holds no copy of it that bko-holt can use, and this bko-rescue can't take it from the backup yet.";
pub const NO_LAYOUT_ON_STICK_TODO: &str = "Restore with another stick that holds this machine's layout, if you have one.  If bko-holt's words say the stick had no room for it, then while the machine still runs: make room on this stick, or write a newer image to it, and back the machine up again.  The shell can look at the BACKOTTER partition.";
// What the stick says of a machine's layout (holt-json.md's open question
// 18): the Machine screen's notice before the password, and the Disks
// screen's advice, for that reason alone.
pub const NO_LAYOUT_NOTICE_TITLE: &str = "No disk layout on this stick";
/// What to do when the reason is `stick_full`: room helps.
pub const ADVICE_ROOM: &str = "To keep it on this stick: while the machine still runs, make room on the stick, or write a newer image to it, then back the machine up again.";
/// `system_too_big`: no stick can hold it.
pub const ADVICE_TOO_BIG: &str = "No stick can hold it, so room on this one won't help.";
/// No layout, and no reason given.
pub const ADVICE_NONE: &str = "While the machine still runs, back it up again with this stick plugged in.";
pub const FROM_BACKUP: &str = "A backup can hold its own copy of the layout, and bko-rescue reads it from the backup you choose.  A backup that holds none (one made before backups kept it) can't be restored with this stick.";
pub const NOT_FROM_BACKUP: &str = "This stick's bko-holt can't read a backup's own layout, so this stick can't restore this machine's disks.  Restore with another stick that holds its layout, or write a newer image to this one.";
/// `system_too_big`: no stick holds it, so a newer image's bko-holt,
/// which reads it from the backup, is the way.
pub const NOT_FROM_BACKUP_TOO_BIG: &str = "This stick's bko-holt can't read a backup's own layout, so this stick can't restore this machine's disks.  Restore with a stick that has a newer image: its bko-holt reads the layout from the backup you choose.";
pub const NO_LAYOUT_ON_STICK_FIRST: &str = "Restore with another stick that holds this machine's layout, if you have one.";
pub const NO_LAYOUT_ON_STICK_FIRST_TOO_BIG: &str = "Restore with a stick that has a newer image: its bko-holt reads the layout from the backup you choose.";
pub const NO_LAYOUT_IN_BACKUP_FIRST: &str = "Go back and choose a newer backup, or use a stick that holds this machine's layout.";
pub const NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG: &str = "Go back and choose a newer backup.";
pub const SHELL_LOOKS: &str = "The shell can look at the BACKOTTER partition.";
/// N bytes in MiB to a tenth, rounded up (bko-holt's words round a need so).
pub fn mib_up(n: u64) -> String {
    let t = (u128::from(n) * 10).div_ceil(1 << 20);
    format!("{}.{} MiB", t / 10, t % 10)
}
/// Why the stick holds no layout: CODE and BYTES from the row (None: none
/// named), or NONE (no layout, no reason).
pub fn left_out_why(code: Option<&str>, bytes: Option<u64>, none: bool) -> String {
    if none {
        return "the file this stick keeps for it (its system.json) carries none, and doesn't say why.".to_string();
    }
    match (code, bytes) {
        (Some("stick_full"), Some(n)) => format!("the backup tool left it out, as the stick had no room for it at the machine's last backup (with it, the file was {}).", mib_up(n)),
        (Some("stick_full"), None) => "the backup tool left it out, as the stick had no room for it at the machine's last backup.".to_string(),
        (Some("system_too_big"), Some(n)) => format!("the backup tool left it out, as with it the file was {}, more than a stick's bko-holt reads.", mib_up(n)),
        (Some("system_too_big"), None) => "the backup tool left it out, as with it the file was more than a stick's bko-holt reads.".to_string(),
        _ => "the backup tool left it out.".to_string(),
    }
}
/// The Machine screen's notice for NAME: WHY, what the backup gives
/// (FROM: this bko-holt reads a backup's own layout; TOO_BIG: no stick
/// can hold it, so another isn't offered), and ADVICE.
pub fn no_layout_notice(name: &str, why: &str, from: bool, advice: &str, too_big: bool) -> String {
    let from = match (from, too_big) {
        (true, _) => FROM_BACKUP,
        (false, false) => NOT_FROM_BACKUP,
        (false, true) => NOT_FROM_BACKUP_TOO_BIG,
    };
    let advice = if advice.is_empty() { String::new() } else { format!("\n\n{advice}") };
    format!("This stick holds no disk layout for {name}: {why}\n\n{from}{advice}")
}
/// The Disks screen's what-to-do, FIRST then the advice for the reason.
pub fn no_layout_todo(first: &str, advice: &str) -> String {
    if advice.is_empty() {
        format!("{first}  {SHELL_LOOKS}")
    } else {
        format!("{first}  {advice}  {SHELL_LOOKS}")
    }
}
pub const LAYOUT_NONE_TYPED: &str = "A typed address has no layout on this stick: the old disks' layout is on the stick a machine was set up with, and this bko-rescue can't take it from the backup yet.";
pub const NO_LAYOUT_IN_BACKUP_WHY: &str = "bko-holt needs the old disks' layout to know them.  This backup holds none of its own (it is older than that), and this stick none bko-holt can use.";
pub const NO_LAYOUT_IN_BACKUP_TODO: &str = "Go back and choose a newer backup, or use a stick that holds this machine's layout.  If bko-holt's words say the stick had no room, then while the machine runs: make room on it, or write a newer image to it, and back up again.";
pub const LAYOUT_NONE_TYPED_IN_BACKUP: &str = "This backup holds no layout of its own (it is older than that), and a typed address has none on this stick.  Go back and choose a newer backup, or the machine on the first screen.";
pub const LAYOUT_NO_ID: &str = "bko-holt didn't name the machine in a form this stick takes.";
pub const LAYOUT_NO_HOLT: &str = "bko-holt isn't here to copy the layout off the BACKOTTER partition.";
pub const LAYOUT_NOT_WRITTEN: &str = "bko-holt said it copied the layout off the BACKOTTER partition, but the file isn't as it said.";
pub fn layout_refused(why: &str) -> String {
    format!("bko-holt couldn't copy the layout off the BACKOTTER partition: {why}")
}
pub const HEADERS_TITLE: &str = "Fetching the encryption headers";
pub const HEADERS_TEXT: &str = "bko-holt is reading the old disks' encryption headers from the backup.  Nothing is written to a disk.";
pub const HEADERS_FAILED_TITLE: &str = "the encryption headers couldn't be fetched";
pub fn headers_failed(why: &str) -> String {
    format!("bko-holt was asked for the old disks' encryption headers, and said: {why}")
}
pub const HEADERS_FAILED_WHY: &str = "The old disks were encrypted, and the backup kept their encryption headers.  The restore writes them back, so the keys that opened the disks open them again.";
pub const HEADERS_FAILED_TODO: &str = "Try again; if it fails the same way, make a report.";
pub const HEADERS_MISMATCH_STICK_TODO: &str = "This backup holds no layout of its own (it was made before backups kept one), so the stick's copy was used, and it is a newer backup's: its headers aren't this backup's.  Go back and choose the newest backup.";
pub const HEADERS_MISMATCH_UNASKED_TODO: &str = "The stick's copy of the layout was used (this bko-holt can't read a backup's own), and it is another backup's: its headers aren't this backup's.  Go back and choose the newest backup.";
pub const LAYOUT_DIFFERS: &str = "This backup's disk layout differs from the stick's copy; the backup's is used.";
pub fn layout_from_stick(written: &str) -> String {
    format!("This backup holds no disk layout of its own (it was made before backups kept one): the stick's copy is used, written {written}.")
}
/// The same, from a bko-holt that doesn't pass `layouts_since` on
/// (holt-json.md's open question 32): it can't be told from a backup made
/// since this machine's backups began to keep one.  (A tagged backup never
/// gets here: it stops on the problem screen first.)
pub fn layout_from_stick_unsure(written: &str) -> String {
    format!("This backup holds no disk layout of its own: the stick's copy is used, written {written}.  This stick's bko-holt can't say when this machine's backups began to keep one, so this backup may have been made since then and lost its own, and the stick's copy may be another backup's layout.  A newer image on the stick can tell.")
}
pub const HEADERS_NO_REPO: &str = "the backup to fetch them from isn't chosen yet.";
pub const SNAP_LAYOUT_TITLE: &str = "Reading this backup's layout";
pub const SNAP_LAYOUT_TEXT: &str = "bko-holt is reading the old disks' layout from the backup you chose.  Nothing is written to a disk.";
pub const SNAP_LAYOUT_FAILED_TITLE: &str = "this backup's layout couldn't be read";
pub fn snap_layout_failed(why: &str) -> String {
    format!("bko-holt was asked for the layout this backup holds, and said: {why}")
}
pub const SNAP_LAYOUT_FAILED_WHY: &str = "Each backup holds the old disks' layout as it was at that backup, and bko-holt plans the restore from it.";
pub const SNAP_LAYOUT_FAILED_TODO: &str = "Try again.  If it says the backup is another machine's, go back and choose this machine's backup.  If it fails the same way, make a report.";
pub const SNAP_LAYOUT_NOT_WRITTEN: &str = "it said it wrote the layout, but the file isn't as it said.";
/// A backup that holds no layout of its own, though it should (open
/// question 22): tagged unchecked, or made after the machine's backups
/// began to keep one.  Never the stick's copy.
pub const LAYOUT_MISSING_TITLE: &str = "this backup's layout is missing";
pub const LAYOUT_MISSING_UNCHECKED: &str = "This backup holds no disk layout of its own.  It is marked unchecked: the check after the backup failed.";
pub fn layout_missing_since(since: &str) -> String {
    format!("This backup holds no disk layout of its own, though this machine's backups have kept one since {since}.  Its check after the backup may have failed.")
}
pub const LAYOUT_MISSING_WHY: &str = "The stick's copy of the layout is another backup's: the disks may have been different then.  So it isn't used for this backup.";
pub const LAYOUT_MISSING_TODO: &str = "Go back and choose another backup: the newest one not marked unchecked.  If every backup says this, make a report.";
pub const HEADERS_NOT_WRITTEN: &str = "it said it fetched them, but its directory isn't as it said.";

// ---- One old disk ----
pub fn one_disk_title(n: usize, of: usize) -> String {
    format!("Old disk {n} of {of}: where does it go?")
}
pub const ONE_DISK_KEYS: &str = "Arrows: choose | Enter: OK | Tab: buttons | Esc: back";
pub fn from_backup_of(host: &str) -> String {
    format!("From the backup of {host}:")
}
pub const PUT_IT_ON: &str = "Put it on this disk of this computer.  The disk you pick is ERASED.";
pub const NO_SERIAL: &str = "no serial";
pub const NO_CANDIDATES: &str = "No disk of this computer can take it.";
pub fn row_slack(diff: &str) -> String {
    format!("{diff} smaller: only free space at the end is lost")
}
pub fn row_smaller(diff: &str, m: &str, old: &str, new: &str) -> String {
    format!("{diff} smaller: {m} would shrink from {old} to {new}")
}
pub fn row_much_smaller(m: &str, old: &str, new: &str, pct: &str) -> String {
    if new.is_empty() {
        format!("much smaller: {m} would shrink from {old}, {pct} %")
    } else {
        format!("much smaller: {m} would shrink from {old} to {new}, {pct} %")
    }
}
pub fn row_bigger(diff: &str, m: &str, old: &str, new: &str) -> String {
    format!("{diff} bigger: {m} would grow from {old} to {new} (you choose)")
}
/// "Left free", or "left free, or / grows" where bko-holt's `--fit
/// SRC=fill` can grow it (rescue-screens.md): one line, so the list's
/// other disks stay in view.
pub fn row_much_bigger(diff: &str) -> String {
    format!("{diff} bigger: left free")
}
pub fn row_much_bigger_grow(diff: &str, m: &str) -> String {
    format!("{diff} bigger: left free, or {m} grows (you choose)")
}
pub fn row_wont_fit(m: &str, used: &str, most: &str) -> String {
    format!("too small: {m} uses {used}; the most it could get is {most}")
}
/// With the space used at the backup where the plan gives it (holt-json.md's
/// open question 36): `; 41.7 GB in use at the backup`.
pub fn row_cant_resize(m: &str, used: Option<&str>) -> String {
    match used {
        Some(u) => format!("too small: {m} can't be made smaller here; {u} in use at the backup"),
        None => format!("too small: {m} can't be made smaller here"),
    }
}
pub fn row_unknown(verdict: &str) -> String {
    format!("can't be used: bko-holt says {verdict}")
}
pub fn wont_fit(m: &str, used: &str, most: &str, need: &str) -> String {
    format!("{m} holds {used}; the most it could get on this disk is {most}.  It needs {need}, with room to spare.  Choose another disk.")
}
pub fn cant_resize(why: &str, m: &str, used: Option<&str>) -> String {
    // (Most of bko-holt's reasons have no full stop.)
    let why = why.trim_end_matches('.');
    match used {
        Some(u) => format!("{why}.  {m}: {u} in use at the backup.  Choose another disk."),
        None => format!("{why}.  Choose another disk."),
    }
}
pub const CANT_RESIZE_WHY: &str = "bko-holt can't make this layout smaller.";
pub fn unknown_verdict(verdict: &str) -> String {
    format!("bko-holt's verdict on this disk is \"{verdict}\", which this bko-rescue doesn't know, so it isn't taken.  Choose another disk.")
}
pub const MUCH_SMALLER: &str = "much smaller";
pub const A_LITTLE_SMALLER: &str = "a little smaller";
pub const TOO_SMALL: &str = "too small";
pub const BIGGER: &str = "bigger";

// ---- The size screens ----
pub const LITTLE_SMALLER_TITLE: &str = "This disk is a little smaller";
pub const LITTLE_BIGGER_TITLE: &str = "This disk is a little bigger";
pub const MUCH_SMALLER_TITLE: &str = "This disk is much smaller: you decide";
pub const MUCH_BIGGER_TITLE: &str = "This disk is much bigger";
pub const OFFER_KEYS: &str = "Tab: buttons | Enter: press | o: raw output | Esc: back to the disk list";
#[allow(clippy::too_many_arguments)]
pub fn was_is(n: usize, old: &str, old_size: &str, new: &str, new_size: &str, diff: &str, smaller: bool) -> String {
    if smaller {
        format!("Old disk {n} ({old}) was {old_size}.  The disk you chose, {new}, is {new_size}: {diff} smaller.")
    } else {
        format!("Old disk {n} ({old}) was {old_size}.  The disk you chose, {new}, is {new_size}: {diff} bigger.")
    }
}
/// Of a btrfs that bko-holt measured: its plan says whether it fits, or refuses.
const MAY_NOT_FIT: &str = "so it may not fit.  The Review screen will tell, before anything is erased";
/// (Snapshots that find no room are left out: the plan names them.)
const FITS: &str = "so it fits with room to spare, not counting any snapshots";
/// ROOMY: with the room to spare that bko-holt wants.
pub fn shrink_text(system: bool, m: &str, old: &str, new: &str, pct: &str, used: Option<&str>, roomy: bool) -> String {
    let what = if system {
        format!("So the partitions as they were don't fit.  The system partition can be made smaller to fit.  It is shown as {m}, and holds the operating system and the home folders.")
    } else {
        format!("So the partitions as they were don't fit.  The largest partition, {m}, can be made smaller to fit.")
    };
    let used = match used {
        Some(u) if !roomy => format!("  Space used on {m}: {u}, {MAY_NOT_FIT}."),
        Some(u) => format!("  Space used on {m}: {u}, {FITS}."),
        None => format!("  bko-holt says the data on {m} fits."),
    };
    format!("{what}\n  {m} will shrink from {old} to {new}, by {pct} %.\n{used}\n  The other partitions stay as they were.")
}
pub const SLACK_TEXT: &str = "Only free space at the end of the old disk is lost: no partition changes size.  The table is fitted to the smaller disk.";
pub fn grow_text(system: bool, m: &str, old: &str, new: &str, pct: &str, diff: &str) -> String {
    let what = if system { format!("Or the system partition ({m}) can grow:") } else { format!("Or the largest partition ({m}) can grow:") };
    format!("The partitions can stay as they were, with the extra {diff} left free at the end of the disk.  {what}\n  {m} will grow from {old} to {new}, by {pct} %.\n  The other partitions stay as they were either way.")
}
pub const OR_ANOTHER: &str = "Or choose another disk.";
pub fn fit_refused(text: &str) -> String {
    format!("bko-holt can't fit it there: {text}")
}
pub const BTN_SHRINK: &str = "Shrink the system partition";
pub const BTN_GROW: &str = "Grow the system partition";
pub const BTN_KEEP_SIZES: &str = "Keep the old sizes";
pub const BTN_ANOTHER_DISK: &str = "Another disk";
pub fn decide_sizes(m: &str, pct: &str, old: &str, new: &str, used: &str, fits: bool, roomy: bool) -> String {
    let fit = if fits && !roomy { MAY_NOT_FIT } else if fits { FITS } else { "so it would fit" };
    let m = &part_name(m);
    if new.is_empty() {
        format!("To fit, {m} would shrink by {pct} %:\n  Old size:    {old}\n  Space used:  {used} at the backup, {fit}\nThe other partitions stay as they were.")
    } else {
        format!("To fit, {m} would shrink by {pct} %:\n  Old size:    {old}\n  New size:    {new}\n  Space used:  {used} at the backup, {fit}\nThe other partitions stay as they were.")
    }
}
/// A partition as the size screens name it: `the system partition (/)`.
pub fn part_name(m: &str) -> String {
    if m == "/" {
        "the system partition (/)".to_string()
    } else {
        m.to_string()
    }
}
pub const DECIDE_KEYS: &str = "Arrows: choose | Tab: buttons | Enter: OK | o: raw output | Esc: back";
pub const MUCH_BIGGER_KEYS: &str = "Arrows: choose | Tab: buttons | Enter: OK | o: raw output | Esc: back";
pub const DECIDE_WHY: &str = "This stick offers a shrink of up to 10 % with a button.  This is more, so you decide, and nothing is chosen for you.";
/// An older bko-holt's `beyond_limit` (this one says `smaller`, with
/// `fill`).
pub const BEYOND_LIMIT: &str = "This stick's bko-holt can't shrink a partition this far, though the data would fit: this disk can't be used here.  A newer stick image can.";
/// The stick's bko-holt lists no `fit_per_disk` (it has no `--fit`): no
/// size changes.  A bigger disk keeps the old sizes; a smaller one can't
/// be used.
pub const NO_FIT_ON_STICK: &str = "this stick's bko-holt can't change partition sizes (it has no --fit).  A newer stick image can.";
pub const NO_FIT_SMALLER: &str = "This stick's bko-holt can't change partition sizes (it has no --fit), so the partitions as they were don't fit this disk.  Choose another disk, or write a newer image to the stick.";
/// What is mounted keeps its size where only the partition grows
/// (`grow.mount_stays`): KEEPS the mount, WHY bko-holt's words.
pub fn stays(keeps: Option<&str>, why: &str) -> String {
    match keeps {
        Some(k) => format!("{} keeps its size: bko-holt says {why}.", cap_first(&part_name(k))),
        None => format!("What is on it keeps its size: bko-holt says {why}."),
    }
}
fn cap_first(x: &str) -> String {
    let mut c = x.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
pub fn shrink_row(m: &str, new: &str, disk: &str) -> String {
    format!("Shrink {m} to {new} and restore onto {disk}")
}
pub const CHOOSE_ANOTHER: &str = "Choose another disk";
pub const CHOOSE_ONE_FIRST: &str = "Choose one first: move to it with the arrows.";
/// A much bigger disk: kept as it was, or (GROW: the old and new size)
/// the largest partition grown to fill it; WHY_NOT, bko-holt's reason it
/// can't grow.  UNUSED: what an MBR entry's reach still leaves unused.
pub fn much_bigger_text(diff: &str, m: &str, grow: Option<(&str, &str)>, why_not: Option<&str>, unused: Option<&str>) -> String {
    match (grow, why_not) {
        (Some((old, new)), _) => {
            let name = if m == "/" { "the system partition (/)".to_string() } else { format!("the largest partition ({m})") };
            let what = match unused {
                None => format!("Or {name} can grow to fill it:"),
                Some(u) => format!("Or {name} can grow as far as an MBR partition reaches, leaving {u} unused:"),
            };
            format!("The partitions can stay as they were, with the extra {diff} left free at the end of the disk.  {what}\n  Old size:    {old}\n  New size:    {new}\nThe other partitions stay as they were either way.")
        }
        (None, Some(why)) => format!("The partitions stay as they were, with the extra {diff} left free at the end of the disk, to be used later.  {} can't grow to fill it: {why}", cap_first(&part_name(m))),
        (None, None) => format!("The partitions stay as they were, with the extra {diff} left free at the end of the disk, to be used later."),
    }
}
pub fn keep_row(diff: &str) -> String {
    format!("Keep the old sizes, and leave {diff} free")
}
pub fn grow_row(m: &str, new: &str, short: bool) -> String {
    if short {
        format!("Grow {m} to {new}, as far as it reaches")
    } else {
        format!("Grow {m} to {new}, to fill the disk")
    }
}

/// The LV `--fit SRC=fill-lv` grows with the partition (holt-json.md's
/// open question 37), as the much bigger screen names it.
pub struct GrowLvText<'a> {
    /// The partition (`sda3`).
    pub part: &'a str,
    /// The LV's mount (`/`, `/home`) and name (`vg/root`).
    pub mount: &'a str,
    pub lv: &'a str,
    /// The PV is inside LUKS on the partition.
    pub luks: bool,
}

impl GrowLvText<'_> {
    /// `the system partition (/, LVM's vg/root inside sda3)`.
    fn named(&self) -> String {
        let inside = if self.luks { format!("LUKS on {}", self.part) } else { self.part.to_string() };
        if self.mount == "/" {
            format!("the system partition (/, LVM's {} inside {inside})", self.lv)
        } else {
            format!("{} (LVM's {} inside {inside})", self.mount, self.lv)
        }
    }
    /// The volume group: `vg` of `vg/root`.
    fn vg(&self) -> &str {
        self.lv.split('/').next().unwrap_or(self.lv)
    }
}

/// A much bigger disk whose largest partition holds LVM, the LV growable
/// with it: the partition's and the LV's old and new sizes, and what the
/// partition grown alone does.  UNUSED: what an MBR entry's reach still
/// leaves unused.
pub fn much_bigger_lv_text(diff: &str, x: &GrowLvText, part: (&str, &str), lv: (&str, &str), unused: Option<&str>) -> String {
    much_bigger_lv_text_short(diff, x, part, lv, unused, 0)
}

/// `much_bigger_lv_text` with its last DROP sentences left out (1: "The
/// other partitions stay ...", 2: "Grown alone ..." too), for a body that
/// wouldn't fit the screen whole (long disk models, LV and partition
/// names, the MBR wording): the figures and the rows say what matters.
pub fn much_bigger_lv_text_short(diff: &str, x: &GrowLvText, part: (&str, &str), lv: (&str, &str), unused: Option<&str>, drop: usize) -> String {
    let how = match unused {
        None => "can grow to fill it".to_string(),
        Some(u) => format!("can grow as far as an MBR partition reaches, leaving {u} unused"),
    };
    let (a, b) = (format!("{}:", x.part), format!("{}:", x.mount));
    let w = a.chars().count().max(b.chars().count()) + 2;
    let mut t = format!(
        "The partitions can stay as they were, with the extra {diff} left free at the end of the disk.  Or the largest partition ({}) {how}, and {} with it:\n  {a:<w$}{} -> {}\n  {b:<w$}{} -> {}",
        x.part,
        x.named(),
        part.0,
        part.1,
        lv.0,
        lv.1,
    );
    if drop < 2 {
        t += &format!("\nGrown alone, {} leaves {} its size: the new room stays free in {}.", x.part, x.mount, x.vg());
    }
    if drop < 1 {
        t += "\nThe other partitions stay as they were either way.";
    }
    t
}

/// The third row: `Grow sda3 and / (vg/root) to fill the disk: / to 950 GB`.
/// A list row is cut at `ROW_TEXT` columns, never wrapped: where it would
/// be longer (ubuntu-vg/ubuntu-lv, nvme0n1p3), the LV's name goes first
/// (the text above names it), then how far, so the new size stays seen.
pub fn grow_lv_row(part: &str, m: &str, lv: &str, new: &str, short: bool) -> String {
    let how = if short { "as far as it reaches" } else { "to fill the disk" };
    [
        format!("Grow {part} and {m} ({lv}) {how}: {m} to {new}"),
        format!("Grow {part} and {m} {how}: {m} to {new}"),
        format!("Grow {part} and {m}: {m} to {new}"),
    ]
    .into_iter()
    .find(|r| r.chars().count() <= ROW_TEXT)
    .unwrap_or_else(|| format!("Grow {part} and {m}: {m} to {new}"))
}

/// The columns a list row's text has: the list's row less its "( ) "
/// (widgets/list.rs).
pub const ROW_TEXT: usize = crate::widgets::list::ROW_W as usize - 4;

/// Review's line for `--fit SRC=fill-lv`: the partition and its LV.
#[allow(clippy::too_many_arguments)]
pub fn grows_lv(part: &str, old: &str, new: &str, m: &str, lv: &str, lv_old: &str, lv_new: &str, short: bool) -> String {
    let how = if short { "as far as an MBR partition reaches" } else { "to fill the disk" };
    format!("{part} grows from {old} to {new}, {how}, and {m} ({lv}) from {lv_old} to {lv_new} with it, as you chose.")
}

// ---- 6. Passphrases ----
pub fn passphrase_title(n: usize, of: usize) -> String {
    format!("Passphrase {n} of {of}")
}
pub fn opens(names: &[String], holds: &[String]) -> String {
    let what = if names.len() > 1 { format!("{} encrypted containers ({})", names.len(), names.join(", ")) } else { format!("the encrypted container {}", names.first().map(String::as_str).unwrap_or("")) };
    match holds.len() {
        0 => format!("This passphrase opens {what}."),
        1 => format!("This passphrase opens {what}, which holds {}.", holds[0]),
        _ => format!("This passphrase opens {what}, which hold {}.", holds.join(", ")),
    }
}
/// The disks a passphrase opens, as the mock names them: `the system disk
/// (CT1000P3PSSD8)`.
pub fn opens_disks(disks: &[String]) -> String {
    match disks {
        [one] => format!("This passphrase opens the encrypted disk: {one}."),
        [a, b] => format!("This passphrase opens both encrypted disks: {a} and {b}."),
        [rest @ .., last] => format!("This passphrase opens {} encrypted disks: {} and {last}.", disks.len(), rest.join(", ")),
        [] => String::new(),
    }
}
pub fn role_disk(role: &str, disk: &str) -> String {
    format!("the {role} disk ({disk})")
}
pub const PASS_NEW: &str = "You will type it every time the computer starts.  It may be the old one or a new one.  If it is forgotten, nothing can open these disks: write it down.";
pub const PASS_KEPT_HEADER: &str = "The backup kept this disk's own encryption header, so only the passphrase it had opens it: type the passphrase this disk had.";
pub const PASS_RESUME: &str = "These disks hold a restore started before, and its containers are made: type the passphrase given the first time.";
/// After the wipe (holt-json.md's open question 25), a retry's key asked again.
pub const PASS_AFTER_WIPE: &str = "The passphrases were wiped once the boot stage's first steps were done, and trying again needs this one: type the passphrase given before.";
pub const LABEL_PASSPHRASE: &str = "Passphrase:";
pub const LABEL_AGAIN: &str = "Type it again:";
pub const PASSPHRASE_KEYS: &str = "Type | Tab: next field and buttons | Enter: next field, then OK | Esc: back";
pub const PASS_EMPTY: &str = "Type a passphrase first: an empty one isn't taken.";
pub const PASS_MISMATCH: &str = "The two didn't match, so both are cleared: type them again.";
pub fn pass_length(min: u64, max: u64) -> String {
    format!("It must be {min} to {max} characters long: type it again.")
}
pub fn kb_as_at_start(set: &str, host: &str) -> String {
    format!("Keyboard: {set}, as at {host}'s start-up prompt.")
}
pub fn kb_not_at_start(set: &str, host: &str, there: &str) -> String {
    format!("Keyboard: {set}.  {host}'s start-up prompt uses {there}: a passphrase of plain letters and digits is the safest.")
}
pub fn kb_start_unknown(set: &str, host: &str) -> String {
    format!("Keyboard: {set}.  Which layout {host}'s start-up prompt uses isn't known; plain letters and digits are the safest.")
}
/// No start-up prompt asks this passphrase (the dump's `prompts` names it
/// nowhere; review of open question 34).
pub fn kb_not_asked_at_start(set: &str, host: &str) -> String {
    format!("Keyboard: {set}.  {host} doesn't ask for this passphrase at start-up: it is typed later, in whichever layout is set then.  Plain letters and digits are the safest.")
}
/// THERE: the layouts of the prompts that ask it, in order (holt-json.md's
/// open question 34: GRUB's US, then the initramfs's German).
pub fn kb_start_differs(set: &str, host: &str, there: &[String]) -> String {
    format!("Keyboard: {set}.  {host} asks for this passphrase at start-up in {}: plain letters and digits that type the same in each are the safest.", there.join(", then in "))
}
/// A new passphrase with characters on other keys at its start-up prompts
/// (holt-json.md's open question 47): warned of, never refused.
pub const KEYS_DIFFER_TITLE: &str = "Keys that differ at start-up";
/// THERE as in `kb_start_differs`; MOVED and UNTYPED from `moved_list`
/// (either may be empty, not both); US the name of US's layout, which has
/// no key for UNTYPED's; PARTIAL: a layout there whose keys this stick
/// doesn't know (review of open question 47).
pub fn keys_differ(host: &str, there: &[String], us: &str, moved: &str, untyped: &str, partial: bool) -> String {
    let other = if there.len() > 2 { "another" } else { "the other" };
    let mut t = format!("{host} asks for this passphrase at start-up in {}.", there.join(", then in "));
    if !untyped.is_empty() {
        t.push_str(&format!("  These characters in it have no key in {us}: {untyped}"));
    }
    if !moved.is_empty() {
        let these = if untyped.is_empty() { "These characters in it" } else { "These others" };
        t.push_str(&format!("  {these} are on other keys in one than in {other}: {moved}"));
    }
    if partial {
        t.push_str("  This stick doesn't know the keys of every layout here, so there may be more.");
    }
    t.push_str("\n\n");
    if !untyped.is_empty() {
        t.push_str(&format!("At the {us} prompt it can't be typed at all, so it never unlocks there: type another without them."));
    }
    if !moved.is_empty() {
        if !untyped.is_empty() {
            t.push_str("  ");
        }
        t.push_str(&format!("Typed with the same keys each time, it unlocks at one prompt and not at {other}.  Keep it only if you know where each is at every prompt."));
    }
    t
}
pub const KEYS_DIFFER_KEYS: &str = "Tab: buttons | Enter: press";
pub const BTN_TYPE_ANOTHER: &str = "Type another";
pub const BTN_KEEP_THIS_ONE: &str = "Keep this one";
pub const PASS_TYPE_ANOTHER: &str = "Type another passphrase, or the same one again and then Keep this one.";
/// The most characters `moved_list` names; the rest are counted.
pub const MOVED_MAX: usize = 12;
/// `y, z, @ and \u{e4} (U+00E4)`: printable ASCII as itself, which every
/// console draws; any other character by its code, after its glyph where
/// a UTF-8 screen may draw it (`text::allowed`), so that a DEC or ASCII
/// screen's `?` still names it (review of open question 47).  U+FFFD
/// stands for bytes that aren't text.
pub fn moved_list(chars: &[char]) -> String {
    let named: Vec<String> = chars
        .iter()
        .take(MOVED_MAX)
        .map(|&c| match c {
            '!'..='~' => c.to_string(),
            _ if crate::text::allowed(c) && !c.is_whitespace() => format!("{c} (U+{:04X})", c as u32),
            _ => format!("U+{:04X}", c as u32),
        })
        .collect();
    let more = chars.len().saturating_sub(MOVED_MAX);
    match named.split_last() {
        None => String::new(),
        Some((last, [])) if more == 0 => format!("{last}."),
        Some((last, rest)) if more == 0 => format!("{} and {last}.", rest.join(", ")),
        Some(_) => format!("{}, and {more} more.", named.join(", ")),
    }
}
/// What a passphrase opens, for the start-up keyboard's screen when there
/// is more than one: `the passphrase for /home`.
pub fn passphrase_for(names: &[String], holds: &[String]) -> String {
    if holds.is_empty() {
        format!("the passphrase of {}", names.join(", "))
    } else {
        format!("the passphrase for {}", holds.join(", "))
    }
}
pub const BOOT_KB_TITLE: &str = "Keyboard for the disk passphrase";
/// OWN is the machine's own layout (`keyboard.canonical`), when the
/// backup names it; MOVES what differs between the two, when known; WHICH
/// the passphrase (`passphrase_for`) when there is more than one.
pub fn boot_kb(host: &str, now: &str, there: &str, own: Option<&str>, moves: Option<&str>, which: Option<&str>) -> String {
    let which = which.unwrap_or("the disk passphrase");
    let first = match own {
        Some(own) => format!("When {host} starts, it asks for {which} before its {own} layout is loaded, so the keyboard acts as {there} there."),
        None => format!("When {host} starts, it asks for {which} with the keyboard acting as {there}.  This stick is set to {now}."),
    };
    let last = match moves {
        Some(m) => format!("With {there} on a {now} keyboard, {m}.  A passphrase of the other letters, digits and spaces types the same with either layout."),
        None => "A passphrase of plain letters, digits and spaces types the same with most layouts.".to_string(),
    };
    format!("{first}\n\nSwitch to {there} now?  Then the passphrase you type here is typed the same way at each start.\n\n{last}")
}
/// What moves between US and a layout, for the start-up keyboard's
/// screen: the layouts this knows (the mock's German), else nothing said.
pub fn layout_moves(layout: &str) -> Option<&'static str> {
    match layout {
        "de" | "at" | "ch" => Some(YZ_SWAPPED_BOOT),
        _ => None,
    }
}
pub const YZ_SWAPPED_BOOT: &str = "Y and Z are swapped and most symbols move";
pub const KEY_BLOCKED_TITLE: &str = "a disk this stick can't unlock";
pub fn key_blocked_what(group: &str) -> String {
    format!("The encrypted container {group} needs a key this bko-rescue can't ask for.")
}
pub const KEY_FILE_ELSEWHERE: &str = "The backed-up system opened it with a key file kept on another disk or outside the backup, which the restore can't bring back.";
pub fn unlock_unknown(kind: &str) -> String {
    format!("bko-holt says it is unlocked by \"{kind}\", which this bko-rescue doesn't know, so it never skips the question.")
}
pub const KEY_BLOCKED_TODO: &str = "Restore it from the shell with bko-holt load and --key-file, or make a report.";

// ---- 7. Resume offer ----
pub const RESUME_TITLE: &str = "A restore was started here before";
pub fn resume_head(host: &str) -> String {
    format!("These disks already hold part of a restore of {host}:")
}
pub const STARTED_NOT_FINISHED: &str = "started, not known to be finished";
pub const RESUME_CHOICES: &str = "Go on: nothing is erased.  What isn't done is done again, your files copied back over what is there, then the rest.\nStart again: everything on these disks is erased first.\nEither way, Review comes next and asks for the serials.";
/// The choices when which backup the disks were being filled from isn't
/// known: Go on's line names the chosen one, made WHEN.
pub fn resume_choices_unsure(when: &str) -> String {
    let rest = RESUME_CHOICES.split_once('\n').map_or("", |x| x.1);
    format!("Go on: only for a restore of the same backup, the one of {when}.  Which backup it was isn't known here.  Nothing is erased, so files of another would stay on these disks.\n{rest}")
}
/// The choices where the system there is complete, and only its other
/// snapshots are left to make.
pub fn resume_choices_snapshots() -> String {
    let rest = RESUME_CHOICES.split_once('\n').map_or("", |x| x.1);
    format!("Go on: nothing is erased, and the system on these disks stays as it is.  Only its other snapshots are made.\n{rest}")
}
/// CHOICES where only the opened disks tell how far the restore got.
pub fn resume_choices_ask_again(choices: &str) -> String {
    let (go_on, rest) = choices.split_once('\n').unwrap_or((choices, ""));
    format!("{go_on}  A complete system there stays as it is: only its other snapshots are made.\n{rest}")
}
pub fn resume_only_again(why: &str) -> String {
    format!("It can't be gone on with: {why}.\nStart again erases everything on these disks first.  Review comes next and asks for the serials.")
}
pub const BTN_GO_ON: &str = "Go on";
pub const BTN_START_AGAIN: &str = "Start again";
pub const RESUME_KEYS: &str = "Tab: buttons | Enter: press | Esc: back";

// ---- 8. Review ----
pub const REVIEW_TITLE: &str = "Ready to restore";
pub const REVIEW_KEYS: &str = "Type the serials | Tab: next | Enter on Restore: start | c: commands | Esc";
pub const REVIEW_KEYS_DRY: &str = "Type the serials | Tab: next | Enter on Show: walk through | c: commands | Esc";
/// Review's words for a disk with no serial of its own (one place: the
/// open question's answer, `review::confirm_by`).
pub fn by_size_text(example: &str) -> String {
    format!("A disk with no serial of its own is confirmed by its size and name here instead, as its row shows: {example}.")
}
pub fn by_size_tail(expect: &str, shared: bool) -> String {
    if shared {
        format!("serial shared: type {expect}")
    } else {
        format!("no serial: type {expect}")
    }
}
pub fn review_unshown(nodes: &str) -> String {
    format!("bko-holt's plan writes {nodes}, which isn't among the disks found here, so it can't be confirmed: go back to Disks, or make a report.")
}
pub const REVIEW_NO_ROWS: &str = "bko-holt's plan names no disk to write, so there is nothing to confirm: go back to Disks, or make a report.";
pub const BTN_TO_PASSPHRASES: &str = "Go back to the passphrases";
pub const BTN_TO_RESUME: &str = "Go back to the Resume choice";
/// MARK: what `Snap::mark` says the backup is, if anything.
pub fn review_head(host: &str, os: Option<&str>, mark: Option<&str>, when: &str, size: Option<&str>, same: bool) -> String {
    let os = os.map(|x| format!(" ({x})")).unwrap_or_default();
    let mark = mark.map(|x| x.to_ascii_uppercase() + " ").unwrap_or_default();
    let size = size.map(|x| format!(", {x}")).unwrap_or_default();
    let from = if same { "Backed up from this computer." } else { "Backed up from a different computer." };
    format!("Restore {host}{os} from the {mark}backup of {when}{size}.  {from}")
}
pub const REVIEW_ERASE: &str = "These disks will be ERASED, then filled from the backup.  Type the last six characters of each serial.  Check it against the label on the disk if you can: that's how you know it is the right disk.";
pub const REVIEW_ERASE_PLAIN: &str = "These disks will be ERASED, then filled from the backup:";
pub fn review_go_on(stage: &str) -> String {
    format!("Nothing is erased: the restore goes on from \"{stage}\".  Type the last six characters of each serial all the same.")
}
pub fn review_go_on_plain(stage: &str) -> String {
    format!("Nothing is erased: the restore goes on from \"{stage}\" on these disks:")
}
pub const WORD_ERASED: &str = "ERASED";
pub const WORD_WRITTEN: &str = "WRITTEN";
pub const WORD_GOES_ON: &str = "goes on";
pub fn plain_disk(n: usize, name: &str, size: &str) -> String {
    format!("Disk {n}: {name}, {size},")
}
pub fn ask_serial(n: usize) -> String {
    format!("Type the last six characters of disk {n}'s serial, or b to go back:")
}
pub fn ask_size(n: usize, expect: &str) -> String {
    format!("Disk {n} has no serial of its own: type its size and name, {expect}, or b to go back:")
}
pub fn wrong_serial(n: usize, name: &str) -> String {
    format!("What is typed for disk {n} ({name}) isn't the end of its serial.  Check it against the disk's label.")
}
/// Short, so the notice line shows what to type whole.
pub fn wrong_size(n: usize, expect: &str) -> String {
    format!("Disk {n} has no serial of its own: type {expect}, its size and name.")
}
pub fn confirmed(n: usize) -> String {
    format!("Disk {n} confirmed.")
}
pub fn own_disk_review(name: &str, host: &str, role: &str, date: &str) -> String {
    format!("The {name} is {}: anything saved on it after {date} is lost.", own(host, role))
}
/// Two or more of them, each by its name and what it held: one sentence,
/// what is lost first, as a long one goes on past the screen's end.
pub fn own_disks_review(disks: &[(String, String)], host: &str, date: &str) -> String {
    let named: Vec<String> = disks.iter().map(|(name, role)| format!("the {name} ({role})")).collect();
    let list = match named.as_slice() {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        x => x.concat(),
    };
    format!("Anything saved after {date} on {host}'s own disks is lost: {list}.")
}
pub const CHANGES: &str = "Changes:";
pub const CHANGES_NONE: &str = "Changes: none.";
pub const NO_PROBLEMS: &str = "No problems found.";
pub fn review_problem(text: &str) -> String {
    format!("Problem: {text}")
}
pub fn not_touched(what: &str) -> String {
    format!("Not touched: {what}.")
}
pub const THIS_STICK: &str = "this stick";
pub const NOTHING_ELSE: &str = "no other disk";
/// Review's last line.  An earlier run may have changed the disks (Resume,
/// a failed run's fix), so it says nothing of what was.
pub const NOTHING_CHANGED: &str = "No disk is changed before you go on from here.  Back is safe.";
pub fn shrinks(m: &str, pct: &str, old: &str, new: &str, decided: bool) -> String {
    match (m, decided) {
        (_, true) => format!("{m} shrinks by {pct} %, from {old} to {new}, as you chose."),
        ("/", false) => format!("/ (the system partition) shrinks by {pct} %, {old} to {new}."),
        _ => format!("{m} shrinks by {pct} %, {old} to {new}."),
    }
}
/// A grown partition in Review: FILL chosen (SHORT: an MBR entry's reach
/// stops it); KEEPS, the mount that keeps its size where only the
/// partition grows.
pub fn grows(m: &str, pct: &str, old: &str, new: &str, fill: bool, short: bool, keeps: Option<&str>) -> String {
    let mut x = match (fill, short) {
        (true, false) => format!("{m} grows from {old} to {new}, to fill the disk, as you chose."),
        (true, true) => format!("{m} grows from {old} to {new}, as far as an MBR partition reaches, as you chose."),
        _ => format!("{m} grows by {pct} %, from {old} to {new}."),
    };
    if let Some(k) = keeps {
        x.push_str(&format!("  {k} keeps its size: the new room is left inside {m}."));
    }
    x
}
pub fn made_as(m: &str, to: &str, was: &str) -> String {
    format!("{m} is made as {to}, not {was}.")
}
/// An accepted `zfs_stale_pool`'s device (Review's changes).
pub fn pool_is_erased(dev: &str) -> String {
    format!("{dev} is erased: the old pool on it isn't in the backup.")
}
/// The same for disk AT here (`/dev/sda`), where bko-backup left something out.
pub fn is_erased(at: &str) -> String {
    format!("{at} is erased: what is on it may be in no backup.")
}
/// An accepted `boot_area_missing`'s device or disk (Review's changes).
pub fn boot_area_change(dev: &str) -> String {
    format!("{dev}: its boot files or boot code aren't restored, as the backup has no copy of them.")
}
/// An accepted one that bko-holt doesn't recognise, or doesn't restore (Review's changes).
pub fn is_gone(dev: &str) -> String {
    format!("{dev} is erased: what is on it isn't in the backup.")
}
pub fn comes_back_empty(lv: &str) -> String {
    format!("{lv} comes back empty: its content isn't in the backup.")
}
/// The same for an `only_copy` of which the backup may have a part, or others'
/// files for its place (`Lack::empties`).
pub fn comes_back_without(dev: &str) -> String {
    format!("{dev} comes back without the files the backup doesn't have.")
}
pub fn come_back_without(n: usize) -> String {
    format!("{n} filesystems come back without the files the backup doesn't have.")
}
/// An accepted `luks_unread`'s device (Review's changes).
pub fn luks_defaults_change(dev: &str) -> String {
    format!("{dev} is encrypted with cryptsetup's defaults: the backup couldn't read how it was.")
}
/// N of them, LVS when every one is an LV (`VG/LV`).
pub fn come_back_empty(n: usize, lvs: bool) -> String {
    if lvs {
        format!("{n} LVs come back empty: their content isn't in the backup.")
    } else {
        format!("{n} filesystems and LVs come back empty: their content isn't in the backup.")
    }
}
pub const CHANGE_PASSPHRASE: &str = "The encrypted disks open with the passphrase you typed.";
pub const NO_OTHER_FS: &str = "Another filesystem: not for this system.";
pub const BTN_RESTORE: &str = "Restore";
pub const BTN_RESTORE_NOW: &str = "Restore now";
pub const BTN_SHOW_WHAT: &str = "Show what would happen";
pub const BTN_COMMANDS: &str = "Commands";
pub const BTN_EVERY_COMMAND: &str = "Show every command";
pub const REVIEW_PROBLEM_TITLE: &str = "the plan has a problem";
pub fn review_problem_what(text: &str) -> String {
    format!("bko-holt found a problem with the plan, so the restore can't start: {text}")
}
pub const REVIEW_PROBLEM_WHY: &str = "bko-holt checks everything before it writes anything, and stops at the first thing it can't do as the backup was.";
pub const ERASE_PROBLEM_WHY: &str = "A disk that holds something is written only when it is named to be erased, as the typed serials do.";
pub const REVIEW_PROBLEM_TODO: &str = "Go back and change what it names, or make a report.";
pub const LV_UNREAD_TODO: &str = "If you can do without what was on it, let it come back empty.  Else restore another backup, made when it was active, or make a report.";
pub const BTN_ACCEPT_EMPTY: &str = "It may come back empty";
pub const ACCEPT_EMPTY_TITLE: &str = "Come back empty?";
pub fn accept_empty(lv: &str) -> String {
    format!("{lv} was not active when the backup's layout was made, so its content isn't in the backup.  Nothing can give it back from there.\n\nThe restored system gets {lv} at its size, without its content.  Everything else is restored as before.\n\nLet {lv} come back empty?")
}
pub const BTN_LEAVE_EMPTY: &str = "Yes, empty";
/// A raw volume whose image the backup hasn't (holt-json.md's
/// `raw_image_missing` with an `lv`): empty only on an explicit yes too.
pub const RAW_MISSING_TODO: &str = "If you can do without what was on it, let it come back empty.  Else restore another backup, one that has it, or make a report.";
/// MOUNT: where the restored fstab mounts it, if anywhere.
pub fn raw_missing(lv: &str, mount: Option<&str>) -> String {
    let fstab = mount.map(|m| format!("  The restored fstab still names it, for {m}: make its filesystem, or take that line out, before starting the restored system.")).unwrap_or_default();
    format!(
        "{lv} isn't in this backup, which has no image of it.  If its only copy is on a disk this restore erases, it is lost.\n\n\
         The restored system gets {lv} at its size, EMPTY.{fstab}  Everything else is restored as before.\n\n\
         Let {lv} come back empty?"
    )
}
/// A LUKS2 volume whose header metadata the backup couldn't read
/// (holt-json.md's `luks_unread`, the user's decision, 2026-12-22): made
/// with cryptsetup's defaults only on an explicit yes, No the default.
pub const LUKS_UNREAD_TODO: &str = "If cryptsetup's default encryption settings will do, let the restore use them.  Else restore another backup, made when that header could be read, or make a report.";
pub const BTN_LUKS_DEFAULTS: &str = "Use the defaults";
pub const LUKS_UNREAD_TITLE: &str = "Use the default encryption?";
pub const BTN_USE_DEFAULTS: &str = "Yes, use them";
pub fn luks_unread(dev: &str) -> String {
    format!(
        "{dev} is an encrypted volume (LUKS2), and the backup couldn't read how it was made: its cipher, key size, passphrase cost, tokens and options such as allow-discards aren't known.\n\n\
         If you go on, the restore makes {dev} with cryptsetup's defaults for them.  It is still encrypted, with the passphrase you give, and its files are restored as before.\n\n\
         Make {dev} with cryptsetup's defaults?"
    )
}
/// A filesystem whose files the backup doesn't have, or not all (`Lack`), its
/// only copy on a disk the restore wipes (holt-json.md's `only_copy`, audit
/// 2026-12-14 A27): erased and made anew without them only on an explicit
/// yes, No the default.
pub const BTN_ERASE_ONLY_COPY: &str = "It may be erased";
pub const ONLY_COPY_TODO: &str = "If you can do without what is on it, let the restore erase it and make it anew, empty.  Else stop here: mount it and back up again, or copy off what it holds.";
/// The same of several LVs, one problem for all.
pub const ONLY_COPY_LVS_TODO: &str = "If you can do without what is on them, let the restore erase them and make them anew: each is asked about on its own.  Else stop here: mount them and back up again, or copy off what they hold.";
/// The same where no backup of the system ever has them, mounted or not.
pub const ONLY_COPY_LVS_APART_TODO: &str = "If you can do without what is on them, let the restore erase them and make them anew: each is asked about on its own.  Else stop here: copy off what they hold, or back them up another way.";
/// The same for each LACK (WAY: `only_copy_keep`'s).
pub fn only_copy_todo(lack: Lack, way: Option<&str>) -> String {
    let go_on = match lack {
        Lack::Unmounted => return ONLY_COPY_TODO.to_string(),
        Lack::Hidden => "If you can do without what is on it, let the restore erase it and make it anew without its files.",
        Lack::UnmountedApart | Lack::OwnTree | Lack::Fuse => "If you can do without what is on it, let the restore erase it and make it anew, empty.",
        Lack::HiddenPart | Lack::Part | Lack::Unknown => "If you can do without the files the backup doesn't have, let the restore erase it and make it anew without them.",
    };
    format!("{go_on}  Else stop here: {}.", only_copy_keep(lack, way))
}
/// How to keep the files of one: WAY, what bko-holt says to do for the next
/// backup to have them, only where it was hidden or mounted in part: no backup ever has them
/// where it isn't the system's own.
fn only_copy_keep(lack: Lack, way: Option<&str>) -> String {
    match way.filter(|_| matches!(lack, Lack::Hidden | Lack::HiddenPart | Lack::Part)) {
        Some(w) => format!("{w}, then back up again, or copy off what it holds"),
        None => "copy off what it holds, or back it up another way".to_string(),
    }
}
pub const ONLY_COPY_TITLE: &str = "Erase its only copy?";
/// Where the backup has part of its files, or may have.
pub const ONLY_COPY_PART_TITLE: &str = "Erase what the backup lacks?";
pub fn only_copy_title(lack: Lack) -> &'static str {
    match lack {
        Lack::HiddenPart | Lack::Part | Lack::Fuse | Lack::Unknown => ONLY_COPY_PART_TITLE,
        _ => ONLY_COPY_TITLE,
    }
}
/// LACK: why the backup hasn't its files; DEV: the device; TY, MOUNT: its type
/// and fstab's mount point, when the plan names them; DISK: the disk it is on
/// now; WAY: `only_copy_keep`'s.
pub fn only_copy(lack: Lack, dev: &str, ty: Option<&str>, mount: Option<&str>, disk: Option<&str>, way: Option<&str>) -> String {
    let what = type_and_line(ty, mount);
    let on = disk.map(|d| format!(" on {d}")).unwrap_or_default();
    let why = match lack {
        Lack::Unmounted => {
            return format!(
                "{dev}{what} is{on} right now, and that is its only copy: it was mounted nowhere when the backup was made, so the backup has none of its files.\n\n\
                 If you go on, the restore erases {dev} and makes it anew, EMPTY.  Nothing can give its files back after that.  To keep them, say No, mount it and back up again, or copy off what it holds.\n\n\
                 Erase {dev} and restore it empty?"
            );
        }
        Lack::UnmountedApart => "and that is its only copy: it was mounted nowhere when the backup was made, so the backup has none of its files.".to_string(),
        Lack::Hidden => "and that is its only copy: when the backup was made, something else was mounted over it and hid it, so the backup has none of its files.".to_string(),
        Lack::HiddenPart => "and the backup has only part of its files: when it was made, something else was mounted over some of them and hid them.  This is the only copy of the files the backup doesn't have.".to_string(),
        Lack::Part => "and the backup has only part of its files: when it was made, only part of it was mounted.  This is the only copy of the files the backup doesn't have.".to_string(),
        Lack::OwnTree => format!("and that is its only copy: a backup of this system holds the system's own partitions only, and {dev} isn't one of them.  So the backup has none of its files, though it was mounted."),
        Lack::Fuse => "and this may be its only copy: when the backup was made, something was mounted by FUSE, and the backup doesn't say from which device.  So it isn't known whether the backup has its files.".to_string(),
        Lack::Unknown => "and the backup has none of its files, or not all of them.  This is the only copy of the files the backup doesn't have.".to_string(),
    };
    let (anew, end) = anew_as(lack);
    let anew = if lack == Lack::Fuse { "leaves its place EMPTY".to_string() } else { format!("makes it {anew}") };
    let too = kept_by_none(lack);
    // (With a way the first is what to do before a backup.)
    let keep = only_copy_keep(lack, way);
    let say_no = if keep.starts_with("copy off") { "say No and" } else { "say No," };
    format!(
        "{dev}{what} is{on} right now, {why}\n\n\
         If you go on, the restore erases {dev} and {anew}.  Nothing can give those files back after that.  To keep them, {say_no} {keep}{too}.\n\n\
         Erase {dev} and restore it {end}?"
    )
}
/// How the restore makes one with LACK, and how the question says it.
fn anew_as(lack: Lack) -> (&'static str, &'static str) {
    if lack.empties() { ("anew, EMPTY", "empty") } else { ("anew without them", "without them") }
}
/// That no backup ever has the files of one with LACK, after how to keep them.
fn kept_by_none(lack: Lack) -> &'static str {
    match lack {
        Lack::UnmountedApart => ": a new backup of this system wouldn't have them, mounted or not",
        Lack::OwnTree => ": a new backup of this system wouldn't have them either",
        _ => "",
    }
}
/// A filesystem's type and the mount point fstab lists it for, in brackets.
fn type_and_line(ty: Option<&str>, mount: Option<&str>) -> String {
    match (ty, mount) {
        (Some(t), Some(m)) => format!(" ({t}, listed in fstab for {m})"),
        (Some(t), None) => format!(" ({t})"),
        (None, Some(m)) => format!(" (listed in fstab for {m})"),
        (None, None) => String::new(),
    }
}
/// The fix and the question of an `only_copy` for a btrfs's seed device
/// (`seed_of`): the backup has the files, but not that btrfs's make-up; or, with
/// a LACK, not the files either (WAY: `only_copy_keep`'s).  SEVERAL: more than
/// one btrfs is built on it.
pub fn only_copy_seed_todo(lacks: bool, several: bool) -> String {
    let built = if several {
        "Several btrfs are built on this seed device, and the restore can't build them so again."
    } else {
        "Another btrfs is built on this seed device, and the restore can't build it so again."
    };
    let can = if lacks {
        "It can leave this one empty, but the backup doesn't have all the files."
    } else if several {
        "It can put all the files of each on the drive that was added for it, and leave this one empty."
    } else {
        "It can put all its files on the drive that was added, and leave this one empty."
    };
    format!("{built}  {can}")
}
pub const ONLY_COPY_SEED_TITLE: &str = "Leave the seed device empty?";
pub fn only_copy_seed(lack: Option<Lack>, several: bool, dev: &str, way: Option<&str>) -> String {
    let built = if several {
        "several btrfs are built on it, and the restore can't build those again"
    } else {
        "another btrfs is built on it, and the restore can't build that again"
    };
    if let Some(lack) = lack {
        let (why, of) = lacks(lack, dev);
        let keep = only_copy_keep(lack, way);
        let say_no = if keep.starts_with("copy off") { "say No and" } else { "say No," };
        return format!(
            "{dev} is a seed device: {built}.  {why}.  If you go on, {dev} comes back EMPTY, without its label.\n\n\
             On the old disk itself, the restore erases {dev}, and this may be {of}.  To keep them, {say_no} {keep}{}.\n\n\
             Go on, with {dev} left empty?",
            kept_by_none(lack)
        );
    }
    let (go, shows) = if several {
        ("all the files of each go to the drive that was added for it", "each of them")
    } else {
        ("all the files go to the drive that was added", "that btrfs")
    };
    format!(
        "{dev} is a seed device: {built}.  If you go on, {go}, which must have room for them, and {dev} comes back EMPTY, without its label.\n\n\
         The backup has the files as {shows} shows them.  What was changed or deleted there since is on {dev} alone: on the old disk itself, the restore erases it.\n\n\
         Go on, with {dev} left empty?"
    )
}
/// An accepted seed device whose files the backup has (Review's changes).
pub fn seed_comes_back_empty(dev: &str, several: bool) -> String {
    let to = if several { "drives that were added" } else { "drive that was added" };
    format!("{dev} comes back empty: its files go to the {to} to it.")
}
/// Why the backup hasn't the files of DEV, a sentence without its end, and what
/// this may be the only copy of.
fn lacks(lack: Lack, dev: &str) -> (String, &'static str) {
    let why = match lack {
        Lack::Unmounted | Lack::UnmountedApart => "It was mounted nowhere when the backup was made, so the backup has none of its files".to_string(),
        Lack::Hidden => "When the backup was made, something else was mounted over it and hid it, so the backup has none of its files".to_string(),
        Lack::HiddenPart => "When the backup was made, something else was mounted over some of its files and hid them, so the backup has only part of them".to_string(),
        Lack::Part => "When the backup was made, only part of it was mounted, so the backup has only part of its files".to_string(),
        Lack::OwnTree => format!("A backup of this system holds the system's own partitions only, and {dev} isn't one of them, so the backup has none of its files"),
        Lack::Fuse => "When the backup was made, something was mounted by FUSE, and the backup doesn't say from which device, so it isn't known whether the backup has its files".to_string(),
        Lack::Unknown => "The backup has none of its files, or not all of them".to_string(),
    };
    let of = if matches!(lack, Lack::HiddenPart | Lack::Part | Lack::Unknown) { "the only copy of those it doesn't have" } else { "their only copy" };
    (why, of)
}
/// `only_copy` where it can't be told whether what is there is the one the dump
/// found or an earlier restore's, or whether the backup has its files (its `undated`).
pub fn only_copy_undated(lack: Lack, dev: &str, ty: Option<&str>, mount: Option<&str>, disk: Option<&str>, way: Option<&str>) -> String {
    // (It is the one that the dump found: load makes nothing on another system's.)
    if lack == Lack::Fuse {
        return only_copy(lack, dev, ty, mount, disk, way);
    }
    let what = type_and_line(ty, mount);
    let on = disk.map(|d| format!(" on {d}")).unwrap_or_default();
    let (why, of) = lacks(lack, dev);
    let empty = if lack.empties() { ", empty" } else { "" };
    let (anew, end) = anew_as(lack);
    // (Unmounted: mounting it is how to see it, and to have it backed up.)
    let keep = match lack {
        Lack::Unmounted => String::new(),
        _ => format!("  To keep its files, {}{}.", only_copy_keep(lack, way), kept_by_none(lack)),
    };
    format!(
        "{dev}{what} is{on} right now.  It can't be told whether that is the old one, with its files, or one that an earlier restore made{empty}.  {why}: this may be {of}.\n\n\
         If you go on, the restore erases {dev} and makes it {anew}.  Nothing can give its files back after that.  To see what it holds, say No and mount it.{keep}\n\n\
         Erase {dev} and restore it {end}?"
    )
}
/// `only_copy` of an md array with partitions that nothing mounted (its
/// `partitions`): which the restore makes without them.
pub const MD_PARTITIONS_TODO: &str = "If you can do without what is on the partitions that the backup lacks, go on without them.  Else stop here: mount them and back up again, or copy off what they hold.";
/// The same where no backup of the system ever has them, mounted or not.
pub const MD_PARTITIONS_APART_TODO: &str = "If you can do without what is on the partitions that the backup lacks, go on without them.  Else stop here: copy off what they hold, or back them up another way.";
/// DEV: the array; PARTS: those partitions, MANY or one; DISK: the disk a member
/// is on now; UNREAD: why that can't be read; UNDATED: it may be one that a restore
/// made; APART: no backup of the system ever has them, mounted or not.
pub fn md_partitions(dev: &str, parts: &str, many: bool, disk: Option<&str>, unread: Option<&str>, undated: bool, apart: bool) -> String {
    let (its, was, them, their, hold) = if many { ("partitions", "were", "them", "their", "they hold") } else { ("partition", "was", "it", "its", "it holds") };
    let on = disk.unwrap_or("a disk this restore erases");
    let is = match unread {
        Some(why) => format!("It isn't known whether {dev} is still on {on}: {why}.  This may be {their} only copy."),
        None if undated => format!("{dev} is on {on} right now.  It can't be told whether that is the old one, or one that an earlier restore made.  This may be {their} only copy."),
        None => format!("{dev} is on {on} right now, and that is {their} only copy."),
    };
    let lacks = match (apart, many) {
        (false, _) => format!("{was} mounted nowhere when the backup was made"),
        (true, false) => "isn't the system's own, and the backup holds only what is".to_string(),
        (true, true) => "aren't the system's own, and the backup holds only what is".to_string(),
    };
    let keep = if apart {
        format!("copy off what {hold}, or back {them} up another way: a new backup of this system wouldn't have {them}, mounted or not")
    } else {
        format!("mount {them} and back up again, or copy off what {hold}")
    };
    format!(
        "{dev} is an md (software RAID) array.  Its {its} {parts} {lacks}, so the backup has none of the files on {them}.  {is}\n\n\
         If you go on, the restore makes {dev} anew without partitions, and may erase what was on {them}.  Nothing can give those files back after that.  To keep them, say No and {keep}.\n\n\
         Restore {dev} without {them}?"
    )
}
/// `only_copy` of an imported ZFS pool (its `datasets`): a volume of it, such as a
/// virtual machine's disk, or a dataset that nothing mounted or another mount hid,
/// which no backup has.  WAY: how the next backup has them; none for a volume.
pub fn pool_todo(way: Option<&str>) -> String {
    let keep = way.map_or_else(|| ", and".to_string(), |w| format!(": {w} and back up again, or"));
    format!("If you can do without what is in them, let the restore erase them.  Else stop here{keep} copy off what they hold.")
}
/// The problem of a pool with N of them, more than a problem's text has room for.
pub fn pool_problem_what(pool: Option<&str>, n: usize) -> String {
    let pool = pool.map_or_else(|| "a ZFS pool".to_string(), |p| format!("ZFS pool {p}"));
    format!("bko-holt found a problem with the plan, so the restore can't start: it would erase {n} parts of {pool} that aren't in the backup.  \"{BTN_ERASE_ONLY_COPY}\" names them, and asks.")
}
/// POOL: its name; SETS: their names, MANY or one, after all else, as they may be
/// hundreds; WAY: `pool_todo`'s; HIDDEN: another mount hid one of them; BESIDE: the
/// rescue stick that made the backup hadn't opened the pool; DISK: the disk that the pool is on now; UNREAD: why that can't be read; UNDATED: it may be
/// one that a restore made.
#[allow(clippy::too_many_arguments)]
pub fn pool_data(pool: Option<&str>, sets: &str, many: bool, way: Option<&str>, hidden: bool, beside: bool, disk: Option<&str>, unread: Option<&str>, undated: bool) -> String {
    let pool = pool.map_or_else(|| "a ZFS pool".to_string(), |p| format!("ZFS pool {p}"));
    let (them, their, hold) = if many { ("them", "their", "they hold") } else { ("it", "its", "it holds") };
    let on = disk.unwrap_or("a disk this restore erases");
    let is = match unread {
        Some(why) => format!("It isn't known whether the pool is still on {on}: {why}.  This may be {their} only copy."),
        None if undated => format!("The pool is on {on} right now.  It can't be told whether that is the old one, or one that an earlier restore made.  This may be {their} only copy."),
        None => format!("The pool is on {on} right now, and that is {their} only copy."),
    };
    let or_hidden = if hidden { ", or hidden by another mount," } else { "" };
    let shut = "the rescue stick that made the backup hadn't opened this pool";
    let lacks = match way {
        None if beside => format!("a backup has files, not volumes such as a virtual machine's disk, and {shut}"),
        Some(_) if beside => shut.to_string(),
        None => format!("a backup has files, not volumes such as a virtual machine's disk, nor a dataset that was mounted nowhere{}", or_hidden.trim_end_matches(',')),
        Some(_) => format!("{} mounted nowhere{or_hidden} when the backup was made", if many { "they were" } else { "it was" }),
    };
    let keep = way.map_or_else(String::new, |w| format!("{w} and back up again, or "));
    format!(
        "{} of {pool} {} not in the backup ({lacks}).  {is}\n\n\
         If you go on, the restore erases the pool and makes it anew with {them} EMPTY, and without its snapshots.  Nothing can give that back after that.  To keep what {hold}, say No and {keep}copy off what {hold}.\n\n\
         Restore {pool} without what {hold}?\n\n\
         Not in the backup: {sets}",
        if many { "Parts" } else { "A part" },
        if many { "are" } else { "is" }
    )
}
/// `only_copy` of what bko-holt knows by its name alone (`unrecognised`): BitLocker,
/// ReiserFS; or of a type that it doesn't restore (`left_empty`), NTFS or exFAT.  The
/// restore makes nothing in its place.
pub const UNMADE_CONTENT_TODO: &str = "If you can do without what is on it, let the restore erase it.  Else stop here: copy off what it holds, or back it up another way.";
/// LACK: why the backup hasn't it; DEV: the device; TY: that name; KNOWN: it is of such
/// a type; DISK, UNREAD, UNDATED: as `pool_data`'s.
pub fn unmade_content(lack: Lack, dev: &str, ty: Option<&str>, known: bool, disk: Option<&str>, unread: Option<&str>, undated: bool) -> String {
    let (ty, it) = (ty.map(|t| format!(" ({t})")).unwrap_or_default(), "what is on it");
    let on = disk.unwrap_or("a disk this restore erases");
    let is = match unread {
        Some(why) => format!("It isn't known whether {it} is still on {on}: {why}.  This may be its only copy."),
        None if undated && known => format!("Something like that is on {on} right now, and this may be its only copy."),
        None if undated => format!("Something that bko-holt doesn't recognise is on {on} right now, and this may be its only copy."),
        None => format!("It is on {on} right now, and that is its only copy."),
    };
    let why = match lack {
        Lack::Unmounted | Lack::UnmountedApart => ", and nothing had it mounted or open when the backup was made, so the backup has nothing of it".to_string(),
        _ => format!(".  {}", lacks(lack, dev).0),
    };
    let held = if known { "is a filesystem that BackOtter doesn't restore" } else { "held something that bko-holt doesn't recognise" };
    format!(
        "{dev}{ty} {held}{why}.  {is}\n\n\
         If you go on, the restore erases it and puts nothing of it back.  Nothing can give it back after that.  To keep it, say No and copy off what it holds, or back it up another way.\n\n\
         Erase {it}?"
    )
}
/// The same for DISK here, which isn't blank and may hold THINGS, what
/// bko-backup left out: everything on it is erased, only on an explicit yes.
pub const LEFT_OUT_TODO: &str = "If you can do without what is on that disk, let the restore erase it.  Else stop here, and copy off what it holds.";
pub const LEFT_OUT_TITLE: &str = "Erase this disk?";
pub fn left_out(things: &str, disk: &str) -> String {
    format!(
        "These aren't in the backup, as bko-backup left them out: {things}.\n\n\
         Everything on {disk} will be erased.  Nothing can give it back after that.  To keep something on it, say No and copy it off first.\n\n\
         Go on?"
    )
}
/// What isn't in the backup and may be on a disk that can't be read
/// (`only_copy`'s and `zfs_stale_pool`'s `unread`, the user's decision,
/// 2026-12-22): erased only on an explicit yes, No the default.
pub const UNREAD_TITLE: &str = "Erase what can't be read?";
pub const UNREAD_TODO: &str = "If you can do without what may still be on it, let the restore erase it.  Else stop here: copy off what can still be read of that disk, or restore onto another disk.";
/// LACK, DEV, TY, MOUNT and DISK as for `only_copy`; WHY: what can't be read;
/// POOL: the old ZFS pool that was on it (`old_pool`), if that is what.
pub fn unread(lack: Lack, dev: &str, ty: Option<&str>, mount: Option<&str>, disk: Option<&str>, why: &str, pool: Option<&str>) -> String {
    let what = type_and_line(ty, mount);
    let on = disk.unwrap_or("a disk this restore erases");
    let (held, lost, of, ask) = match pool {
        Some(p) => (
            format!("{p} of {dev}"),
            "It wasn't imported when the backup was made, so the backup has none of its data".to_string(),
            "the only copy",
            format!("Erase that disk, and {p} with it?"),
        ),
        None => {
            let (lost, of) = lacks(lack, dev);
            let of = if of == "their only copy" { "the only copy" } else { of };
            (format!("{dev}{what}"), lost, of, format!("Erase that disk, and restore {dev} {}?", anew_as(lack).1))
        }
    };
    format!(
        "It isn't known whether {held} is still on {on}: {why}.  {lost}: this may be {of}.\n\n\
         If you go on, the restore erases that disk.  Nothing can give back what was on it after that.  To keep it, say No, then copy off what can still be read of the disk, or restore onto another one.\n\n\
         {ask}"
    )
}
/// An old ZFS pool's name and GUID, as `unread` says them.
pub fn old_pool(pool: Option<&str>, guid: Option<&str>) -> String {
    let named = pool.map(|p| format!(" {p}")).unwrap_or_default();
    let id = guid.map(|g| format!(" (GUID {g})")).unwrap_or_default();
    format!("the old ZFS pool{named}{id}")
}
pub const BTN_ERASE_IT: &str = "Yes, erase it";
/// A filesystem bko-holt recognises nothing on that the system mounts
/// (holt-json.md's `fs_unrecognised`, audit 2026-12-14 A18): left empty
/// and unmounted only on an explicit yes, No the default.
pub const FS_UNRECOGNISED_TODO: &str = "If you can do without what is on it, let it come back empty.  Else move its files to a filesystem bko-holt can make and back up again, or make a report.";
pub const FS_UNRECOGNISED_TITLE: &str = "Come back empty?";
/// DEV: the device; TY, MOUNT: its type and mount point, when the plan
/// names them; FSTAB: the restored fstab still names it.
pub fn fs_unrecognised(dev: &str, ty: Option<&str>, mount: Option<&str>, fstab: bool) -> String {
    let what = match (ty, mount) {
        (Some(t), Some(m)) => format!(" ({t}, mounted at {m})"),
        (Some(t), None) => format!(" ({t})"),
        (None, Some(m)) => format!(" (mounted at {m})"),
        (None, None) => String::new(),
    };
    let under = mount.map_or_else(|| "under it".to_string(), |m| format!("under {m}"));
    let fstab = if fstab {
        "  The restored system's fstab still names it: make its filesystem, or take that line out, before you start the restored system."
    } else {
        ""
    };
    format!(
        "{dev}{what} holds something bko-holt doesn't recognise, so none of its files are in the backup.  Nothing can give them back from there.\n\n\
         If you go on, {dev} comes back EMPTY and is not mounted: what it holds now is erased if its disk is restored here, and what the backup has {under} is restored into the filesystem above it.{fstab}\n\n\
         Let {dev} come back empty?"
    )
}
/// An exported ZFS pool with the imported pool's name but another GUID,
/// that no backup has, on a disk the restore wipes (holt-json.md's
/// `zfs_stale_pool`, audit 2026-12-14 list A, entry 6; A14): erased only on
/// an explicit yes, No the default.
pub const ZFS_STALE_POOL_TODO: &str = "If the old pool holds nothing you need (an old install's leftover, say), let the restore erase it.  Else stop here: import it under another name and back up again, or restore onto another disk.";
pub const ZFS_STALE_POOL_TITLE: &str = "Erase an old pool?";
/// DEV: the device; POOL: the pool's name (the restored pool's too); GUID
/// and LIVE: the old pool's GUID and the backed-up pool's, when the plan
/// names them; DISK: the disk it is on now; WITHIN: for a pool on LUKS or
/// md, what it is in (`stale_pool_container`'s words).
pub fn zfs_stale_pool(dev: &str, pool: Option<&str>, guid: Option<&str>, live: Option<&str>, disk: Option<&str>, within: Option<&str>) -> String {
    let on = match (within, disk) {
        (Some(w), Some(d)) => format!(", in {w}, on {d} right now,"),
        (Some(w), None) => format!(", in {w},"),
        (None, Some(d)) => format!(", on {d} right now,"),
        (None, None) => String::new(),
    };
    let named = pool.map(|p| format!(" named {p}")).unwrap_or_default();
    let id = guid.map(|g| format!(" (GUID {g})")).unwrap_or_default();
    let the = pool.map_or_else(|| "the pool".to_string(), |p| format!("the {p}"));
    let live = live.map(|g| format!(" (GUID {g})")).unwrap_or_default();
    let erase = pool.map_or_else(|| format!("the old pool on {dev}"), |p| format!("the old pool {p} on {dev}"));
    format!(
        "{dev}{on} holds an old ZFS pool{named}{id}.  It is not {the} that the backup has{live}: it wasn't imported when the backup was made, so the backup has none of its data.\n\n\
         If you go on, the restore erases it.  Nothing can give its data back after that.  To keep it, say No, then import it under another name and back up again, or restore onto another disk.\n\n\
         Erase {erase}?"
    )
}
/// A ZFS pool that wasn't imported when the backup was made, so that the
/// backup has none of it (holt-json.md's `zfs_not_imported`, QA 2):
/// restored without only on an explicit yes, No the default.
pub const ZFS_NOT_IMPORTED_TODO: &str = "If you can do without that pool (it was left out of the backup on purpose, say), let it come back empty.  Else stop here: import it and back up again.";
pub const ZFS_NOT_IMPORTED_TITLE: &str = "Restore without a pool?";
/// DEV: one of its devices; POOL and GUID: its name and GUID, when the plan
/// names them.
pub fn zfs_not_imported(dev: &str, pool: Option<&str>, guid: Option<&str>) -> String {
    let named = pool.map(|p| format!(" {p}")).unwrap_or_default();
    let id = guid.map(|g| format!(" (GUID {g})")).unwrap_or_default();
    format!(
        "The ZFS pool{named}{id} on {dev} wasn't imported when the backup was made, so the backup has none of its data.  Nothing can give it back from there.\n\n\
         If you go on, {dev} and anything else that pool is on come back EMPTY, and what they hold now is erased if their disks are restored here.  To keep it, say No, then import the pool and back up again.\n\n\
         Restore without the pool{named}?"
    )
}
/// A boot area the backup has no copy of (holt-json.md's
/// `boot_area_missing`, the user's decision, 2026-12-22): restored without
/// it only on an explicit yes, No the default.
pub const BOOT_AREA_TODO: &str = "If you can, back up the old machine again first: a second try may read it.  Or restore another backup.  Or let the restore go on without it.";
pub const BOOT_AREA_TOO_BIG_TODO: &str = "To keep its files, copy them off the old machine first (or, on FreeBSD, mount it and back up again).  Or let the restore go on without it.";
pub const BTN_WITHOUT_BOOT_AREA: &str = "Go on without it";
pub const BOOT_AREA_TITLE: &str = "Restore without it?";
pub const BTN_YES_GO_ON: &str = "Yes, go on";
/// DEV: the partition, or the old disk for boot code in none; WHAT: `esp`,
/// `boot_code`, or the code at the disk's start; TOO_BIG: it was too big to
/// keep, else it couldn't be read; BOOTS: `yes`, `no` or not known; LOADER:
/// the restore puts the system's own boot loader there; AGAIN: what to do
/// once it is done, in bko-holt's words.
pub fn boot_area(dev: &str, what: &str, too_big: bool, boots: &str, loader: bool, again: Option<&str>) -> String {
    let why = if too_big { "it was too big to keep" } else { "it couldn't be read when the backup was made" };
    let (is, on) = match what {
        "esp" => (
            format!("{dev} is an EFI system partition: its files start a system by UEFI.  It was mounted nowhere, so they aren't in the backup, and {why}."),
            if loader { format!("the restore makes {dev} anew with this system's own boot loader.  Any other files it had are lost") } else { format!("{dev} comes back EMPTY") },
        ),
        "boot_code" => (format!("{dev} is a boot partition: its code starts the system by BIOS.  The backup has no copy of it: {why}."), "the restore writes no boot code there".to_string()),
        _ => (format!("The start of the old disk {dev} has boot code, which starts the system by BIOS.  The backup has no copy of it: {why}."), "the restore writes no boot code there".to_string()),
    };
    let starts = match (loader, boots) {
        (true, _) => "",
        (_, "yes") => "  The old machine started without it.",
        (_, "no") => "  Nothing else starts this system: THE RESTORED DISK WILL NOT START.",
        _ => "  The restored system MAY NOT START until its boot loader is put back.",
    };
    let again = again.map(|a| format!("\n\nAfter the restore, {a}.")).unwrap_or_default();
    format!("{is}\n\nIf you go on, {on}.{starts}  Everything else is restored as before.{again}\n\nRestore without it?")
}
/// Done's, for the boot areas restored without (`boot_area`'s AGAIN).
pub const BOOT_AREAS_AGAIN: &str = "Not in the backup, so still to do:";
pub fn boot_area_again(dev: &str, again: &str) -> String {
    format!("  - {dev}: {again}.")
}
/// ... where they don't fit Done's box: the first's DEV, how many MORE, and
/// the button that shows them.
pub fn boot_areas_short(dev: &str, more: usize) -> String {
    let and = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{BOOT_AREAS_AGAIN} {dev}{and} (see < {BTN_TO_DO} >).")
}
pub const BTN_TO_DO: &str = "To do";
pub const TO_DO_TITLE: &str = "Still to do";
/// A stale pool's container (`zfs_stale_pool`'s `container`, for a pool on
/// LUKS or md: review-today P-5), as `zfs_stale_pool` says it: TYPE, the
/// probe's name; AT, the target's device that holds it now.
pub fn stale_pool_container(ty: &str, at: Option<&str>) -> String {
    let what = match ty {
        "crypto_LUKS" => "a LUKS container",
        "linux_raid_member" => "an md (software RAID) array",
        _ => "a container",
    };
    match at {
        Some(a) => format!("{what} on {a}"),
        None => what.to_string(),
    }
}
pub const BTN_DONT: &str = "No";
pub const BTN_TO_DISKS: &str = "Go back and change it";
/// An old disk that holds none of the backup (plan.rs `NOT_IN_BACKUP`,
/// audit 2026-12-14 A6): left out only on an explicit yes, No the default.
pub const LEAVE_OUT_TITLE: &str = "Leave a disk out?";
/// DISKS: each old disk, `old_disk_named`'s; OS: the system, as bko-holt
/// names it; IMAGES: the volumes on them that the backup has images of, when
/// it has any.
pub fn leave_out(os: Option<&str>, disks: &[String], images: Option<&[String]>) -> String {
    let sys = os.map_or_else(|| "this system".to_string(), |o| format!("this {o} system"));
    if let Some(images) = images {
        return leave_out_images(&sys, disks, images);
    }
    let (list, holds, it, goes, its) = match disks {
        [one] => (one.clone(), "holds", "it", "the disk it goes to", "its"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "hold", "them", "the disks they go to", "their"),
        [] => ("An old disk".to_string(), "holds", "it", "the disk it goes to", "its"),
    };
    format!(
        "The backup of {sys} holds only what is on the system's own partitions.  {list} {holds} none of them: nothing on {it} is in the backup, so restoring {it} would erase {goes} and leave {that} empty.\n\n\
         Leave {it} out, and {it} get{s} no disk here: nothing is erased or written for {it}, and the restored system comes back without {its} files.  An old disk that is in this computer is not touched.\n\n\
         Leave {it} out of the restore?",
        s = if disks.len() > 1 { "" } else { "s" },
        that = if disks.len() > 1 { "them" } else { "it" }
    )
}
/// `leave_out`'s where the backup has images of volumes on DISKS.
fn leave_out_images(sys: &str, disks: &[String], images: &[String]) -> String {
    let (list, that, goes, it, gets, its) = match disks {
        [rest @ .., last] if !rest.is_empty() => (format!("{} and {last}", rest.join(", ")), "those disks", "the disks they go to", "them", "they get", "their"),
        _ => (disks.first().map_or("an old disk", String::as_str).to_string(), "that disk", "the disk it goes to", "it", "it gets", "its"),
    };
    let (image, many) = images_of(images);
    let (those, stay) = if many { ("those images", "stay") } else { ("that image", "stays") };
    format!(
        "The backup of {sys} holds what is on the system's own partitions.  Of {list} it has only {image}, and none of {its} files, so restoring {that} would erase {goes} and write nothing back but {those}.\n\n\
         Leave {it} out, and {gets} no disk here: nothing is erased or written for {it}, so not {those} either, which {stay} in the backup.  The restored system comes back without {its} files.  An old disk that is in this computer is not touched.\n\n\
         Leave {it} out of the restore?"
    )
}
/// The images of VOLUMES, within a sentence, and whether they are several.
/// (None named: the plan says that there are some, but not of what.)
fn images_of(volumes: &[String]) -> (String, bool) {
    match volumes {
        [] => ("images of volumes".to_string(), true),
        [one] => (format!("the image of the volume {one}"), false),
        [rest @ .., last] => (format!("the images of the volumes {} and {last}", rest.join(", ")), true),
    }
}
/// `Old disk 2 (WDC WD20EFRX-68EUZN0, 2.00 TB, /srv)`.
pub fn old_disk_named(n: usize, name: &str, size: &str, role: &str) -> String {
    format!("Old disk {n} ({name}, {size}, {role})")
}
pub const BTN_LEAVE_OUT: &str = "Yes, leave out";
/// Review's problem: the fix that asks.
pub const BTN_TO_LEAVE_OUT: &str = "Leave the disk out";
pub const LEAVE_OUT_TODO: &str = "If the restored system can do without what is on that disk, leave it out: nothing is erased or written for it.  Else go back, or make a report.";
pub const LEAVE_OUT_IMAGES_TODO: &str = "If the restored system can do without what is on that disk, leave it out: nothing is erased or written for it.  What the backup has an image of isn't written either, and stays in the backup.  Else go back, or make a report.";
/// After an only copy's own, where its old disk may be left out instead.
pub const OR_LEAVE_OUT_TODO: &str = "Or leave the old disk out: nothing is erased or written for it.  What the backup has an image of on it isn't written either, and stays in the backup.";
/// Disks' row for an old disk left out, and plain mode's line.
pub const LEFT_OUT_ROW: &str = "left out: nothing is erased or written for it";
pub const PLAIN_LEFT_OUT: &str = "It is left out: nothing is erased or written for it.";
/// Review's "Changes:" line for it (IMAGES: `leave_out`'s).
pub fn left_out_change(disk: &str, images: Option<&[String]>) -> String {
    match images.map(images_of) {
        None => format!("{disk} is left out: its files aren't in the backup."),
        Some((image, many)) => format!("{disk} is left out: its files aren't in the backup, and {image} {} written.", if many { "aren't" } else { "isn't" }),
    }
}
/// TEXT, a clause of bko-holt's, as a sentence.
pub fn sentence(text: &str) -> String {
    let mut all = text.trim_end_matches('.').chars();
    match all.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), all.as_str()),
        None => String::new(),
    }
}
/// A volume group that LVM can't make or activate again (plan.rs `VgWay`;
/// the user, 2027-01-01): left out only on an explicit yes, No the default.
pub const LEAVE_OUT_VG_TITLE: &str = "Leave a volume group out?";
/// SAYS: why LVM can't, a sentence; NEEDED: `vg_needed`'s, of another with its
/// name; MISSING: each thing that isn't there without it, a clause; MANY: of
/// several groups.
pub fn leave_out_vg(says: &str, needed: &[String], missing: &[String], many: bool) -> String {
    let (it, that) = if many { ("them", "those groups") } else { ("it", "that group") };
    let needed: String = needed.iter().map(|n| format!("  {n}")).collect();
    let missing: String = missing.iter().map(|m| format!("\n- {m}")).collect();
    format!(
        "{says}{needed}  So the restore can't go on with {that}.\n\n\
         Everything else can be restored.  Without {that}:{missing}\n\n\
         If you still have the old system, answer No, put {that} right there and back up again.  With No, nothing is written here.\n\n\
         Leave {it} out of the restore?"
    )
}
/// Of two volume groups with one name.
pub const WHICH_VG_TITLE: &str = "Which volume group?";
pub const WHICH_VG: &str = "Everything else can be restored if one is left out.  Which one?  You are asked once more before it is.";
pub fn vg_row(on: &str, uuid: &str) -> String {
    format!("Leave out the one on {on}\n  UUID {uuid}")
}
pub fn vg_row_mounts(mounts: &[String]) -> String {
    match mounts {
        [] => "  nothing of it was mounted".to_string(),
        all => format!("  mounted at {}", all.join(", ")),
    }
}
/// Another group with its name, on ON, that can't be left out.
pub fn vg_needed(on: &str, why: &str) -> String {
    format!("The one on {on} can't be left out: {why}.")
}
/// Review's problem: the fix that asks, and what to do.
pub const BTN_TO_LEAVE_OUT_VG: &str = "Leave the group out";
pub const LEAVE_OUT_VG_TODO: &str = "If you still have the old system, put the volume group right there, then back up again.  If not, leave the group out: everything else is restored, and nothing of the group.  Else go back, or make a report.";
pub const VG_NEEDED_TODO: &str = "The restored system needs that volume group, so it can't be left out.  Put it right on the old system, then back up again.  Else go back, or make a report.";
/// A volume group left out, and then back in (Disks' line about it).
pub fn vg_back_in(name: &str) -> String {
    format!("Volume group {name} can be made after all: not left out.")
}
/// A volume group left out is on a disk that this restore erases.
pub const VG_ONLY_COPY_TODO: &str = "If you need what is in that volume group, stop here: copy it off, or restore onto another disk.  If not, let the restore erase it.";
/// VG, left out, is on DEV; VOLUMES: those of it that the backup has nothing of;
/// WHY: the disk can't be read, so it isn't known whether it is still there.
pub fn vg_only_copy(dev: &str, vg: &str, volumes: &str, disk: Option<&str>, why: Option<&str>) -> String {
    let on = disk.unwrap_or("a disk this restore erases");
    let there = match why {
        Some(why) => format!("It isn't known whether volume group {vg}, which you leave out, is still on {on}: {why}."),
        None => format!("Volume group {vg}, which you leave out, is now on {on}."),
    };
    format!(
        "{there}  The backup has nothing of {volumes}, so this may be the only copy.\n\n\
         The restore erases it: {dev} is made and left blank, and what the group holds is lost.\n\n\
         Erase it?"
    )
}
/// Done's words before what is missing with a volume group left out.
pub const VGS_MISSING: &str = "You left out a volume group:";
/// The same where it is too long for the screen.
pub fn vgs_missing_short(name: &str, more: usize) -> String {
    let and = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("You left volume group {name}{and} out, so its volumes aren't there (see < {BTN_MISSING} >).")
}
pub const BTN_MISSING: &str = "Missing";
pub const MISSING_TITLE: &str = "What is missing";
/// A disk `--only-disk` leaves alone that the plan would still touch
/// (plan.rs, `BYSTANDER_CODES`; approved 2026-12-09 by the user).
pub const BYSTANDER_TITLE: &str = "a disk left alone is in the way";
pub const A_DISK_LEFT_ALONE: &str = "a disk this restore leaves alone";
pub fn bystander_what(disk: &str, text: &str) -> String {
    format!("The restore would still touch {disk}, which it leaves alone.  bko-holt says: {text}")
}
pub const BYSTANDER_WHY: &str = "The restore writes only the disks you confirmed; every other disk attached is left alone, so bko-holt stops rather than touch one.";
pub const BYSTANDER_TODO: &str = "Disconnect that disk, then Try again.  Or go back and choose other disks.";
pub const BYSTANDER_NEEDED_TODO: &str = "That disk holds the backup or this stick, so it stays connected: from Shell, stop or close what on it the restore would touch (an md array, an LVM volume group or a LUKS mapping the backup's layout also names), then Try again.  Or go back and choose other disks.";
pub const COMMANDS_TITLE: &str = "Every command, in order";
/// Commands on a Go on that opens first (holt-json.md's open question 38):
/// open's own heading, as the plan's text heads a stage.
pub const OPEN_HEAD: &str = "# ---- open: Go on runs it first (bko-holt load --only open) ----";
pub const OPEN_NOTHING: &str = "# nothing to open";
pub const OPEN_UNLISTED: &str = "# Go on opens the disks first (bko-holt load --only open), but\n# this stick's bko-holt doesn't list those commands in its plan.";
pub const OPEN_THEN: &str = "# ---- then the plan: Go on runs only the stages not done yet ----";
pub fn open_check(dev: &str) -> String {
    format!("# check: {dev}, read back before it is opened")
}
pub fn open_stdin(n: u64) -> String {
    format!("# (with {n} bytes on its standard input)")
}
pub const ADVANCED_FS_TITLE: &str = "Advanced: restore onto another filesystem";
pub const ADVANCED_FS_TEXT: &str = "A filesystem can be made as ext4, XFS or btrfs instead.  Files, owners and permissions stay the same; fstab and the boot setup follow.";
pub const ADVANCED_FS_AFTER: &str = "Changing a filesystem clears the serials typed on Review, since what will be written has changed.";
pub const AS_IT_WAS: &str = "as it was";
pub const CHANGED: &str = "changed";
pub const CANT_CHANGE: &str = "can't change: see below";
pub const BTN_UNDO_ALL: &str = "Undo all";

// ---- 9. Restore ----
pub fn restoring_title(name: &str) -> String {
    format!("Restoring {name}")
}
pub fn dry_title(name: &str) -> String {
    format!("What restoring {name} would do")
}
pub const RESTORE_AFTER: &str = "Leave the computer on, with the stick and the network cable in, until this says Done.  You can walk away.";
/// The archiver runs read-only since open question 5: it reads the backup.
pub const DRY_AFTER: &str = "Nothing is written: commands are shown, and the backup is only read.";
pub fn restoring_plain(name: &str) -> String {
    format!("Restoring {name}.  Leave the computer on, with the stick and the network cable in, until this says Done.")
}
pub fn dry_plain(name: &str) -> String {
    format!("Showing what restoring {name} would do.  Nothing is written: commands are shown, and the backup is only read.")
}
pub const RESTORE_KEYS: &str = "l: log | Tab: to Cancel | Enter on Cancel: stop (asks first) | Esc: nothing";
pub const BTN_CANCEL: &str = "Cancel";
pub const BTN_STOP_PLAIN: &str = "stop (it asks first)";
pub const BTN_LOG: &str = "see the log";
pub const NOW_STARTING: &str = "Now: starting bko-holt.";
pub const NOW_STOPPING: &str = "Now: stopping, once the command running ends.";
pub const NOW_BETWEEN: &str = "Now: between stages.";
/// Between two runs of a restore another bko-rescue, pid PID, runs.
pub fn now_next(pid: u32) -> String {
    format!("Now: waiting for the next step.  The bko-rescue that runs this restore starts it, and may be waiting for you there (pid {pid}).  {}", end_it(pid))
}
pub fn now(what: &str) -> String {
    format!("Now: {what}.")
}
pub fn now_unreadable(why: &str) -> String {
    format!("Now: bko-holt's events can't be read ({why}), so nothing more is shown; waiting for it to end.")
}
pub const NOTHING_TO_DO: &str = "nothing to do";
pub const FAILED_WORD: &str = "FAILED";
pub const STOPPED_WORD: &str = "stopped";
pub fn running_for(d: &str) -> String {
    format!("running for {d}")
}
pub fn would_run(n: usize) -> String {
    format!("would run {n} command{}", if n == 1 { "" } else { "s" })
}
pub fn done_in(label: &str, d: &str) -> String {
    format!("{label}: done in {d}")
}
pub fn plain_started(label: &str) -> String {
    format!("{label}: started")
}
pub fn minutes_left(n: u64) -> String {
    format!("about {n} min left")
}
pub const LESS_THAN_A_MINUTE: &str = "less than a minute left";
pub const STOP_TITLE: &str = "Stop the restore?";
/// What `stop_text` says of the disks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erase {
    /// The erase that Review confirmed hasn't begun.  The restore goes on
    /// while the question is open, so it says when that was.  An earlier
    /// restore may have erased the disks.
    NotYet,
    /// Its partition stage has begun, and not ended.
    Begun,
    /// The same, or not yet, and Shell was opened since Review.
    Asked,
    /// It is over, or none was confirmed.
    Over,
}
pub fn stop_text(name: &str, copying: bool, erase: Erase) -> String {
    let first = if copying {
        "Your files are being copied back.  Stop interrupts the copy now; at any other step, the command running is let finish first."
    } else {
        "Stop lets the command running now finish, then stops.  The copy of your files, if it is running, is interrupted at once."
    };
    let then = match erase {
        Erase::Over => None,
        Erase::NotYet => Some("When this question opened, this attempt had not erased the disks yet.  On the next screen, Try again starts again and erases them."),
        Erase::Begun => Some("The disks may be erased by then.  On the next screen, Try again starts again and erases them."),
        Erase::Asked => Some("The disks may be erased by then.  On the next screen, Try again asks you to confirm the disks again."),
    };
    if let Some(then) = then {
        return format!("{first}\n\n{then}\n\n{BACKUP_SAFE}");
    }
    format!("{first}\n\nThe disks are then half written: {name} won't start from them.  The next screen can go on from where it stopped while this computer stays on; after a restart, the restore may have to start again from the beginning.\n\n{BACKUP_SAFE}")
}
/// The same while the other snapshots are made.
pub const STOP_SNAPSHOTS: &str = "The system itself is complete: only its other snapshots are still being made.  Stop interrupts the one being made now.  The next screen can go on from there, and so can Go on after a restart from this stick.";
pub const DRY_STOP_TITLE: &str = "Stop the dry run?";
pub const DRY_STOP_TEXT: &str = "Nothing has been written, and nothing will be: stopping only ends the list of commands early.";
pub const BTN_KEEP_GOING: &str = "Keep going";
pub const BTN_STOP: &str = "Stop";
pub const STOP_KEYS: &str = "Tab: buttons | Enter: press | Esc: keep going";
pub const STOP_FAILED_TITLE: &str = "The restore couldn't be asked to stop";
pub fn stop_failed(why: &str) -> String {
    format!("{why}\n\nIt goes on, and this screen follows it.  The shell can stop it by hand: SIGTERM to the pid in /run/bko-holt/load.lock.")
}
pub const STOP_NO_PID: &str = "bko-holt hasn't said its pid yet.";
pub const STOP_NO_LOCK: &str = "bko-holt's lock (load.lock) can't be read, so which process is load can't be checked.";
pub const STOP_LOCK_OTHER: &str = "bko-holt's lock names another process than the one this screen follows.";
pub const STOP_NOT_SENT: &str = "The signal couldn't be sent: the process may have ended just now.";
pub const LOG_TITLE: &str = "The log, its last lines";
pub const DRY_LOG_TITLE: &str = "The commands that would run";
pub const LOG_NONE: &str = "bko-holt hasn't written a log yet.";

// ---- 10a. Done ----
pub fn done_title(name: &str) -> String {
    format!("{name} is restored")
}
pub fn done_title_missing(name: &str) -> String {
    format!("{name} is restored, but not all its snapshots")
}
/// Done where N btrfs snapshots aren't there, or aren't all they were; what each
/// lacks is among the warnings.  WIPED: the passwords are.  LATER: they can be
/// made after a restart too (bko-holt's stage `snapshots`).
pub fn snapshots_missing(n: usize, wiped: bool, later: bool) -> String {
    let (were, them) = if n == 1 { ("A btrfs snapshot wasn't".to_string(), "it") } else { (format!("{n} btrfs snapshots weren't"), "them") };
    let ask = if wiped { ", and asks for the backup's password again" } else { "" };
    let (before, or) = if later { ("", format!("  Or restart first: Go on, from this stick, restores {them} later.")) } else { (", before a restart,", String::new()) };
    format!("The system itself is complete.  {were} restored completely, but the backup still has {them}: Try again{before} restores {them}{ask}.{or}")
}
/// After the warnings, where one of them names what is left of a snapshot
/// (bko-holt's own words, load/late.rs).
pub const SNAPSHOT_KEPT: &str = "A name that starts with .bko-holt-unfinished is in the top level of the btrfs: if the system doesn't show that, mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.";
/// Try again for those, which bko-holt's status can't go on to: WHY.
pub fn snapshots_no_go(why: &str) -> String {
    format!("Those snapshots can't be restored in this session: {why}.  The system itself is complete, and the backup still has them.")
}
pub fn dry_done_title(name: &str) -> String {
    format!("The dry run of {name} is done")
}
pub fn in_time(d: &str) -> String {
    format!("in {d}")
}
pub const DONE_PASSPHRASE: &str = "At the next start, type the passphrase you chose for the disks.";
pub const AFTER_FIRST: &str = "After the first start:";
pub fn token_tpm2(container: &str) -> String {
    format!("  - To have {container} unlock by itself again (TPM2), run as root:\n      systemd-cryptenroll --tpm2-device=auto DEVICE\n    DEVICE is {container}'s, as cryptsetup status {container} names it.  Until you do, the computer asks for the passphrase at each start.")
}
pub fn token_fido2(container: &str) -> String {
    format!("  - To unlock {container} with your security key again (FIDO2), run as root:\n      systemd-cryptenroll --fido2-device=auto DEVICE\n    DEVICE is {container}'s, as cryptsetup status {container} names it.")
}
pub fn token_other(container: &str, kind: &str) -> String {
    format!("  - {container}'s {kind} token wasn't restored: enrol it again.")
}
pub fn reformat_after(mount: &str, to: &str, was: &str) -> String {
    format!("  - {mount} is {to} now: check anything that relied on {was} there.")
}
pub fn log_on_stick(name: &str) -> String {
    format!("The log is on the stick, in {name}'s folder.")
}
pub fn log_on_stick_at(name: &str, dir: &str, file: &str) -> String {
    format!("The log is on the stick, in {name}'s folder:\n  {dir}/\n    {file}")
}
/// When the new restore log's stamp isn't later than every other log in
/// the machine's folder (holt-json.md's open question 26): NEW and LATEST
/// in UTC, as `YYYY-MM-DD HH:MM:SS`.  After `log_on_stick`, in place of
/// the path (a default taken: both together fit Failure's box only when
/// the error is short).  A log of the same second says so.  Only a log
/// stamped in the future stops the removal for good, so that is the one
/// to copy off.
pub fn logs_clock(new: &str, latest: &str) -> String {
    let when = if new == latest { "the same second as this one".to_string() } else { format!("later than this one ({new} UTC)") };
    format!("A clock looks wrong: another log there is stamped {latest} UTC, {when}, so none was removed.  If that time is still to come, copy that log off.")
}
/// `logs_clock` in short, after `log_on_stick`, when an end screen's box
/// has no room for its rows (the restore's last line must show).
pub const LOGS_CLOCK_SHORT: &str = "A clock looks wrong, so no old log was removed.";
pub fn log_in_ram(path: &str, why: &str) -> String {
    format!("The log couldn't be saved on the stick ({why}).  It is at\n  {path}\nin this computer's memory only: it's lost when the computer is turned off.")
}
/// `log_in_ram` in short, when an end screen's box has no room for its
/// rows (the last line must show).
pub fn log_in_ram_short(path: &str) -> String {
    format!("The log is in this computer's memory only:\n  {path}")
}
pub fn log_none(why: &str) -> String {
    format!("No log was saved: {why}.")
}
pub const LOG_NO_HOLT_LOG: &str = "bko-holt named no log of its own";
pub const LOG_NO_FOLDER: &str = "this backup's machine has no folder on the stick";
pub const LOG_NOT_READ: &str = "bko-holt's log couldn't be read";
pub fn remove_stick(name: &str) -> String {
    format!("Remove the stick, then press Enter to restart into {name}.")
}
/// FIGURES: the restore's, where its archiver ran read-only ("would
/// restore 184,233 files, 41.7 GB": `184,233 files, 41.7 GB`), and the archiver commands not run
/// (their files not counted); None from a bko-holt before open question 5.
pub fn dry_done(n: usize, figures: Option<(&str, u64)>) -> String {
    let fig = match figures {
        Some((f, 0)) => format!("  Read from the backup, it would restore {f}."),
        Some((f, k)) => format!("  Read from the backup, it would restore {f}, not counting {k} more copy command{} the dry run didn't run.", if k == 1 { "" } else { "s" }),
        None => String::new(),
    };
    format!("Nothing was written: {n} command{} would have run, and none did.  Your disks are as they were.{fig}\n\nShow the commands lists them, in order.  They are in this computer's memory only, until you leave: nothing goes to the stick either.", if n == 1 { "" } else { "s" })
}
/// After `dry_done`, where more steps come after these.
pub const DRY_ASK_AGAIN: &str = "These weren't all the steps: which ones come next, only the opened disks tell, and a dry run doesn't open them.";
pub const BTN_RESTART: &str = "Restart";
pub const BTN_POWER_OFF: &str = "Power off";
pub const BTN_RESTART_ANYWAY: &str = "Restart anyway";
pub const BTN_SHOW_COMMANDS: &str = "Show the commands";
pub const BTN_LEAVE: &str = "Leave bko-rescue";
pub const DONE_KEYS: &str = "Tab: buttons | Enter: press | s: shell";
pub const DRY_DONE_KEYS: &str = "Tab: buttons | Enter: press | l: commands | s: shell";
pub const STICK_IN_TITLE: &str = "The stick is still in";
pub const STICK_IN: &str = "Remove the stick first, or the computer may start from it again.";
// ---- 10c. Restart to go on (Haiku: new partitions are seen only at boot) ----
pub const SCR_RESTART: &str = "Restart";
pub const RESTART_TITLE: &str = "Restart to go on";
pub const RESTART_TEXT: &str = "The disks are partitioned.  Haiku sees new partitions only after a restart, so the restore stops here for now: nothing has failed.\n\nLeave the stick in and press Restart.  bko-rescue starts again from the stick: choose this machine, the same backup and the same disks, and it offers Go on";
/// The end of `RESTART_TEXT`: the stage Go on carries on from, LABEL its
/// plain words (bko-holt's `restart_needed`'s `next`).
pub fn restart_goes_on(label: &str) -> String {
    format!(", which carries on from {label}.")
}
// What bko-holt warned of, on a restore's last screen (QA 6).
pub const BTN_WARNINGS: &str = "Warnings";
pub const WARNINGS_KEY: &str = "w: warnings";
pub const WARNINGS_TITLE: &str = "What bko-holt warned of";
/// Over a list of the N warnings, or of the first of them, with MORE of
/// them under < Warnings >.
pub fn warned(n: usize, more: bool) -> String {
    format!("{}{}:", there_were(n), if more { " (Warnings shows more)" } else { "" })
}
/// N warnings, none of them listed: no room.
pub fn warned_see(n: usize) -> String {
    format!("{}.  Warnings shows {}.", there_were(n), if n == 1 { "it" } else { "them" })
}
/// The last line under < Warnings >, when N of them aren't kept.
pub fn warned_more(n: usize) -> String {
    format!("And {} more, not listed here.", count(n))
}
fn there_were(n: usize) -> String {
    if n == 1 {
        "There was 1 warning".to_string()
    } else {
        format!("There were {} warnings", count(n))
    }
}
/// As the figures under the gauge have it.
fn count(n: usize) -> String {
    crate::demo::thousands(u64::try_from(n).unwrap_or(u64::MAX))
}
pub const RESTART_KEYS: &str = "Tab: buttons | Enter: press | s: shell";
// ---- 10d. A followed step's end, the restore not over ----
/// KNOWN: the run.json of the bko-rescue that started it says more steps
/// come (an older one's says nothing).
pub fn step_title(name: &str, known: bool) -> String {
    format!("{name} {} restored yet", if known { "isn't" } else { "may not be" })
}
pub fn step_text(name: &str, known: bool) -> String {
    let what = if known {
        "That was one step of the restore, and not the last.  The bko-rescue that ran it is gone, so nothing starts the rest."
    } else {
        "That was one step of the restore.  The bko-rescue that ran it is gone, and didn't say whether more steps come after it."
    };
    format!("{what}  Don't restart yet: {name} may not start from these disks.\n\nGo on leads to the first screen.  Choose this machine, the same backup and the same disks there: bko-rescue finds the restore begun here, and offers to go on with it.")
}
/// `step_text`, with that bko-rescue still open (`go_on_there` follows).
pub fn step_elsewhere(known: bool) -> String {
    format!("That was one step of the restore{}", if known { ", and not the last.  The next one didn't start." } else { ".  It isn't known here whether more steps come after it." })
}
/// A followed restore's bko-rescue, pid PID, is still open: only that one
/// goes on, tries again, or restarts.
pub fn go_on_there(pid: u32) -> String {
    format!("The bko-rescue that runs this restore is still open (pid {pid}): go on there.  {}", end_it(pid))
}
pub fn restart_there(pid: u32) -> String {
    format!("The bko-rescue that ran this restore is still open (pid {pid}): restart from there.  {}", end_it(pid))
}
fn end_it(pid: u32) -> String {
    format!("If you can't get to it, end it from the shell here:\n  kill {pid}")
}
pub const OFF_FAILED_TITLE: &str = "That didn't work";
pub fn off_failed(what: &str, why: &str) -> String {
    format!("{what} failed: {why}\n\nThe shell can do it by hand.")
}

// ---- 10b. Failure ----
pub fn stopped_at(label: &str) -> String {
    format!("the restore stopped at \"{label}\"")
}
pub const STOPPED_EARLY: &str = "the restore stopped";
pub const STOPPED_BY_YOU: &str = "Stopped by you.";
pub fn exit_status(prog: &str, status: &str) -> String {
    format!("{prog} failed ({status}):")
}
pub fn status_words(code: Option<i64>, signal: Option<i64>) -> String {
    match (code, signal) {
        (Some(c), _) => format!("exit status {c}"),
        (None, Some(s)) => format!("signal {s}"),
        (None, None) => "no exit status".to_string(),
    }
}
pub fn error_more(n: usize) -> String {
    format!("({n} more lines: Help, then Raw output, shows them.)")
}
pub const BTN_HELP: &str = "Help";
pub const FAILURE_KEYS: &str = "Tab: buttons | Enter: press | h: help | r: report | s: shell";
pub const POWER_OFF_TITLE: &str = "Turn the computer off?";
pub const POWER_OFF_TEXT: &str = "The disks stay as they are, half written.  After a restart, the restore may have to start again from the beginning: what this session knows of them goes with the power.";
/// The same before the erase that Review confirmed has begun.  An earlier
/// restore may have erased the disks, so it speaks of this attempt alone.
pub const POWER_OFF_NOT_ERASED: &str = "The disks stay as they are.  This attempt has not erased the disks yet.  After a restart, the restore has to start again from the beginning.";
/// And where they may have been erased, or not, or written by something else.
pub const POWER_OFF_UNSURE: &str = "The disks stay as they are.  After a restart, the restore may have to start again from the beginning.";
/// And where the system is complete, without its other snapshots.
pub const POWER_OFF_SNAPSHOTS: &str = "The system on these disks is complete: it starts, without its other snapshots.  After a restart from this stick, Go on makes them.";
/// The same, but none of them was begun.
pub const POWER_OFF_SNAPSHOTS_FIRST: &str = "The system on these disks is complete: it starts, without its other snapshots.  Make those before a restart: after one, Go on may copy the backup's files over the system again, also over what was changed since.";
pub const NOT_STARTED: &str = "bko-holt couldn't be started";
pub const MAY_RUN_TITLE: &str = "the restore may be running";
/// systemd doesn't say whether it started bko-holt, in UNIT (WHY: what came
/// instead).
pub fn may_run(unit: &str, why: &str) -> String {
    format!("systemd was asked to start bko-holt, and didn't say whether it did ({why}).  The restore may be running, and writing the disks.\n\nDon't turn the computer off, and don't start another restore.  Leave bko-rescue and start it again: it finds a restore that is running, and shows it.  In the shell, this tells whether it runs:\n  systemctl status {unit}\n\n{BACKUP_SAFE}")
}
pub const BAD_EVENTS: &str = "bko-holt's events didn't make sense";
pub const NO_END: &str = "bko-holt ended without its end event";
pub const NOT_ASKED: &str = "bko-holt didn't run what was asked for";
pub const UNCLEAR: &str = "bko-holt ended, but a stage isn't shown done";
pub fn refused(text: &str) -> String {
    format!("bko-holt refused the run before it did anything: {text}")
}
pub fn checks_stopped(text: &str) -> String {
    format!("bko-holt's checks stopped the run before it wrote anything: {text}")
}
pub fn ended_with(what: &str, status: &str) -> String {
    format!("{what} ({status}).")
}
pub const NO_NEXT_TITLE: &str = "Nothing to try again";
pub const NO_NEXT: &str = "bko-holt's status names no stage to run next, and doesn't say the restore is done.  The shell has the disks as they are; a report says what bko-holt found.";
/// NO_NEXT with bko-holt's reasons Go on can't run (status's `resume.why`),
/// when it gives them: after a reboot, a target it can't take back.
pub fn no_next(why: &str) -> String {
    format!("{NO_NEXT}\n\nGo on can't run: {why}.")
}
/// Try again after the wipe (holt-json.md's open question 25) when
/// bko-holt's status names a stage before boot (STAGES): those read the
/// backup or make the containers again, with the secrets already wiped.
pub fn wiped_no_next(stages: &str) -> String {
    format!("bko-holt's status says these stages would run again: {stages}.  The passwords and passphrases were wiped once the boot stage's key steps were done, so this restore can't go on from here.  The shell has the disks as they are; a report says what bko-holt found.")
}
/// What Failure says where the runs still to come can't be started.
pub const NO_REST: &str = "The rest of the restore wasn't started: there is no plan for it, or a passphrase it needs wasn't typed.";
/// The same where bko-holt's status, asked again once the disks were open,
/// has no Go on: WHY.
pub fn no_go_on(why: &str) -> String {
    format!("The rest of the restore can't be started: {why}.")
}
/// Its reason where it gives none.
pub const NO_GO_ON: &str = "bko-holt's status doesn't say how to go on";
/// Try again where it has no Go on, and the system there may be complete.
pub fn go_on_refused(why: &str) -> String {
    format!("Go on can't run: {why}.  The shell has the disks as they are; a report says what bko-holt found.")
}
/// The rest of the restore reads the backup, after the wipe.
pub const PASSWORD_AGAIN_TITLE: &str = "The backup's password is needed again";
/// COMPLETE: only the other snapshots are left to make.  WAITS: and none was
/// begun, so after a restart Go on may not know that the system is complete.
pub fn password_again(complete: bool, waits: bool) -> String {
    let first = if complete { "The system itself is complete.  Its other snapshots are still to be made, from the backup" } else { "The rest of the restore reads the backup" };
    let before = if complete && waits { "\n\nDo this before a restart.  After one, Go on may copy the backup's files over the system again, also over what was changed since." } else { "" };
    format!("{first}, but the password has been wiped from this computer's memory.\n\nType it again on the next screen, then choose the same backup and the same disks: bko-rescue finds the restore begun here, and offers to go on with it.{before}")
}
// Try again's and Install without an entry's new plan, against the disks
// confirmed on Review.
pub const MOVED_TITLE: &str = "the disks changed";
pub const WORD_SIZE: &str = "size";
pub const WORD_MODEL: &str = "model";
pub const WORD_LINK: &str = "link in /dev";
pub const WORD_SERIAL: &str = "serial";
pub fn moved_what(node: &str, what: &str) -> String {
    format!("bko-holt's new plan writes {node}, but its {what} isn't that of the disk you confirmed on Review.")
}
pub fn moved_new(node: &str) -> String {
    format!("bko-holt's new plan writes {node}, which you didn't confirm on Review.")
}
pub fn moved_unknown(node: &str) -> String {
    format!("bko-holt's new plan writes {node}, which isn't among the disks found here.")
}
pub const MOVED_WHY: &str = "Try again writes only the disks whose confirmation you typed, as they were then.  Another disk may have taken one's name, or a disk was added or taken out.";
pub const MOVED_TODO: &str = "Go back to Disks, choose the disks again, and confirm them on Review.  Nothing more was written.";
/// Disks' notice after a Try again that can't tell what became of the disks
/// since Review (`restore::Wipe::Unsure`).
pub const WIPE_UNSURE: &str = "These disks may have changed since you confirmed them: confirm again.";
pub const BTN_FIRST: &str = "First screen";
pub const ATTACHED_NO_RETRY: &str = "This restore was started by an earlier bko-rescue, so it can't be tried again from here: start again from the first screen.";

// ---- A stage's command failed: the help ----
pub const BTN_NO_ENTRY: &str = "Install without an entry";
pub const BTN_PASSPHRASE_AGAIN: &str = "Type the passphrase again";
pub const HELP_KEYS: &str = "Tab: buttons | Enter: press | s: shell | r: report | o: raw output | Esc: back";
pub const BOOT_TITLE: &str = "the boot loader couldn't be installed";
pub fn boot_what(prog: &str, name: &str) -> String {
    format!("your files are all back, but {prog} couldn't add {name} to this computer's list of things to start (its boot menu).")
}
pub const BOOT_WHY_UEFI: &str = "the stick was started in UEFI mode, so the list can be written, but this computer refused the new entry.  Some computers do.";
pub const BOOT_TODO_UEFI: &str = "put the boot loader where every UEFI computer looks for it by itself, with no entry in the list.  It starts the same way.";
pub const BOOT_WHY_READ_ONLY: &str = "the stick was started in UEFI mode, but this computer's list can't be written from here: its UEFI variables are read-only.";
pub const BOOT_WHY_BIOS: &str = "the stick was started in the older BIOS mode, where that list can't be written.";
pub const BOOT_TODO_BIOS: &str = "put the boot loader where every UEFI computer looks for it by itself, with no entry in the list.  Or restart, and press F12, F11, F8 or Esc while the maker's logo shows; pick the stick's entry with UEFI in its name.  You will be asked again for the machine, the keyboard, the backup password, the backup, the disks and the passphrase, and the files are copied again.";
pub const NO_ENTRY_TITLE: &str = "Install without an entry?";
pub const NO_ENTRY_TEXT: &str = "bko-holt makes the boot loader again, with --removable and --no-nvram: in the place every UEFI computer looks by itself, and no entry in this computer's list.  Then it finishes the restore.  Nothing else on the disks changes.";
pub const PASSPHRASE_TITLE_HELP: &str = "the passphrase didn't open a disk";
pub const PASSPHRASE_WHAT: &str = "cryptsetup couldn't open an encrypted disk with the passphrase typed.";
pub const PASSPHRASE_WHY: &str = "Its header was kept from the backup, so it opens only with the passphrase it had then.";
pub const PASSPHRASE_TODO: &str = "Type the passphrase again: check Caps Lock and the keyboard.";
pub const COPY_TITLE: &str = "the copy of your files failed";
pub const COPY_WHAT: &str = "rustic-bko, which copies your files back, stopped with an error.";
pub const COPY_WHY: &str = "The network or the backup server may have gone away, or a file in the backup couldn't be read.  Raw output shows what it said.";
pub const COPY_TODO: &str = "Try again copies your files again, from the start.  If it fails the same way, make a report.";
pub const LOCK_TITLE: &str = "another restore is running";
pub const LOCK_WHAT: &str = "another bko-holt load is running on this computer, so this one didn't start.";
pub const LOCK_WHY: &str = "Only one restore runs at a time: two would write the same disks.";
pub const LOCK_TODO: &str = "Wait for it to end, or look in the shell: its pid is in /run/bko-holt/load.lock.";
pub const STOPPED_TITLE: &str = "the restore was stopped";
pub const STOPPED_WHAT: &str = "you stopped the restore.";
/// STAGE: where it was.
pub fn stopped_why(stage: Option<&str>) -> String {
    let copy = match stage {
        Some("restore") => " (the copy of your files was interrupted)",
        Some("snapshots") => " (the snapshot being made was interrupted)",
        _ => "",
    };
    format!("the command that was running was let finish{copy}, and nothing ran after it.")
}
pub const STOPPED_TODO: &str = "Try again goes on from where it stopped, while this computer stays on.";
/// The same, and `GENERAL_TODO`'s first sentence, before the erase that
/// Review confirmed has begun: Try again does it.  Of this attempt alone,
/// as POWER_OFF_NOT_ERASED.
pub const TODO_START_AGAIN: &str = "Try again starts again and erases the disks.  This attempt has not erased the disks yet.";
/// Once it has begun, and not ended.
pub const TODO_ERASE_AGAIN: &str = "Try again starts again and erases the disks.";
/// Where it asks first (Shell was opened, or another load was running).
pub const TODO_CONFIRM_AGAIN: &str = "Try again asks you to confirm the disks again.";
pub const GENERAL_TODO_REPORT: &str = "If it fails the same way, make a report.";
pub const CHECKS_TITLE: &str = "bko-holt's checks stopped it";
pub const CHECKS_WHY: &str = "bko-holt checks everything before it writes anything, and stops at the first thing it can't do as the backup was.";
pub const CHECKS_TODO: &str = "Go back and change what it names, or make a report.";
pub const GENERAL_TITLE: &str = "a command bko-holt runs failed";
pub const GENERAL_WHY: &str = "Raw output shows the command, its exit status and what it said.";
pub const GENERAL_TODO: &str = "Try again runs the stage again.  If it fails the same way, make a report: the shell has the disks as they are, mounted at /mnt/bko-target.";
pub const REPORT_TODO: &str = "Make a report: this is bko-holt's to fix.  The shell has the disks as they are, mounted at /mnt/bko-target.";
/// bko-holt refused to write (`commit_refused`): what happened says why,
/// and where the way on is the shell's (Haiku's older restart mark, RT14:
/// the partition stage again there, a restart, then Resume), says so.
pub const REFUSED_TODO: &str = "Nothing was written, and trying again would be refused the same way.  If what happened says how to go on, do that in the shell.  Otherwise make a report: this is bko-holt's to fix.";
pub const RAW_FAILED_TITLE: &str = "What the command said";
pub fn raw_command(line: &str) -> String {
    format!("Command: {line}")
}
pub fn raw_status(s: &str) -> String {
    format!("Ended with: {s}")
}
pub const RAW_TAIL: &str = "Its last lines:";
pub const RAW_STDERR: &str = "bko-holt's own standard error:";

// ---- An earlier bko-rescue's restore ----
pub const EARLIER_TITLE: &str = "A restore is still running";
/// PID: its bko-holt's, once that said it.
pub fn earlier(name: &str, pid: Option<u32>) -> String {
    let pid = pid.map(|p| format!(", pid {p}")).unwrap_or_default();
    format!("A restore of {name}, started by an earlier bko-rescue, is still running here (bko-holt{pid}).  It goes on by itself: Follow it shows it, as it was shown.")
}
/// The same, with that bko-rescue (pid PID) still open.
pub fn earlier_open(name: &str, pid: u32) -> String {
    format!("A restore of {name} is open in another bko-rescue on this computer (pid {pid}).  Follow it shows its steps here too, and changes nothing there.")
}
pub const BTN_FOLLOW: &str = "Follow it";
pub const CANT_FOLLOW_TITLE: &str = "the restore can't be shown";
/// After Follow it, when its events can't be read (WHY).
pub fn cant_follow(name: &str, why: &str) -> String {
    format!("The restore of {name} goes on by itself, but it can't be shown here ({why}).\n\nDon't turn the computer off, and don't start another restore until this one has ended.  Look again tries once more to show it, and goes on to the first screen once it has ended.\n\n{BACKUP_SAFE}")
}
/// The same while no bko-holt runs, that bko-rescue (pid PID) still open.
pub fn cant_follow_open(name: &str, pid: u32, why: &str) -> String {
    format!("The restore of {name} is open in another bko-rescue on this computer (pid {pid}), but it can't be shown here ({why}).  No step of it is running now.\n\nGo on with it there, or close that bko-rescue: Look again then goes on to the first screen.\n\n{BACKUP_SAFE}")
}
pub const ASKING_SYSTEMD: &str = "Asking systemd whether an earlier restore is running.";
/// MAY_RUN_TITLE at the next start, while systemd still doesn't say.
pub fn may_run_yet(name: &str, unit: &str) -> String {
    format!("An earlier bko-rescue asked systemd to start a restore of {name}.  It may be running now, and writing the disks, or may still start: systemd doesn't say.\n\nDon't turn the computer off.  bko-rescue starts no other restore until this is known.  Look again asks systemd once more, and shows a restore that is running.  In the shell, this tells whether it runs:\n  systemctl status {unit}\n\n{BACKUP_SAFE}")
}
pub const EARLIER_UNKNOWN_TITLE: &str = "A restore may still be running";
pub fn earlier_unknown(name: &str) -> String {
    format!("Another bko-rescue started a restore of {name}, and this one can't tell whether it is still running.  So its password and key files are kept, in memory only: a restart of this computer clears them.  Look again checks once more.  Go on leaves that restore alone: while it runs, bko-holt refuses to start a second one.")
}

// ---- Problems and their help ----
pub const BACKUP_SAFE: &str = "Your backup is safe: nothing in it has been changed.";
pub const WHAT_HAPPENED: &str = "What happened: ";
pub const WHY: &str = "Why: ";
pub const TODO: &str = "What can be done: ";
pub const BTN_REPORT: &str = "Report";
pub const BTN_RAW: &str = "Raw output";
pub const BTN_NETWORK: &str = "Network";
pub const BTN_MACHINE: &str = "Another machine";
pub const RAW_TITLE: &str = "What the program said";
pub fn problem_title(what: &str) -> String {
    format!("Problem: {what}")
}
pub fn unreachable_what(name: &str, host: &str) -> String {
    format!("{name}'s backups are on {host}, and this computer couldn't reach it.")
}
pub const UNREACHABLE_WHY: &str = "There's no route to the server: no network, the server is off, or its name isn't known here.";
pub const UNREACHABLE_TODO: &str = "Check the network cable and that the server is on, then try again.";
pub const UNREACHABLE_TITLE: &str = "the backups can't be reached";
pub fn not_found_what(url: &str) -> String {
    format!("Nothing at {url} holds backups.")
}
pub const NOT_FOUND_WHY: &str = "The server answered, but there's no repository at that address: it may be typed wrong, or the backups were moved.";
pub const NOT_FOUND_TODO: &str = "Type the address again, as written on the sheet from when the backups were set up.";
pub const NOT_FOUND_TITLE: &str = "no backups at that address";
pub fn login_what(host: &str) -> String {
    format!("{host} didn't let this stick log in.")
}
pub const LOGIN_WHY: &str = "The server refused the login, or its key isn't the one this stick knows (it may be another server pretending to be it).";
pub const LOGIN_TODO: &str = "Check the address, or log in from the shell to see what the server says.";
pub const LOGIN_TITLE: &str = "the server refused the login";
pub fn login_refused_what(host: &str, user: &str) -> String {
    format!("{host} didn't let this stick log in as {user}: it took none of the stick's keys.")
}
pub const LOGIN_KEY_WHY: &str = "bko-rescue logs in to a server with an SSH key only, never a password.  The server may want a password, or another key.";
pub const LOGIN_KEY_TODO: &str = "Use a key: give the private key file that logs in to the server (one without a passphrase) with < Use a key file >.  To log in as another user, go back and type the address with the name in it: sftp://NAME@server/folder.";
pub const LOGIN_OTHER_TODO: &str = "Check the address, or give the key that logs in to the server with < Use a key file >.  The shell shows what the server says.";
pub const KEY_CHANGED_TITLE: &str = "the server's key has changed";
pub fn key_changed_what(host: &str) -> String {
    format!("{host}'s key isn't the one this computer knows for it, so nothing was sent to it.")
}
pub const KEY_CHANGED_WHY: &str = "The server may have been set up again with a new key, or another computer is pretending to be it.";
pub const KEY_CHANGED_TODO: &str = "Ask whoever runs the server whether its key changed.  If it did, take the old key out in the shell (ssh-keygen -R and the server's name): back here, the key is checked again.";
pub const KEY_UNKNOWN_TITLE: &str = "the server's key couldn't be checked";
pub fn key_unknown_what(host: &str) -> String {
    format!("This stick doesn't know {host}'s key, so it didn't log in.")
}
pub const KEY_UNKNOWN_WHY: &str = "The stick only talks to a server whose key you have checked, and it couldn't fetch this one's key to show you.";
pub const KEY_UNKNOWN_TODO: &str = "Try again: the server's key is asked for first.  The shell can show what the server says.";
pub const BTN_USE_KEY: &str = "Use a key file";
pub const HOSTKEY_ASKING_TITLE: &str = "Asking the server";
pub fn hostkey_asking(host: &str) -> String {
    format!("Asking {host} for its key ...")
}
pub fn hostkey_title(host: &str) -> String {
    format!("Is this {host}?")
}
pub fn hostkey_text(host: &str, fingerprint: &str, server_file: &str) -> String {
    format!(
        "This computer has never talked to {host} before.  {host} says its fingerprint is:\n\n  {fingerprint}\n\nTo check it, run this on {host} itself, or ask whoever runs it:\n\n  ssh-keygen -lf {server_file}\n\nIf the two match, answer Yes.  If they don't, something may be pretending to be {host}: answer No, and nothing is sent to it."
    )
}
pub const BTN_THEY_MATCH: &str = "Yes, they match";
pub const HOSTKEY_KEYS: &str = "Tab: buttons | Enter: press | Esc: no";
pub const HOSTKEY_NOT_KEPT: &str = "the server's key couldn't be kept";
pub const HOSTKEY_NO_HOME: &str = "This system doesn't say where root's known_hosts file is.";
pub fn login_title(host: &str) -> String {
    format!("Log in to {host}")
}
pub fn login_text(host: &str, user: &str) -> String {
    format!("bko-rescue logs in to {host} with an SSH key, never a password.  Type the path of the private key file that logs in as {user} (one without a passphrase), for example on a USB stick mounted from the shell:")
}
pub const LOGIN_AFTER: &str = "The key is copied into this session's memory, used only to read the backups, and wiped when bko-rescue ends.  An empty field: root's own keys only.";
// A rest-server that wants a login (restlogin.rs).
pub fn rest_login_text(name: &str, host: &str, user: &str) -> String {
    format!("{name}'s backups are on {host}, which wants a login: the password of its user {user}.")
}
pub const REST_LOGIN_TYPE: &str = "Type the server's password:";
pub const REST_LOGIN_TYPE_PLAIN: &str = "Type the server's password, or press Enter alone for other choices:";
pub const REST_LOGIN_AFTER: &str = "This is the server's password, not the backup's: that one is asked for next.  It is kept in this session's memory only, and wiped when bko-rescue ends.";
pub const REST_LOGIN_TOO_LONG: &str = "The address with this password in it is too long to use.";
pub fn rest_refused_why(user: &str) -> String {
    format!("The server refused the login as {user} (it then says no more than that nothing is there), or there's no repository at that address: it may be typed wrong, or the backups were moved.")
}
pub const REST_REFUSED_TODO: &str = "Type the server's password again.  If the address is wrong, go back to the first screen and type it, as written on the sheet from when the backups were set up.";
pub const REST_NO_LOGIN_WHY: &str = "The server answered, but gave no repository at that address: it may be typed wrong, the backups were moved, or the server wants a login.";
pub const REST_NO_LOGIN_TODO: &str = "Type the address again, as written on the sheet from when the backups were set up.  For a server that wants a login, put its user's name in the address: rest:https://NAME@server/folder.";
pub const BTN_LOG_IN_AGAIN: &str = "Log in again";
pub const KEY_NOT_ABSOLUTE: &str = "Type the whole path, from /.";
pub const KEY_UNREADABLE: &str = "That file can't be read.";
pub const KEY_TOO_BIG: &str = "That file is too big to be a key.";
pub const KEY_PUBLIC: &str = "That's a public key: give the private key beside it (the same name without .pub).";
pub const KEY_NOT_KEY: &str = "That isn't a private key file.";
pub const KEY_PASSPHRASE: &str = "ssh can't use that key as it is: it has a passphrase, or ssh can't read it.  bko-rescue takes a key without a passphrase.";
pub fn mismatch_what(name: &str) -> String {
    format!("These aren't the backups the stick knows for {name}: the repository's ID isn't the one in its settings.")
}
pub fn id_unchecked(name: &str) -> String {
    format!("The stick couldn't check these are {name}'s backups: the repository's ID, or the one in its settings, can't be read to compare.")
}
pub const MISMATCH_WHY: &str = "The address may point at another machine's backups, or the repository was made again since the stick was last updated.";
pub const MISMATCH_TODO: &str = "Pick another machine, or type the address of this one's backups.  bko-rescue never switches by itself.";
pub const MISMATCH_TITLE: &str = "these aren't this machine's backups";
pub fn error_what(name: &str) -> String {
    format!("rustic-bko couldn't read {name}'s backups.")
}
pub const ERROR_WHY: &str = "It reported an error of its own: Raw output shows what it said.";
pub const ERROR_TODO: &str = "Try again; if it fails the same way, make a report.";
pub const ERROR_TITLE: &str = "the backups couldn't be read";
pub fn rustic_missing(path: &str) -> String {
    format!("rustic-bko, which reads the backups, isn't here: {path}.")
}
pub const UNREADABLE_LIST: &str = "rustic-bko's list of backups couldn't be read.";

// ---- The bug report ----
pub const MAKING_REPORT_TITLE: &str = "Making a report";
pub const MAKING_REPORT: &str = "Gathering what a bug report needs: the versions, this computer's disks, and what went wrong.";
pub const REPORT_TITLE: &str = "Report saved";
pub fn report_on_stick(path: &str) -> String {
    format!("The report is on this stick, in its BACKOTTER partition:\n  {path}")
}
pub fn report_in_ram(path: &str) -> String {
    format!("The report is at\n  {path}\nIt's in this computer's memory only: it's lost when the computer is turned off.  The shell can copy it somewhere.")
}
pub const REPORT_DRY_RUN: &str = "This is a dry run, so the report wasn't written to the stick.";
/// Run from RAM with the stick pulled (docs/design/rescue-ram.md, R5c).
pub const STICK_GONE: &str = "the stick this system was started from isn't plugged in (it runs from RAM)";
pub fn stick_gone_pending(path: &str) -> String {
    format!("{STICK_GONE}; a copy for it waits in {path}")
}

// ---- Files waiting for the stick (docs/design/rescue-ram.md, L2) ----
pub const SCR_STICK: &str = "Stick";
pub const STICK_BACK_TITLE: &str = "The stick is back";
/// FILES: "1 file", "3 files".
pub fn stick_back(dev: &str, files: &str, dir: &str) -> String {
    format!(
        "The BackOtter stick this system was started from is plugged in again ({dev}).\n\n{files} made while it was out (restore logs, bug reports) wait for it in {dir}.  Saved, each goes to its own folder on the stick's BACKOTTER partition, which is mounted for this only; a file of the same name there is kept."
    )
}
pub fn btn_save_files(files: &str) -> String {
    format!("Save {files} to the stick")
}
pub const BTN_NOT_NOW: &str = "Not now";
pub const PENDING_SAVED_TITLE: &str = "Saved on the stick";
pub const PENDING_NOT_SAVED_TITLE: &str = "Not all saved on the stick";
pub fn pending_saved(files: &str, list: &str) -> String {
    format!("{files} saved on the stick, in its BACKOTTER partition:\n  {list}")
}
pub fn pending_failed(path: &str, why: &str, dir: &str) -> String {
    format!("{path} couldn't be saved ({}): it still waits in {dir}.", why.trim_end_matches('.'))
}
pub fn pending_mount_failed(why: &str, dir: &str) -> String {
    format!("The stick's BACKOTTER partition couldn't be mounted: {}.\n\nNothing was saved: the files still wait in {dir}.", why.trim_end_matches('.'))
}
pub fn pending_unmount_failed(why: &str, dir: &str) -> String {
    format!(
        "The stick's BACKOTTER partition couldn't be unmounted: {}.  So the copies in {dir} are kept, as the stick's may not all be written yet: don't pull the stick until the partition is unmounted.",
        why.trim_end_matches('.')
    )
}
pub fn pending_refused(why: &str, dir: &str) -> String {
    format!("Nothing was written to the stick: {}.\n\nThe files still wait in {dir}.", why.trim_end_matches('.'))
}
pub fn pending_not_the_stick(dev: &str) -> String {
    format!("{dev} isn't the stick this system was started from any more (its serial or label differ, or another partition has them too)")
}
pub const PENDING_STICK_TOOL: &str =
    "bko-stick-backup, bko-stick-restore or bko-realworld-1a is running and uses the stick; try again once it ends";
pub const OTHER_STICK_TITLE: &str = "Another stick";
pub fn other_stick(dev: &str, serial: &str, want: &str, files: &str, dir: &str) -> String {
    format!(
        "A BackOtter stick is plugged in ({dev}), but it isn't the one this system was started from: its serial is {serial}, and that one's is {want}.\n\nNothing is written to it.  {files} wait in {dir} for the stick this system was started from."
    )
}
pub const PENDING_TWO_TITLE: &str = "Two sticks alike";
pub fn pending_two(devs: &str, files: &str, dir: &str) -> String {
    format!(
        "More than one partition has the serial of the stick this system was started from ({devs}): a copy of the stick, perhaps.  Nothing is written to either.\n\nUnplug all but that stick, and the {files} waiting in {dir} are offered to it."
    )
}
pub fn report_why_ram(why: &str) -> String {
    format!("It couldn't be saved on the stick: {why}.")
}
pub fn report_too_big(size: &str, cap: &str) -> String {
    format!("it is {size}, over the {cap} the stick takes for one file")
}
/// What makes room for a report: the other reports, when there are some
/// (OTHERS), else whatever else is on the partition.  "Other", not
/// "older": under a wrong clock they may be stamped later (holt-json.md's
/// open question 20).
fn report_room_way(others: bool) -> &'static str {
    if others {
        "To make room, copy the other reports in backotter/reports off the stick on another computer, then remove them there"
    } else {
        "To make room, copy files you don't need off the stick's BACKOTTER partition on another computer, then remove them there"
    }
}
pub fn report_no_room(need: &str, free: &str, others: bool) -> String {
    format!("it needs {need}, and the stick's BACKOTTER partition has {free} free.  {}", report_room_way(others))
}
pub fn report_short(after: &str, min: &str, others: bool) -> String {
    format!("it would leave the stick's BACKOTTER partition {after} free, and the restore logs need {min} there.  {}", report_room_way(others))
}
/// When the new report's stamp isn't later than every other on the stick
/// (holt-json.md's open question 20): NEW and LATEST in UTC, as
/// `YYYY-MM-DD HH:MM:SS`.
pub fn reports_clock(new: &str, latest: &str) -> String {
    format!("A report on the stick is stamped {latest} UTC, later than this one ({new} UTC), so a clock looks wrong: this computer's, or the one that saved that report.  So the older reports stayed.  Copy reports off the stick on another computer before it fills.")
}
/// Why neither report was saved, when the two reasons differ.
pub fn report_why_ram_each(first: &str, second: &str) -> String {
    format!("The report couldn't be saved on the stick: {first}.\nThe UNREDACTED one couldn't be saved on the stick: {second}.")
}
pub fn reports_removed(n: usize) -> String {
    let kept = super::report::REPORTS_KEPT;
    if n == 1 {
        format!("The stick keeps its {kept} newest reports, so the oldest was removed from it.")
    } else {
        format!("The stick keeps its {kept} newest reports, so the {n} oldest were removed from it.")
    }
}
pub const REPORT_GITHUB: &str = "Plug the stick into another computer, open an issue at\n  github.com/mchobbit/backotter/issues\nand attach the file.\n\nYou need a free GitHub account.  If you have none, send the file to whoever set up your backups.";
pub const REPORT_REDACTED: &str = "No passwords or keys are in it.  The hostname, serials, UUIDs and user names are replaced by stand-ins.  Advanced makes one that keeps them.";
pub const REPORT_PRIVATE: &str = "The UNREDACTED file is for sharing privately: don't attach it to an issue.";
pub fn report_both(first: &str, second: &str) -> String {
    format!("Both reports are saved, beside each other:\n  {first}\n  {second}")
}
pub const BTN_VIEW: &str = "View it";
pub const BTN_ADVANCED: &str = "Advanced";
pub const REPORT_FAILED_TITLE: &str = "The report couldn't be made";
pub const REPORT_FAILED: &str = "bko-holt report-bug didn't write the report.  Raw output shows what it said.";
pub const REPORT_NO_STRIP: &str = "The list of what to take out of it (the password hint, the typed address) couldn't be written, so no report was made:";
pub const VIEW_TITLE: &str = "The report";
pub const ADVANCED_TITLE: &str = "Advanced: a report that isn't redacted";
pub const ADVANCED_TEXT: &str = "The report you saved replaces these with stand-ins.  This one keeps them as they are:\n  - the hostname and machine-id\n  - disk serials and WWIDs\n  - the UUIDs and GUIDs of disks, partitions and filesystems\n  - partition and filesystem labels\n  - user names, and MAC, IP and e-mail addresses\n  - ZFS GUIDs, hostids, disk signatures and FAT serials\n  - the backup's address and key-file paths\nNeither report holds a password, a passphrase or a key.";
pub const ADVANCED_WARN: &str = "GitHub issues are public: anyone can read them.  Don't attach this report to an issue.  Share it privately: with whoever set up your backups, or with the developer if they ask for it.";
pub const ADVANCED_PLAIN: &str = "To make it, type YES.  Enter alone shows the other choices, Back among them.";
pub const TYPE_YES: &str = "To make it, type YES:";
pub const TYPE_YES_FIRST: &str = "Type YES to make it, or Esc to go back.";
pub const BTN_MAKE_IT: &str = "Make it";
pub const YES: &str = "yes";

// ---- Leaving ----
pub const SESSION_FAILED: &str = "bko-rescue can't make its directory in memory";
/// Haiku (ui.md's open question 4): the RAM file system for the passwords
/// couldn't be had, so none is written and bko-rescue doesn't go on.
pub const NO_RAM_FOR_SECRETS: &str = "no file system in memory for the passwords, so none is written to the stick's disk and bko-rescue stops";

/// Every constant above, for the test that they're clean.
pub const ALL: &[&str] = &[
    SCR_MACHINE, SCR_NETWORK, SCR_REPOSITORY, SCR_KEYBOARD, SCR_SNAPSHOT, SCR_REPORT, SCR_DISKS, SCR_START, START_TITLE, CHECK_HOLT_TITLE, CHECKING_HOLT, MACHINE_TITLE,
    MACHINE_NONE_HERE, MACHINE_AFTER, MACHINE_PICK_FIRST, NO_NAME, BTN_TYPE_LOCATION, BTN_KEYBOARD, STATE_CHECKSUM_BAD,
    SCAN_TITLE, SCANNING, FOUND_TEXT, FOUND_TYPE, FOUND_PICK_FIRST, DRIVE_TITLE, BTN_LOOK_AGAIN, DRIVE_ENCRYPTED, DRIVE_IF_ENCRYPTED, LAYOUT_OLD_NONE, LAYOUT_OLD_UNREADABLE, LAYOUT_OLD_HEADERS,
    STATE_CHECKSUM_MISSING, STATE_SCHEMA_UNKNOWN, STATE_UNREADABLE, STATE_OTHER, STATE_NO_REPO, STATE_BAD_REPO, LOCATION_TITLE, LOCATION_ASK,
    LOCATION_EXAMPLES, LOCATION_MISSING, LOCATION_DAMAGED, LOCATION_UNREADABLE, LOCATION_EMPTY, LOCATION_NO_HOLT,
    LOCATION_EMPTY_FIELD, LOCATION_BAD, KEYBOARD_BEFORE_TYPING, TWO_STICKS_TITLE, TWO_STICKS, BTN_RETRY, HOLT_TITLE,
    HOLT_TOO_OLD, HOLT_NO_LOCK, LACKS_ONLY_DISK, LACKS_WIPE_SECRET, LACKS_SSH_KEY, LACKS_FIT, LACKS_FIT_FILL_LV, LACKS_OTHER, HOLT_LACKS_TITLE, HOLT_LACKS_WHY, HOLT_LACKS_TODO, HOLT_NO_SFTP_TITLE, HOLT_NO_SFTP_WHY, HOLT_NO_SFTP_TODO, STARTING, DRY_RUN_BANNER, NETWORK_TITLE, NETWORK_PORTS, NETWORK_NO_PORTS, NETWORK_CANT_LIST, PORT_NO_CABLE,
    PORT_NO_ADDRESS, PORT_UP, PORT_UNKNOWN, NO_WIFI, BTN_TRY_AGAIN, BTN_SET_BY_HAND, NETWORK_WAITING, SET_BY_HAND_TITLE,
    SET_BY_HAND, KB_SSH_SHORT, KB_SERIAL_SHORT, PASSWORD_TITLE, TYPE_PASSWORD, PASSWORD_NOT_THIS, PASSWORD_KEPT, TYPE_PASSWORD_PLAIN, PASSWORD_KEPT_PLAIN, BTN_KEPT, YZ_SWAPPED, HINT_HEAD, BTN_RECOVERY,
    OPENING_TITLE, FROM_DEFAULT, FROM_CHOSEN, K_CHANGES, KEYBOARD_SSH, KEYBOARD_SERIAL, KEYBOARD_FIXED, OFFER_TITLE,
    OFFER_DESKTOP, BTN_ANOTHER_LAYOUT, LAYOUT_TITLE, LAYOUT_TEXT, TRY_IT, LAYOUT_FAILED_TITLE, RECOVERY_TITLE, RECOVERY_TEXT,
    RECOVERY_PLAIN, RECOVERY_AFTER, RECOVERY_CHECKING, RECOVERY_SUM, RECOVERY_NOT_IT, RECOVERY_PROBLEM_TITLE, WHICH_TITLE,
    STORE_TIMED_OUT, STORE_UNREACHABLE, STORE_NOT_FOUND, STORE_LOGIN, STORE_ERROR, STORE_LIST_UNREAD, STORE_PLACE,
    WHICH_PICK_FIRST, SNAPSHOT_TITLE, NEWEST, NEWEST_USUAL, NONE_ROW, NONE_ROW_WHY, SNAPSHOT_NO_PATH, NEWEST_UNCHECKED, INCOMPLETE, DEGRADED, MARKED_AFTER, GAPS_TITLE, BTN_USE_BACKUP, BTN_CHOOSE_ANOTHER, NO_SNAPSHOTS_TITLE, BACKUP_SAFE,
    WHAT_HAPPENED, WHY, TODO, BTN_REPORT, BTN_RAW, BTN_NETWORK, BTN_MACHINE, RAW_TITLE, UNREACHABLE_WHY, UNREACHABLE_TODO,
    UNREACHABLE_TITLE, NOT_FOUND_WHY, NOT_FOUND_TODO, NOT_FOUND_TITLE, LOGIN_WHY, LOGIN_TODO, LOGIN_TITLE, LOGIN_KEY_WHY, LOGIN_KEY_TODO, LOGIN_OTHER_TODO, KEY_CHANGED_TITLE, KEY_CHANGED_WHY, KEY_CHANGED_TODO, KEY_UNKNOWN_TITLE, KEY_UNKNOWN_WHY, KEY_UNKNOWN_TODO, BTN_USE_KEY, HOSTKEY_ASKING_TITLE, BTN_THEY_MATCH, HOSTKEY_KEYS, HOSTKEY_NOT_KEPT, HOSTKEY_NO_HOME, LOGIN_AFTER, REST_LOGIN_AFTER, REST_LOGIN_TOO_LONG, REST_REFUSED_TODO, REST_NO_LOGIN_WHY, REST_NO_LOGIN_TODO, REST_LOGIN_TYPE, REST_LOGIN_TYPE_PLAIN, BTN_LOG_IN_AGAIN, HOLT_NO_LOGIN_TITLE, HOLT_NO_LOGIN_WHY, HOLT_NO_LOGIN_TODO, LACKS_REPO_FILE, KEY_NOT_ABSOLUTE, KEY_UNREADABLE, KEY_TOO_BIG, KEY_PUBLIC, KEY_NOT_KEY, KEY_PASSPHRASE, MISMATCH_WHY,
    MISMATCH_TODO, MISMATCH_TITLE, ERROR_WHY, ERROR_TODO, ERROR_TITLE, UNREADABLE_LIST, MAKING_REPORT_TITLE, MAKING_REPORT,
    REPORT_TITLE, REPORT_DRY_RUN, REPORT_GITHUB, REPORT_REDACTED, REPORT_PRIVATE, BTN_VIEW, BTN_ADVANCED,
    REPORT_FAILED_TITLE, REPORT_FAILED, REPORT_NO_STRIP, VIEW_TITLE, ADVANCED_TITLE, ADVANCED_TEXT, ADVANCED_WARN, ADVANCED_PLAIN, TYPE_YES,
    TYPE_YES_FIRST, BTN_MAKE_IT, YES, SESSION_FAILED, NO_RAM_FOR_SECRETS,
    SCR_PASSPHRASES, SCR_RESUME, SCR_REVIEW, SCR_RESTORE, SCR_DONE, SCR_FAILURE, BTN_BACK, DISKS_TITLE, DISKS_KEYS, PLANNING_TITLE, PLANNING, PLANNING_FIT, PLANNING_REVIEW, STATUS_TITLE, STATUS_TEXT, ROLE_SYSTEM, ROLE_SYSTEM_SHORT, ROLE_NOTHING, BY_WWID, BY_IDENTITY, WILL_BE_ERASED, CHOSEN_BY_YOU, NO_TARGET, PLAIN_NO_TARGET, PLAIN_ERASED, NOT_USED, NOT_OFFERED, ALREADY_USED, BLANK, UNREAD, REFUSED_STICK, REFUSED_BACKUP, REFUSED_ROOT, REFUSED_IN_USE, REFUSED_UNKNOWN, REFUSED_READ_ONLY, REFUSED_SECTOR, BTN_OK, BTN_THESE_ARE_RIGHT, PLAN_FAILED_TITLE, PLAN_FAILED_WHY, PLAN_FAILED_TODO, NO_LAYOUT_TITLE, NO_LAYOUT_WHY, NO_LAYOUT_TODO, NO_LAYOUT_ON_STICK_WHY, NO_LAYOUT_ON_STICK_TODO, LAYOUT_NONE_TYPED, LAYOUT_NO_ID, LAYOUT_NO_HOLT, LAYOUT_NOT_WRITTEN, HEADERS_TITLE, HEADERS_TEXT, HEADERS_FAILED_TITLE, HEADERS_FAILED_WHY, HEADERS_FAILED_TODO, HEADERS_MISMATCH_STICK_TODO, HEADERS_MISMATCH_UNASKED_TODO, LAYOUT_DIFFERS, HEADERS_NO_REPO, HEADERS_NOT_WRITTEN, SNAP_LAYOUT_TITLE, SNAP_LAYOUT_TEXT, SNAP_LAYOUT_FAILED_TITLE, SNAP_LAYOUT_FAILED_WHY, SNAP_LAYOUT_FAILED_TODO, SNAP_LAYOUT_NOT_WRITTEN, LAYOUT_MISSING_TITLE, LAYOUT_MISSING_UNCHECKED, LAYOUT_MISSING_WHY, LAYOUT_MISSING_TODO, UNCHECKED, UNCHECKED_AFTER, NO_LAYOUT_IN_BACKUP_WHY, NO_LAYOUT_IN_BACKUP_TODO, LAYOUT_NONE_TYPED_IN_BACKUP, NO_LAYOUT_NOTICE_TITLE, ADVICE_ROOM, ADVICE_TOO_BIG, ADVICE_NONE, FROM_BACKUP, NOT_FROM_BACKUP, NOT_FROM_BACKUP_TOO_BIG, NO_LAYOUT_ON_STICK_FIRST, NO_LAYOUT_ON_STICK_FIRST_TOO_BIG, NO_LAYOUT_IN_BACKUP_FIRST, NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG, SHELL_LOOKS, ONE_DISK_KEYS, PUT_IT_ON, NO_SERIAL, NO_CANDIDATES, CANT_RESIZE_WHY, MUCH_SMALLER, A_LITTLE_SMALLER, TOO_SMALL, BIGGER, LITTLE_SMALLER_TITLE, LITTLE_BIGGER_TITLE, MUCH_SMALLER_TITLE, MUCH_BIGGER_TITLE, OFFER_KEYS, SLACK_TEXT, OR_ANOTHER, BTN_SHRINK, BTN_GROW, BTN_KEEP_SIZES, BTN_ANOTHER_DISK, DECIDE_WHY, BEYOND_LIMIT, NO_FIT_ON_STICK, NO_FIT_SMALLER, CHOOSE_ANOTHER, CHOOSE_ONE_FIRST, PASS_NEW, PASS_KEPT_HEADER, PASS_RESUME, LABEL_PASSPHRASE, LABEL_AGAIN, PASSPHRASE_KEYS, PASS_EMPTY, PASS_MISMATCH, BOOT_KB_TITLE, KEYS_DIFFER_TITLE, KEYS_DIFFER_KEYS, BTN_TYPE_ANOTHER, BTN_KEEP_THIS_ONE, PASS_TYPE_ANOTHER, KEY_BLOCKED_TITLE, KEY_FILE_ELSEWHERE, KEY_BLOCKED_TODO, RESUME_TITLE, STARTED_NOT_FINISHED, RESUME_CHOICES, BTN_GO_ON, BTN_START_AGAIN, REVIEW_TITLE, REVIEW_KEYS, REVIEW_ERASE, REVIEW_ERASE_PLAIN, WORD_ERASED, WORD_WRITTEN, WORD_GOES_ON, CHANGES, CHANGES_NONE, NO_PROBLEMS, THIS_STICK, NOTHING_ELSE, NOTHING_CHANGED, CHANGE_PASSPHRASE, NO_OTHER_FS, BTN_RESTORE, BTN_RESTORE_NOW, BTN_SHOW_WHAT, BTN_COMMANDS, BTN_EVERY_COMMAND, REVIEW_PROBLEM_TITLE, REVIEW_PROBLEM_WHY, ERASE_PROBLEM_WHY, REVIEW_PROBLEM_TODO, LV_UNREAD_TODO, BTN_ACCEPT_EMPTY, ACCEPT_EMPTY_TITLE, BTN_LEAVE_EMPTY, BTN_ERASE_ONLY_COPY, ONLY_COPY_TODO, ONLY_COPY_LVS_TODO, ONLY_COPY_LVS_APART_TODO, MD_PARTITIONS_TODO, MD_PARTITIONS_APART_TODO, ONLY_COPY_TITLE, LEFT_OUT_TODO, LEFT_OUT_TITLE, ONLY_COPY_SEED_TITLE, ONLY_COPY_PART_TITLE, BTN_ERASE_IT, FS_UNRECOGNISED_TODO, FS_UNRECOGNISED_TITLE, ZFS_STALE_POOL_TODO, ZFS_STALE_POOL_TITLE, UNREAD_TITLE, UNREAD_TODO, BOOT_AREA_TODO, BOOT_AREA_TOO_BIG_TODO, BTN_WITHOUT_BOOT_AREA, BOOT_AREA_TITLE, BTN_YES_GO_ON, BOOT_AREAS_AGAIN, BTN_TO_DO, TO_DO_TITLE, BTN_DONT, BTN_TO_DISKS, LEAVE_OUT_TITLE, BTN_LEAVE_OUT, BTN_TO_LEAVE_OUT, LEAVE_OUT_TODO, LEAVE_OUT_IMAGES_TODO, OR_LEAVE_OUT_TODO, LEAVE_OUT_VG_TITLE, WHICH_VG_TITLE, WHICH_VG, BTN_TO_LEAVE_OUT_VG, LEAVE_OUT_VG_TODO, VG_NEEDED_TODO, VG_ONLY_COPY_TODO, VGS_MISSING, BTN_MISSING, MISSING_TITLE, LEFT_OUT_ROW, PLAIN_LEFT_OUT, BYSTANDER_TITLE, A_DISK_LEFT_ALONE, BYSTANDER_WHY, BYSTANDER_TODO, BYSTANDER_NEEDED_TODO, BTN_TO_PASSPHRASES, BTN_TO_RESUME, RESUME_KEYS, REVIEW_KEYS_DRY, REVIEW_NO_ROWS, YZ_SWAPPED_BOOT, DECIDE_KEYS, MUCH_BIGGER_KEYS, COMMANDS_TITLE, OPEN_HEAD, OPEN_NOTHING, OPEN_UNLISTED, OPEN_THEN, ADVANCED_FS_TITLE, ADVANCED_FS_TEXT, ADVANCED_FS_AFTER, AS_IT_WAS, CHANGED, CANT_CHANGE, BTN_UNDO_ALL,
    RAW_MISSING_TODO,
    RESTORE_AFTER, DRY_AFTER, RESTORE_KEYS, BTN_CANCEL, BTN_STOP_PLAIN, BTN_LOG, NOW_STARTING, NOW_STOPPING, NOW_BETWEEN, NOTHING_TO_DO, FAILED_WORD, STOPPED_WORD, LESS_THAN_A_MINUTE, STOP_TITLE, STOP_SNAPSHOTS, DRY_ASK_AGAIN, DRY_STOP_TITLE, DRY_STOP_TEXT, BTN_KEEP_GOING, BTN_STOP, STOP_KEYS, STOP_FAILED_TITLE, STOP_NO_PID, STOP_NO_LOCK, STOP_LOCK_OTHER, STOP_NOT_SENT, LOG_TITLE, DRY_LOG_TITLE, LOG_NONE,
    DONE_PASSPHRASE, AFTER_FIRST, LOG_NO_HOLT_LOG, LOG_NO_FOLDER, LOG_NOT_READ, LOGS_CLOCK_SHORT, BTN_RESTART, BTN_POWER_OFF, BTN_RESTART_ANYWAY, BTN_SHOW_COMMANDS, BTN_LEAVE, DONE_KEYS, SCR_RESTART, RESTART_TITLE, RESTART_TEXT, BTN_WARNINGS, WARNINGS_KEY, WARNINGS_TITLE, RESTART_KEYS, DRY_DONE_KEYS, STICK_IN_TITLE, STICK_IN, OFF_FAILED_TITLE,
    STOPPED_EARLY, STOPPED_BY_YOU, BTN_HELP, FAILURE_KEYS, POWER_OFF_TITLE, POWER_OFF_TEXT, POWER_OFF_SNAPSHOTS, POWER_OFF_SNAPSHOTS_FIRST, NO_REST, NO_GO_ON, PASSWORD_AGAIN_TITLE, NOT_STARTED, BAD_EVENTS, NO_END, NOT_ASKED, UNCLEAR, BTN_FIRST, ATTACHED_NO_RETRY,
    STICK_GONE, BTN_NO_ENTRY, BTN_PASSPHRASE_AGAIN, HELP_KEYS, BOOT_TITLE, BOOT_WHY_UEFI, BOOT_TODO_UEFI, BOOT_WHY_BIOS, BOOT_TODO_BIOS, NO_ENTRY_TITLE, NO_ENTRY_TEXT, PASSPHRASE_TITLE_HELP, PASSPHRASE_WHAT, PASSPHRASE_WHY, PASSPHRASE_TODO, COPY_TITLE, COPY_WHAT, COPY_WHY, COPY_TODO, LOCK_TITLE, LOCK_WHAT, LOCK_WHY, LOCK_TODO, STOPPED_TITLE, STOPPED_WHAT, BOOT_WHY_READ_ONLY, NO_NEXT_TITLE, NO_NEXT, MOVED_TITLE, WORD_SIZE, WORD_MODEL, WORD_LINK, WORD_SERIAL, MOVED_WHY, MOVED_TODO, WIPE_UNSURE, STOPPED_TODO, TODO_START_AGAIN, TODO_ERASE_AGAIN, TODO_CONFIRM_AGAIN, POWER_OFF_NOT_ERASED, POWER_OFF_UNSURE, GENERAL_TODO_REPORT, CHECKS_TITLE, CHECKS_WHY, CHECKS_TODO, GENERAL_TITLE, GENERAL_WHY, GENERAL_TODO, REPORT_TODO, REFUSED_TODO, RAW_FAILED_TITLE, RAW_TAIL, RAW_STDERR, EARLIER_TITLE, BTN_FOLLOW, EARLIER_UNKNOWN_TITLE,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Clean;

    /// An own disk by what it held, as `disks::role` says it.
    #[test]
    fn an_own_disk_is_named_by_what_it_held() {
        for (role, own) in [(ROLE_SYSTEM, "own system disk"), ("/srv", "own /srv disk"), ("/srv, /home", "own /srv, /home disk"), (ROLE_NOTHING, "own disk")] {
            assert_eq!(own_disk_review("CT1000P3PSSD8", "lovelace", role, "22 Nov 2026"), format!("The CT1000P3PSSD8 is lovelace's {own}: anything saved on it after 22 Nov 2026 is lost."));
            assert_eq!(
                own_disk(1, "lovelace", role, "22 Nov 2026"),
                format!("Old disk 1 is lovelace's {own}.  It will be erased and refilled from the 22 Nov 2026 backup: anything saved on it after that is lost.")
            );
        }
        let both = [("CT1000P3PSSD8".to_string(), ROLE_SYSTEM.to_string()), ("ST8000VN004-2M2101".to_string(), ROLE_NOTHING.to_string())];
        assert_eq!(
            own_disks_review(&both, "lovelace", "22 Nov 2026"),
            "Anything saved after 22 Nov 2026 on lovelace's own disks is lost: the CT1000P3PSSD8 (the system) and the ST8000VN004-2M2101 (nothing mounted from it)."
        );
    }

    #[test]
    fn every_string_is_clean_as_it_is() {
        for s in ALL {
            assert_eq!(Clean::text(s, usize::MAX).as_str(), *s);
            assert!(s.is_ascii(), "{s:?}: plain ASCII, so every console shows it");
        }
        for s in [
            machine_here("x", "y"),
            holt_lacks(LACKS_ONLY_DISK),
            holt_lacks(LACKS_WIPE_SECRET),
            holt_lacks_what(LACKS_SSH_KEY),
            holt_no_sftp_what("lovelace", "sftp://nas.local/backotter/lovelace"),
            found_of(&["lovelace".to_string(), "babbage".to_string()]),
            done_title_missing("lovelace"),
            snapshots_missing(1, false, false),
            snapshots_missing(2, true, true),
            snapshots_no_go("x"),
            password_again(true, true),
            password_again(false, false),
            no_go_on(NO_GO_ON),
            go_on_refused("x"),
            resume_choices_ask_again(&resume_choices_snapshots()),
            store_kept("WD Elements 25A3, 4.00 TB", "/run/bko-store/sdb4"),
            drive_labelled("BKO BACKUP"),
            drive_by_uuid("ABCD-1234"),
            drive_serial("WX12"),
            drive_missing("lovelace", "the drive labelled BKO (ext4)"),
            drive_locked("lovelace", "the drive labelled BKO (encrypted, ext4)", "/dev/sdb1", "bko-sdb1"),
            drive_unlocked("lovelace", "the drive labelled BKO (encrypted, ext4)", "/dev/sdb1", "bko-sdb1"),
            drive_no_backups("lovelace", "the drive labelled BKO (ext4)", "WD Elements 25A3, 4.00 TB"),
            drive_several("lovelace", "the drive labelled BKO (ext4)", 2),
            drive_cant_look("lovelace", "the drive labelled BKO (ext4)"),
            kept_on_drive("lovelace", "WD Elements 25A3, 4.00 TB", "/run/bko-store/sdb4/backotter/machines/x/repo"),
            kept_on_drive_rw("lovelace", "WD Elements 25A3, 4.00 TB", "/mnt/backotter/machines/x/repo"),
            drive_guessed("1b2c3d4e-0000-4000-8000-000000000001"),
            drive_cant_read("lovelace", "the drive labelled BKO (xfs)", "/dev/sdb1", Some("mount: wrong fs type")),
            drive_cant_read("lovelace", "the drive labelled BKO (xfs)", "/dev/sdb1", None),
            drive_copies("lovelace", "the drive labelled BKO (ext4)", &["WD Elements 25A3, 4.00 TB".to_string(), "/dev/sdc1".to_string()]),
            opening_store("lovelace", "WD Elements 25A3, 4.00 TB"),
            which_store_text(2),
            which_store_failed_text(1, &["babbage"]),
            which_store_failed_text(2, &["babbage", "turing"]),
            which_store_none_text(false, &["babbage"]),
            which_store_none_text(true, &["babbage", "turing"]),
            which_failed_row("babbage    ", "repo_error"),
            which_failed_line("babbage", STORE_ERROR, "repo_error"),
            which_failed_why("babbage", STORE_TIMED_OUT, "timeout"),
            layout_from_old(Some("22 Nov 2026 01:00 UTC")),
            layout_from_old(None),
            network_text("x", "y"),
            login_refused_what("nas.local", "root"),
            key_changed_what("nas.local"),
            key_unknown_what("nas.local"),
            hostkey_asking("nas.local"),
            hostkey_title("nas.local"),
            hostkey_text("nas.local", "SHA256:x", "/etc/ssh/ssh_host_ed25519_key.pub"),
            login_title("nas.local"),
            rest_login_text("lovelace", "nas.local", "m"),
            rest_refused_why("m"),
            holt_no_login_what("lovelace", "rest:https://m@nas.local/lovelace"),
            login_text("nas.local", "root"),
            offer("lovelace", "German", "de, nodeadkeys", "English (US)"),
            report_in_ram("/run/bko-rescue/reports/x"),
            stop_text("lovelace", true, Erase::Over),
            stop_text("lovelace", true, Erase::NotYet),
            stop_text("lovelace", true, Erase::Begun),
            stop_text("lovelace", true, Erase::Asked),
            problem_title(MAY_RUN_TITLE),
            may_run("bko-rescue-load-411-1", "no answer in 60 s"),
            may_run_yet("lovelace", "bko-rescue-load-411-1"),
            problem_title(CANT_FOLLOW_TITLE),
            cant_follow("lovelace", "/run/bko-rescue/s-411-0/events-1: No such file or directory (os error 2)"),
            cant_follow_open("lovelace", 411, "/run/bko-rescue/s-411-0/events-1: No such file or directory (os error 2)"),
            ASKING_SYSTEMD.to_string(),
            open_check("/dev/md/1"),
            open_stdin(412),
            row_cant_resize("/", Some("41.7 GB")),
            cant_resize(CANT_RESIZE_WHY, "/", Some("41.7 GB")),
            dry_done(92, None),
            dry_done(92, Some(("184,233 files, 41.7 GB", 0))),
            dry_done(92, Some(("184,233 files, 41.7 GB", 1))),
            token_tpm2("cryptroot"),
            log_on_stick_at("lovelace", "backotter/machines/x", "20261123T141812Z.log.gz"),
            log_in_ram_short("/run/bko-rescue/restore-logs/20261123T141812Z.log.gz"),
            logs_clock("2000-01-01 00:03:12", "2026-11-23 14:18:12"),
            logs_clock("2000-01-01 00:03:12", "2000-01-01 00:03:12"),
            earlier("lovelace", Some(4711)),
            earlier("lovelace", None),
            step_title("lovelace", true),
            step_text("lovelace", true),
            step_text("lovelace", false),
            warned(1, false),
            warned(1234, true),
            warned_see(1),
            warned_see(1234),
            warned_more(1234),
            step_elsewhere(true),
            step_elsewhere(false),
            go_on_there(4711),
            restart_there(4711),
            now_next(4711),
            earlier_open("lovelace", 4711),
            earlier_unknown("lovelace"),
            old_disk(1, "Samsung SSD 870 EVO 500GB", "500 GB", ROLE_SYSTEM),
            shrink_text(true, "/", "465 GB", "445 GB", "4.3", Some("41.7 GB"), true),
            shrink_text(true, "/", "465 GB", "45 GB", "90", Some("41.7 GB"), false),
            review_head("lovelace", Some("Debian 13"), None, "22 Nov 2026 02:00 CET", Some("61.2 GB"), false),
            review_head("lovelace", Some("Debian 13"), Some(INCOMPLETE), "22 Nov 2026 02:00 CET", Some("61.2 GB"), false),
            scan_failed("it took too long, and was stopped"),
            scan_skipped(&["sdc1".to_string(), "sdd2".to_string()]),
            gaps_text("22 Nov 2026 02:00 CET", &[Gap::Partial(Some(3)), Gap::LeftOut("/home".into()), Gap::Degraded("md0".into()), Gap::Refused, Gap::Asks]),
            boot_kb("lovelace", "German", "English (US)", Some("German"), Some(YZ_SWAPPED_BOOT), None),
            boot_kb("lovelace", "English (US)", "German", None, None, Some("the passphrase for /home")),
            kb_start_differs("English (US)", "lovelace", &["English (US)".to_string(), "German".to_string()]),
            passphrase_for(&["cryptroot".to_string()], &[]),
            keys_differ("lovelace", &["English (US)".to_string(), "German".to_string()], "English (US)", &moved_list(&['#', '@', 'y']), &moved_list(&['\u{e4}', '\u{20ac}']), true),
            by_size_text("12.9 GB vdb"),
            by_size_tail("12.9 GB vdb", true),
            review_unshown("sdq"),
            bystander_what("the KINGSTON SA400S37480G", "x"),
            leave_out(Some("Ubuntu Core"), &[old_disk_named(2, "WDC WD20EFRX-68EUZN0", "2.00 TB", "/srv")], None),
            leave_out(None, &["Old disk 2".to_string(), "Old disk 3".to_string(), "Old disk 4".to_string()], None),
            leave_out(None, &["Old disk 2".to_string(), "Old disk 3".to_string()], Some(&["nas/a".to_string(), "nas/b".to_string()])),
            only_copy(Lack::Unmounted, "sdb2", Some("ext4"), Some("/data"), Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None),
            only_copy(Lack::Unmounted, "sdb2", None, None, None, None),
            only_copy(Lack::Hidden, "sdb2", None, None, None, Some("mount it elsewhere")),
            only_copy(Lack::HiddenPart, "sdb2", None, None, None, None),
            only_copy(Lack::Part, "sdb2", None, None, None, Some("mount it whole")),
            only_copy(Lack::OwnTree, "sdb2", None, None, None, None),
            only_copy(Lack::UnmountedApart, "sdb2", None, None, None, None),
            only_copy(Lack::Fuse, "sdb2", None, None, None, None),
            only_copy(Lack::Unknown, "sdb2", None, None, None, None),
            only_copy_todo(Lack::Hidden, Some("mount it elsewhere")),
            only_copy_todo(Lack::HiddenPart, None),
            only_copy_todo(Lack::OwnTree, None),
            comes_back_without("sdb2"),
            come_back_without(3),
            left_out("sdb2 (ntfs \"Windows\", 300 GiB), ZFS dataset tank/old", "the WDC WD20EFRX-68EUZN0 (sdb)"),
            only_copy_seed(None, false, "sdb2", None),
            only_copy_seed(None, true, "sdb2", None),
            only_copy_seed(Some(Lack::Hidden), false, "sdb2", Some("mount it elsewhere")),
            only_copy_seed(Some(Lack::HiddenPart), false, "sdb2", None),
            only_copy_seed(Some(Lack::OwnTree), false, "sdb2", None),
            only_copy_seed(Some(Lack::Unknown), false, "sdb2", None),
            only_copy_seed(Some(Lack::Unknown), true, "sdb2", None),
            only_copy_seed_todo(false, false),
            only_copy_seed_todo(true, false),
            only_copy_seed_todo(true, true),
            only_copy_seed_todo(false, true),
            seed_comes_back_empty("sdb2", false),
            seed_comes_back_empty("sdb2", true),
            md_partitions("md0", "md0p2 (ext4)", false, Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None, false, false),
            md_partitions("md0", "md0p2 (ext4), md0p3 (xfs)", true, None, Some("sdb1 can't be read"), false, false),
            md_partitions("md0", "md0p2 (ext4), md0p3 (xfs)", true, None, None, true, true),
            pool_todo(None),
            pool_todo(Some("mount them")),
            pool_problem_what(Some("rpool"), 300),
            pool_problem_what(None, 300),
            is_gone("sdb2"),
            pool_data(Some("rpool"), "rpool/data/vm-100-disk-0", false, None, true, false, Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None, false),
            pool_data(Some("rpool"), "rpool/ROOT/old, rpool/ROOT/older", true, Some("mount them"), false, false, None, None, true),
            pool_data(None, "rpool/ROOT/old", false, Some("unmount what hides it"), true, true, None, Some("sdb1 can't be read"), false),
            only_copy_undated(Lack::Unmounted, "sdb2", Some("vfat"), Some("/data"), Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None),
            only_copy_undated(Lack::Hidden, "sdb2", None, None, None, Some("mount it elsewhere")),
            only_copy_undated(Lack::HiddenPart, "sdb2", None, None, None, None),
            only_copy_undated(Lack::Part, "sdb2", None, None, None, Some("mount it whole")),
            only_copy_undated(Lack::OwnTree, "sdb2", None, None, None, None),
            only_copy_undated(Lack::UnmountedApart, "sdb2", None, None, None, None),
            only_copy_undated(Lack::Fuse, "sdb2", None, None, None, None),
            only_copy_undated(Lack::Unknown, "sdb2", None, None, None, None),
            unread(Lack::Unmounted, "sdb2", Some("ext4"), Some("/data"), Some("the WDC WD20EFRX-68EUZN0 (sdb)"), "sdb2 can't be read at byte 0 (x)", None),
            unread(Lack::HiddenPart, "sdb2", None, None, None, "x", None),
            unread(Lack::OwnTree, "sdb2", None, None, None, "x", None),
            unread(Lack::Unmounted, "sdb2", None, None, None, "x", Some(&old_pool(None, None))),
            fs_unrecognised("sd0d", Some("gefs"), Some("/data"), true),
            fs_unrecognised("vg/x", None, None, false),
            raw_missing("pve/vm-101-disk-0", Some("/data")),
            raw_missing("pve/vm-101-disk-0", None),
            zfs_stale_pool("vdb1", Some("rpool"), Some("900"), Some("777"), Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None),
            zfs_stale_pool("vdb1", None, None, None, None, None),
            zfs_stale_pool("dm-3", Some("rpool"), Some("900"), Some("777"), Some("the WDC WD20EFRX-68EUZN0 (sdb)"), Some(&stale_pool_container("crypto_LUKS", Some("sdb2")))),
            zfs_stale_pool("md127", None, None, None, None, Some(&stale_pool_container("linux_raid_member", None))),
            stale_pool_container("other", None),
            zfs_not_imported("vdb1", Some("tank"), Some("900")),
            zfs_not_imported("vdb1", None, None),
            boot_area("vdb2", "esp", true, "unsure", false, Some("put it there")),
            boot_area("dk0", "esp", false, "yes", true, None),
            boot_area("vtbd0p1", "boot_code", false, "yes", false, None),
            boot_area("vda", "boot_areas", false, "no", false, None),
            boot_area_change("vda"),
            boot_area_again("vdb2", "put it there"),
            boot_areas_short("vdb2", 1),
            come_back_empty(3, false),
            leave_out_vg("Volume group vg0 was exported.", &[vg_needed("sda3", "the system's / is on it")], &["sdb1 is made and left blank".to_string()], false),
            leave_out_vg("The source has 3 volume groups named vg0.", &[], &["sdb1 is made and left blank".to_string()], true),
            vg_row("sdb1, sdb2", "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"),
            vg_row_mounts(&["/srv".to_string()]),
            vg_row_mounts(&[]),
            vg_back_in("vg0"),
            vg_only_copy("sdb1", "vg0", "vg0/srv", Some("the WDC WD20EFRX-68EUZN0 (sdb)"), None),
            vg_only_copy("sdb1", "vg0", "vg0/srv", None, Some("sdb1 can't be read")),
            vgs_missing_short("vg0", 1),
            left_out_change("Old disk 2 (WDC WD20EFRX-68EUZN0)", None),
            left_out_change("Old disk 2 (WDC WD20EFRX-68EUZN0)", Some(&["nas/a".to_string()])),
            opens_disks(&["the system disk (CT1000P3PSSD8)".to_string(), "the /srv disk (WDC WD20EFRX-68EUZN0)".to_string()]),
            own_disks_review(&[("CT1000P3PSSD8".to_string(), ROLE_SYSTEM.to_string()), ("WDC WD20EFRX-68EUZN0".to_string(), "/srv".to_string())], "lovelace", "22 Nov 2026"),
            headers_failed("x"),
            layout_from_stick("20 Nov 2026 03:00 CET"),
            snap_layout_failed("x"),
            layout_not_back("French (AZERTY) (fr)", "an unknown layout"),
            layout_missing_since("1 Dec 2026 03:00 CET"),
            left_out_why(Some("stick_full"), Some(20 << 20), false),
            left_out_why(Some("system_too_big"), Some(70 << 20), false),
            left_out_why(None, None, true),
            no_layout_notice("lovelace", "x.", true, ADVICE_ROOM, false),
            no_layout_notice("lovelace", "x.", false, "", false),
            no_layout_notice("lovelace", "x.", false, ADVICE_TOO_BIG, true),
            no_layout_todo(NO_LAYOUT_ON_STICK_FIRST, ADVICE_NONE),
            no_layout_todo(NO_LAYOUT_IN_BACKUP_FIRST, ""),
            no_layout_todo(NO_LAYOUT_ON_STICK_FIRST_TOO_BIG, ADVICE_TOO_BIG),
            no_layout_todo(NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG, ADVICE_TOO_BIG),
            stays(Some("/"), "x"),
            grow_row("sda3", "965 GB", true),
            much_bigger_text("500 GB", "/", Some(("465 GB", "2.20 TB")), None, Some("1.80 TB")),
            grows("sda3", "4.0", "465 GB", "965 GB", true, true, Some("/")),
        ] {
            assert_eq!(Clean::text(&s, usize::MAX).as_str(), s);
        }
    }

    /// Every gap is named, long lists cut after three.
    #[test]
    fn what_a_backup_lacks_in_words() {
        let left = |v: &[&str]| v.iter().map(|x| Gap::LeftOut(x.to_string())).collect::<Vec<_>>();
        let t = gaps_text("22 Nov 2026 02:00 CET", &left(&["/a", "/b", "/c", "/d", "vg0/e"]));
        assert_eq!(t, "The backup of 22 Nov 2026 02:00 CET:\n- Left out of it, so empty after a restore: /a, /b, /c and 2 more.\n\nChoosing it erases nothing yet.  Use this backup all the same?");
        assert!(gaps_text("x", &left(&["/a", "/b"])).contains(": /a and /b."));
        assert!(gaps_text("x", &[Gap::Partial(Some(1))]).contains("whole when it was made: 1.  "));
        assert!(gaps_text("x", &[Gap::Partial(None)]).contains("whole when it was made: an unknown number.  "));
        assert!(gaps_text("x", &[Gap::Degraded("md0".into())]).contains("made: md0.  Restored here, it may be degraded again, or the restore is refused.  \"Restore this PC\""));
        assert!(gaps_text("x", &[Gap::Refused]).contains("a restore refuses it as it is") && gaps_text("x", &[Gap::Asks]).contains("needs a decision from you"));
    }

    /// Open question 47: the characters named, the rest counted.
    #[test]
    fn the_moved_characters_named() {
        assert_eq!(moved_list(&[]), "");
        assert_eq!(moved_list(&['y']), "y.");
        assert_eq!(moved_list(&['@', 'y', 'z']), "@, y and z.");
        assert_eq!(moved_list(&['\u{7}', '\u{a0}', char::REPLACEMENT_CHARACTER]), "U+0007, U+00A0 and U+FFFD.");
        // Review: what a screen can't draw, or draws as `?` in DEC or
        // ASCII, is named by its code too.
        assert_eq!(moved_list(&['\u{df}', '\u{e4}', '\u{ad}', '\u{200b}', '\u{20ac}']), "\u{df} (U+00DF), \u{e4} (U+00E4), U+00AD, U+200B and U+20AC.");
        let text = Clean::text(&moved_list(&['\u{e4}', '\u{20ac}']), usize::MAX);
        let dec: String = text.as_str().chars().map(|c| crate::text::shown(c, crate::term::out::Lines::Dec)).collect();
        assert_eq!(dec, "? (U+00E4) and U+20AC.");
        let many: Vec<char> = "!\"#&'()*+-/:;<=>".chars().collect();
        assert_eq!(moved_list(&many), "!, \", #, &, ', (, ), *, +, -, /, :, and 4 more.");
    }

    /// Review of open question 47: characters US has no key for are told
    /// apart from those only on other keys; three layouts aren't "the
    /// other"; a layout this stick doesn't know is said.
    #[test]
    fn the_keys_differ_words() {
        let two = ["English (US)".to_string(), "German (de)".to_string()];
        let moved = keys_differ("lovelace", &two, "English (US)", "@ and Z.", "", false);
        assert_eq!(moved, "lovelace asks for this passphrase at start-up in English (US), then in German (de).  These characters in it are on other keys in one than in the other: @ and Z.\n\nTyped with the same keys each time, it unlocks at one prompt and not at the other.  Keep it only if you know where each is at every prompt.");
        let none = keys_differ("lovelace", &two, "English (US)", "", "\u{fc} (U+00FC).", false);
        assert_eq!(none, "lovelace asks for this passphrase at start-up in English (US), then in German (de).  These characters in it have no key in English (US): \u{fc} (U+00FC).\n\nAt the English (US) prompt it can't be typed at all, so it never unlocks there: type another without them.");
        let three = ["English (US)".to_string(), "French (fr)".to_string(), "German (de)".to_string()];
        let both = keys_differ("lovelace", &three, "English (US)", "y.", "\u{fc} (U+00FC).", true);
        assert!(both.contains("have no key in English (US): \u{fc} (U+00FC).  These others are on other keys in one than in another: y.  This stick doesn't know the keys of every layout here, so there may be more.\n\nAt the English (US) prompt it can't be typed at all, so it never unlocks there: type another without them.  Typed with the same keys each time, it unlocks at one prompt and not at another."), "{both}");
    }

    /// The grow's words: never "fills the disk" where an MBR entry's reach
    /// stops it, and the mount named as keeping its size where only the
    /// partition grows.
    #[test]
    fn a_grow_says_how_far_and_what_stays() {
        assert_eq!(grow_row("/", "965 GB", false), "Grow / to 965 GB, to fill the disk");
        assert_eq!(grow_row("/", "2.20 TB", true), "Grow / to 2.20 TB, as far as it reaches");
        let t = much_bigger_text("2.50 TB", "/", Some(("465 GB", "2.20 TB")), None, Some("1.80 TB"));
        assert!(t.contains("Or the system partition (/) can grow as far as an MBR partition reaches, leaving 1.80 TB unused:") && !t.contains("fill it"), "{t}");
        assert!(much_bigger_text("500 GB", "/", Some(("465 GB", "965 GB")), None, None).contains("can grow to fill it:"));
        assert!(much_bigger_text("500 GB", "/", None, Some("why"), None).contains("used later.  The system partition (/) can't grow"), "a sentence starts with a capital");
        assert_eq!(stays(Some("/"), "the volume group vg0 grows"), "The system partition (/) keeps its size: bko-holt says the volume group vg0 grows.");
        assert_eq!(stays(None, "x"), "What is on it keeps its size: bko-holt says x.");
        assert_eq!(grows("/", "4.0", "465 GB", "965 GB", true, false, None), "/ grows from 465 GB to 965 GB, to fill the disk, as you chose.");
        assert_eq!(grows("sda3", "4.0", "465 GB", "2.20 TB", true, true, Some("/")), "sda3 grows from 465 GB to 2.20 TB, as far as an MBR partition reaches, as you chose.  / keeps its size: the new room is left inside sda3.");
        assert_eq!(grows("/", "4.9", "465 GB", "490 GB", false, true, None), "/ grows by 4.9 %, from 465 GB to 490 GB.");
        // The LV grown with the partition (`--fit SRC=fill-lv`), as
        // rescue-screens.md draws it.
        let x = GrowLvText { part: "sda3", mount: "/", lv: "vg/root", luks: false };
        assert_eq!(
            much_bigger_lv_text("500 GB", &x, ("465 GB", "965 GB"), ("450 GB", "950 GB"), None),
            "The partitions can stay as they were, with the extra 500 GB left free at the end of the disk.  Or the largest partition (sda3) can grow to fill it, and the system partition (/, LVM's vg/root inside sda3) with it:\n  sda3:  465 GB -> 965 GB\n  /:     450 GB -> 950 GB\nGrown alone, sda3 leaves / its size: the new room stays free in vg.\nThe other partitions stay as they were either way."
        );
        let x = GrowLvText { part: "sda3", mount: "/home", lv: "vg0/home", luks: true };
        let t = much_bigger_lv_text("1.50 TB", &x, ("465 GB", "2.20 TB"), ("400 GB", "2.10 TB"), Some("80.0 GB"));
        assert!(t.contains("Or the largest partition (sda3) can grow as far as an MBR partition reaches, leaving 80.0 GB unused, and /home (LVM's vg0/home inside LUKS on sda3) with it:\n  sda3:   465 GB -> 2.20 TB\n  /home:  400 GB -> 2.10 TB\n"), "{t}");
        assert!(t.contains("Grown alone, sda3 leaves /home its size: the new room stays free in vg0."), "{t}");
        assert_eq!(grow_lv_row("sda3", "/", "vg/root", "950 GB", false), "Grow sda3 and / (vg/root) to fill the disk: / to 950 GB");
        assert_eq!(grow_lv_row("sda3", "/", "vg/root", "2.10 TB", true), "Grow sda3 and / (vg/root) as far as it reaches: / to 2.10 TB");
        // Rows longer than a list row takes (review of 2026-12-10): the
        // LV's name goes, then how far; the new size always stays.
        assert_eq!(grow_lv_row("sda3", "/", "ubuntu-vg/ubuntu-lv", "948 GB", false), "Grow sda3 and / to fill the disk: / to 948 GB");
        assert_eq!(grow_lv_row("nvme0n1p3", "/", "vg/root", "2.10 TB", true), "Grow nvme0n1p3 and / as far as it reaches: / to 2.10 TB");
        assert_eq!(grow_lv_row("nvme0n1p3", "/srv/data", "data-vg/srv", "2.10 TB", true), "Grow nvme0n1p3 and /srv/data: /srv/data to 2.10 TB");
        for (p, m, lv) in [("sda3", "/", "kali-vg/root"), ("nvme0n1p3", "/", "ubuntu-vg/ubuntu-lv"), ("nvme0n1p3", "/var/lib/docker", "vg/docker")] {
            for short in [false, true] {
                let r = grow_lv_row(p, m, lv, "2.10 TB", short);
                assert!(r.chars().count() <= ROW_TEXT && r.ends_with(&format!("{m} to 2.10 TB")), "{r}");
            }
        }
        // The body shortened: the last sentences go first.
        let x = GrowLvText { part: "sda3", mount: "/", lv: "vg/root", luks: false };
        let one = much_bigger_lv_text_short("500 GB", &x, ("465 GB", "965 GB"), ("450 GB", "950 GB"), None, 1);
        assert!(one.ends_with("stays free in vg.") && !one.contains("The other partitions"), "{one}");
        let two = much_bigger_lv_text_short("500 GB", &x, ("465 GB", "965 GB"), ("450 GB", "950 GB"), None, 2);
        assert!(two.ends_with("/:     450 GB -> 950 GB"), "{two}");
        assert_eq!(
            grows_lv("sda3", "465 GB", "965 GB", "/", "vg/root", "450 GB", "950 GB", false),
            "sda3 grows from 465 GB to 965 GB, to fill the disk, and / (vg/root) from 450 GB to 950 GB with it, as you chose."
        );
        assert!(grows_lv("sda3", "465 GB", "2.20 TB", "/", "vg/root", "450 GB", "2.10 TB", true).contains("2.20 TB, as far as an MBR partition reaches, and /"));
    }
}
