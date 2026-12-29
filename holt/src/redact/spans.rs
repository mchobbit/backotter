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

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "56ae978f-0d70-49eb-9dd1-19B174F48D8B";
    const LVM: &str = "Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u";
    const MD: &str = "75f651e9:d640a5a9:c9fdc179:785E99B1";
    const MAC: &str = "52:54:00:12:34:aB";

    type Finder = fn(&str) -> Vec<(usize, usize)>;

    /// What a finder found in `s`, as text and in its order.
    fn found(finder: Finder, s: &str) -> Vec<&str> {
        finder(s).into_iter().map(|(a, b)| &s[a..b]).collect()
    }

    /// `mac_spans` finds exactly `want` in each text, @ being `MAC`.
    fn check_macs(table: &[(&str, &[&str])]) {
        for (text, want) in table {
            let text = text.replace('@', MAC);
            let want: Vec<String> = want.iter().map(|w| w.replace('@', MAC)).collect();
            assert_eq!(found(mac_spans, &text), want, "{text}");
        }
    }

    #[test]
    fn hex_digits_and_letters_are_ascii() {
        for c in 0..=u8::MAX {
            let hex = b"0123456789abcdefABCDEF".contains(&c);
            let letter = matches!(c, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z');
            assert_eq!((is_hex(c), is_alnum(c)), (hex, letter), "{c:#x}");
        }
    }

    #[test]
    fn hex_bytes_never_fails() {
        // autorewritten
        assert_eq!(
            hex_bytes("0123456789abcdef"),
            0x0123_4567_89ab_cdef_u64.to_be_bytes()
        );
        assert_eq!(hex_bytes("ABCDEF"), [0xab, 0xcd, 0xef]);
        assert_eq!(hex_bytes("abc"), [0xab, 0xc0]);
        assert_eq!(hex_bytes("zz1"), [0x00, 0x10]);
        assert_eq!(hex_bytes("1h1H1/1:"), [0x10; 4]);
        assert_eq!(hex_bytes("g1:2é"), [0x01, 0x02, 0x00]);
        assert!(hex_bytes("").is_empty());
    }

    #[test]
    fn grouped_ids_stand_alone() {
        // autorewritten
        let finders: [(Finder, &str); 3] = [(uuid_spans, UUID), (lvm_spans, LVM), (md_spans, MD)];
        for (finder, id) in finders {
            let len = id.len();
            assert_eq!(finder(id), [(0, len)]);
            for beside in ["-", "_", " ", "/", "é"] {
                let at = beside.len();
                let text = format!("{beside}{id}{beside}");
                assert_eq!(finder(&text), [(at, at + len)], "{text}");
            }
            for beside in ["0", "a", "z", "Z"] {
                assert!(finder(&format!("{beside}{id}")).is_empty(), "{beside}{id}");
                assert!(finder(&format!("{id}{beside}")).is_empty(), "{id}{beside}");
            }
            let two = format!("{id} {id}");
            assert_eq!(finder(&two), [(0, len), (len + 1, 2 * len + 1)]);
            // Every byte counts: none missing, none other than its kind.
            assert!(finder("").is_empty());
            assert!(finder(&id[1..]).is_empty());
            assert!(finder(&id[..len - 1]).is_empty());
            for at in 0..len {
                let text = format!("{}.{}", &id[..at], &id[at + 1..]);
                assert!(finder(&text).is_empty(), "{text}");
            }
        }
    }

    #[test]
    fn a_colon_goes_on_only_where_colons_separate() {
        for (finder, id, want) in [(uuid_spans as Finder, UUID, 1), (md_spans, MD, 0)] {
            assert_eq!(finder(&format!(":{id}")).len(), want, "{id}");
            assert_eq!(finder(&format!("{id}:")).len(), want, "{id}");
        }
    }

    #[test]
    fn lvm_ids_are_no_words_and_no_hex() {
        let taken = |s: &str| lvm_spans(s) == [(0, s.len())];
        assert!(taken("ghijkl-mnop-qrst-uvwx-yzab-cdef-ghijk1"));
        assert!(!taken("ghijkl-mnop-qrst-uvwx-yzab-cdef-ghijkl"));
        assert!(!taken("123456-1234-1234-1234-1234-1234-123456"));
        assert!(!taken("abcde1-ABCD-1234-abcd-1234-abcd-123456"));
        assert!(taken("abcde1-ABCD-1234-abcd-1234-abcd-12345g"));
        assert!(taken("ABCDE1-ABCD-1234-ABCD-1234-ABCD-12345G"));
    }

    #[test]
    fn patterns_are_the_callers() {
        // autorewritten
        let digits = |s| pattern_spans(s, &[1, 2], b'.', |c| c.is_ascii_digit());
        assert_eq!(
            digits("1.23 4.56,a7.89 1.2x 7.8 0.12"),
            [(0, 4), (5, 9), (25, 29)]
        );
        // From the left, and behind a hit it goes on.
        assert_eq!(
            pattern_spans("ab-cd-ef-gh-ij", &[2, 2], b'-', is_alnum),
            [(0, 5), (6, 11)]
        );
    }

    #[test]
    fn macs_with_colons() {
        // autorewritten
        assert_eq!(mac_spans(&format!("é {MAC}, {MAC}")), [(3, 20), (22, 39)]);
        check_macs(&[
            ("", &[]),
            ("(@)", &["@"]),
            ("é@", &["@"]),
            ("x@", &[]),
            ("@0", &[]),
            ("52:54:00:12:34", &[]),
            ("52:54:00:12:34:5", &[]),
            ("5:54:00:12:34:56", &[]),
            ("52:54:0:12:34:56", &[]),
            ("52-54-00-12-34-56", &[]),
            // A colon of the text's on either side.
            ("authenticated @: ok", &["@"]),
            ("@::", &[]),
            ("addr:@", &["@"]),
            (" :@", &["@"]),
            (" :@: @", &["@", "@"]),
            ("eth0:@", &["@"]),
            ("MAC:@", &["@"]),
            ("x:@", &["@"]),
            ("beef:@:", &["@"]),
            ("@g", &["@"]),
            ("é@g", &[]),
            // Another pair before it: an address of 7, or a DHCP client's 01.
            ("ab:@", &[]),
            ("01:@", &["@"]),
            ("10:@", &[]),
            ("xab:@", &["@"]),
            ("éab:@", &["@"]),
            ("\u{663}ab:@", &["@"]),
            ("(ab:@", &[]),
            ("1500:52:@", &[]),
            ("08:00:@", &[]),
            ("01:52:54:0:12:34:56", &[]),
        ]);
    }

    #[test]
    fn a_firewall_line_has_two_macs() {
        // autorewritten
        let (to, from) = ("52:54:00:12:34:56", "02:a1:b2:c3:d4:e5");
        let line = format!("IN=eth0 MAC={to}:{from}:08:00 SRC=");
        assert_eq!(mac_spans(&line), [(12, 29), (30, 47)]);
        for text in [
            format!("{to}:{from}:08:00"),
            format!("mac={to}:{from}:08:00"),
            format!("MAC= {to}:{from}:08:00"),
            format!("MAC={to}:{from}:08"),
            format!("MAC={to}:{from}:08:00:00"),
            format!("MAC={to}:{from}:08:0"),
            format!("MAC=5:{}:{from}:08:00", &to[3..]),
        ] {
            assert!(mac_spans(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn macs_behind_a_name() {
        // autorewritten
        for prefix in ["MAC:", "MAC(", "enx", "wlx", "wwx"] {
            for (behind, count) in [
                ("5254001234aB", 1),
                ("5254001234aBg", 1),
                ("5254001234aB)", 1),
                ("5254001234aé", 0),
                ("5254001234a", 0),
                ("5254001234aB6", 0),
                ("", 0),
            ] {
                let text = format!("\"{prefix}{behind}");
                let start = 1 + prefix.len();
                let want = vec![(start, start + 12); count];
                assert_eq!(mac_spans(&text), want, "{text}");
            }
        }
        // Only a card's name must be a word's start.
        for (text, count) in [
            ("xMAC:525400123456", 1),
            ("xMAC(525400123456", 1),
            ("_enx525400123456", 1),
            ("xenx525400123456", 0),
            ("éwlx525400123456", 0),
            ("0wwx525400123456", 0),
            ("mac:525400123456", 0),
            ("ENX525400123456", 0),
            ("MAC=525400123456", 0),
        ] {
            assert_eq!(mac_spans(text).len(), count, "{text}");
        }
    }

    #[test]
    fn macs_on_a_command_line() {
        // autorewritten
        check_macs(&[
            ("BOOTIF=01-52-54-00-12-34-56 x", &["52-54-00-12-34-56"]),
            ("BOOTIF=xyz52-54-00-12-34-56-78", &["52-54-00-12-34-56"]),
            ("BOOTIF=é-52-54-00-12-34-56", &["52-54-00-12-34-56"]),
            ("BOOTIF=01-éé-54-00-12-34-56", &[]),
            ("BOOTIF=ab-é", &[]),
            ("BOOTIF=01-52-54-00-12-34-5", &[]),
            ("BOOTIF=01-52-54-00-12-34-5é", &[]),
            ("BOOTIF=01-52-54-00-12-34-5g", &[]),
            ("BOOTIF=01-52-54-00-12-34_56", &[]),
            ("BOOTIF=", &[]),
            ("bootif=01-52-54-00-12-34-56", &[]),
            // Twice: as one beside a colon, and by dracut's form.
            ("ifname=boot:@", &["@", "@"]),
            // Nine parts: only by dracut's form.
            ("ip=dhcp:1500:52:@", &["@"]),
            ("skip=dhcp:1500:52:@", &["@"]),
            ("ifname=ab:cd:@\u{a0}x", &["@"]),
            ("ip=ab:cd:@\" x", &["@"]),
            ("ip=ab:cd:@' x", &["@"]),
            ("ip=ab:cd:@\\n x", &["@"]),
            ("ip=ab:cd:@, x", &[]),
            ("ip=ab:cd:@:x", &[]),
            ("ip=ab:cd:52:54:00:12:34:5g", &[]),
            ("ip=ab cd:12:@", &[]),
            ("ip=@", &["@"]),
            ("ip=dhcp", &[]),
            ("ip=éééééééééé", &[]),
            ("IP=ab:cd:@", &[]),
        ]);
    }

    #[test]
    fn macs_come_rule_by_rule() {
        // autorewritten
        // Backwards in the text, so that no order but the rules' fits.
        let text = "wwx00000000000a wlx000000000009 enx000000000008 \
                    ip=ab:cd:00:00:00:00:00:07 ifname=ab:cd:00:00:00:00:00:06 \
                    BOOTIF=01-00-00-00-00-00-05 x:00:00:00:00:00:04 \
                    MAC(000000000003 MAC:000000000002 00:00:00:00:00:01";
        let last_digits: String = found(mac_spans, text)
            .iter()
            .filter_map(|mac| mac.chars().last())
            .collect();
        assert_eq!(last_digits, "123456789a");
    }

    /// A load option in hex, with the description "A".
    fn load_option(path_len: usize, path: &[&str]) -> String {
        let [low, high, ..] = path_len.to_le_bytes();
        format!("01000000{low:02x}{high:02x}41000000{}", path.concat())
    }

    #[test]
    fn load_options_give_their_mac_nodes() {
        // autorewritten
        let disk = "04010800aabbccdd";
        // A real one has 32 bytes for the address, and the interface's type.
        let one = format!("030b25005254001234AB{}", "00".repeat(27));
        let two = "030b0a00020000000001";
        let zero = "030b0a00000000000000";
        let ones = "030b0a00ffffffffffff";
        let short = "030b0900ffffffff01";
        let other = "030c0a00020000000002";
        let instance = "7f010400";
        let end = "7fff0400";
        let (mac1, mac2) = ("5254001234ab", "020000000001");
        let cases: [(&[&str], &[&str]); 9] = [
            (&[disk, &one, end], &[mac1]),
            (&[two, &one, two, end], &[mac2, mac1]),
            (&[zero, ones, short, other, two], &[mac2]),
            (&[two, instance, &one], &[mac2, mac1]),
            (&[two, end, &one], &[mac2]),
            // Lengths that can't be: 0, 3 (steps of 3 and 5 bytes would lead
            // to the next node), and more than there is.
            (&[two, "04010000", &one], &[mac2]),
            (&[two, "04010300aa050000", &one], &[mac2]),
            (&[two, "0401ff00", &one], &[mac2]),
            (&[], &[]),
        ];
        for (path, want) in cases {
            let len = path.concat().len() / 2;
            assert_eq!(load_option_macs(&load_option(len, path)), want, "{path:?}");
        }
    }

    #[test]
    fn a_load_options_path_ends_where_it_says() {
        // autorewritten
        let node = "030b0a00020000000001";
        let other = "030b0a00020000000002";
        let macs = |len, path: &[&str]| load_option_macs(&load_option(len, path));
        let mac = ["020000000001"];
        // The loader's own data behind the path isn't read.
        assert_eq!(macs(10, &[node, other]), mac);
        assert_eq!(macs(19, &[node, other]), mac);
        assert_eq!(macs(20, &[node, other]).len(), 2);
        assert!(macs(9, &[node]).is_empty());
        assert!(macs(0, &[node]).is_empty());
        // Too big a length, in the high byte too, reads what is there.
        assert_eq!(macs(11, &[node]), mac);
        assert_eq!(macs(0x0100, &[node]), mac);
        assert_eq!(macs(0xffff, &[node]), mac);
        // Bytes over, too few for a node.
        assert_eq!(macs(13, &[node, "030b0a"]), mac);
    }

    #[test]
    fn load_options_that_dont_parse() {
        // autorewritten
        let node = "030b0a00020000000001";
        let good = load_option(10, &[node]);
        assert_eq!(load_option_macs(&format!("\u{a0} {good}\n")).len(), 1);
        for end in 0..good.len() {
            assert!(load_option_macs(&good[..end]).is_empty(), "{end}");
        }
        assert!(load_option_macs(&format!("{good}0")).is_empty());
        assert!(load_option_macs(&format!("{good}0g")).is_empty());
        // The description: an empty one; U+4100 and U+0041, whose last 00 is
        // no half of the NUL; one without a NUL.
        for (description, count) in [("0000", 1), ("004141000000", 1), ("41004200", 0)] {
            let option = format!("010000000a00{description}{node}");
            assert_eq!(load_option_macs(&option).len(), count, "{option}");
        }
    }

    #[test]
    fn user_names() {
        // autorewritten
        for name in ["a", "Z", "_", "_apt", "a-b.c_9", &"a".repeat(32)] {
            assert!(user_like(name), "{name}");
        }
        let too_long = "a".repeat(33);
        for name in [
            "", "9a", "-a", ".a", "a$", "a b", "a+", "é", "aé", &too_long,
        ] {
            assert!(!user_like(name), "{name}");
        }
    }

    #[test]
    fn serials_of_by_id_links() {
        // autorewritten
        let buses = "ata scsi usb nvme mmc ieee1394 memstick virtio cciss";
        for bus in buses.split(' ') {
            let link = format!("/dev/disk/by-id/{bus}-My-Model_S3RIAL");
            assert_eq!(link_serials(&link), ["S3RIAL"], "{link}");
        }
        for (name, want) in [
            ("ATA-A_BCDE", ""),
            ("wwn-A_BCDE", ""),
            ("DISK-A_BCDE", ""),
            ("ata-BCDE", ""),
            ("ata-", ""),
            // Four bytes at least.
            ("ata-A_BCD", ""),
            ("ata-A_éé", "éé"),
            // A partition, a LUN, or both.
            ("ata-A_BCDE-part12", "BCDE"),
            ("ata-A_BCDE-part", "BCDE-part"),
            ("ata-A_BCDE-part1x", "BCDE-part1x"),
            ("ata-A_BCDE-part1-part2", "BCDE-part1"),
            ("usb-A_BCDE-0:0", "BCDE"),
            ("usb-A-B_BCDE-0:0", "BCDE"),
            ("usb-A_BCDE-0:0-part1", "BCDE"),
            ("usb-A_BCDE-0:0:12", "BCDE"),
            ("usb-A_BCDE-00", "BCDE-00"),
            ("usb-A_BCDE-0:a", "BCDE-0:a"),
            ("usb-A_BCDE-a:0", "BCDE-a:0"),
            // A namespace: one, of up to two digits, behind model and serial.
            ("nvme-A_BCDE_1", "BCDE"),
            ("nvme-A_BCDE_12", "BCDE"),
            ("nvme-A_BCDE_12-part3", "BCDE"),
            ("nvme-A_BCDE_123", ""),
            ("nvme-A_BCDE_1x", ""),
            ("nvme-A_BCDE_1_2", ""),
            ("nvme-A_BCDE_", "BCDE"),
            ("nvme-A_1234", "1234"),
            ("nvme-BCDE_12", ""),
        ] {
            let serials = link_serials(&format!("by-id/{name}"));
            assert_eq!(serials.join(" "), want, "{name}");
        }
    }

    #[test]
    fn serials_of_diskid_links() {
        // autorewritten
        for (id, want) in [
            ("ABCD", "ABCD"),
            ("", ""),
            ("a", ""),
            ("ABC", ""),
            ("1234", "1234"),
            ("AB_C%20D_1", "AB_C%20D_1"),
            ("ABCDp2", "ABCD"),
            ("Ap123", ""),
            ("ABCDs12", "ABCD"),
            ("ABCDs1a", "ABCD"),
            ("ABCDs1h", "ABCD"),
            ("ABCDs1i", "ABCDs1i"),
            ("ABCDs1A", "ABCDs1A"),
            ("ABCDs1ab", "ABCDs1ab"),
            ("ABCDsa", "ABCDsa"),
            ("ABCDs", "ABCDs"),
            ("ABCDP2", "ABCDP2"),
            ("ABCD1a", "ABCD1a"),
            ("ABCD12", "ABCD12"),
            ("s1234", "s1234"),
            ("éép1", "éé"),
        ] {
            let serials = link_serials(&format!("/dev/diskid/DISK-{id}"));
            assert_eq!(serials.join(" "), want, "{id}");
        }
        assert!(link_serials("diskid/ata-A_BCDE diskid/disk-ABCDE diskid/ABCDE").is_empty());
    }

    #[test]
    fn serials_come_once_and_by_folder() {
        // autorewritten
        let text = "diskid/DISK-DDDD by-id/ata-A_BBBB by-id/dm-name-by-id/usb-A_AAAA \
                    by-id/ata-A_BBBB-part1 diskid/DISK-AAAA diskid/DISK-CCCC by-id/ata-A_bbbb";
        assert_eq!(link_serials(text), ["BBBB", "AAAA", "bbbb", "DDDD", "CCCC"]);
        // What ends a name, and what doesn't.
        for end in ["\"", "/", ",", " ", "\n", "\u{a0}"] {
            let text = format!("by-id/ata-A_BCDE{end}FG diskid/DISK-HIJK{end}LM");
            assert_eq!(link_serials(&text), ["BCDE", "HIJK"], "{text}");
        }
        assert_eq!(link_serials("by-id/ata-A_BCDE'F;G"), ["BCDE'F;G"]);
    }
}
