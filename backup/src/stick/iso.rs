//! A small file read off an ISO 9660 with Rock Ridge names, as the rescue
//! image's partition 1 is: the image's marker, for `stick update` (renew.rs).
//! Nothing is mounted for it: the image is a plain file, and a stick whose
//! update was stopped may show no partition.

use bko_holt::bytes::{ByteSource, le32};

const BLOCK: u64 = 2048;
/// The biggest folder read.
const FOLDER_MAX: u32 = 1 << 20;

/// Where a file or folder is.
struct Extent {
    block: u32,
    bytes: u32,
    folder: bool,
    /// It goes on in another extent, which this doesn't read.
    more: bool,
}

/// What the file PATH on SRC holds; None: there is no such file.
///
/// # Errors
///
/// SRC isn't such a file system, can't be read, or the file is over MAX bytes.
pub fn read_file(src: &dyn ByteSource, path: &[&str], max: u32) -> Result<Option<Vec<u8>>, String> {
    let volume = src
        .read_exact_at(16 * BLOCK, 2048)
        .ok_or("it can't be read")?;
    if volume[..6] != *b"\x01CD001" {
        return Err("it isn't an ISO 9660 file system".into());
    }
    let mut at = extent(&volume[156..190]);
    for name in path {
        if !at.folder {
            return Ok(None);
        }
        match find(src, &at, name)? {
            Some(found) => at = found,
            None => return Ok(None),
        }
    }
    if at.folder {
        return Ok(None);
    }
    read(src, &at, max).map(Some)
}

fn extent(record: &[u8]) -> Extent {
    Extent {
        block: le32(record, 2),
        bytes: le32(record, 10),
        folder: record[25] & 2 != 0,
        more: record[25] & 0x80 != 0,
    }
}

fn read(src: &dyn ByteSource, at: &Extent, max: u32) -> Result<Vec<u8>, String> {
    if at.bytes > max || at.more {
        return Err(format!("something on it is over {max} bytes"));
    }
    src.read_exact_at(u64::from(at.block) * BLOCK, at.bytes as usize)
        .ok_or_else(|| "it can't be read".into())
}

/// NAME in the folder AT.
fn find(src: &dyn ByteSource, at: &Extent, name: &str) -> Result<Option<Extent>, String> {
    let folder = read(src, at, FOLDER_MAX)?;
    // (No record goes over a block's end.)
    for block in folder.chunks(2048) {
        let mut rest = block;
        while let Some(&len) = rest.first().filter(|&&len| len >= 34) {
            let Some((record, after)) = rest.split_at_checked(len.into()) else {
                return Err("a folder on it is damaged".into());
            };
            if rock_ridge(src, record).is_some_and(|n| n == name.as_bytes()) {
                return Ok(Some(extent(record)));
            }
            rest = after;
        }
    }
    Ok(None)
}

/// The Rock Ridge name in RECORD; None when it has none.
fn rock_ridge(src: &dyn ByteSource, record: &[u8]) -> Option<Vec<u8>> {
    // After the ISO name, whose end is made even.
    let fields = (33 + usize::from(record[32])).next_multiple_of(2);
    let mut area = record.get(fields..)?.to_vec();
    let mut name = Vec::new();
    let mut named = false;
    // (Few areas follow one another; a ring of them ends here.)
    for _ in 0..8 {
        let mut next = None;
        let mut rest = &area[..];
        while let Some((field, after)) = rest
            .get(2)
            .filter(|&&len| len >= 4)
            .and_then(|&len| rest.split_at_checked(len.into()))
        {
            match &field[..2] {
                b"NM" if field.len() >= 5 => {
                    named = true;
                    name.extend(&field[5..]);
                }
                b"CE" if field.len() >= 28 => {
                    next = Some((le32(field, 4), le32(field, 12), le32(field, 20)));
                }
                b"ST" => break,
                _ => {}
            }
            rest = after;
        }
        let Some((block, offset, bytes)) = next.filter(|n| n.2 <= 2048) else {
            break;
        };
        let place = u64::from(block) * BLOCK + u64::from(offset);
        area = src.read_exact_at(place, bytes as usize)?;
    }
    named.then_some(name)
}

