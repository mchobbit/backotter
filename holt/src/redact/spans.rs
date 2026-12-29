pub(super) fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

pub(super) fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// The bytes that `h` spells in hex.  It never fails: what is no hex digit
/// counts as 0, and so does the low half that an odd last digit lacks.
pub(super) fn hex_bytes(h: &str) -> Vec<u8> {
    h.as_bytes()
        .chunks(2)
        .map(|pair| {
            let low = pair.get(1).map_or(0, |&c| hex_val(c));
            (hex_val(pair[0]) << 4) | low
        })
        .collect()
}

/// The UUID-shaped runs in `s`: 8-4-4-4-12 hex digits, not inside a longer
/// run of letters and digits.
pub(super) fn uuid_spans(s: &str) -> Vec<(usize, usize)> {
    pattern_spans(s, &[8, 4, 4, 4, 12], b'-', is_hex)
}

/// The LVM UUIDs in `s`. Hyphenated words and hex numbers can have that shape
/// too, so one needs a digit and a letter past f.
pub(super) fn lvm_spans(s: &str) -> Vec<(usize, usize)> {
    let mut spans = pattern_spans(s, &[6, 4, 4, 4, 4, 4, 6], b'-', is_alnum);
    spans.retain(|&(start, end)| {
        let id = &s.as_bytes()[start..end];
        id.iter().any(u8::is_ascii_digit) && id.iter().any(|&c| c != b'-' && !is_hex(c))
    });
    spans
}

/// The UUIDs in `s` as mdadm writes them: four times 8 hex digits, with ':'.
pub(super) fn md_spans(s: &str) -> Vec<(usize, usize)> {
    pattern_spans(s, &[8, 8, 8, 8], b':', is_hex)
}

/// Where `s` has groups of `ok` bytes, as long as `groups` says and with
/// `sep` between them: from the left, never overlapping.
pub(super) fn pattern_spans(
    s: &str,
    groups: &[usize],
    sep: u8,
    ok: fn(u8) -> bool,
) -> Vec<(usize, usize)> {
    // autorewritten
    let text = s.as_bytes();
    let len = groups.iter().sum::<usize>() + groups.len() - 1;
    // With such a neighbour it's a part of something longer. A '-' may stand
    // beside it: names are glued together with those.
    let continues = |c: u8| is_alnum(c) || (sep == b':' && c == b':');
    let mut spans = Vec::new();
    let mut start = 0;
    while start + len <= text.len() {
        let end = start + len;
        // The neighbours first: this runs at every byte of a dump, and they
        // rule out most places at once.
        let alone = (start == 0 || !continues(text[start - 1]))
            && text.get(end).is_none_or(|&c| !continues(c));
        if alone && fits(&text[start..end], groups, sep, ok) {
            spans.push((start, end));
            start = end;
        } else {
            start += 1;
        }
    }
    spans
}

/// Whether `t` starts with `groups` of `ok` bytes, `sep` between them. It
/// must be at least that long.
fn fits(t: &[u8], groups: &[usize], sep: u8, ok: fn(u8) -> bool) -> bool {
    // autorewritten
    let mut at = 0;
    for (n, len) in groups.iter().enumerate() {
        if n > 0 {
            if t[at] != sep {
                return false;
            }
            at += 1;
        }
        if !t[at..at + len].iter().all(|&c| ok(c)) {
            return false;
        }
        at += len;
    }
    true
}

/// A MAC address with separators, 17 bytes long: the groups for `fits`.
const SIX_PAIRS: [usize; 6] = [2; 6];

/// The MAC addresses in `s`, rule by rule, a rule's prefixes one by one, and
/// then by position. Two rules can give the same one.
pub(super) fn mac_spans(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let plain = pattern_spans(s, &SIX_PAIRS, b':', is_hex);
    let mut beside_colons = macs_beside_colons(s);
    beside_colons.retain(|span| plain.binary_search(span).is_err());
    [
        plain,
        efi_macs(s),
        beside_colons,
        bootif_macs(s),
        dracut_macs(s),
        card_name_macs(s),
    ]
    .concat()
}

/// Whether `s` starts with a MAC address without separators: 12 hex digits,
/// not 13.
fn starts_with_bare_mac(s: &str) -> bool {
    s.bytes().take_while(|&c| is_hex(c)).count() == 12
}

