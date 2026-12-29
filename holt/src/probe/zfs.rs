//! ZFS vdev labels.  Each label holds the pool's configuration as an nvlist
//! (the format of /etc/zfs/zpool.cache too), parsed here into JSON so a
//! pool's layout shows even when it isn't imported.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, hex};
use crate::json::{Obj, Value};

/// The size of a label, which starts at a multiple of it.
const LABEL_SIZE: u64 = 256 << 10;
/// Where a label's nvlist is, from the label's start.
const NVLIST_OFFSET: u64 = 16 << 10;
/// The room that it has there.
const NVLIST_SIZE: usize = 112 << 10;

/// Offsets of the four labels on a device of `size` bytes: two at its start,
/// two at its end.  On a device too small for four, only the first.
pub fn label_offsets(size: u64) -> Vec<u64> {
    let end = size - size % LABEL_SIZE;
    if end < 4 * LABEL_SIZE {
        return vec![0];
    }
    vec![0, LABEL_SIZE, end - 2 * LABEL_SIZE, end - LABEL_SIZE]
}

/// The configuration in each label that has a readable one, with whether the
/// label is one of the two at the start of the device.
fn configs(src: &dyn ByteSource) -> impl Iterator<Item = (bool, Value)> {
    let offsets = label_offsets(src.size()).into_iter().enumerate();
    offsets.filter_map(|(i, offset)| {
        let packed = src.read_at(offset + NVLIST_OFFSET, NVLIST_SIZE);
        Some((i < 2, unpack(&packed).ok()?))
    })
}

/// One label on a device (`labels_of`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Label {
    /// It is one of the two at the start of the device.
    pub(crate) front: bool,
    /// The GUID of its pool; None: a cache or spare device's, which doesn't
    /// say whose it is.
    pub(crate) pool: Option<u64>,
    /// The GUID of the vdev that it says the device is.
    pub(crate) guid: u64,
    /// The GUID of the top-level vdev which that is or is in, where the pool
    /// can't be imported without it: not a log's.
    pub(crate) data: Option<u64>,
}

/// The labels on a device by which ZFS takes it, wherever they are: any of
/// the four, where `probe` goes by those at the start alone; mke2fs leaves the
/// two at the end.
pub(crate) fn labels_of(src: &dyn ByteSource) -> Vec<Label> {
    configs(src)
        .filter_map(|(front, config)| label(front, &config))
        .collect()
}

/// The label that holds CONFIG; None for one that ZFS passes over
/// (`zpool_read_label`).
fn label(front: bool, config: &Value) -> Option<Label> {
    // autorewritten
    let state = config.get_u64("state")?;
    let guid = config.get_u64("guid").filter(|&guid| guid != 0)?;
    let spare_or_cache = matches!(state, 3 | 4);
    if spare_or_cache {
        return Some(Label {
            front,
            pool: None,
            guid,
            data: None,
        });
    }
    let pool = config.get_u64("pool_guid")?;
    let detached = config.get_u64("txg")? == 0; // by `zpool detach`
    if detached {
        return None;
    }
    let is_log = config.u64_at(&["vdev_tree", "is_log"]).unwrap_or(0) != 0;
    Some(Label {
        front,
        pool: Some(pool),
        guid,
        data: config.get_u64("top_guid").filter(|_| !is_log),
    })
}

/// What zeroes the two labels at the end of the device DEV of SIZE bytes.
pub(crate) fn zero_end_labels(dev: &str, size: u64) -> String {
    let first = (size / LABEL_SIZE).saturating_sub(2);
    format!("dd if=/dev/zero of={dev} bs=256K seek={first} count=2")
}

/// The vdev that a device is, by the first of its labels that names a pool or
/// a vdev.
pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let valid: Vec<(bool, Value)> = configs(src)
        .filter(|(_, config)| config.get("pool_guid").is_some() || config.get("guid").is_some())
        .collect();
    let labels_valid = valid.len() as i64;
    let (front, config) = valid.into_iter().next()?;
    // Labels 2 and 3 sit at the end, where a disk whose last partition is a
    // vdev has them too: only a device with a label at its start is a vdev.
    if !front {
        return None;
    }
    let number = |key| config.get_u64(key);
    let decimal = |key| number(key).map(|n| n.to_string());
    let state = match number("state") {
        Some(0) => "active",
        Some(1) => "exported",
        Some(2) => "destroyed",
        Some(3) => "spare",
        Some(4) => "l2cache",
        Some(5) => "uninitialized",
        _ => "unknown",
    };
    let details = Obj::new()
        .set("labels_valid", labels_valid)
        .set("pool_name", config.get("name").cloned())
        .set("pool_guid", decimal("pool_guid"))
        .set("vdev_guid", decimal("guid"))
        .set("top_guid", decimal("top_guid"))
        .set("pool_state", state)
        .set("txg", number("txg"))
        .set("spa_version", number("version"))
        .set("hostname", config.get("hostname").cloned())
        .set("hostid", number("hostid"));
    Some(Content {
        kind: "zfs_member".into(),
        usage: "filesystem",
        uuid: decimal("pool_guid"),
        label: config.get_str("name").map(str::to_string),
        version: decimal("version"),
        details,
        extra: Some(config),
    })
}

/// How deep a list may be nested: the outermost is at depth 0.
const MAX_DEPTH: usize = 32;
/// The most elements a pair may say it has.
const MAX_ELEMENTS: u32 = 1 << 20;

// The type of a pair's value, as libnvpair numbers them.
const DATA_TYPE_BOOLEAN: u32 = 1;
const DATA_TYPE_BYTE: u32 = 2;
const DATA_TYPE_INT16: u32 = 3;
const DATA_TYPE_UINT16: u32 = 4;
const DATA_TYPE_INT32: u32 = 5;
const DATA_TYPE_UINT32: u32 = 6;
const DATA_TYPE_INT64: u32 = 7;
const DATA_TYPE_UINT64: u32 = 8;
const DATA_TYPE_STRING: u32 = 9;
const DATA_TYPE_BYTE_ARRAY: u32 = 10;
const DATA_TYPE_INT16_ARRAY: u32 = 11;
const DATA_TYPE_UINT16_ARRAY: u32 = 12;
const DATA_TYPE_INT32_ARRAY: u32 = 13;
const DATA_TYPE_UINT32_ARRAY: u32 = 14;
const DATA_TYPE_INT64_ARRAY: u32 = 15;
const DATA_TYPE_UINT64_ARRAY: u32 = 16;
const DATA_TYPE_STRING_ARRAY: u32 = 17;
const DATA_TYPE_HRTIME: u32 = 18;
const DATA_TYPE_NVLIST: u32 = 19;
const DATA_TYPE_NVLIST_ARRAY: u32 = 20;
const DATA_TYPE_BOOLEAN_VALUE: u32 = 21;
const DATA_TYPE_INT8: u32 = 22;
const DATA_TYPE_UINT8: u32 = 23;
const DATA_TYPE_BOOLEAN_ARRAY: u32 = 24;
const DATA_TYPE_INT8_ARRAY: u32 = 25;
const DATA_TYPE_UINT8_ARRAY: u32 = 26;

/// A packed nvlist: a 4-byte header (encoding: 0 native, as in
/// /etc/zfs/zpool.cache; 1 XDR, as in vdev labels; then the native
/// encoding's byte order, 1 = little-endian), then the list.  That starts
/// with its version and flags, 4 bytes each, in both encodings, so 12 bytes
/// come before the first pair.
pub fn unpack(b: &[u8]) -> Result<Value, String> {
    match b.first_chunk::<12>() {
        None => Err("too short".into()),
        Some([0, ..]) => unpack_native(b),
        Some([1, ..]) => unpack_xdr(b),
        Some([e, ..]) => Err(format!("unknown nvlist encoding {e}")),
    }
}

/// The XDR encoding: big-endian, everything in multiples of 4 bytes.  A list
/// is its version and flags, then its pairs.  Each pair is its size here and
/// its size in memory, the name, type and element count, then the value; two
/// sizes of 0 end the list.
fn unpack_xdr(b: &[u8]) -> Result<Value, String> {
    let (_header, rest) = b.split_at(4);
    Xdr { rest }.list(0)
}

