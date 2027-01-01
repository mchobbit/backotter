//! "Is this stick good enough?" (stick-config.md): the write-time
//! warnings past bko-holt's `schema_warnings` (the stick is still written:
//! an old stick that can fetch the repository location is better than
//! nothing).
//!
//! - `zfs_features_unknown`: an entry of system.json's
//!   `requirements.zfs_features` is missing from the marker's
//!   `zfs.features`, so the stick can't import the pool.  A marker whose
//!   `zfs` is null (an image without ZFS) misses them all.
//! - `kernel_newer`: the machine runs a newer kernel series (major.minor)
//!   than the stick's (7.2 against 7.0).  The marker doesn't list the
//!   image's modules, so all it can say is that one may be missing.
//! - `bcachefs_secure_boot`: a bcachefs file system in the layout, and the
//!   machine booted with Secure Boot on: the image's bcachefs module is
//!   built by DKMS and isn't signed.

use bko_holt::json::Value;

/// A warning: its code and words.
pub type Warning = (&'static str, String);

/// A kernel release's series, `7.0.0-30-generic` as (7, 0).  `None` when it
/// doesn't start with two numbers that fit, one character apart.
fn series(release: &str) -> Option<(u64, u64)> {
    let mut numbers = release
        .split(|c: char| !c.is_ascii_digit())
        .map_while(|digits| digits.parse().ok());
    Some((numbers.next()?, numbers.next()?))
}

/// The strings of the array at PATH in V: none if there is no such array.
fn strings_at<'a>(v: &'a Value, path: &[&str]) -> impl Iterator<Item = &'a str> {
    v.arr_at(path).iter().filter_map(Value::as_str)
}

/// Whether V (a layout, or a part of one) has a bcachefs file system: a
/// `type`, `fstype` or `vfstype` of `bcachefs` anywhere in it.
fn has_bcachefs(v: &Value) -> bool {
    // autorewritten
    match v {
        Value::Obj(members) => members.iter().any(|(key, x)| {
            let is_bcachefs = matches!(key.as_str(), "type" | "fstype" | "vfstype")
                && x.as_str() == Some("bcachefs");
            is_bcachefs || has_bcachefs(x)
        }),
        Value::Arr(items) => items.iter().any(has_bcachefs),
        _ => false,
    }
}