/// EFI's "MAC:525400123456" (a PXE entry's description) and "MAC(5254...".
fn efi_macs(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let mut spans = Vec::new();
    for prefix in ["MAC:", "MAC("] {
        for (i, _) in s.match_indices(prefix) {
            let start = i + prefix.len();
            if starts_with_bare_mac(&s[start..]) {
                spans.push((start, start + 12));
            }
        }
    }
    spans
}

/// MACs by the runs of hex digits and colons: each run is taken as a whole and
/// judged by its parts. This finds the ones beside a colon of the text's, which
/// the plain pattern refuses, but plain ones too: `mac_spans` drops those that
/// the pattern has already.
fn macs_beside_colons(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let in_run = |c: char| c.is_ascii_hexdigit() || c == ':';
    let all_pairs = |parts: &[&str]| parts.iter().all(|part| part.len() == 2);
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(skipped) = s[at..].find(in_run) {
        let start = at + skipped;
        let run = s[start..].split(|c| !in_run(c)).next().unwrap_or("");
        at = start + run.len();

        // One colon behind is the text's: "authenticated 52:54:...:56: ok".
        let run = run.strip_suffix(':').unwrap_or(run);
        let end = start + run.len();
        let before = &s[..start];
        let glued = before.ends_with(char::is_alphanumeric);
        let parts: Vec<&str> = run.split(':').collect();
        match parts.len() {
            6 if all_pairs(&parts) && !glued => spans.push((end - 17, end)),
            // A part before the address: none of its own if it's no pair
            // ("addr:52:54:...", "eth0:52:54:..."), the end of a word
            // ("MAC:52:54:...", where the run starts at the A), or the 01
            // that a DHCP client puts there.
            7 if all_pairs(&parts[1..]) && (parts[0].len() != 2 || glued || parts[0] == "01") => {
                spans.push((end - 17, end));
            }
            // A firewall's log line: MAC=, two addresses, the packet's type.
            14 if all_pairs(&parts) && before.ends_with("MAC=") => {
                spans.push((start, start + 17));
                spans.push((start + 18, start + 35));
            }
            _ => {}
        }
    }
    spans
}

/// PXELINUX's BOOTIF=01-52-54-00-12-34-56 on a kernel command line (the
/// first pair is the hardware type).
fn bootif_macs(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let mut spans = Vec::new();
    for (i, prefix) in s.match_indices("BOOTIF=") {
        let start = i + prefix.len() + "01-".len();
        let end = start + 17;
        // `get`: the text can end before that, or have a longer character.
        if s.get(start..end)
            .is_some_and(|mac| fits(mac.as_bytes(), &SIX_PAIRS, b'-', is_hex))
        {
            spans.push((start, end));
        }
    }
    spans
}

/// dracut's ifname=NAME:MAC and ip=...:MTU:MAC on a kernel command line.
fn dracut_macs(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let ends_value = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\\');
    let mut spans = Vec::new();
    for prefix in ["ifname=", "ip="] {
        for (i, _) in s.match_indices(prefix) {
            let start = i + prefix.len();
            let value = s[start..].split(ends_value).next().unwrap_or("").as_bytes();
            let mac = value.len().saturating_sub(17);
            if mac > 0 && value[mac - 1] == b':' && fits(&value[mac..], &SIX_PAIRS, b':', is_hex) {
                spans.push((start + mac, start + value.len()));
            }
        }
    }
    spans
}

/// systemd's names for a card of no known slot: enx525400123456.
fn card_name_macs(s: &str) -> Vec<(usize, usize)> {
    // autorewritten
    let mut spans = Vec::new();
    for prefix in ["enx", "wlx", "wwx"] {
        for (i, _) in s.match_indices(prefix) {
            let start = i + prefix.len();
            let in_word = s[..i].ends_with(char::is_alphanumeric);
            if !in_word && starts_with_bare_mac(&s[start..]) {
                spans.push((start, start + 12));
            }
        }
    }
    spans
}