struct Xdr<'a> {
    /// What is still to be read.
    rest: &'a [u8],
}

impl Xdr<'_> {
    /// The list that starts here, inside DEPTH others.
    fn list(&mut self, depth: usize) -> Result<Value, String> {
        // autorewritten
        if depth > MAX_DEPTH {
            return Err("nvlist nested too deeply".into());
        }
        let _version = self.u32()?;
        let _flags = self.u32()?;
        let mut list = Obj::new();
        loop {
            let pair = self.rest;
            let size = self.u32()? as usize;
            let size_in_memory = self.u32()?;
            if size == 0 && size_in_memory == 0 {
                return Ok(list.build());
            }
            // The size counts its own two fields, 8 bytes, too.
            let next_pair = pair
                .get(size..)
                .filter(|_| size >= 8)
                .ok_or("bad nvpair size")?;
            let name = self.string()?;
            let data_type = self.u32()?;
            let nelem = self.u32()?;
            if nelem > MAX_ELEMENTS {
                return Err("nvpair has too many elements".into());
            }
            let value = match self.value(data_type, nelem, depth)? {
                Some(value) => value,
                None => {
                    self.rest = next_pair;
                    Value::Null
                }
            };
            // A pair's size covers its embedded lists too.
            if self.rest.len() != next_pair.len() {
                return Err(format!("nvpair {name} size mismatch"));
            }
            list.put(&name, value);
        }
    }

    /// The value of a pair in a list at DEPTH; None, and nothing read, for a
    /// type not known here (double, ...).
    fn value(&mut self, data_type: u32, nelem: u32, depth: usize) -> Result<Option<Value>, String> {
        // autorewritten
        Ok(Some(match data_type {
            DATA_TYPE_BOOLEAN => true.into(), // it has no value: present means true
            DATA_TYPE_BOOLEAN_VALUE => self.boolean()?.into(),
            // XDR has no integer of under 32 bits: each of these fills an int.
            DATA_TYPE_BYTE | DATA_TYPE_INT8 | DATA_TYPE_UINT8 | DATA_TYPE_INT16
            | DATA_TYPE_UINT16 | DATA_TYPE_INT32 => self.i32()?.into(),
            DATA_TYPE_UINT32 => self.u32()?.into(),
            DATA_TYPE_INT64 => self.i64()?.into(),
            DATA_TYPE_UINT64 | DATA_TYPE_HRTIME => self.u64()?.into(),
            DATA_TYPE_STRING => self.string()?.into(),
            DATA_TYPE_NVLIST => self.list(depth + 1)?,

            DATA_TYPE_BYTE_ARRAY => hex(self.opaque(nelem as usize)?).into(),
            DATA_TYPE_BOOLEAN_ARRAY => self.counted_array(nelem, Self::boolean)?,
            DATA_TYPE_INT8_ARRAY
            | DATA_TYPE_UINT8_ARRAY
            | DATA_TYPE_INT16_ARRAY
            | DATA_TYPE_UINT16_ARRAY
            | DATA_TYPE_INT32_ARRAY => self.counted_array(nelem, Self::i32)?,
            DATA_TYPE_UINT32_ARRAY => self.counted_array(nelem, Self::u32)?,
            DATA_TYPE_INT64_ARRAY => self.counted_array(nelem, Self::i64)?,
            DATA_TYPE_UINT64_ARRAY => self.counted_array(nelem, Self::u64)?,
            DATA_TYPE_STRING_ARRAY => self.array(nelem, Self::string)?,
            DATA_TYPE_NVLIST_ARRAY => self.array(nelem, |xdr| xdr.list(depth + 1))?,
            _ => return Ok(None),
        }))
    }

    /// An array of numbers, which starts with the element count once more.
    fn counted_array<T: Into<Value>>(
        &mut self,
        nelem: u32,
        element: fn(&mut Self) -> Result<T, String>,
    ) -> Result<Value, String> {
        if self.u32()? != nelem {
            return Err("array count mismatch".into());
        }
        self.array(nelem, element)
    }

    fn array<T: Into<Value>>(
        &mut self,
        nelem: u32,
        element: impl Fn(&mut Self) -> Result<T, String>,
    ) -> Result<Value, String> {
        // autorewritten
        let mut elements = Vec::new();
        for _ in 0..nelem {
            elements.push(element(self)?.into());
        }
        Ok(Value::Arr(elements))
    }

    fn string(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.opaque(len)?).into_owned())
    }

    /// LEN bytes, which are padded to a multiple of 4.
    fn opaque(&mut self, len: usize) -> Result<&[u8], String> {
        let padded_len = len.checked_next_multiple_of(4).ok_or("bad length")?;
        let (padded, rest) = self
            .rest
            .split_at_checked(padded_len)
            .ok_or("nvlist truncated")?;
        self.rest = rest;
        let (bytes, _padding) = padded.split_at(len);
        Ok(bytes)
    }

    fn boolean(&mut self) -> Result<bool, String> {
        Ok(self.u32()? != 0)
    }

    fn i32(&mut self) -> Result<i32, String> {
        self.take().map(i32::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.take().map(u32::from_be_bytes)
    }

    fn i64(&mut self) -> Result<i64, String> {
        self.take().map(i64::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.take().map(u64::from_be_bytes)
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (bytes, rest) = self.rest.split_first_chunk().ok_or("nvlist truncated")?;
        self.rest = rest;
        Ok(*bytes)
    }
}

/// The native encoding: libnvpair's in-memory nvpairs copied out.  Each
/// pair is size (i32), name length (i16, with its NUL), reserved (i16),
/// element count (i32), type (i32), the name, then the value 8-aligned
/// from the pair's start; a size of 0 ends a list.  Embedded nvlists follow
/// right after the pair that holds them, each ended the same way.
struct Native<'a> {
    b: &'a [u8],
    i: usize,
    little: bool,
}

