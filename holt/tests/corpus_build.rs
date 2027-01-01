//! Builds H1's dump corpus (holt/tests/corpus, its README) from raw dumps:
//! `BKO_HOLT_CORPUS_RAW` holds GUEST/src.json for each guest and
//! provenance.tsv (testvm/test2/h1/collect-dumps.sh's), and the redacted
//! corpus goes to `BKO_HOLT_CORPUS_OUT`: GUEST/src.json and index.tsv.
//! It's `#[ignore]`d: it runs only by hand, on the host that holds the raw
//! dumps (they never leave it), with `--ignored`.
//!
//! For each dump, in this order:
//!   1. `bugreport::check_plan` on the raw dump: load's plan of its
//!      redaction is the raw dump's own, pseudonyms aside, and no identifier
//!      is left (the real proof: a corpus dump alone can only show that
//!      pseudonyms survive a second redaction);
//!   2. `redact::redact`, the dump on its own; twice, and both must be the
//!      same bytes;
//!   3. e-mail addresses in string values (kernel build signatures such as
//!      NetBSD's, which redact.rs keeps) become `builder-at-redacted`; a
//!      systemd-sysupdate match pattern
//!      (`boot.sysupdate.transfers[].source.match_pattern[]`, and target's)
//!      whose every '@' is a specifier (`gnomeos_@v.efi`) is no address and
//!      stays; a disk's serial in an EFI load option's bytes (the
//!      firmware's own NVMe or SATA entry holds it in UTF-16) becomes its
//!      pseudonym, at the same length: a backstop since redact.rs gives
//!      such names same-length stand-ins itself (9897f63a), so it finds
//!      nothing in a build with that redact.rs;
//!   4. third-party boot code (`esp_image[].b64`, `boot_code.image_b64`,
//!      `boot_code.code_b64`, `boot_code.gap_b64`, and Ubuntu Core's
//!      `boot_areas.mbr_code_b64` and `bios_boot.image_b64`) is replaced by a fixed
//!      filler of the same length, its redacted bytes' length and CRC-32 kept
//!      in index.tsv; an ESP image's own checksum (`esp_image_format.crc32`,
//!      which write-table checks) becomes the filled image's;
//!   5. the result is planned against the redacted, unfilled dump (the same
//!      plan, or index.tsv says how it differs), and `check_plan` runs on it
//!      too.
//!
//! The guests are provenance.tsv's: a dump in `BKO_HOLT_CORPUS_RAW` that it
//! doesn't list (an earlier collection's), a listed guest without its dump,
//! or a dump in `BKO_HOLT_CORPUS_OUT` that this build doesn't make stops the
//! build before it starts.  Every dump is built before anything is written;
//! the old index.tsv goes first and the new one is written last, so a killed
//! build leaves no index.tsv beside a half-made corpus.  Two builds of the
//! same raw dumps give the same bytes.

mod common;

use bko_holt::bugreport::{CheckPlanError, CheckPlanFailure};
use bko_holt::json::{self, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What a filled blob's bytes become, repeated to the original's length.
const FILLER: &[u8] = b"bko-holt corpus: boot code left out, see holt/tests/corpus/README.md\n";
/// What an e-mail address in a string value becomes.
const EMAIL_SCRUB: &str = "builder-at-redacted";

/// The e-mail-shaped tokens of S, `[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}`,
/// as byte ranges.
fn email_spans(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
    let domain = |c: u8| c.is_ascii_alphanumeric() || c == b'.' || c == b'-';
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'@' {
            i += 1;
            continue;
        }
        let mut st = i;
        while st > 0 && local(b[st - 1]) {
            st -= 1;
        }
        let mut en = i + 1;
        while en < b.len() && domain(b[en]) {
            en += 1;
        }
        // The longest domain that ends in a dot and 2 or more letters.
        let mut best = None;
        for e in (i + 2..=en).rev() {
            let d = &b[i + 1..e];
            if let Some(dot) = d.iter().rposition(|&c| c == b'.') {
                let tld = &d[dot + 1..];
                if dot > 0 && tld.len() >= 2 && tld.iter().all(u8::is_ascii_alphabetic) {
                    best = Some(e);
                    break;
                }
            }
        }
        match best {
            Some(e) if st < i => {
                out.push((st, e));
                i = e;
            }
            _ => i += 1,
        }
    }
    out
}

/// S with each whole-word HOST (no ASCII letter or digit either side)
/// become TO; adds the count to N.
fn replace_word(s: &str, host: &str, to: &str, n: &mut usize) -> String {
    let alnum = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let mut out = String::new();
    let mut last = 0;
    for (i, _) in s.match_indices(host) {
        let j = i + host.len();
        if !alnum(s[..i].chars().next_back()) && !alnum(s[j..].chars().next()) {
            out += &s[last..i];
            out += to;
            last = j;
            *n += 1;
        }
    }
    out + &s[last..]
}

/// The kernel's version strings in `os` can hold the guest's own hostname,
/// which redact.rs replaced everywhere else (a build signature,
/// user@HOST:/usr/obj; a hostname that is Debian's release tag): the
/// pseudonym there too, or the dump shows which name it stands for.  A
/// backstop since redact.rs replaces it there itself.
fn scrub_kernel_hosts(v: &Value, r: &bko_holt::redact::Redactor, n: &mut usize) -> Value {
    let hosts: Vec<_> = r
        .entries
        .iter()
        .filter(|e| e.kind == bko_holt::redact::Kind::Hostname)
        .collect();
    let Value::Obj(top) = v else { return v.clone() };
    Value::Obj(
        top.iter()
            .map(|(k, x)| {
                let Value::Obj(os) = x else {
                    return (k.clone(), x.clone());
                };
                if k != "os" {
                    return (k.clone(), x.clone());
                }
                (
                    k.clone(),
                    Value::Obj(
                        os.iter()
                            .map(|(f, y)| match y {
                                Value::Str(s) if f == "kernel_version" || f == "kernel_release" => {
                                    (
                                        f.clone(),
                                        Value::Str(hosts.iter().fold(s.clone(), |s, e| {
                                            replace_word(&s, &e.original, &e.pseudonym, n)
                                        })),
                                    )
                                }
                                _ => (f.clone(), y.clone()),
                            })
                            .collect(),
                    ),
                )
            })
            .collect(),
    )
}

