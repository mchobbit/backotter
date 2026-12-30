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

    fn codes(m: &str, s: &str) -> Vec<&'static str> {
        warnings(&parse(m).unwrap(), &parse(s).unwrap())
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    const MARKER: &str = r#"{"kernel": "7.0.0-30-generic", "zfs": {"version": "2.4.1", "features": ["encryption", "draid"]}}"#;

    #[test]
    fn zfs_features_against_the_marker() {
        let s = r#"{"requirements": {"zfs_features": ["encryption"]}}"#;
        assert!(codes(MARKER, s).is_empty());
        let s = r#"{"requirements": {"zfs_features": ["encryption", "raidz_expansion"]}}"#;
        let w = warnings(&parse(MARKER).unwrap(), &parse(s).unwrap());
        assert_eq!(w[0].0, "zfs_features_unknown");
        assert!(
            w[0].1.contains("raidz_expansion") && !w[0].1.contains("encryption,"),
            "{}",
            w[0].1
        );
        assert!(w[0].1.contains("OpenZFS 2.4.1"), "{}", w[0].1);
        // No ZFS on the image.
        let w = warnings(&parse(r#"{"zfs": null}"#).unwrap(), &parse(s).unwrap());
        assert!(w[0].1.contains("has no ZFS"), "{}", w[0].1);
        // No pools: nothing to say, whatever the image.
        assert!(
            codes(
                r#"{"zfs": null}"#,
                r#"{"requirements": {"zfs_features": []}}"#
            )
            .is_empty()
        );
    }

    #[test]
    fn newer_kernel_series() {
        assert!(codes(MARKER, r#"{"os": {"kernel": "7.0.9-31-generic"}}"#).is_empty());
        assert!(codes(MARKER, r#"{"os": {"kernel": "6.12.48+deb13-amd64"}}"#).is_empty());
        assert_eq!(
            codes(MARKER, r#"{"os": {"kernel": "7.2.1-arch1-1"}}"#),
            ["kernel_newer"]
        );
        assert_eq!(
            codes(MARKER, r#"{"os": {"kernel": "8.0"}}"#),
            ["kernel_newer"]
        );
        // A marker with no kernel, or a machine's that won't parse: no word.
        assert!(codes("{}", r#"{"os": {"kernel": "9.9.9"}}"#).is_empty());
        assert!(codes(MARKER, r#"{"os": {"kernel": "unknown"}}"#).is_empty());
        assert_eq!(series("7.0.0-30-generic"), Some((7, 0)));
        assert_eq!(series("6.12.48+deb13-amd64"), Some((6, 12)));
    }

    #[test]
    fn bcachefs_with_secure_boot() {
        let lay = r#""layout": {"storage": {"disks": [{"partitions": [{"content": {"type": "bcachefs"}}]}]}}"#;
        let on = format!(r#"{{"os": {{"secure_boot": true}}, {lay}}}"#);
        let off = format!(r#"{{"os": {{"secure_boot": false}}, {lay}}}"#);
        assert_eq!(codes(MARKER, &on), ["bcachefs_secure_boot"]);
        assert!(codes(MARKER, &off).is_empty());
        let ext4 = on.replace("bcachefs", "ext4");
        assert!(codes(MARKER, &ext4).is_empty());
        // Without its layout (left out for room), it can't tell: no word.
        assert!(codes(MARKER, r#"{"os": {"secure_boot": true}}"#).is_empty());
    }
}