impl Native<'_> {
    fn n<const N: usize>(&self, o: usize) -> Result<[u8; N], String> {
        let s = self
            .b
            .get(o..o.checked_add(N).ok_or("bad offset")?)
            .ok_or("nvlist truncated")?;
        let mut a: [u8; N] = s.try_into().map_err(|_| "nvlist truncated".to_string())?;
        if !self.little {
            a.reverse();
        }
        Ok(a)
    }
    fn u16(&self, o: usize) -> Result<u16, String> {
        self.n::<2>(o).map(u16::from_le_bytes)
    }
    fn u32(&self, o: usize) -> Result<u32, String> {
        self.n::<4>(o).map(u32::from_le_bytes)
    }
    fn u64(&self, o: usize) -> Result<u64, String> {
        self.n::<8>(o).map(u64::from_le_bytes)
    }
    fn cstr_until(&self, o: usize, limit: usize) -> Result<String, String> {
        let rest = self.b.get(o..limit).ok_or("nvlist truncated")?;
        let end = rest
            .iter()
            .position(|&c| c == 0)
            .ok_or("unterminated string")?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    fn list(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("nvlist nested too deeply".into());
        }
        let mut o = Obj::new();
        loop {
            let start = self.i;
            let size = self.u32(start)? as usize;
            if size == 0 {
                self.i += 4;
                break;
            }
            let name_len = self.u16(start + 4)? as usize;
            let nelem = self.u32(start + 8)?;
            let typ = self.u32(start + 12)? as i32;
            // Bound every nvpair header, aligned value offset, string, and
            // element array strictly within `start..end`.
            let end = start
                .checked_add(size)
                .filter(|&e| e <= self.b.len())
                .ok_or("bad nvpair size")?;
            let voff = (16usize.saturating_add(name_len) + 7) & !7;
            if name_len == 0 || size < voff || nelem > MAX_ELEMENTS {
                return Err("bad nvpair size".into());
            }
            let name = self.cstr_until(start + 16, start + 16 + name_len)?;
            // The value is 8-aligned from the pair's start (pairs themselves
            // start at 12 in the file, so not from the file's).
            let v = start + voff;
            let check_end = |p: usize, len: usize| -> Result<(), String> {
                p.checked_add(len)
                    .filter(|&e| e <= end)
                    .map(|_| ())
                    .ok_or_else(|| "nvlist truncated".into())
            };
            let scalar = |w: usize, signed: bool| -> Result<Value, String> {
                check_end(v, w)?;
                let raw = match w {
                    1 => u64::from(self.n::<1>(v)?[0]),
                    2 => u64::from(self.u16(v)?),
                    4 => u64::from(self.u32(v)?),
                    _ => self.u64(v)?,
                };
                Ok(if signed {
                    let shift = 64 - 8 * w as u32;
                    Value::Int(((raw << shift) as i64) >> shift)
                } else {
                    Value::UInt(raw)
                })
            };
            let elem = |k: usize, w: usize, signed: bool| -> Result<Value, String> {
                let p = v
                    .checked_add(k.checked_mul(w).ok_or("bad offset")?)
                    .ok_or("bad offset")?;
                check_end(p, w)?;
                let raw = match w {
                    1 => u64::from(self.n::<1>(p)?[0]),
                    2 => u64::from(self.u16(p)?),
                    4 => u64::from(self.u32(p)?),
                    _ => self.u64(p)?,
                };
                Ok(if signed {
                    let shift = 64 - 8 * w as u32;
                    Value::Int(((raw << shift) as i64) >> shift)
                } else {
                    Value::UInt(raw)
                })
            };
            let value = match typ {
                1 => Value::Bool(true),
                2 | 23 => scalar(1, false)?,
                22 => scalar(1, true)?,
                3 => scalar(2, true)?,
                4 => scalar(2, false)?,
                5 => scalar(4, true)?,
                6 => scalar(4, false)?,
                21 => {
                    check_end(v, 4)?;
                    Value::Bool(self.u32(v)? != 0)
                }
                7 => scalar(8, true)?,
                8 | 18 => scalar(8, false)?,
                9 => Value::Str(self.cstr_until(v, end)?),
                10 => {
                    check_end(v, nelem as usize)?;
                    Value::Str(crate::bytes::hex(&self.b[v..v + nelem as usize]))
                }
                11..=16 | 24..=26 => {
                    let (w, signed) = match typ {
                        11 => (2, true),
                        12 => (2, false),
                        13 => (4, true),
                        14 => (4, false),
                        15 => (8, true),
                        16 => (8, false),
                        24 => (4, false),
                        25 => (1, true),
                        _ => (1, false),
                    };
                    let a = (0..nelem as usize)
                        .map(|k| elem(k, w, signed))
                        .collect::<Result<Vec<_>, _>>()?;
                    if typ == 24 {
                        Value::Arr(
                            a.into_iter()
                                .map(|x| Value::Bool(x != Value::UInt(0)))
                                .collect(),
                        )
                    } else {
                        Value::Arr(a)
                    }
                }
                17 => {
                    // nelem pointers, then the strings one after another.
                    let ptrs = (nelem as usize).checked_mul(8).ok_or("bad nvpair size")?;
                    check_end(v, ptrs)?;
                    let mut p = v + ptrs;
                    let mut a = Vec::new();
                    for _ in 0..nelem {
                        let s = self.cstr_until(p, end)?;
                        p += s.len() + 1;
                        a.push(Value::Str(s));
                    }
                    Value::Arr(a)
                }
                19 | 20 => Value::Null, // filled in below
                _ => Value::Null,
            };
            self.i = start + size;
            let value = match typ {
                19 => self.list(depth + 1)?,
                20 => {
                    let mut a = Vec::new();
                    for _ in 0..nelem {
                        a.push(self.list(depth + 1)?);
                    }
                    Value::Arr(a)
                }
                _ => value,
            };
            o.put(&name, value);
        }
        Ok(o.build())
    }
}

fn unpack_native(b: &[u8]) -> Result<Value, String> {
    let mut n = Native {
        b,
        i: 12,
        little: b[1] == 1,
    };
    n.list(0)
}

/// Encodes JSON-ish values as an XDR nvlist, for tests: strings, u64s,
/// nested objects, arrays of objects, and `true` as `DATA_TYPE_BOOLEAN`.
#[cfg(test)]
pub mod pack {
    use crate::json::Value;

    pub fn nvlist(v: &Value, out: &mut Vec<u8>) {
        // autorewritten
        out.extend(word(0)); // version
        out.extend(word(1)); // flags: no name twice
        for (name, value) in v.as_object().unwrap() {
            // The type codes as numbers: the decoder's constants would hide a wrong one.
            let (data_type, nelem, data) = match value {
                Value::Bool(true) => (1, 0, vec![]),
                Value::UInt(n) => (8, 1, n.to_be_bytes().to_vec()),
                Value::Str(text) => (9, 1, string(text)),
                Value::Obj(_) => (19, 1, list(value)),
                Value::Arr(lists) => (20, lists.len(), lists.iter().flat_map(list).collect()),
                _ => panic!("can't pack {value:?}"),
            };
            let pair = [&string(name)[..], &word(data_type), &word(nelem), &data].concat();
            let size = word(4 + 4 + pair.len());
            // The second is the size in memory, which nothing here reads: the
            // first does for it.
            out.extend([size, size].concat());
            out.extend(pair);
        }
        out.extend([0; 8]);
    }