/// The warnings for writing SYSTEM to the stick whose marker is MARKER
/// (as a document: its `kernel` and `zfs`).
pub fn warnings(marker: &Value, system: &Value) -> Vec<Warning> {
    [
        zfs_features_unknown(marker, system),
        kernel_newer(marker, system),
        bcachefs_secure_boot(system),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn zfs_features_unknown(marker: &Value, system: &Value) -> Option<Warning> {
    // autorewritten
    let known: Vec<&str> = strings_at(marker, &["zfs", "features"]).collect();
    let unknown: Vec<&str> = strings_at(system, &["requirements", "zfs_features"])
        .filter(|feature| !known.contains(feature))
        .collect();
    if unknown.is_empty() {
        return None;
    }
    let unknown = unknown.join(", ");
    let why = if marker.get("zfs").is_none_or(Value::is_null) {
        "this stick's image has no ZFS".to_string()
    } else {
        let version = marker.str_at(&["zfs", "version"]);
        let version = version.unwrap_or("(version unknown)");
        format!("this stick's OpenZFS {version} doesn't know {unknown}")
    };
    Some((
        "zfs_features_unknown",
        format!(
            "this machine's ZFS pools use {unknown}, and {why}: the stick can't import them; \
             write a newer image to the stick"
        ),
    ))
}

/// Says nothing when either release is missing or has no series to compare.
fn kernel_newer(marker: &Value, system: &Value) -> Option<Warning> {
    // autorewritten
    let ours = system.str_at(&["os", "kernel"])?;
    let sticks = marker.get_str("kernel")?;
    if series(ours)? > series(sticks)? {
        Some((
            "kernel_newer",
            format!(
                "this machine runs kernel {ours}, a newer series than the stick's {sticks}: \
                 the stick may lack a driver this machine needs; write a newer image to the stick"
            ),
        ))
    } else {
        None
    }
}

/// Says nothing when SYSTEM came without its layout (left out for room): it
/// can't tell.
fn bcachefs_secure_boot(system: &Value) -> Option<Warning> {
    // autorewritten
    let secure_boot = system.bool_at(&["os", "secure_boot"]) == Some(true);
    if secure_boot && system.get("layout").is_some_and(has_bcachefs) {
        Some((
            "bcachefs_secure_boot",
            "this machine has a bcachefs file system and booted with Secure Boot on: \
             the stick's bcachefs module isn't signed, so a restore needs Secure Boot turned off first"
                .to_string(),
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::json::parse;

    const MARKER: &str = r#"{"kernel": "7.0.0-30-generic", "zfs": {"version": "2.4.1", "features": ["encryption", "draid"]}}"#;

    #[track_caller]
    fn check(marker: &str, system: &str, want: &[Warning]) {
        let got = warnings(&parse(marker).unwrap(), &parse(system).unwrap());
        assert_eq!(got, want, "marker {marker}, system {system}");
    }

    fn zfs(missing: &str, why: &str) -> Warning {
        let text = format!(
            "this machine's ZFS pools use {missing}, and this stick's {why}: the stick can't import them; write a newer image to the stick"
        );
        ("zfs_features_unknown", text)
    }

    fn kernel(ours: &str, sticks: &str) -> Warning {
        let text = format!(
            "this machine runs kernel {ours}, a newer series than the stick's {sticks}: the stick may lack a driver this machine needs; write a newer image to the stick"
        );
        ("kernel_newer", text)
    }

    fn bcachefs() -> Warning {
        let text = "this machine has a bcachefs file system and booted with Secure Boot on: the stick's bcachefs module isn't signed, so a restore needs Secure Boot turned off first";
        ("bcachefs_secure_boot", text.to_string())
    }

    #[test]
    fn all_three_in_order() {
        let system = r#"{"layout": {"type": "bcachefs"}, "os": {"secure_boot": true, "kernel": "7.2.1-arch1-1"},
            "requirements": {"zfs_features": ["raidz_expansion"]}}"#;
        let want = [
            zfs(
                "raidz_expansion",
                "OpenZFS 2.4.1 doesn't know raidz_expansion",
            ),
            kernel("7.2.1-arch1-1", "7.0.0-30-generic"),
            bcachefs(),
        ];
        check(MARKER, system, &want);
    }

    #[test]
    fn documents_with_nothing_to_compare() {
        for odd in ["{}", "null", "[]", "7", r#""zfs""#] {
            check(MARKER, odd, &[]);
            check(odd, "{}", &[]);
            check(odd, r#"{"os": {"kernel": "9.9.9"}}"#, &[]);
        }
    }

    #[test]
    fn zfs_features_the_stick_lacks() {
        // What the pools use, and the ones the stick doesn't know.
        for (used, missing) in [
            (r#"["encryption"]"#, ""),
            (r#"["draid", "encryption"]"#, ""),
            (r#"["encryption", "raidz_expansion"]"#, "raidz_expansion"),
            // In the machine's order, as often as it names them.
            (r#"["z", "draid", "z", "a", "z"]"#, "z, z, a, z"),
            // Only the very name will do.
            (
                r#"["draid2", "raid", "Draid", " draid", ""]"#,
                "draid2, raid, Draid,  draid, ",
            ),
            (r#"[7, null, ["x"], "x"]"#, "x"),
            ("[7, null]", ""),
            // No pools.
            ("[]", ""),
            ("null", ""),
            (r#""x""#, ""),
            (r#"{"x": "x"}"#, ""),
        ] {
            let system = format!(r#"{{"requirements": {{"zfs_features": {used}}}}}"#);
            let why = format!("OpenZFS 2.4.1 doesn't know {missing}");
            let want = (!missing.is_empty()).then(|| zfs(missing, &why));
            check(MARKER, &system, want.as_slice());
        }
    }

    #[test]
    fn zfs_of_the_marker() {
        let system = r#"{"requirements": {"zfs_features": ["a", "b"]}}"#;
        let none = "image has no ZFS";
        let unknown = "OpenZFS (version unknown) doesn't know a, b";
        for (marker, missing, why) in [
            ("{}", "a, b", none),
            ("null", "a, b", none),
            (r#"{"zfs": null}"#, "a, b", none),
            // The first of two `zfs` counts.
            (r#"{"zfs": null, "zfs": {"features": ["a"]}}"#, "a, b", none),
            (r#"{"zfs": {}}"#, "a, b", unknown),
            (r#"{"zfs": "2.4.1"}"#, "a, b", unknown),
            (r#"{"zfs": ["a", "b"]}"#, "a, b", unknown),
            (
                r#"{"zfs": {"version": 2, "features": "a"}}"#,
                "a, b",
                unknown,
            ),
            (
                r#"{"zfs": {"version": "2.3", "features": [null, "b"]}}"#,
                "a",
                "OpenZFS 2.3 doesn't know a",
            ),
            (
                r#"{"zfs": {"version": ""}}"#,
                "a, b",
                "OpenZFS  doesn't know a, b",
            ),
        ] {
            check(marker, system, &[zfs(missing, why)]);
        }
        // No pools: nothing to say, whatever the image.
        let no_pools = r#"{"requirements": {"zfs_features": []}}"#;
        check(r#"{"zfs": null}"#, no_pools, &[]);
    }

    #[test]
    fn kernel_series_compared() {
        for (ours, sticks, newer) in [
            ("7.0.9-31-generic", "7.0.0-30-generic", false),
            ("6.12.48+deb13-amd64", "7.0.0-30-generic", false),
            ("6.18.1", "7.0.0", false),
            ("7.2.1-arch1-1", "7.0.0-30-generic", true),
            ("8.0", "7.0.0-30-generic", true),
            ("8.0", "7.9", true),
            // As numbers, not as text.
            ("6.10.0", "6.9.0", true),
            ("6.9.0", "6.10.0", false),
            // One that can't be read, on either side.
            ("unknown", "7.0.0", false),
            ("9", "7.0.0", false),
            ("9.9.9", "unknown", false),
            ("9.9.9", "", false),
        ] {
            let marker = format!(r#"{{"kernel": "{sticks}"}}"#);
            let system = format!(r#"{{"os": {{"kernel": "{ours}"}}}}"#);
            let want = newer.then(|| kernel(ours, sticks));
            check(&marker, &system, want.as_slice());
        }
        check(r#"{"kernel": 7.0}"#, r#"{"os": {"kernel": "9.9.9"}}"#, &[]);
        check(MARKER, r#"{"os": {"kernel": 9.9}}"#, &[]);
        // The first of two counts.
        let twice = r#"{"os": {"kernel": "7.0", "kernel": "9.9.9"}}"#;
        check(MARKER, twice, &[]);
    }

    #[test]
    fn series_of_a_release() {
        for (release, want) in [
            ("7.0.0-30-generic", Some((7, 0))),
            ("6.12.48+deb13-amd64", Some((6, 12))),
            ("7.0", Some((7, 0))),
            ("7.2-rc1", Some((7, 2))),
            ("7.2rc1", Some((7, 2))),
            ("7-1", Some((7, 1))),
            ("07.010", Some((7, 10))),
            // Up to u64's end.
            (
                "18446744073709551615.18446744073709551615",
                Some((u64::MAX, u64::MAX)),
            ),
            ("18446744073709551616.1", None),
            ("1.100000000000000000000", None),
            ("", None),
            ("7", None),
            ("7.", None),
            (".7", None),
            ("7..0", None),
            ("v7.0", None),
            ("+7.0", None),
            ("7.+1", None),
            (" 7.0", None),
            // Arabic digits.
            ("7.\u{660}", None),
            ("7.2\u{660}", Some((7, 2))),
        ] {
            assert_eq!(series(release), want, "{release:?}");
        }
    }

    #[test]
    fn bcachefs_in_the_layout() {
        let deep = |x: &str| format!("{}{x}{}", "[".repeat(250), "]".repeat(250));
        for (layout, found) in [
            (
                r#"{"storage": {"disks": [{"partitions": [{"content": {"type": "bcachefs"}}]}]}}"#,
                true,
            ),
            (
                r#"{"storage": {"disks": [{"partitions": [{"content": {"type": "ext4"}}]}]}}"#,
                false,
            ),
            (r#"{"fstype": "bcachefs"}"#, true),
            (r#"{"mounts": [{}, {"vfstype": "bcachefs"}]}"#, true),
            // Any of a key given twice.
            (r#"{"type": "ext4", "type": "bcachefs"}"#, true),
            (r#"{"type": {"type": "bcachefs"}}"#, true),
            (&deep(r#"{"type": "bcachefs"}"#), true),
            (&deep(r#"{"type": "ext4"}"#), false),
            // Another key, another value.
            (r#"{"parttype": "bcachefs", "bcachefs": "type"}"#, false),
            (r#"{"type": "bcachefs2", "fstype": "Bcachefs"}"#, false),
            (r#"{"type": ["bcachefs"]}"#, false),
            (r#""bcachefs""#, false),
            ("null", false),
        ] {
            let system = format!(r#"{{"os": {{"secure_boot": true}}, "layout": {layout}}}"#);
            let want = found.then(bcachefs);
            check(MARKER, &system, want.as_slice());
        }
        // Without its layout (left out for room), it can't tell: no word.
        check(MARKER, r#"{"os": {"secure_boot": true}}"#, &[]);
    }

    #[test]
    fn bcachefs_without_secure_boot() {
        for os in [
            "{}",
            "null",
            r#"{"secure_boot": false}"#,
            r#"{"secure_boot": null}"#,
            r#"{"secure_boot": "true"}"#,
            r#"{"secure_boot": false, "secure_boot": true}"#,
        ] {
            let system = format!(r#"{{"os": {os}, "layout": {{"type": "bcachefs"}}}}"#);
            check(MARKER, &system, &[]);
        }
        // Only the layout counts.
        let elsewhere = r#"{"type": "bcachefs", "os": {"secure_boot": true, "type": "bcachefs"}}"#;
        check(MARKER, elsewhere, &[]);
    }
}