/// The MAC addresses in an EFI load option (`load_option_hex`: attributes,
/// the device path's length, the description in UTF-16 to its NUL, then
/// the device path): each `MAC()` node's (type 3, subtype 11) first six
/// bytes, as 12 lower-case hex digits, none all zero or all ff, each once.
/// A load option that doesn't parse gives what was read before it stopped.
pub(super) fn load_option_macs(h: &str) -> Vec<String> {
    // autorewritten
    let h = h.trim();
    if h.len() % 2 != 0 || !h.bytes().all(is_hex) {
        return Vec::new();
    }
    let option = hex_bytes(h);
    if option.len() < 6 {
        return Vec::new();
    }
    let path_len = usize::from(u16::from_le_bytes([option[4], option[5]]));
    let described = &option[6..];
    let Some(nul) = described.chunks_exact(2).position(|unit| unit == [0, 0]) else {
        return Vec::new();
    };
    // Behind the path there can be optional data, which is no node.
    let path = &described[2 * nul + 2..];
    let mut path = &path[..path_len.min(path.len())];

    let mut macs = Vec::new();
    while let [kind, subtype, low, high, ..] = *path {
        let len = usize::from(u16::from_le_bytes([low, high]));
        let path_ends = (kind, subtype) == (0x7f, 0xff);
        // A node is at least its own four bytes of head.
        if path_ends || len < 4 || len > path.len() {
            break;
        }
        let (node, rest) = path.split_at(len);
        path = rest;
        if (kind, subtype) == (3, 11) && len >= 10 {
            let mac = &node[4..10];
            let digits: String = mac.iter().map(|byte| format!("{byte:02x}")).collect();
            if mac != [0; 6] && mac != [0xff; 6] && !macs.contains(&digits) {
                macs.push(digits);
            }
        }
    }
    macs
}

/// A user name as /etc/passwd allows it.
pub(super) fn user_like(u: &str) -> bool {
    u.len() <= 32
        && u.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && u.bytes().all(|c| is_alnum(c) || b"_.-".contains(&c))
}

/// The by-id names to look at. The others (wwn-, dm-name-, md-) are passed
/// over.
const BUSES: [&str; 9] = [
    "ata-",
    "scsi-",
    "usb-",
    "nvme-",
    "mmc-",
    "ieee1394-",
    "memstick-",
    "virtio-",
    "cciss-",
];

/// The serial numbers in /dev/disk/by-id links (udev's BUS-MODEL_SERIAL,
/// with spaces as '_') and FreeBSD's diskid/DISK-SERIAL: a device whose
/// serial is nowhere else in the dump (a CD drive, a USB stick) still has
/// it there. Each is given once, udev's first.
pub(super) fn link_serials(s: &str) -> Vec<String> {
    // autorewritten
    let udev = names_in(s, "by-id/").filter_map(udev_serial);
    let freebsd = names_in(s, "diskid/").filter_map(freebsd_serial);
    let mut serials: Vec<String> = Vec::new();
    for serial in udev.chain(freebsd) {
        if serial.len() >= 4 && !serials.iter().any(|known| known == serial) {
            serials.push(serial.to_string());
        }
    }
    serials
}

/// The file names that stand behind `dir` in `s`.
fn names_in<'a>(s: &'a str, dir: &'a str) -> impl Iterator<Item = &'a str> {
    let ends_name = |c: char| c.is_whitespace() || matches!(c, '"' | '/' | ',');
    s.match_indices(dir)
        .filter_map(move |(i, _)| s[i + dir.len()..].split(ends_name).next())
}

fn udev_serial(name: &str) -> Option<&str> {
    let id = BUSES.iter().find_map(|bus| name.strip_prefix(bus))?;
    let (model, last) = strip_part_and_lun(id).rsplit_once('_')?;
    // nvme-MODEL_SERIAL_1: the namespace.
    let is_namespace = last.len() <= 2 && last.bytes().all(|c| c.is_ascii_digit());
    match model.rsplit_once('_') {
        Some((_, serial)) if is_namespace => Some(serial),
        _ => Some(last),
    }
}

fn freebsd_serial(name: &str) -> Option<&str> {
    let id = name.strip_prefix("DISK-")?;
    Some(strip_slice(strip_part_and_lun(id)))
}

/// `id` without its -part3 (udev), then without its -0:0 (a USB LUN).
fn strip_part_and_lun(id: &str) -> &str {
    // autorewritten
    let id = match id.rsplit_once("-part") {
        Some((disk, n)) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => disk,
        _ => id,
    };
    match id.rsplit_once('-') {
        Some((disk, lun))
            if lun.contains(':') && lun.bytes().all(|c| c.is_ascii_digit() || c == b':') =>
        {
            disk
        }
        _ => id,
    }
}

/// `id` without FreeBSD's partition suffix: p2, s1, s1a.
fn strip_slice(id: &str) -> &str {
    let numbered = id.strip_suffix(|c| matches!(c, 'a'..='h')).unwrap_or(id);
    let lettered = numbered.trim_end_matches(|c: char| c.is_ascii_digit());
    let has_number = lettered.len() < numbered.len();
    match lettered.strip_suffix(['p', 's']) {
        Some(disk) if has_number && !disk.is_empty() => disk,
        _ => id,
    }
}