    fn string(text: &str) -> Vec<u8> {
        let mut out = [&word(text.len()), text.as_bytes()].concat();
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    fn word(n: usize) -> [u8; 4] {
        (n as u32).to_be_bytes()
    }

    fn list(v: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        nvlist(v, &mut out);
        out
    }

    pub fn packed(v: &Value) -> Vec<u8> {
        [vec![1, 1, 0, 0], list(v)].concat()
    }

    /// A vdev of `size` bytes whose four labels hold `cfg`.
    pub fn vdev(size: usize, cfg: &Value) -> Vec<u8> {
        let mut img = vec![0; size];
        for (at, label) in labels(size as u64, cfg) {
            img[at as usize..][..label.len()].copy_from_slice(&label);
        }
        img
    }

    /// What such a vdev holds, and at which byte.
    pub fn labels(size: u64, cfg: &Value) -> Vec<(u64, Vec<u8>)> {
        let packed = packed(cfg);
        let offsets = super::label_offsets(size).into_iter();
        offsets
            .map(|offset| (offset + super::NVLIST_OFFSET, packed.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use std::cell::RefCell;
    use std::fmt::Debug;

    /// Equal, and each number of the same kind too: by `Value`'s own equality
    /// `Int(1)` is `UInt(1)`.
    #[track_caller]
    fn assert_same(got: &impl Debug, want: &impl Debug, what: &str) {
        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{what}");
    }

    fn error(message: &str) -> Result<Value, String> {
        Err(message.into())
    }

    // Devices and their labels.

    const SIZE: u64 = 64 << 20;
    /// Where the nvlists are on a device of that size.
    const NVLISTS: [u64; 4] = [
        16 << 10,
        (256 + 16) << 10,
        SIZE - (512 - 16) * 1024,
        SIZE - (256 - 16) * 1024,
    ];

    /// A device that has only its nvlists, and notes what is read of it.
    struct Device {
        size: u64,
        nvlists: Vec<(u64, Vec<u8>)>,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl ByteSource for Device {
        fn size(&self) -> u64 {
            self.size
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let mut here = self.nvlists.iter().filter(|(at, _)| *at == offset);
            here.next().map_or(vec![], |(_, nvlist)| nvlist.clone())
        }
    }

    /// A device whose four labels hold CONFIGS; None: a damaged one.
    fn device(configs: [Option<&Value>; 4]) -> Device {
        let packed = |config: Option<&Value>| config.map_or(vec![0xff; 100], pack::packed);
        Device {
            size: SIZE,
            nvlists: NVLISTS.into_iter().zip(configs.map(packed)).collect(),
            reads: RefCell::default(),
        }
    }

    fn config() -> Value {
        parse(
            r#"{"version": 5000, "name": "rpool", "state": 0, "txg": 1234,
                "pool_guid": 15105800815207446011, "hostid": 77, "hostname": "debian",
                "top_guid": 42, "guid": 43, "vdev_tree": {"type": "mirror", "is_log": 0}}"#,
        )
        .unwrap()
    }

    fn with(key: &str, value: impl Into<Value>) -> Value {
        let mut config = config();
        config.put(key, value);
        config
    }

    fn without(key: &str) -> Value {
        let mut pairs = config().as_object().unwrap().clone();
        pairs.retain(|(k, _)| k != key);
        Value::Obj(pairs)
    }

    #[test]
    fn two_labels_at_each_end_of_the_whole_label_sizes() {
        const KIB: u64 = 1 << 10;
        const LAST_WHOLE: u64 = u64::MAX - (256 * KIB - 1);
        for (size, want) in [
            (0, vec![0]),
            (512 * KIB, vec![0]),
            (1024 * KIB - 1, vec![0]),
            (1024 * KIB, vec![0, 256 * KIB, 512 * KIB, 768 * KIB]),
            (1280 * KIB - 1, vec![0, 256 * KIB, 512 * KIB, 768 * KIB]),
            (1280 * KIB, vec![0, 256 * KIB, 768 * KIB, 1024 * KIB]),
        ] {
            assert_eq!(label_offsets(size), want, "{size}");
        }
        assert_eq!(
            label_offsets(u64::MAX)[2..],
            [LAST_WHOLE - 512 * KIB, LAST_WHOLE - 256 * KIB]
        );
    }

    #[test]
    fn end_labels_are_zeroed_where_they_are() {
        for (size, first) in [
            (0, 0),
            (512 << 10, 0),
            (768 << 10, 1),
            (SIZE - 1, 253),
            (SIZE, 254),
            (SIZE + 1000, 254),
        ] {
            assert_eq!(
                zero_end_labels("/dev/sdk1", size),
                format!("dd if=/dev/zero of=/dev/sdk1 bs=256K seek={first} count=2")
            );
        }
        assert_eq!(label_offsets(SIZE)[2], 254 * LABEL_SIZE);
    }

    #[test]
    fn each_label_is_read_once_and_in_order() {
        let good = Some(&config());
        let small = Device {
            size: 1000,
            ..device([good; 4])
        };
        for (device, offsets) in [
            (device([good; 4]), &NVLISTS[..]),
            (device([None, None, good, good]), &NVLISTS),
            (device([None; 4]), &NVLISTS),
            (small, &NVLISTS[..1]),
        ] {
            let want: Vec<_> = offsets.iter().map(|&at| (at, 112 << 10)).collect();
            labels_of(&device);
            assert_eq!(device.reads.take(), want);
            probe(&device);
            assert_eq!(device.reads.take(), want);
        }
    }

    #[test]
    fn labels_of_tells_where_each_label_is() {
        let guids = [1u64, 2, 3, 4].map(|guid| with("guid", guid));
        let found = |configs| -> Vec<_> {
            let labels = labels_of(&device(configs));
            labels.iter().map(|l| (l.guid, l.front)).collect()
        };
        let all = guids.each_ref().map(Some);
        assert_eq!(found(all), [(1, true), (2, true), (3, false), (4, false)]);
        let [_, second, third, _] = all;
        assert_eq!(found([None, second, None, None]), [(2, true)]);
        assert_eq!(found([None, None, third, None]), [(3, false)]);
        assert_eq!(found([None; 4]), []);
    }

    #[test]
    fn labels_of_takes_the_labels_that_zfs_takes() {
        const POOL: Option<u64> = Some(15_105_800_815_207_446_011);
        /// A label's `pool` and `data`.
        type PoolAndData = (Option<u64>, Option<u64>);
        const IN_USE: Option<PoolAndData> = Some((POOL, Some(42)));
        const SPARE: Option<PoolAndData> = Some((None, None));
        let tree = |is_log: Value| with("vdev_tree", Obj::new().set("is_log", is_log));
        let spare = |mut config: Value| {
            config.put("state", 3u64);
            config
        };
        // None: the label is passed over.
        for (what, config, want) in [
            ("active", config(), IN_USE),
            ("exported", with("state", 1u64), IN_USE),
            ("destroyed", with("state", 2u64), IN_USE),
            ("spare", with("state", 3u64), SPARE),
            ("cache", with("state", 4u64), SPARE),
            ("state 5", with("state", 5u64), IN_USE),
            ("no state", without("state"), None),
            ("state as text", with("state", "0"), None),
            ("no pool", without("pool_guid"), None),
            ("pool as text", with("pool_guid", "7"), None),
            ("pool 0", with("pool_guid", 0u64), Some((Some(0), Some(42)))),
            ("spare, no pool", spare(without("pool_guid")), SPARE),
            ("detached", with("txg", 0u64), None),
            ("txg 1", with("txg", 1u64), IN_USE),
            ("no txg", without("txg"), None),
            ("spare, no txg", spare(without("txg")), SPARE),
            ("spare, txg 0", spare(with("txg", 0u64)), SPARE),
            ("no guid", without("guid"), None),
            ("guid 0", with("guid", 0u64), None),
            ("spare, no guid", spare(without("guid")), None),
            ("spare, guid 0", spare(with("guid", 0u64)), None),
            ("no top_guid", without("top_guid"), Some((POOL, None))),
            ("top_guid 0", with("top_guid", 0u64), Some((POOL, Some(0)))),
            ("log", tree(1u64.into()), Some((POOL, None))),
            ("log 2", tree(2u64.into()), Some((POOL, None))),
            ("log as flag", tree(true.into()), IN_USE),
            ("no tree", without("vdev_tree"), IN_USE),
        ] {
            let want = want.map(|(pool, data)| Label {
                front: true,
                pool,
                guid: 43,
                data,
            });
            let got = labels_of(&device([Some(&config), None, None, None]));
            assert_eq!(got, Vec::from_iter(want), "{what}");
        }
    }

    #[test]
    fn probe_describes_the_vdev() {
        let config = config();
        let got = probe(&device([Some(&config); 4])).unwrap();
        assert_eq!(got.kind, "zfs_member");
        assert_eq!(got.usage, "filesystem");
        assert_eq!(got.uuid.as_deref(), Some("15105800815207446011"));
        assert_eq!(got.label.as_deref(), Some("rpool"));
        assert_eq!(got.version.as_deref(), Some("5000"));
        let want = Obj::new()
            .set("labels_valid", 4i32)
            .set("pool_name", "rpool")
            .set("pool_guid", "15105800815207446011")
            .set("vdev_guid", "43")
            .set("top_guid", "42")
            .set("pool_state", "active")
            .set("txg", 1234u64)
            .set("spa_version", 5000u64)
            .set("hostname", "debian")
            .set("hostid", 77u64);
        assert_same(&got.details, &want, "details");
        assert_same(&got.extra, &Some(config), "extra");
    }

    #[test]
    fn probe_leaves_null_what_the_label_lacks() {
        // A name that isn't text is shown as it is, but is no label.
        let config = Obj::new().set("guid", "x").set("name", 5u64).build();
        let got = probe(&device([Some(&config), None, None, None])).unwrap();
        assert_eq!((got.uuid, got.label, got.version), (None, None, None));
        let want = Obj::new()
            .set("labels_valid", 1i32)
            .set("pool_name", 5u64)
            .set("pool_guid", Value::Null)
            .set("vdev_guid", Value::Null)
            .set("top_guid", Value::Null)
            .set("pool_state", "unknown")
            .set("txg", Value::Null)
            .set("spa_version", Value::Null)
            .set("hostname", Value::Null)
            .set("hostid", Value::Null);
        assert_same(&got.details, &want, "details");
    }

    #[test]
    fn probe_names_the_pool_state() {
        for (state, want) in [
            (Value::from(0u64), "active"),
            (1u64.into(), "exported"),
            (2u64.into(), "destroyed"),
            (3u64.into(), "spare"),
            (4u64.into(), "l2cache"),
            (5u64.into(), "uninitialized"),
            (6u64.into(), "unknown"),
            ("0".into(), "unknown"),
        ] {
            let config = with("state", state);
            let details = probe(&device([Some(&config); 4])).unwrap().details.build();
            assert_eq!(details.get_str("pool_state"), Some(want));
        }
    }

    #[test]
    fn probe_goes_by_the_first_valid_label_if_it_is_at_the_start() {
        let named = ["a", "b", "c", "d"].map(|name| with("name", name));
        let [a, b, c, d] = named.each_ref().map(Some);
        let no_guids = Obj::new().set("name", "e").build();
        let e = Some(&no_guids);
        let only_vdev = Obj::new().set("name", "f").set("guid", 1u64).build();
        let f = Some(&only_vdev);
        let only_pool = Obj::new().set("name", "g").set("pool_guid", 1u64).build();
        let g = Some(&only_pool);
        for (labels, want) in [
            ([a, b, c, d], Some(("a", 4))),
            ([None, b, c, d], Some(("b", 3))),
            ([None, b, None, None], Some(("b", 1))),
            ([a, None, None, d], Some(("a", 2))),
            ([None, None, c, d], None),
            ([None, None, None, d], None),
            ([None; 4], None),
            // One without a GUID isn't valid.
            ([e, b, e, d], Some(("b", 2))),
            ([e, e, c, d], None),
            ([f, g, None, None], Some(("f", 2))),
            ([g, f, None, None], Some(("g", 2))),
        ] {
            let got = probe(&device(labels)).map(|content| {
                let valid = content.details.build().get_u64("labels_valid").unwrap();
                (content.label.unwrap(), valid)
            });
            assert_eq!(got, want.map(|(name, valid)| (name.to_string(), valid)));
        }
    }

    // Nvlists, encoded by hand.

    // The codes of the types that aren't numbers (`for_each_number_type` has those).
    const BOOLEAN: u32 = 1;
    const STRING: u32 = 9;
    const BYTE_ARRAY: u32 = 10;
    const STRING_ARRAY: u32 = 17;
    const NVLIST: u32 = 19;
    const NVLIST_ARRAY: u32 = 20;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Encoding {
        Xdr,
        /// Native, by its byte order.
        Little,
        Big,
    }
    use Encoding::{Big, Little, Xdr};

    impl Encoding {
        /// The lowest WIDTH bytes of N.
        fn number(self, width: usize, n: i64) -> Vec<u8> {
            let mut bytes = n.to_le_bytes()[..width].to_vec();
            if self != Little {
                bytes.reverse();
            }
            bytes
        }

        fn word(self, n: u32) -> Vec<u8> {
            self.number(4, n.into())
        }

        fn string(self, text: &[u8]) -> Vec<u8> {
            if self != Xdr {
                return [text, b"\0"].concat();
            }
            let mut out = [&self.word(text.len() as u32), text].concat();
            out.resize(out.len().next_multiple_of(4), b'#');
            out
        }

        /// What the data of an array of LEN numbers starts with.
        fn count(self, len: u32) -> Vec<u8> {
            if self == Xdr { self.word(len) } else { vec![] }
        }

        fn named(self, name: &[u8], data_type: u32, nelem: u32, data: &[u8]) -> Vec<u8> {
            let [data_type, nelem] = [data_type, nelem].map(|n| self.word(n));
            if self == Xdr {
                let pair = [&self.string(name), &data_type, &nelem, data].concat();
                let size = self.word(8 + pair.len() as u32);
                let size_in_memory = self.word(1);
                return [size, size_in_memory, pair].concat();
            }
            let name_len = self.number(2, name.len() as i64 + 1);
            let mut out = [&name_len, &b"##"[..], &nelem, &data_type, name, b"\0"].concat();
            out.resize((4 + out.len()).next_multiple_of(8) - 4, b'#');
            out.extend(data);
            [self.word(4 + out.len() as u32), out].concat()
        }

        /// A pair of name "x".
        fn pair(self, data_type: u32, nelem: u32, data: &[u8]) -> Vec<u8> {
            self.named(b"x", data_type, nelem, data)
        }

        /// A pair of name "x" that holds LISTS.
        fn holding(self, data_type: u32, nelem: u32, lists: &[Vec<u8>]) -> Vec<u8> {
            let lists = lists.concat();
            if self == Xdr {
                self.pair(data_type, nelem, &lists)
            } else {
                [self.pair(data_type, nelem, &[]), lists].concat()
            }
        }

        fn list(self, pairs: &[Vec<u8>]) -> Vec<u8> {
            let version_and_flags: &[u8] = if self == Xdr { &[0xee; 8] } else { &[] };
            let end: &[u8] = if self == Xdr { &[0; 8] } else { &[0; 4] };
            [version_and_flags, &pairs.concat(), end].concat()
        }

        fn header(self) -> Vec<u8> {
            match self {
                Xdr => vec![1, 0xee, 0xee, 0xee],
                Little => [[0, 1, 0xee, 0xee], [0xee; 4], [0xee; 4]].concat(),
                Big => [[0, 0, 0xee, 0xee], [0xee; 4], [0xee; 4]].concat(),
            }
        }

        fn blob(self, pairs: &[Vec<u8>]) -> Vec<u8> {
            [self.header(), self.list(pairs)].concat()
        }

        /// What `unpack` makes of PAIR, with another after it that isn't lost.
        #[track_caller]
        fn value(self, pair: Vec<u8>) -> Value {
            let after = self.named(b"after", BOOLEAN, 0, &[]);
            let list = unpack(&self.blob(&[pair, after])).unwrap();
            let [(name, value), after] = &list.as_object().unwrap()[..] else {
                panic!("not two pairs: {list:?}");
            };
            assert_eq!(name, "x");
            assert_eq!(after, &("after".into(), Value::Bool(true)));
            value.clone()
        }

        fn error(self, pairs: &[Vec<u8>]) -> String {
            unpack(&self.blob(pairs)).unwrap_err()
        }

        /// The error when the blob ends right after PAIR.
        fn error_at_end(self, pair: &[u8]) -> String {
            let mut blob = self.blob(&[pair.to_vec()]);
            blob.truncate(blob.len() - if self == Xdr { 8 } else { 4 });
            unpack(&blob).unwrap_err()
        }
    }

    /// A type of number, in an encoding.
    struct Number {
        code: u32,
        /// The code of an array of them.
        array: Option<u32>,
        /// The bytes that one takes.
        width: usize,
        /// 0, 1 and one that needs all its bytes and, if signed, its sign.
        examples: [i64; 3],
        read_as: fn(i64) -> Value,
    }

    fn for_each_number_type(test: impl Fn(Encoding, Number)) {
        const INT: fn(i64) -> Value = Value::Int;
        const UINT: fn(i64) -> Value = |n| Value::UInt(n as u64);
        const BOOL: fn(i64) -> Value = |n| Value::Bool(n != 0);
        // How the native encoding's are read, and XDR's: there each takes at
        // least 4 bytes, and those that would take fewer are all signed.
        for (code, array, width, example, native, xdr) in [
            (2, None, 1, 0x81, UINT, INT),                        // BYTE
            (22, Some(25), 1, -0x7f, INT, INT),                   // INT8
            (23, Some(26), 1, 0x81, UINT, INT),                   // UINT8
            (3, Some(11), 2, -0x7ffe, INT, INT),                  // INT16
            (4, Some(12), 2, 0x8001, UINT, INT),                  // UINT16
            (5, Some(13), 4, -0x7ffe_fdfc, INT, INT),             // INT32
            (6, Some(14), 4, 0x8001_0203, UINT, UINT),            // UINT32
            (7, Some(15), 8, -0x7ffe_fdfc_fbfa_f9f8, INT, INT),   // INT64
            (8, Some(16), 8, -0x7ffe_fdfc_fbfa_f9f8, UINT, UINT), // UINT64
            (18, None, 8, -0x7ffe_fdfc_fbfa_f9f8, UINT, UINT),    // HRTIME
            (21, Some(24), 4, 0x0001_0000, BOOL, BOOL),           // BOOLEAN_VALUE
        ] {
            let of = |width, read_as| Number {
                code,
                array,
                width,
                examples: [0, 1, example],
                read_as,
            };
            test(Xdr, of(width.max(4), xdr));
            test(Little, of(width, native));
            test(Big, of(width, native));
        }
    }

    #[test]
    fn numbers() {
        for_each_number_type(|encoding, number| {
            for n in number.examples {
                let data = encoding.number(number.width, n);
                // One number, whatever the element count says.
                for nelem in [0, 1, 9] {
                    let got = encoding.value(encoding.pair(number.code, nelem, &data));
                    let what = format!("{encoding:?} type {}: {n}", number.code);
                    assert_same(&got, &(number.read_as)(n), &what);
                }
            }
        });
        // XDR's small unsigned ones have room for a sign too.
        for code in [2, 4, 23] {
            let got = Xdr.value(Xdr.pair(code, 1, &[0xff; 4]));
            assert_same(&got, &Value::Int(-1), &format!("type {code}"));
        }
    }

    #[test]
    fn arrays_of_numbers() {
        for_each_number_type(|encoding, number| {
            let Some(code) = number.array else { return };
            for len in 0..=3 {
                let numbers = &number.examples[..len];
                let mut data = encoding.count(len as u32);
                data.extend(
                    numbers
                        .iter()
                        .flat_map(|&n| encoding.number(number.width, n)),
                );
                let got = encoding.value(encoding.pair(code, len as u32, &data));
                let want = Value::Arr(numbers.iter().copied().map(number.read_as).collect());
                assert_same(&got, &want, &format!("{encoding:?} type {code}"));
            }
        });
    }

    /// A pair with fewer bytes than its numbers take: in the native encoding
    /// none are read beyond it; XDR finds afterwards that some were, unless the
    /// blob ends there.
    #[test]
    fn numbers_cut_short() {
        for_each_number_type(|encoding, number| {
            let one = encoding.number(number.width, 1);
            let three = [encoding.count(3), one.repeat(3)].concat();
            let pairs = [
                Some((number.code, 1, one)),
                number.array.map(|code| (code, 3, three)),
            ];
            for (code, nelem, data) in pairs.into_iter().flatten() {
                let pair = encoding.pair(code, nelem, &data[..data.len() - 1]);
                let what = format!("{encoding:?} type {code}");
                assert_eq!(encoding.error_at_end(&pair), "nvlist truncated", "{what}");
                let want = match encoding {
                    Xdr => "nvpair x size mismatch",
                    _ => "nvlist truncated",
                };
                assert_eq!(encoding.error(&[pair]), want, "{what}");
            }
        });
    }

    #[test]
    fn xdr_number_array_with_another_count() {
        for code in [11, 12, 13, 14, 15, 16, 24, 25, 26] {
            for count in [0, 1, 3, u32::MAX] {
                let data = [Xdr.word(count), vec![0; 24]].concat();
                let pair = Xdr.pair(code, 2, &data);
                assert_eq!(Xdr.error(&[pair]), "array count mismatch", "type {code}");
            }
            let pair = Xdr.pair(code, 2, &[0; 3]);
            assert_eq!(Xdr.error_at_end(&pair), "nvlist truncated", "type {code}");
        }
    }

    #[test]
    fn booleans_strings_and_bytes() {
        for encoding in [Xdr, Little, Big] {
            let value = |data_type, nelem, data: &[u8]| {
                encoding.value(encoding.pair(data_type, nelem, data))
            };
            assert_same(&value(BOOLEAN, 0, &[]), &Value::Bool(true), "flag");
            assert_same(&value(BOOLEAN, 9, &[]), &Value::Bool(true), "flag");
            for text in ["", "a", "ab", "abc", "abcd", "abcde", "\u{e9}"] {
                let data = encoding.string(text.as_bytes());
                assert_same(&value(STRING, 1, &data), &Value::from(text), "string");
            }
            let not_utf8 = value(STRING, 1, &encoding.string(b"a\xffb"));
            assert_same(&not_utf8, &Value::from("a\u{fffd}b"), "not UTF-8");

            let texts = ["", "a", "bcd", "efgh"];
            for len in 0..=texts.len() {
                let mut data = vec![0xee; if encoding == Xdr { 0 } else { 8 * len }];
                for text in &texts[..len] {
                    data.extend(encoding.string(text.as_bytes()));
                }
                let want = Value::from(texts[..len].to_vec());
                let got = value(STRING_ARRAY, len as u32, &data);
                assert_same(&got, &want, &format!("{encoding:?} strings"));
            }

            for (len, want) in ["", "0a", "0aff", "0aff00", "0aff0010", "0aff00107f"]
                .into_iter()
                .enumerate()
            {
                let mut data = [0x0a, 0xff, 0, 0x10, 0x7f][..len].to_vec();
                if encoding == Xdr {
                    data.resize(len.next_multiple_of(4), b'#');
                }
                let got = value(BYTE_ARRAY, len as u32, &data);
                assert_same(&got, &Value::from(want), &format!("{encoding:?} bytes"));
            }
        }
    }

    #[test]
    fn xdr_keeps_a_nul_in_a_name_or_string() {
        let pair = Xdr.named(b"a\0b", STRING, 1, &Xdr.string(b"c\0d"));
        let want = Obj::new().set("a\0b", "c\0d").build();
        assert_same(&unpack(&Xdr.blob(&[pair])), &Ok::<_, ()>(want), "NUL");
    }

    #[test]
    fn xdr_strings_and_bytes_cut_short() {
        for (data_type, nelem, data) in [
            (STRING, 1, &[0, 0, 0][..]),
            (STRING, 1, &[0, 0, 0, 5, b'a', b'b', b'c', b'd', b'e', 0, 0]),
            (STRING, 1, &[0xff, 0xff, 0xff, 0xff]),
            (STRING, 1, &[0xff, 0xff, 0xff, 0xfc]),
            (STRING_ARRAY, 2, &[0, 0, 0, 1, b'a', 0, 0, 0]),
            (BYTE_ARRAY, 5, &[1, 2, 3, 4, 5, 0, 0]),
        ] {
            let pair = Xdr.pair(data_type, nelem, data);
            assert_eq!(Xdr.error_at_end(&pair), "nvlist truncated", "{data:?}");
        }
    }

    #[test]
    fn native_strings_and_bytes_end_within_their_pair() {
        const UNTERMINATED: &str = "unterminated string";
        const TRUNCATED: &str = "nvlist truncated";
        let ends = |pointers: usize, text: &[u8]| [&vec![0; pointers * 8], text].concat();
        for (data_type, nelem, data, want) in [
            (STRING, 1, ends(0, b""), UNTERMINATED),
            (STRING, 1, ends(0, b"abc"), UNTERMINATED),
            (BYTE_ARRAY, 5, vec![1; 4], TRUNCATED),
            (STRING_ARRAY, 2, vec![0; 15], TRUNCATED),
            (STRING_ARRAY, 2, ends(2, b""), UNTERMINATED),
            (STRING_ARRAY, 2, ends(2, b"a\0"), UNTERMINATED),
            (STRING_ARRAY, 2, ends(2, b"a\0b"), UNTERMINATED),
            // Invalid UTF-8 makes the next string start 2 bytes late.
            (STRING_ARRAY, 2, ends(2, b"\xff\0b\0"), UNTERMINATED),
            (STRING_ARRAY, 2, ends(2, b"\xff\0b"), TRUNCATED),
        ] {
            for encoding in [Little, Big] {
                let pair = encoding.pair(data_type, nelem, &data);
                assert_eq!(encoding.error(&[pair]), want, "{data_type} {data:?}");
            }
        }
        let pair = Little.pair(STRING_ARRAY, 2, &ends(2, b"\xff\0a\0b\0"));
        assert_same(
            &Little.value(pair),
            &Value::from(vec!["\u{fffd}", "b"]),
            "after one that isn't UTF-8",
        );
    }

    #[test]
    fn unknown_types_are_passed_over() {
        for encoding in [Xdr, Little, Big] {
            for data_type in [0, 27, 28, 255, 256 + 9, u32::MAX] {
                for len in [0, 8, 24] {
                    let pair = encoding.pair(data_type, 1, &vec![0xee; len]);
                    let what = format!("{encoding:?} type {data_type}");
                    assert_same(&encoding.value(pair), &Value::Null, &what);
                }
            }
        }
    }

    #[test]
    fn lists_in_lists() {
        for encoding in [Xdr, Little, Big] {
            let number = |n: i64| encoding.pair(8, 1, &encoding.number(8, n));
            let lists = [1, 2].map(|n| encoding.list(&[number(n)]));
            let want = [1u64, 2].map(|n| Obj::new().set("x", n).build());
            let empty = encoding.list(&[]);

            // One list, whatever the element count says.
            for nelem in [0, 1, 9] {
                let pair = encoding.holding(NVLIST, nelem, &lists[..1]);
                assert_same(&encoding.value(pair), &want[0], "a list");
            }
            let pair = encoding.holding(NVLIST, 1, std::slice::from_ref(&empty));
            assert_same(&encoding.value(pair), &Obj::new().build(), "an empty list");
            for len in 0..=2 {
                let pair = encoding.holding(NVLIST_ARRAY, len as u32, &lists[..len]);
                let want = Value::Arr(want[..len].to_vec());
                assert_same(&encoding.value(pair), &want, "an array of lists");
            }

            let bad = [
                encoding.list(&[]),
                encoding.list(&[number(1)[..12].to_vec()]),
            ];
            for (data_type, lists) in [(NVLIST, &bad[1..]), (NVLIST_ARRAY, &bad)] {
                let pair = encoding.holding(data_type, 2, lists);
                assert_eq!(encoding.error(&[pair]), "bad nvpair size");
            }
        }
    }

    #[test]
    fn at_most_32_lists_deep() {
        for encoding in [Xdr, Little, Big] {
            for data_type in [NVLIST, NVLIST_ARRAY] {
                let nested = |depth| {
                    let inner = encoding.list(&[]);
                    let list = (0..depth).fold(inner, |list, _| {
                        encoding.list(&[encoding.holding(data_type, 1, &[list])])
                    });
                    unpack(&[encoding.header(), list].concat())
                };
                assert!(nested(32).is_ok(), "{encoding:?} type {data_type}");
                assert_eq!(nested(33), error("nvlist nested too deeply"));
            }
        }
    }

    #[test]
    fn at_most_a_mebi_of_elements() {
        const MOST: u32 = 1 << 20;
        for encoding in [Xdr, Little, Big] {
            let too_many = match encoding {
                Xdr => "nvpair has too many elements",
                _ => "bad nvpair size",
            };
            for data_type in 0..=27 {
                let pair = encoding.pair(data_type, MOST + 1, &[]);
                assert_eq!(encoding.error(&[pair]), too_many, "type {data_type}");
            }
            let pair = encoding.pair(BOOLEAN, MOST, &[]);
            assert_same(&encoding.value(pair), &Value::Bool(true), "the most");
            // A count that is allowed, but not true.
            for data_type in [BYTE_ARRAY, STRING_ARRAY, NVLIST_ARRAY, 13, 16, 24, 26] {
                let pair = encoding.pair(data_type, MOST, &encoding.count(MOST));
                assert_eq!(encoding.error_at_end(&pair), "nvlist truncated");
            }
        }
    }

    #[test]
    fn names() {
        for encoding in [Xdr, Little, Big] {
            // Of each length, for the padding after it.
            for len in 0..=9 {
                let name = "abcdefghi"[..len].to_string();
                let pair = encoding.named(name.as_bytes(), STRING, 1, &encoding.string(b"v"));
                let want = Obj::new().set(&name, "v").build();
                assert_same(&unpack(&encoding.blob(&[pair])), &Ok::<_, ()>(want), &name);
            }
            // Not UTF-8, and too long for a signed 16-bit length.
            let long = [&b"\xff"[..], &[b'n'; 40_000]].concat();
            let list = unpack(&encoding.blob(&[encoding.named(&long, BOOLEAN, 0, &[])])).unwrap();
            let want = format!("\u{fffd}{}", "n".repeat(40_000));
            assert_eq!(list, Value::Obj(vec![(want, Value::Bool(true))]));
        }
    }

    #[test]
    fn a_repeated_name_keeps_its_place_and_the_last_value() {
        for encoding in [Xdr, Little, Big] {
            let pairs = [(b"b", 1), (b"a", 2), (b"b", 3)]
                .map(|(name, n)| encoding.named(name, 8, 1, &encoding.number(8, n)));
            let want = Obj::new().set("b", 3u64).set("a", 2u64).build();
            assert_same(
                &unpack(&encoding.blob(&pairs)),
                &Ok::<_, ()>(want),
                "repeated",
            );
        }
    }

    #[test]
    fn header() {
        for encoding in [0, 1, 7] {
            for len in 0..12 {
                assert_eq!(unpack(&vec![encoding; len]), error("too short"));
            }
        }
        assert_eq!(unpack(&[0; 12]), error("nvlist truncated"));
        assert_eq!(unpack(&[1; 12]), error("nvlist truncated"));
        assert_eq!(unpack(&[2; 12]), error("unknown nvlist encoding 2"));
        assert_eq!(unpack(&[255; 64]), error("unknown nvlist encoding 255"));
        // Any byte order but 1 is big-endian.
        for order in [0, 2, 255] {
            let mut blob = Big.blob(&[Big.pair(BOOLEAN, 0, &[])]);
            blob[1] = order;
            assert!(unpack(&blob).is_ok(), "byte order {order}");
        }
    }

    /// A pair that lost its end has a bad size, unless too little is left of it
    /// to tell.
    #[test]
    fn every_cut_is_an_error() {
        for encoding in [Xdr, Little, Big] {
            let pairs = [
                encoding.pair(8, 1, &encoding.number(8, 7)),
                encoding.named(b"name", STRING, 1, &encoding.string(b"value")),
            ];
            let blob = encoding.blob(&pairs);
            let header = if encoding == Xdr { 8 } else { 16 };
            let mut start = 12;
            for pair in &pairs {
                for left in 0..pair.len() {
                    let want = if left < header {
                        "nvlist truncated"
                    } else {
                        "bad nvpair size"
                    };
                    assert_eq!(unpack(&blob[..start + left]), error(want), "{encoding:?}");
                }
                start += pair.len();
            }
            for cut in start..blob.len() {
                assert_eq!(unpack(&blob[..cut]), error("nvlist truncated"));
            }
        }
    }

    #[test]
    fn xdr_pair_sizes() {
        let read = |words: &[u32]| {
            let words = words.iter().map(|&n| Xdr.word(n));
            let list = [vec![0; 8], words.collect::<Vec<_>>().concat()].concat();
            unpack(&[Xdr.header(), list].concat())
        };
        let unknown = 99;
        // Size, size in memory, length of the name, type, element count.
        for (words, want) in [
            (&[7, 1, 0, BOOLEAN, 0, 0, 0][..], "bad nvpair size"),
            (&[0, 1, 0, BOOLEAN, 0, 0, 0], "bad nvpair size"),
            (&[29, 1, 0, BOOLEAN, 0, 0, 0], "bad nvpair size"),
            (&[u32::MAX, 1, 0, BOOLEAN, 0, 0, 0], "bad nvpair size"),
            (&[28, 1, 0, BOOLEAN, 0, 0, 0], "nvpair  size mismatch"),
            (&[16, 1, 0, BOOLEAN, 0, 0, 0], "nvpair  size mismatch"),
            (&[28, 1, 0, unknown, 0, 0, 0], "nvlist truncated"),
            (&[20, 1, 0, unknown, 0, 0], "nvlist truncated"),
            (&[8, 1, 0, BOOLEAN], "nvlist truncated"),
            (&[8, 1, 0], "nvlist truncated"),
            (&[8, 1, 1], "nvlist truncated"),
            // The count is looked at before the type and the size.
            (
                &[20, 1, 0, unknown, u32::MAX, 0, 0],
                "nvpair has too many elements",
            ),
        ] {
            assert_eq!(read(words), error(want), "{words:?}");
        }
        for (words, value) in [
            (&[20, 0, 0, BOOLEAN, 0, 0, 0][..], Value::Bool(true)),
            (&[20, 1, 0, unknown, 0, 0, 0], Value::Null),
            // An unknown type goes by the size alone, even back to the name.
            (&[8, 1, 0, 0, 0], Value::Null),
        ] {
            assert_eq!(read(words), Ok(Obj::new().set("", value).build()));
        }
    }

    #[test]
    fn native_pair_sizes() {
        let read = |size: u32, name_len: i64, nelem: u32, rest: &[u8]| {
            let mut blob = Little.header();
            blob.extend(Little.word(size));
            blob.extend(Little.number(2, name_len));
            blob.extend([0; 2]);
            blob.extend(Little.word(nelem));
            blob.extend(Little.word(BOOLEAN));
            blob.extend(rest);
            unpack(&blob)
        };
        let name = b"n\0\0\0\0\0\0\0\0\0\0\0";
        let flag = |name: &str| Ok(Obj::new().set(name, true).build());
        assert_eq!(read(24, 2, 0, name), flag("n"));
        assert_eq!(read(28, 2, 0, &[&name[..], &[0; 4]].concat()), flag("n"));
        // The name ends at its first NUL.
        assert_eq!(read(24, 8, 0, name), flag("n"));
        assert_eq!(read(24, 1, 0, &[0; 12]), flag(""));
        for (what, got) in [
            ("no name", read(24, 0, 0, name)),
            ("no room for the name", read(16, 2, 0, name)),
            ("nor for its padding", read(23, 2, 0, name)),
            ("a name past the pair", read(24, 9, 0, name)),
            ("the longest name", read(24, 0xffff, 0, name)),
            ("size 1", read(1, 2, 0, name)),
            ("past the end", read(29, 2, 0, name)),
            ("far past it", read(u32::MAX, 2, 0, name)),
            ("too many elements", read(24, 1, u32::MAX, b"no NUL here.")),
        ] {
            assert_eq!(got, error("bad nvpair size"), "{what}");
        }
        // The name is looked at before the value, here none.
        let mut pair = Little.pair(8, 1, &[]);
        assert_eq!(pair[16..18], *b"x\0");
        pair[17] = b'y';
        assert_eq!(Little.error(&[pair]), "unterminated string");
        // A NUL in the padding isn't the name's.
        assert_eq!(read(24, 1, 0, name), error("unterminated string"));
        assert_eq!(read(28, 2, 0, name), error("nvlist truncated"));
    }

    #[test]
    fn pack_encodes_what_unpack_reads() {
        let list = Obj::new().build();
        let config = Obj::new()
            .set("abc", "de")
            .set("f", true)
            .set("n", 0x0102_0304_0506_0708_u64)
            .set("l", list.clone())
            .set("a", vec![list.clone(), list])
            .build();
        // Each pair: its sizes, name, type and element count, value.
        let want: Vec<u8> = [
            &[1, 1, 0, 0][..],
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0, 0, 0, 32, 0, 0, 0, 32],
            &[0, 0, 0, 3, b'a', b'b', b'c', 0],
            &[0, 0, 0, 9, 0, 0, 0, 1],
            &[0, 0, 0, 2, b'd', b'e', 0, 0],
            &[0, 0, 0, 24, 0, 0, 0, 24],
            &[0, 0, 0, 1, b'f', 0, 0, 0],
            &[0, 0, 0, 1, 0, 0, 0, 0],
            &[0, 0, 0, 32, 0, 0, 0, 32],
            &[0, 0, 0, 1, b'n', 0, 0, 0],
            &[0, 0, 0, 8, 0, 0, 0, 1],
            &[1, 2, 3, 4, 5, 6, 7, 8],
            &[0, 0, 0, 40, 0, 0, 0, 40],
            &[0, 0, 0, 1, b'l', 0, 0, 0],
            &[0, 0, 0, 19, 0, 0, 0, 1],
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 0, 56, 0, 0, 0, 56],
            &[0, 0, 0, 1, b'a', 0, 0, 0],
            &[0, 0, 0, 20, 0, 0, 0, 2],
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0; 8],
        ]
        .concat();
        assert_eq!(pack::packed(&config), want);
        assert_same(&unpack(&want), &Ok::<_, ()>(config.clone()), "read back");
        let mut out = vec![7];
        pack::nvlist(&config, &mut out);
        assert_eq!(out, [&[7], &want[4..]].concat());

        let size = 2 << 20;
        let labels = pack::labels(size, &config);
        let offsets = [16u64, 256 + 16, 2048 - 512 + 16, 2048 - 256 + 16];
        assert_eq!(labels, offsets.map(|kib| (kib << 10, want.clone())));
        let mut image = pack::vdev(size as usize, &config);
        assert_eq!(image.len() as u64, size);
        for (at, packed) in labels {
            let label = &mut image[at as usize..][..packed.len()];
            assert_eq!(label, packed);
            label.fill(0);
        }
        assert!(image.iter().all(|&b| b == 0));
    }

    /// The debian13-zfs test guest's real files (`OpenZFS` 2.3.9).
    const REAL_CACHE: &[u8] = include_bytes!("../../tests/fixtures/debian13-zfs.zpool.cache");
    const REAL_LABEL: &[u8] = include_bytes!("../../tests/fixtures/debian13-zfs.label0.nvlist");

    #[test]
    fn real_zpool_cache_is_native() {
        let want = r#"{"rpool": {
            "version": 5000, "name": "rpool", "state": 0, "txg": 165,
            "pool_guid": 15105800815207446011, "errata": 0, "min_alloc": 4096, "max_alloc": 4096,
            "hostid": 2047587737, "hostname": "(none)", "com.delphix:has_per_vdev_zaps": true,
            "vdev_children": 1,
            "vdev_tree": {
                "type": "root", "id": 0, "guid": 15105800815207446011, "create_txg": 4,
                "com.klarasystems:vdev_zap_root": 129,
                "children": [{
                    "type": "disk", "id": 0, "guid": 12321095712930874282, "path": "/dev/vda3",
                    "whole_disk": 0, "metaslab_array": 256, "metaslab_shift": 29, "ashift": 12,
                    "asize": 13952876544, "min_alloc": 4096, "is_log": 0, "create_txg": 4,
                    "com.delphix:vdev_zap_leaf": 130, "com.delphix:vdev_zap_top": 131}]},
            "features_for_read": {
                "com.delphix:hole_birth": true, "com.delphix:embedded_data": true,
                "com.klarasystems:vdev_zaps_v2": true}}}"#;
        assert_eq!(REAL_CACHE[0], 0);
        assert_same(&unpack(REAL_CACHE), &parse(want), "zpool.cache");
    }

    #[test]
    fn real_label_is_xdr() {
        let want = r#"{
            "version": 5000, "name": "rpool", "state": 0, "txg": 424,
            "pool_guid": 15105800815207446011, "errata": 0, "min_alloc": 4096, "max_alloc": 4096,
            "hostid": 2047587737, "hostname": "(none)", "top_guid": 12321095712930874282,
            "guid": 12321095712930874282, "vdev_children": 1,
            "vdev_tree": {
                "type": "disk", "id": 0, "guid": 12321095712930874282, "path": "/dev/vda3",
                "whole_disk": 0, "metaslab_array": 256, "metaslab_shift": 29, "ashift": 12,
                "asize": 13952876544, "min_alloc": 4096, "is_log": 0, "create_txg": 4},
            "features_for_read": {
                "com.delphix:hole_birth": true, "com.delphix:embedded_data": true,
                "com.klarasystems:vdev_zaps_v2": true}}"#;
        assert_eq!(REAL_LABEL[0], 1);
        assert_same(&unpack(REAL_LABEL), &parse(want), "label");
    }

    #[test]
    fn damage_never_panics() {
        for real in [REAL_CACHE, REAL_LABEL] {
            let whole = unpack(real);
            for cut in 0..real.len() {
                let got = unpack(&real[..cut]);
                // The label's file has bytes after its nvlist: cut there, it's whole.
                assert!(got.is_err() || got == whole, "cut at {cut}");
            }
            for at in 0..real.len() {
                for damage in [0x01, 0x80, 0xff] {
                    let mut blob = real.to_vec();
                    blob[at] ^= damage;
                    let _ = unpack(&blob);
                }
            }
        }
    }
}
