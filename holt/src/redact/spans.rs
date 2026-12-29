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

pub(super) fn mac_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = pattern_spans(s, &[2, 2, 2, 2, 2, 2], b':', is_hex);
    let known = out.len();
    // EFI's "MAC:525400123456" (a PXE entry's description) and "MAC(5254...".
    for pre in ["MAC:", "MAC("] {
        let b = s.as_bytes();
        let mut from = 0;
        while let Some(i) = s[from..].find(pre) {
            let st = from + i + pre.len();
            if b.len() >= st + 12
                && b[st..st + 12].iter().all(|&c| is_hex(c))
                && b.get(st + 12).is_none_or(|&c| !is_hex(c))
            {
                out.push((st, st + 12));
            }
            from = st;
        }
    }
    // Beside a colon of the text's ("authenticated 52:54:00:12:34:56: ok",
    // "addr:52:54:..."), after a DHCP client's 01, and the two a firewall's
    // log line has before the packet's type (MAC=, 14 pairs).
    let run = |c: char| c.is_ascii_hexdigit() || c == ':';
    let mut at = 0;
    while let Some(i) = s[at..].find(run) {
        let st = at + i;
        at = s[st..].find(|c| !run(c)).map_or(s.len(), |n| st + n);
        let end = at - usize::from(s[..at].ends_with(':'));
        let groups: Vec<&str> = s[st..end.max(st)].split(':').collect();
        let pairs = groups.iter().rev().take_while(|g| g.len() == 2).count();
        let glued = s[..st].ends_with(char::is_alphanumeric);
        let ends = match groups.len() {
            14 if pairs == 14 && s[..st].ends_with("MAC=") => vec![end - 24, end - 6],
            6 if pairs == 6 && !glued => vec![end],
            7 if pairs == 6 || pairs == 7 && (glued || groups[0] == "01") => vec![end],
            _ => Vec::new(),
        };
        for e in ends {
            if out[..known].binary_search(&(e - 17, e)).is_err() {
                out.push((e - 17, e));
            }
        }
    }
    // On a kernel command line: PXELINUX's BOOTIF=01-52-54-00-12-34-56 (the
    // first pair is the hardware type), dracut's ifname=NAME:MAC and
    // ip=...:MTU:MAC; and systemd's names for a card of no known slot.
    for (i, pre) in s.match_indices("BOOTIF=") {
        let st = i + pre.len() + 3;
        let mac = s.get(st..st + 17).map(str::as_bytes);
        if mac.is_some_and(|m| fits(m, &[2, 2, 2, 2, 2, 2], b'-', is_hex)) {
            out.push((st, st + 17));
        }
    }
    for pre in ["ifname=", "ip="] {
        for (i, _) in s.match_indices(pre) {
            let st = i + pre.len();
            let end = s[st..]
                .find(|c: char| c.is_whitespace() || "\"'\\".contains(c))
                .map_or(s.len(), |n| st + n);
            let mac = end.saturating_sub(17);
            if mac > st
                && s.as_bytes()[mac - 1] == b':'
                && s.get(mac..end)
                    .is_some_and(|m| fits(m.as_bytes(), &[2, 2, 2, 2, 2, 2], b':', is_hex))
            {
                out.push((mac, end));
            }
        }
    }
    for pre in ["enx", "wlx", "wwx"] {
        for (i, _) in s.match_indices(pre) {
            let st = i + pre.len();
            let word = !s[..i].ends_with(char::is_alphanumeric);
            let digits = s[st..].bytes().take_while(|&c| is_hex(c)).count();
            if word && digits == 12 {
                out.push((st, st + 12));
            }
        }
    }
    out
}

