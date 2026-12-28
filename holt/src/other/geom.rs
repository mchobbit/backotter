//! What GEOM (`FreeBSD`) names a disk by, where a restore can't keep it.

/// The device of an fstab line FILE, SPEC that names its disk by the serial
/// number (GEOM's diskid/): what to say of it, None for any other line.
pub(super) fn by_serial(file: &str, spec: &str) -> Option<String> {
    let place = if file.starts_with('/') { file } else { "swap" };
    spec.starts_with("/dev/diskid/").then(|| format!("/etc/fstab names {place}'s disk by its serial number ({spec}). On a disk with another serial number that line finds nothing, and the restored system may stop in single-user mode at its first start until the line is changed: name the partition by a GPT label (/dev/gpt/...) instead"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_by_the_disks_serial_number_is_said() {
        let w = by_serial("/data", "/dev/diskid/DISK-S1p2").unwrap();
        assert!(
            w.starts_with(
                "/etc/fstab names /data's disk by its serial number (/dev/diskid/DISK-S1p2)."
            ),
            "{w}"
        );
        assert!(
            by_serial("none", "/dev/diskid/DISK-S1p3")
                .unwrap()
                .contains("swap's disk")
        );
        assert_eq!(by_serial("/data", "/dev/gpt/diskid"), None);
    }
}