/// Firmware names a disk's own boot entry after its model and serial ("UEFI
/// QEMU NVMe Ctrl SERIAL 1"), in its `description` and, in UTF-16, in its
/// `load_option_hex`.  redact.rs replaces both since 9897f63a (the blob's
/// with a stand-in of the serial's length); before it, only the
/// description (steamos3's first build).  A backstop: a serial still in a
/// load option becomes its pseudonym, filled with '_' or cut to the
/// serial's length, so that every offset in the load option stays; adds
/// the count to N.
fn scrub_option_serials(v: &Value, r: &bko_holt::redact::Redactor, n: &mut usize) -> Value {
    let utf16 = |s: &str| {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>()
    };
    let mut subs: Vec<(Vec<u8>, Vec<u8>)> = r
        .entries
        .iter()
        .filter(|e| e.kind == bko_holt::redact::Kind::Serial)
        .map(|e| (e.original.trim(), e.pseudonym.as_str()))
        .filter(|(o, _)| o.is_ascii() && o.len() >= 4)
        .map(|(o, p)| {
            let fit: String = p
                .chars()
                .chain(std::iter::repeat('_'))
                .take(o.len())
                .collect();
            (utf16(o), utf16(&fit))
        })
        .collect();
    // The longest first: a serial may begin with another.
    subs.sort_by_key(|(o, _)| std::cmp::Reverse(o.len()));
    scrub_option_serials_in(v, "", &subs, n)
}