/// The MAC addresses in an EFI load option (`load_option_hex`: attributes,
/// the device path's length, the description in UTF-16 to its NUL, then
/// the device path): each `MAC()` node's (type 3, subtype 11) first six
/// bytes, as 12 lower-case hex digits, none all zero or all ff.  A load
/// option that doesn't parse gives what was read before it stopped.
pub(super) fn load_option_macs(h: &str) -> Vec<String> {
    let h = h.trim();
    if h.len() % 2 != 0 || !h.bytes().all(is_hex) {
        return Vec::new();
    }
    let b = hex_bytes(&h.to_ascii_lowercase());
    if b.len() < 6 {
        return Vec::new();
    }
    let path_len = usize::from(u16::from_le_bytes([b[4], b[5]]));
    let mut i = 6;
    while i + 1 < b.len() && (b[i], b[i + 1]) != (0, 0) {
        i += 2;
    }
    i += 2;
    let end = i.saturating_add(path_len).min(b.len());
    let mut out = Vec::new();
    while i + 4 <= end {
        let (ty, sub, len) = (
            b[i],
            b[i + 1],
            usize::from(u16::from_le_bytes([b[i + 2], b[i + 3]])),
        );
        if len < 4 || i + len > end || (ty, sub) == (0x7f, 0xff) {
            break;
        }
        if (ty, sub) == (3, 11) && len >= 10 {
            let mac: String = b[i + 4..i + 10]
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect();
            if mac.bytes().any(|c| c != b'0') && mac != "ffffffffffff" && !out.contains(&mac) {
                out.push(mac);
            }
        }
        i += len;
    }
    out
}

/// A user name as /etc/passwd allows it.
pub(super) fn user_like(u: &str) -> bool {
    let b = u.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter()
            .all(|&c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// The serial numbers in /dev/disk/by-id links (udev's BUS-MODEL_SERIAL,
/// with spaces as '_') and FreeBSD's diskid/DISK-SERIAL: a device whose
/// serial is nowhere else in the dump (a CD drive, a USB stick) still has
/// it there.
pub(super) fn link_serials(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (pre, buses) in [
        (
            "by-id/",
            &[
                "ata-",
                "scsi-",
                "usb-",
                "nvme-",
                "mmc-",
                "ieee1394-",
                "memstick-",
                "virtio-",
                "cciss-",
            ][..],
        ),
        ("diskid/", &["DISK-"][..]),
    ] {
        let mut from = 0;
        while let Some(i) = s[from..].find(pre) {
            let st = from + i + pre.len();
            from = st;
            let rest = &s[st..];
            let name = &rest[..rest
                .find(|c: char| c == '"' || c == '/' || c.is_whitespace() || c == ',')
                .unwrap_or(rest.len())];
            let Some(bus) = buses.iter().find(|b| name.starts_with(**b)) else {
                continue;
            };
            let mut id = &name[bus.len()..];
            // -part3 (udev), -0:0 (a USB LUN), p3 / s1a (FreeBSD's slices).
            if let Some(p) = id
                .rfind("-part")
                .filter(|&p| id[p + 5..].bytes().all(|c| c.is_ascii_digit()) && p + 5 < id.len())
            {
                id = &id[..p];
            }
            if let Some(p) = id.rfind('-').filter(|&p| {
                id[p + 1..].contains(':')
                    && id[p + 1..].bytes().all(|c| c.is_ascii_digit() || c == b':')
            }) {
                id = &id[..p];
            }
            let mut segs: Vec<&str> = id.split('_').collect();
            // nvme-MODEL_SERIAL_1: the namespace.
            if segs.len() > 2
                && segs
                    .last()
                    .is_some_and(|l| l.len() <= 2 && l.bytes().all(|c| c.is_ascii_digit()))
            {
                segs.pop();
            }
            let ser = if *bus == "DISK-" {
                strip_slice(id)
            } else if segs.len() >= 2 {
                segs.last().copied().unwrap_or("")
            } else {
                ""
            };
            if ser.len() >= 4 && !out.iter().any(|x| x == ser) {
                out.push(ser.to_string());
            }
        }
    }
    out
}

/// FreeBSD's partition suffix: p2, s1, s1a.
fn strip_slice(id: &str) -> &str {
    let b = id.as_bytes();
    let mut e = b.len();
    if e > 0 && (b'a'..=b'h').contains(&b[e - 1]) && e > 1 && b[e - 2].is_ascii_digit() {
        e -= 1;
    }
    let digits_end = e;
    while e > 0 && b[e - 1].is_ascii_digit() {
        e -= 1;
    }
    if e < digits_end && e > 1 && (b[e - 1] == b'p' || b[e - 1] == b's') {
        &id[..e - 1]
    } else {
        id
    }
}