/// Such a file system for tests: a folder `.disk` with FILES.
#[doc(hidden)]
pub fn sample(files: &[(&str, &str)]) -> Vec<u8> {
    fn record(iso_name: &[u8], name: &str, block: u32, bytes: usize, folder: bool) -> Vec<u8> {
        let bytes = u32::try_from(bytes).unwrap_or(0);
        let mut r = vec![0; 33];
        r[2..6].copy_from_slice(&block.to_le_bytes());
        r[10..14].copy_from_slice(&bytes.to_le_bytes());
        r[25] = if folder { 2 } else { 0 };
        r[32] = u8::try_from(iso_name.len()).unwrap_or(0);
        r.extend(iso_name);
        r.resize(r.len().next_multiple_of(2), 0);
        // Another field first, as Rock Ridge has several.
        r.extend(b"RR\x05\x01\x89");
        if !name.is_empty() {
            let len = u8::try_from(name.len() + 5).unwrap_or(0);
            r.extend([b'N', b'M', len, 1, 0]);
            r.extend(name.as_bytes());
        }
        r.resize(r.len().next_multiple_of(2), 0);
        r[0] = u8::try_from(r.len()).unwrap_or(0);
        r
    }
    let mut blocks: Vec<Vec<u8>> = vec![Vec::new(); 20];
    let mut volume = b"\x01CD001\x01".to_vec();
    volume.resize(156, 0);
    volume.extend(record(&[0], "", 18, 2048, true));
    blocks[16] = volume;
    let folder = |own: u32| {
        let mut b = record(&[0], "", own, 2048, true);
        b.extend(record(&[1], "", 18, 2048, true));
        b
    };
    blocks[18] = folder(18);
    blocks[18].extend(record(b"_DISK", ".disk", 19, 2048, true));
    blocks[19] = folder(19);
    for (n, (name, text)) in files.iter().enumerate() {
        let at = u32::try_from(blocks.len()).unwrap_or(0);
        let iso_name = format!("F{n}.;1");
        let it = record(iso_name.as_bytes(), name, at, text.len(), false);
        blocks[19].extend(it);
        for part in text.as_bytes().chunks(2048) {
            blocks.push(part.to_vec());
        }
    }
    blocks
        .into_iter()
        .flat_map(|mut b| {
            b.resize(2048, 0);
            b
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::bytes::MemSource;

    #[test]
    fn reads_a_file_by_its_rock_ridge_name() {
        let long = "x".repeat(5000);
        let iso = MemSource(sample(&[("info", "Ubuntu"), ("long.json", &long)]));
        let read = |path: &[&str], max| read_file(&iso, path, max);
        let has = |text: &str| Ok(Some(text.as_bytes().to_vec()));
        assert_eq!(read(&[".disk", "info"], 9), has("Ubuntu"));
        assert_eq!(read(&[".disk", "long.json"], 5000), has(&long));
        for none in [
            &[".disk", "Info"][..],
            &["disk", "info"],
            &[".disk"],
            &[".disk", "info", "x"],
            &[],
        ] {
            assert_eq!(read(none, 9), Ok(None), "{none:?}");
        }
        assert!(read(&[".disk", "info"], 5).unwrap_err().contains("over 5"));
    }

    #[test]
    fn what_is_no_such_file_system() {
        let info = &[".disk", "info"];
        let of = |b: Vec<u8>| read_file(&MemSource(b), info, 9).unwrap_err();
        assert!(of(vec![0; 90_000]).contains("isn't an ISO 9660"));
        assert!(of(vec![0; 9]).contains("can't be read"));
        // Cut off before the folder; a record longer than its block.
        let whole = sample(&[("info", "Ubuntu")]);
        assert!(of(whole[..19 * 2048].to_vec()).contains("can't be read"));
        let mut bad = whole;
        bad[18 * 2048..][..2048].fill(255);
        assert!(of(bad).contains("damaged"));
    }

    /// The real image `BKO_BACKUP_TEST_IMAGE` names, when it does.
    #[test]
    fn a_real_image() {
        let Some(path) = std::env::var_os("BKO_BACKUP_TEST_IMAGE") else {
            return;
        };
        let image = bko_holt::bytes::FileSource::open(path.as_ref()).unwrap();
        let table = super::super::gpt::of_image(&image).unwrap();
        let p1 = table.part(1).on(&image);
        let marker = read_file(&p1, &[".disk", "backotter.json"], 1 << 16).unwrap();
        let marker = String::from_utf8(marker.unwrap()).unwrap();
        let marker = bko_holt::stick::parse_marker(&marker).unwrap();
        assert_eq!(
            (marker.platform.as_deref(), marker.number),
            (Some("linux"), 3)
        );
        let info = read_file(&p1, &[".disk", "info"], 1 << 16)
            .unwrap()
            .unwrap();
        assert!(String::from_utf8(info).unwrap().contains(" amd64 "));
    }
}