/// `scrub_option_serials` of V, which sits under KEY, with SUBS (from, to).
fn scrub_option_serials_in(
    v: &Value,
    key: &str,
    subs: &[(Vec<u8>, Vec<u8>)],
    n: &mut usize,
) -> Value {
    match v {
        Value::Str(h) if key == "load_option_hex" && h.len() % 2 == 0 => {
            let byte = |i: usize| h.get(i..i + 2).and_then(|d| u8::from_str_radix(d, 16).ok());
            let Some(mut b) = (0..h.len())
                .step_by(2)
                .map(byte)
                .collect::<Option<Vec<u8>>>()
            else {
                return v.clone();
            };
            let (mut i, before) = (0, *n);
            while i < b.len() {
                let hit = subs.iter().find(|(from, _)| b[i..].starts_with(from));
                if let Some((from, to)) = hit {
                    b[i..i + from.len()].copy_from_slice(to);
                    i += from.len();
                    *n += 1;
                } else {
                    i += 1;
                }
            }
            if *n == before {
                return v.clone();
            }
            Value::Str(bko_holt::bytes::hex(&b))
        }
        Value::Arr(a) => Value::Arr(
            a.iter()
                .map(|x| scrub_option_serials_in(x, key, subs, n))
                .collect(),
        ),
        Value::Obj(kv) => Value::Obj(
            kv.iter()
                .map(|(k, x)| (k.clone(), scrub_option_serials_in(x, k, subs, n)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Whether PATH (keys, None for an array's element) is a systemd-sysupdate
/// transfer's match pattern: `boot.sysupdate.transfers[].source.match_pattern[]`
/// or `boot.sysupdate.transfers[].target.match_pattern[]` (sysupdate.rs's).
fn is_match_pattern(path: &[Option<&str>]) -> bool {
    matches!(
        path,
        [
            Some("boot"),
            Some("sysupdate"),
            Some("transfers"),
            None,
            Some("source" | "target"),
            Some("match_pattern"),
            None
        ]
    )
}

/// Whether each '@' of S starts a systemd-sysupdate specifier (sysupdate.d(5):
/// @v version, @u, @f, @a, @g, @r, @t, @m, @s, @d, @l, @h): one of those
/// letters after it, and no letter or digit after that.  `gnomeos_@v.efi` is
/// a match pattern, not an e-mail address.
fn only_specifiers(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len()).filter(|&i| b[i] == b'@').all(|i| {
        b.get(i + 1).is_some_and(|c| b"vufagrtmsdlh".contains(c))
            && !b.get(i + 2).is_some_and(u8::is_ascii_alphanumeric)
    })
}

/// V with its e-mail addresses become EMAIL_SCRUB; adds the count to N.  A
/// sysupdate match pattern whose every '@' is a specifier is left as it is.
fn scrub_emails(v: &Value, n: &mut usize) -> Value {
    scrub_emails_at(v, &mut Vec::new(), n)
}

/// `scrub_emails` of V at PATH in the dump (`is_match_pattern`'s).
fn scrub_emails_at<'a>(v: &'a Value, path: &mut Vec<Option<&'a str>>, n: &mut usize) -> Value {
    match v {
        Value::Str(s) => {
            if is_match_pattern(path) && only_specifiers(s) {
                return v.clone();
            }
            let spans = email_spans(s);
            if spans.is_empty() {
                return v.clone();
            }
            let mut out = String::new();
            let mut last = 0;
            for (a, b) in spans {
                out += &s[last..a];
                out += EMAIL_SCRUB;
                last = b;
                *n += 1;
            }
            out += &s[last..];
            Value::Str(out)
        }
        Value::Arr(a) => Value::Arr(
            a.iter()
                .map(|x| {
                    path.push(None);
                    let y = scrub_emails_at(x, path, n);
                    path.pop();
                    y
                })
                .collect(),
        ),
        Value::Obj(kv) => Value::Obj(
            kv.iter()
                .map(|(k, x)| {
                    path.push(Some(k.as_str()));
                    let y = scrub_emails_at(x, path, n);
                    path.pop();
                    (k.clone(), y)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A blob filled: its JSON path, its bytes and their CRC-32.
struct Filled {
    path: String,
    bytes: usize,
    crc32: u32,
}

fn filler(n: usize) -> Vec<u8> {
    FILLER.iter().copied().cycle().take(n).collect()
}

/// Whether KEY, in an object under PARENT's key, is boot code the corpus
/// leaves out: a disk's or partition's `boot_code` images, an unmounted
/// ESP's chunks (other/mod.rs's `esp_image`), Ubuntu Core's MBR code and BIOS
/// Boot image (`boot.snapcore.boot_areas`, snapcore.rs's).
fn is_boot_code(parent: &str, key: &str) -> bool {
    (parent == "boot_code" && matches!(key, "image_b64" | "code_b64" | "gap_b64"))
        || (parent == "esp_image" && key == "b64")
        || (parent == "boot_areas" && key == "mbr_code_b64")
        || (parent == "bios_boot" && key == "image_b64")
}

/// V with its boot code filled; PARENT is the key V sits under (an array's
/// elements sit under the array's key).  A boot-code value that isn't base64
/// is left as it is and its path put in BAD: that dump isn't made.
fn fill(
    v: &Value,
    path: &str,
    parent: &str,
    out: &mut Vec<Filled>,
    bad: &mut Vec<String>,
) -> Value {
    match v {
        Value::Obj(kv) => with_esp_crc(Value::Obj(
            kv.iter()
                .map(|(k, x)| {
                    let p = format!("{path}.{k}");
                    if let Value::Str(s) = x {
                        if is_boot_code(parent, k) {
                            let Some(raw) = bko_holt::bytes::unbase64(s) else {
                                bad.push(p.trim_start_matches('.').to_string());
                                return (k.clone(), x.clone());
                            };
                            out.push(Filled {
                                path: p,
                                bytes: raw.len(),
                                crc32: bko_holt::bytes::crc32(&raw),
                            });
                            return (
                                k.clone(),
                                Value::Str(bko_holt::bytes::base64(&filler(raw.len()))),
                            );
                        }
                    }
                    (k.clone(), fill(x, &p, k, out, bad))
                })
                .collect(),
        )),
        Value::Arr(a) => Value::Arr(
            a.iter()
                .enumerate()
                .map(|(i, x)| fill(x, &format!("{path}.{i}"), parent, out, bad))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// V; a partition whose `esp_image` was filled, with the filled image's
/// checksum in `esp_image_format` (dumps since 2026-12-18 have one):
/// write-table refuses an image that isn't its checksum's, so the corpus
/// dump's partition table couldn't be planned.
fn with_esp_crc(mut v: Value) -> Value {
    let mut crc = 0;
    for c in v.get_arr("esp_image").into_iter().flatten() {
        let b = c.get_str("b64").and_then(bko_holt::bytes::unbase64);
        let (Some(off), Some(b)) = (c.get_u64("offset"), b) else {
            return v;
        };
        crc = bko_holt::other::esp_crc_update(crc, off, &b);
    }
    if v.get("esp_image").is_some() {
        if let Some(old) = v.at_mut(&["esp_image_format", "crc32"]) {
            *old = crc.into();
        }
    }
    v
}

type Provenance = BTreeMap<String, BTreeMap<String, String>>;

/// provenance.tsv (collect-dumps.sh's, beside the raw dumps) by guest: its
/// header's columns to the row's values.  It must be there, with a guest
/// column and one row a guest.
fn provenance(raw: &Path) -> Result<Provenance, String> {
    let p = raw.join("provenance.tsv");
    let text = std::fs::read_to_string(&p).map_err(|e| {
        format!(
            "{}: {e} (collect-dumps.sh writes it beside the raw dumps)",
            p.display()
        )
    })?;
    let mut lines = text.lines();
    let cols: Vec<&str> = lines.next().unwrap_or("").split('\t').collect();
    if !cols.contains(&"guest") {
        return Err(format!("{}: no guest column", p.display()));
    }
    let mut out = BTreeMap::new();
    for (i, l) in lines.enumerate() {
        if l.is_empty() {
            continue;
        }
        let row: BTreeMap<String, String> = cols
            .iter()
            .zip(l.split('\t'))
            .map(|(c, v)| (c.to_string(), v.to_string()))
            .collect();
        let Some(g) = row.get("guest").filter(|g| !g.is_empty()).cloned() else {
            return Err(format!("{}: line {} names no guest", p.display(), i + 2));
        };
        if out.insert(g.clone(), row).is_some() {
            return Err(format!("{}: two rows for {g}", p.display()));
        }
    }
    Ok(out)
}

/// The names of DIR's subdirectories that hold a src.json, sorted (none when
/// DIR isn't there).
fn dumps_in(dir: &Path) -> Result<Vec<String>, String> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut v: Vec<String> = rd
        .filter_map(Result::ok)
        .filter(|e| e.path().join("src.json").is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    v.sort();
    Ok(v)
}

/// The guests to build: provenance.tsv's, each with RAW/GUEST/src.json.  A
/// dump provenance.tsv doesn't list (an earlier collection's, or no source
/// now) or a listed guest without its dump is an error.
fn raw_guests(raw: &Path, prov: &Provenance) -> Result<Vec<String>, String> {
    let dumps = dumps_in(raw)?;
    let extra: Vec<&str> = dumps
        .iter()
        .filter(|g| !prov.contains_key(*g))
        .map(String::as_str)
        .collect();
    let missing: Vec<&str> = prov
        .keys()
        .filter(|g| !dumps.contains(g))
        .map(String::as_str)
        .collect();
    let mut bad = Vec::new();
    if !extra.is_empty() {
        bad.push(format!(
            "dumps that provenance.tsv doesn't list (an earlier collection's?): {}",
            extra.join(", ")
        ));
    }
    if !missing.is_empty() {
        bad.push(format!(
            "provenance.tsv's guests without GUEST/src.json: {}",
            missing.join(", ")
        ));
    }
    if prov.is_empty() {
        bad.push("provenance.tsv lists no guest".to_string());
    }
    if bad.is_empty() {
        Ok(prov.keys().cloned().collect())
    } else {
        Err(format!("{}: {}", raw.display(), bad.join("; ")))
    }
}

/// The provenance columns index.tsv carries (`raw_sha256` stays on the host).
const PROV: [&str; 8] = [
    "host",
    "run",
    "result",
    "report_time",
    "generated",
    "tool_version",
    "generation",
    "image",
];

struct Built {
    text: String,
    row: Vec<String>,
    log: String,
    /// The raw dump's `check_plan` failure, when it failed but the corpus dump
    /// was still made (the plan differs, or it doesn't map back): the class
    /// for the log, the whole message for the host-only error file.
    raw_fail: Option<(String, String)>,
}

/// `check_plan`'s message up to its first detail: what kind of failure,
/// without the identifiers the rest may quote from the raw dump.
fn failure_class(e: &CheckPlanError) -> &'static str {
    e.kind.class()
}

/// Whether `check_plan`'s failure on a raw dump stops that dump (a leak, or
/// no JSON to build from), or is reported while the dump is still made (a
/// plan that differs, a redaction that doesn't map back), its own leak
/// checks standing in for the ones `check_plan` didn't reach.  By kind, every
/// kind named: a new one has to be placed here.
fn stops_the_dump(kind: CheckPlanFailure) -> bool {
    match kind {
        CheckPlanFailure::LeftInDump | CheckPlanFailure::LeftInPlan | CheckPlanFailure::NotJson => {
            true
        }
        CheckPlanFailure::MapBack | CheckPlanFailure::PlanDiffers | CheckPlanFailure::LoadArgs => {
            false
        }
    }
}

/// A built dump, or why it wasn't: (class, message).
type BuildResult = Result<Built, (String, String)>;

fn build_one(guest: &str, raw_text: &str, prov: Option<&BTreeMap<String, String>>) -> BuildResult {
    let hard = |class: &str, detail: String| (class.to_string(), detail);
    let v = json::parse(raw_text).map_err(|e| hard("not JSON", e.message.to_string()))?;
    // 1. The proof on the raw dump.  A leak it finds stops this dump; a plan
    // that differs, or a redaction that doesn't map back, is reported (the
    // test fails at the end) but the dump is still made, its own leak checks
    // below standing in for the ones check_plan didn't reach.
    let (raw_check, raw_fail) = match bko_holt::bugreport::check_plan(raw_text) {
        Ok((ids, lines)) => (format!("ok:{ids}:{lines}"), None),
        Err(e) => {
            let class = failure_class(&e);
            if stops_the_dump(e.kind) {
                return Err(hard(
                    &format!("check_plan on the raw dump: {class}"),
                    e.message,
                ));
            }
            (
                format!("FAIL:{}", class.replace(' ', "-")),
                Some((class.to_string(), e.message)),
            )
        }
    };
    // 2. Redaction, twice.
    let (red, r) = bko_holt::redact::redact(&v);
    let red_text = red.pretty();
    if bko_holt::redact::redact(&v).0.pretty() != red_text {
        return Err(hard("two redactions of the dump differ", String::new()));
    }
    let leaks = r.leaks(&red_text);
    if !leaks.is_empty() {
        return Err(hard(
            "an identifier is left in the redacted dump",
            format!("{leaks:?}"),
        ));
    }
    let a =
        common::plan(&red_text, 0).map_err(|e| hard("the redacted dump can't be planned", e))?;
    let leaks = r.leaks(&(a.out.clone() + &a.err));
    if !leaks.is_empty() {
        return Err(hard(
            "an identifier is left in the redacted dump's plan",
            format!("{leaks:?}"),
        ));
    }
    // 3, 4. E-mail addresses, serials in EFI load options, boot code.
    let mut scrubbed = 0;
    let scrubbed_v = scrub_kernel_hosts(&scrub_emails(&red, &mut scrubbed), &r, &mut scrubbed);
    let scrubbed_v = scrub_option_serials(&scrubbed_v, &r, &mut scrubbed);
    let (mut filled, mut undecodable) = (Vec::new(), Vec::new());
    let out = fill(&scrubbed_v, "", "", &mut filled, &mut undecodable);
    if !undecodable.is_empty() {
        return Err(hard("boot code that isn't base64", undecodable.join(" ")));
    }
    let text = out.pretty();
    // 5. The filled dump plans as the redacted one does, and passes check_plan.
    let b = common::plan(&text, 0).map_err(|e| hard("the corpus dump can't be planned", e))?;
    let fill_plan = if a == b {
        "same".to_string()
    } else {
        let (ta, tb) = (common::golden_text(&a), common::golden_text(&b));
        let problem =
            (b.out.contains("# Problems (") && !a.out.contains("# Problems (")) || b.code != a.code;
        format!(
            "differs:{}{}:{}",
            common::lines_changed(&ta, &tb),
            if problem { ":problem" } else { "" },
            common::stages_changed(&ta, &tb).join("+")
        )
    };
    let (n_after, _) = bko_holt::bugreport::check_plan(&text).map_err(|e| {
        hard(
            &format!("check_plan on the corpus dump: {}", failure_class(&e)),
            e.message,
        )
    })?;
    let after = format!("ok:{n_after}");
    let empty = BTreeMap::new();
    let p = prov.unwrap_or(&empty);
    let mut row = vec![guest.to_string()];
    for c in PROV {
        row.push(
            p.get(c)
                .filter(|x| !x.is_empty())
                .cloned()
                .unwrap_or_else(|| "-".into()),
        );
    }
    let blob_bytes: usize = filled.iter().map(|f| f.bytes).sum();
    row.extend([
        r.entries.len().to_string(),
        raw_check.clone(),
        scrubbed.to_string(),
        filled.len().to_string(),
        blob_bytes.to_string(),
        fill_plan.clone(),
        after.clone(),
        if filled.is_empty() {
            "-".into()
        } else {
            filled
                .iter()
                .map(|f| {
                    format!(
                        "{}={}/{:08x}",
                        f.path.trim_start_matches('.'),
                        f.bytes,
                        f.crc32
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        },
    ]);
    let head = match &raw_fail {
        None => {
            let (ids, lines) = raw_check
                .trim_start_matches("ok:")
                .split_once(':')
                .unwrap_or(("?", "?"));
            format!("ok    {guest}: {ids} identifiers, plan of {lines} lines")
        }
        Some((class, _)) => format!(
            "RAW   {guest}: check_plan on the raw dump: {class} (the message, which may quote the raw dump, is in the raw directory's corpus-build-errors.txt)"
        ),
    };
    let log = format!(
        "{head}; {scrubbed} e-mail address(es), hostname(s) and serial(s) scrubbed; {} boot-code blob(s), {blob_bytes} bytes, filled; filled plan {fill_plan}; check_plan of the corpus dump {after}",
        filled.len()
    );
    Ok(Built {
        text,
        row,
        log,
        raw_fail,
    })
}

/// index.tsv's columns: the guest, its provenance (collect-dumps.sh's), what
/// the build did, and each filled blob as PATH=BYTES/CRC32.  `check_plan_raw`
/// is `ok:IDENTIFIERS:PLAN_LINES` or `FAIL:CLASS`; `check_plan` the corpus
/// dump's (`ok:IDENTIFIERS`).
const COLUMNS: [&str; 17] = [
    "guest",
    "host",
    "run",
    "result",
    "report_time",
    "generated",
    "tool_version",
    "generation",
    "image",
    "identifiers",
    "check_plan_raw",
    "scrubbed",
    "blobs",
    "blob_bytes",
    "fill_plan",
    "check_plan",
    "filled",
];

#[test]
#[ignore = "needs BKO_HOLT_CORPUS_RAW and BKO_HOLT_CORPUS_OUT"]
fn corpus_build() {
    let (Some(raw), Some(out)) = (
        std::env::var_os("BKO_HOLT_CORPUS_RAW"),
        std::env::var_os("BKO_HOLT_CORPUS_OUT"),
    ) else {
        panic!(
            "set BKO_HOLT_CORPUS_RAW (the raw dumps: GUEST/src.json, provenance.tsv) and BKO_HOLT_CORPUS_OUT (the corpus to write)"
        );
    };
    let (raw, out) = (PathBuf::from(raw), PathBuf::from(out));
    assert_ne!(
        raw.canonicalize().ok(),
        out.canonicalize().ok(),
        "BKO_HOLT_CORPUS_OUT must not be the raw directory"
    );
    let prov = provenance(&raw).unwrap_or_else(|e| panic!("{e}"));
    let guests = raw_guests(&raw, &prov).unwrap_or_else(|e| panic!("{e}"));
    let stale: Vec<String> = dumps_in(&out)
        .unwrap_or_else(|e| panic!("{e}"))
        .into_iter()
        .filter(|g| !guests.contains(g))
        .collect();
    assert!(
        stale.is_empty(),
        "{} holds dumps this build doesn't make: {} (build into an empty directory, or remove them)",
        out.display(),
        stale.join(", ")
    );
    // Every dump is built before anything is written.
    let built: Vec<(&String, BuildResult)> = guests
        .iter()
        .map(|g| {
            let r = match std::fs::read(raw.join(g).join("src.json")).map(String::from_utf8) {
                Ok(Ok(text)) => build_one(g, &text, prov.get(g)),
                Ok(Err(_)) => Err(("not UTF-8".to_string(), String::new())),
                Err(e) => Err(("can't be read".to_string(), e.to_string())),
            };
            (g, r)
        })
        .collect();
    std::fs::create_dir_all(&out).unwrap();
    // The old index goes first: a build killed from here on leaves none.
    let _ = std::fs::remove_file(out.join("index.tsv"));
    let mut index = COLUMNS.join("\t") + "\n";
    let (mut hard, mut soft, mut errors) = (Vec::new(), Vec::new(), String::new());
    for (g, r) in built {
        match r {
            Ok(b) => {
                println!("{}", b.log);
                let d = out.join(g);
                std::fs::create_dir_all(&d).unwrap();
                common::write_atomic(&d.join("src.json"), b.text.as_bytes())
                    .unwrap_or_else(|e| panic!("{e}"));
                index += &(b.row.join("\t") + "\n");
                if let Some((class, msg)) = b.raw_fail {
                    soft.push(format!("{g}: {class}"));
                    errors += &format!("{g}: {msg}\n");
                }
            }
            Err((class, msg)) => {
                // Nothing of this dump is written, and an older one goes.
                let _ = std::fs::remove_file(out.join(g).join("src.json"));
                println!(
                    "FAIL  {g}: {class} (no corpus dump made; the message is in the raw directory's corpus-build-errors.txt)"
                );
                hard.push(format!("{g}: {class}"));
                errors += &format!("{g}: {class}: {msg}\n");
            }
        }
    }
    common::write_atomic(&out.join("index.tsv"), index.as_bytes())
        .unwrap_or_else(|e| panic!("{e}"));
    // The messages quote the raw dumps: they stay beside them.
    let elog = raw.join("corpus-build-errors.txt");
    if errors.is_empty() {
        let _ = std::fs::remove_file(&elog);
    } else {
        std::fs::write(&elog, &errors).unwrap();
    }
    println!(
        "{} of {} dumps built into {}; check_plan on the raw dump failed for {} of them, which are still in the corpus",
        guests.len() - hard.len(),
        guests.len(),
        out.display(),
        soft.len()
    );
    assert!(
        hard.is_empty() && soft.is_empty(),
        "not made: {hard:?}; made, but check_plan failed on the raw dump: {soft:?}"
    );
}

#[test]
fn check_plan_failures_by_kind() {
    use CheckPlanFailure as F;
    // index.tsv's FAIL:CLASS and the log carry these words: as they were.
    let classes = [
        (
            F::MapBack,
            "the redacted dump doesn't map back to the original",
        ),
        (F::PlanDiffers, "the plan of the redacted dump differs"),
        (F::LeftInPlan, "left in the redacted dump's plan"),
        (F::LeftInDump, "left in the redacted dump"),
        (F::NotJson, "not JSON"),
        (F::LoadArgs, "load's arguments"),
    ];
    for (k, c) in classes {
        assert_eq!(k.class(), c);
        // A leak stops the dump, and so does no JSON; the rest are reported.
        assert_eq!(
            stops_the_dump(k),
            matches!(k, F::LeftInPlan | F::LeftInDump | F::NotJson),
            "{k:?}"
        );
        assert_eq!(
            k.is_leak(),
            matches!(k, F::LeftInPlan | F::LeftInDump),
            "{k:?}"
        );
    }
    let e = bko_holt::bugreport::check_plan("{").unwrap_err();
    assert_eq!(e.kind, F::NotJson);
    assert!(
        e.message.starts_with("not JSON: ") && e.to_string() == e.message,
        "{e}"
    );
    assert_eq!(failure_class(&e), "not JSON");
}

#[test]
fn a_hostname_in_the_kernels_version_strings() {
    let d = json::parse(
        r#"{"host": {"hostname": "oldbox"}, "os": {"id": "x",
            "kernel_version": "X 6.4 #1: Mon root@oldbox:/usr/obj/oldboxes/sys/oldbox",
            "kernel_release": "6.12+oldbox-amd64", "pretty_name": "oldbox"}}"#,
    )
    .unwrap();
    let (red, r) = bko_holt::redact::redact(&d);
    // redact.rs replaces it there itself; the backstop, on what an older one
    // left, does the same.
    let mut n = 0;
    assert_eq!(scrub_kernel_hosts(&red, &r, &mut n).pretty(), red.pretty());
    assert_eq!(n, 0);
    let v = scrub_kernel_hosts(&d, &r, &mut n);
    assert_eq!(
        v.get("os").map(Value::pretty),
        red.get("os").map(Value::pretty)
    );
    let s = |k: &str| {
        v.at(&["os", k])
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    };
    assert_eq!(n, 3);
    assert_eq!(
        s("kernel_version"),
        "X 6.4 #1: Mon root@host1:/usr/obj/oldboxes/sys/host1"
    );
    assert_eq!(s("kernel_release"), "6.12+host1-amd64");
    assert_eq!(s("pretty_name"), "oldbox", "only the kernel's strings");
    let mut n = 0;
    assert_eq!(scrub_kernel_hosts(&v, &r, &mut n).pretty(), v.pretty());
    assert_eq!(n, 0);
}

#[test]
fn a_disks_serial_in_an_efi_load_option() {
    // "UEFI QEMU NVMe Ctrl qemudisk42 1", as OVMF writes it: attributes, the
    // path's length, the description in UTF-16, an end node.
    let option = |serial: &str| {
        let text: Vec<u8> = format!("UEFI QEMU NVMe Ctrl {serial} 1")
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let b = [&[1, 0, 0, 0, 4, 0][..], &text, &[0x7f, 0xff, 4, 0]].concat();
        bko_holt::bytes::hex(&b)
    };
    let d = json::parse(&format!(
        r#"{{"storage": {{"disks": [{{"name": "nvme0n1", "serial": "qemudisk42"}}]}},
            "boot": {{"efi": {{"entries": [
              {{"description": "UEFI QEMU NVMe Ctrl qemudisk42 1", "load_option_hex": "{}"}},
              {{"description": "SteamOS", "load_option_hex": "{}"}}]}}}}}}"#,
        option("qemudisk42"),
        option("other")
    ))
    .unwrap();
    let (red, r) = bko_holt::redact::redact(&d);
    let s = |v: &Value, i: &str, k: &str| {
        v.at(&["boot", "efi", "entries", i, k])
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    };
    // redact.rs's own stand-in, of the serial's length (9897f63a): the
    // backstop finds nothing left.
    assert_eq!(s(&red, "0", "description"), "UEFI QEMU NVMe Ctrl serial1 1");
    assert_eq!(s(&red, "0", "load_option_hex"), option("serial1xxx"));
    assert_eq!(s(&red, "1", "load_option_hex"), option("other"));
    let mut n = 0;
    assert_eq!(scrub_option_serials(&red, &r, &mut n).pretty(), red.pretty());
    assert_eq!(n, 0);
    // A serial a redaction left in a load option (as one before 9897f63a
    // did: steamos3's first build) becomes its pseudonym.
    let mut n = 0;
    let v = scrub_option_serials(&d, &r, &mut n);
    assert_eq!(n, 1);
    assert_eq!(s(&v, "0", "load_option_hex"), option("serial1___"));
    assert_eq!(s(&v, "1", "load_option_hex"), option("other"));
    let mut n = 0;
    assert_eq!(scrub_option_serials(&v, &r, &mut n).pretty(), v.pretty());
    assert_eq!(n, 0);
}

#[test]
fn e_mail_shapes() {
    // Shaped like a BSD kernel's build signature; the addresses are RFC 2606's.
    let s = "NetBSD 11.0 (GENERIC) #0: Sat Mar  1 00:00:00 UTC 2026\n\tbuilds@mkrepro.example.org:/usr/src/sys/arch/amd64/compile/GENERIC";
    assert_eq!(email_spans(s).len(), 1);
    let mut n = 0;
    let v = scrub_emails(&Value::Str(s.into()), &mut n);
    assert_eq!(n, 1);
    assert_eq!(
        v.as_str().unwrap(),
        s.replace("builds@mkrepro.example.org", EMAIL_SCRUB)
    );
    for not in ["user@host", "a@b.c", "@example.org", "root@", "x@y.12"] {
        assert!(email_spans(not).is_empty(), "{not}");
    }
    assert_eq!(email_spans("root@www.example.com:/usr/obj").len(), 1);
}

#[test]
fn sysupdate_match_patterns_are_not_e_mail() {
    // GNOME OS's transfers: their patterns look like addresses to email_spans.
    let pats = r#"["gnomeos_@v.efi", "gnomeos_@v+@l-@d.efi", "gnomeos-x86-64_@v.usr-x86-64.raw.xz", "builds@mkrepro.example.org"]"#;
    let v = json::parse(&format!(
        r#"{{"boot": {{"sysupdate": {{"transfers": [
            {{"source": {{"match_pattern": {pats}}}, "target": {{"match_pattern": {pats}}}}}]}}}},
          "os": {{"match_pattern": {pats}}}}}"#
    ))
    .unwrap();
    let mut n = 0;
    let out = scrub_emails(&v, &mut n);
    let at = |p: &[&str]| -> Vec<String> {
        out.at(p)
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    };
    let t = &out
        .at(&["boot", "sysupdate", "transfers"])
        .unwrap()
        .as_array()
        .unwrap()[0];
    for side in ["source", "target"] {
        let got: Vec<&str> = t
            .at(&[side, "match_pattern"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        // The specifiers kept; an address at the same path still scrubbed.
        assert_eq!(
            got,
            [
                "gnomeos_@v.efi",
                "gnomeos_@v+@l-@d.efi",
                "gnomeos-x86-64_@v.usr-x86-64.raw.xz",
                EMAIL_SCRUB
            ],
            "{side}"
        );
    }
    // Elsewhere, the same strings are scrubbed as before.
    assert!(
        at(&["os", "match_pattern"])
            .iter()
            .all(|s| s.contains(EMAIL_SCRUB)),
        "{:?}",
        at(&["os", "match_pattern"])
    );
    assert_eq!(n, 2 + 4);
    for (s, yes) in [
        ("gnomeos_@v.efi", true),
        ("@v+@l-@d", true),
        ("x_@h", true),
        ("user@vendor.example.org", false),
        ("a@x.efi", false),
        ("gnomeos_@v.efi user@example.org", false),
    ] {
        assert_eq!(only_specifiers(s), yes, "{s}");
    }
}

#[test]
fn boot_code_is_filled_to_its_length() {
    let code = bko_holt::bytes::base64(&[0xeb, 0x63, 0x90, 1, 2, 3, 4]);
    let img = bko_holt::bytes::base64(&vec![7u8; 1500]);
    let v = json::parse(&format!(
        r#"{{"storage": {{"disks": [{{"boot_code": {{"kind": "grub2", "code_b64": "{code}", "first_bytes": "eb6390"}},
            "partitions": [{{"esp_image": [{{"offset": 0, "b64": "{img}"}}], "boot_code": {{"image_b64": "{img}"}}}}]}}]}},
            "boot": {{"efi": {{"entries": [{{"load_option_hex": "0100"}}]}}}}, "b64": "{img}"}}"#
    ))
    .unwrap();
    let (mut f, mut bad) = (Vec::new(), Vec::new());
    let o = fill(&v, "", "", &mut f, &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
    let paths: Vec<&str> = f.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            ".storage.disks.0.boot_code.code_b64",
            ".storage.disks.0.partitions.0.esp_image.0.b64",
            ".storage.disks.0.partitions.0.boot_code.image_b64"
        ]
    );
    assert_eq!(f[1].bytes, 1500);
    assert_eq!(f[1].crc32, bko_holt::bytes::crc32(&vec![7u8; 1500]));
    let back_in = |o: &Value, p: &[&str]| {
        bko_holt::bytes::unbase64(o.at(p).and_then(Value::as_str).unwrap()).unwrap()
    };
    let back = |p: &[&str]| back_in(&o, p);
    assert_eq!(
        back(&[
            "storage",
            "disks",
            "0",
            "partitions",
            "0",
            "esp_image",
            "0",
            "b64"
        ]),
        filler(1500)
    );
    assert_eq!(
        back(&["storage", "disks", "0", "boot_code", "code_b64"]).len(),
        7
    );
    // Not boot code: kept.
    assert_eq!(
        o.at(&["storage", "disks", "0", "boot_code", "first_bytes"]),
        v.at(&["storage", "disks", "0", "boot_code", "first_bytes"])
    );
    assert_eq!(
        o.at(&["boot", "efi", "entries", "0", "load_option_hex"]),
        v.at(&["boot", "efi", "entries", "0", "load_option_hex"])
    );
    assert_eq!(o.get("b64"), v.get("b64"));
    assert_eq!(
        o.at(&[
            "storage",
            "disks",
            "0",
            "partitions",
            "0",
            "esp_image",
            "0",
            "offset"
        ])
        .and_then(Value::as_u64),
        Some(0)
    );
    // An ESP image's checksum is the filled image's, as write-table takes it;
    // what else its format says stays.
    let esp = json::parse(&format!(
        r#"{{"partitions": [{{"esp_image": [{{"offset": 512, "b64": "{img}"}}, {{"offset": 4096, "b64": "{code}"}}],
            "esp_image_format": {{"version": 2, "kind": "fat", "stored_bytes": 1507, "crc32": 1}}}}]}}"#
    ))
    .unwrap();
    let (mut f, mut bad) = (Vec::new(), Vec::new());
    let o = fill(&esp, "", "", &mut f, &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
    let crc = bko_holt::other::esp_crc_update(0, 512, &filler(1500));
    let crc = bko_holt::other::esp_crc_update(crc, 4096, &filler(7));
    let format = ["partitions", "0", "esp_image_format"];
    assert_eq!(
        o.at(&format).map(Value::compact),
        Some(format!(
            r#"{{"version":2,"kind":"fat","stored_bytes":1507,"crc32":{crc}}}"#
        ))
    );
    // Ubuntu Core's boot areas: the MBR code and BIOS Boot's image, not
    // their SHA-256.
    let sc = json::parse(&format!(r#"{{"boot": {{"snapcore": {{"boot_areas": {{"mbr_code_b64": "{code}", "mbr_code_sha256": "ab", "bios_boot": {{"image_b64": "{img}", "sha256": "cd"}}}}}}}}}}"#)).unwrap();
    let (mut f, mut bad) = (Vec::new(), Vec::new());
    let o = fill(&sc, "", "", &mut f, &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(
        f.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(),
        [
            ".boot.snapcore.boot_areas.mbr_code_b64",
            ".boot.snapcore.boot_areas.bios_boot.image_b64"
        ]
    );
    assert_eq!(
        back_in(&o, &["boot", "snapcore", "boot_areas", "mbr_code_b64"]),
        filler(7)
    );
    assert_eq!(
        o.at(&["boot", "snapcore", "boot_areas", "mbr_code_sha256"])
            .and_then(Value::as_str),
        Some("ab")
    );
    // Boot code that isn't base64 is named, not emptied.
    let torn =
        json::parse(r#"{"storage": {"disks": [{"boot_code": {"code_b64": "not base64!"}}]}}"#)
            .unwrap();
    let (mut f, mut bad) = (Vec::new(), Vec::new());
    let o = fill(&torn, "", "", &mut f, &mut bad);
    assert_eq!(bad, ["storage.disks.0.boot_code.code_b64"]);
    assert!(f.is_empty());
    assert_eq!(o, torn);
}

#[test]
fn raw_dumps_come_from_provenance_tsv() {
    let dir = bko_holt::testutil::TempDir::new("corpus-build-raw");
    let raw = dir.path().join("raw");
    for g in ["a", "b"] {
        std::fs::create_dir_all(raw.join(g)).unwrap();
        std::fs::write(raw.join(g).join("src.json"), "{}").unwrap();
    }
    std::fs::create_dir_all(raw.join("empty")).unwrap();
    let tsv = |rows: &str| {
        std::fs::write(
            raw.join("provenance.tsv"),
            format!("guest\thost\trun\n{rows}"),
        )
        .unwrap();
    };
    assert!(
        provenance(&raw).unwrap_err().contains("provenance.tsv"),
        "none there"
    );
    tsv("a\tchopin\tr4all\nb\tcinqcent\tr4all\n");
    let p = provenance(&raw).unwrap();
    assert_eq!(p["b"]["host"], "cinqcent");
    assert_eq!(raw_guests(&raw, &p).unwrap(), ["a", "b"]);
    // b's dump from an earlier collection, which this one didn't list.
    tsv("a\tchopin\tr4all\n");
    let e = raw_guests(&raw, &provenance(&raw).unwrap()).unwrap_err();
    assert!(
        e.contains("doesn't list (an earlier collection's?): b"),
        "{e}"
    );
    // A listed guest without its dump.
    tsv("a\tchopin\tr4all\nb\tchopin\tr4all\nc\tchopin\tr4all\n");
    assert!(
        raw_guests(&raw, &provenance(&raw).unwrap())
            .unwrap_err()
            .contains("without GUEST/src.json: c")
    );
    // Malformed: two rows for a guest, a row without one, no guest column.
    tsv("a\tchopin\tr4all\na\tcinqcent\tr4all\n");
    assert!(provenance(&raw).unwrap_err().contains("two rows for a"));
    tsv("\tchopin\tr4all\n");
    assert!(
        provenance(&raw)
            .unwrap_err()
            .contains("line 2 names no guest")
    );
    std::fs::write(raw.join("provenance.tsv"), "host\trun\n").unwrap();
    assert!(provenance(&raw).unwrap_err().contains("no guest column"));
    assert_eq!(
        dumps_in(&dir.path().join("nosuch")).unwrap(),
        Vec::<String>::new()
    );
}
