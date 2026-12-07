//! Deterministic CBOR (RFC 8949 §4.2.1), only the types a COSE turn signature uses: integers, byte
//! strings, text strings, arrays, maps, `true`, `false` and `null`.
//!
//! [`encode`] writes the one deterministic form: every integer and length in its shortest head,
//! definite lengths only, map keys sorted by the bytes of their encodings. [`decode`] reads that
//! form and nothing else: it refuses floats, tags, indefinite lengths, simple values other than
//! the three above, duplicate or unsorted map keys, trailing bytes, and any head longer than it has
//! to be (it encodes what it read again and compares). Hand-written on purpose: the subset is
//! small, and a general-purpose crate decides on its own what "deterministic" means.

/// One CBOR data item of the subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// An unsigned integer (major type 0).
    Uint(u64),
    /// A negative integer (major type 1): the value is `-1 - n`.
    Neg(u64),
    /// A byte string (major type 2).
    Bytes(Vec<u8>),
    /// A text string (major type 3), valid UTF-8, taken as it is.
    Text(String),
    /// An array (major type 4).
    Array(Vec<Item>),
    /// A map (major type 5), in any order: [`encode`] sorts it.
    Map(Vec<(Item, Item)>),
    /// `false` or `true` (simple values 20 and 21).
    Bool(bool),
    /// `null` (simple value 22).
    Null,
}

impl Item {
    /// The integer `value`, signed.
    #[cfg(test)]
    pub(crate) fn int(value: i64) -> Self {
        match u64::try_from(value) {
            Ok(n) => Self::Uint(n),
            // -1 - n = value, so n = -1 - value, which fits a u64 for every negative i64.
            Err(_) => Self::Neg(value.unsigned_abs() - 1),
        }
    }

    /// The text `value`.
    #[cfg(test)]
    pub(crate) fn text(value: &str) -> Self {
        Self::Text(value.to_owned())
    }

    /// The bytes `value`.
    pub(crate) fn bytes(value: &[u8]) -> Self {
        Self::Bytes(value.to_vec())
    }
}

/// The deepest nesting [`decode`] reads: a COSE message is three levels deep.
const MAX_DEPTH: usize = 8;

/// The deterministic encoding of `item`.
pub(crate) fn encode(item: &Item) -> Vec<u8> {
    let mut out = Vec::new();
    write(item, &mut out);
    out
}

fn head(major: u8, n: u64, out: &mut Vec<u8>) {
    let major = major << 5;
    // Each arm is the shortest head that holds `n` (RFC 8949 §4.2.1, "preferred serialization").
    match n {
        0..=23 => out.push(major | n as u8),
        24..=0xff => out.extend_from_slice(&[major | 24, n as u8]),
        0x100..=0xffff => {
            out.push(major | 25);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(major | 26);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
        _ => {
            out.push(major | 27);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

fn write(item: &Item, out: &mut Vec<u8>) {
    match item {
        Item::Uint(n) => head(0, *n, out),
        Item::Neg(n) => head(1, *n, out),
        Item::Bytes(b) => {
            head(2, b.len() as u64, out);
            out.extend_from_slice(b);
        }
        Item::Text(t) => {
            head(3, t.len() as u64, out);
            out.extend_from_slice(t.as_bytes());
        }
        Item::Array(items) => {
            head(4, items.len() as u64, out);
            for item in items {
                write(item, out);
            }
        }
        Item::Map(entries) => {
            let mut encoded: Vec<(Vec<u8>, Vec<u8>)> = entries
                .iter()
                .map(|(k, v)| (encode(k), encode(v)))
                .collect();
            // Core deterministic encoding: keys in the bytewise lexicographic order of their
            // encodings (RFC 8949 §4.2.1).
            encoded.sort_by(|a, b| a.0.cmp(&b.0));
            head(5, encoded.len() as u64, out);
            for (k, v) in encoded {
                out.extend_from_slice(&k);
                out.extend_from_slice(&v);
            }
        }
        Item::Bool(false) => out.push(0xf4),
        Item::Bool(true) => out.push(0xf5),
        Item::Null => out.push(0xf6),
    }
}

/// The item `bytes` holds, when they are exactly one item of the subset in its deterministic
/// encoding; `None` for anything else, with no reason: every refusal is the same "malformed".
pub(crate) fn decode(bytes: &[u8]) -> Option<Item> {
    let mut reader = Reader { bytes, at: 0 };
    let item = reader.item(0)?;
    if reader.at != bytes.len() {
        return None;
    }
    // One encoding only: whatever was read, the deterministic form of it must be the input. This
    // refuses a head longer than its value needs, which the reader accepts.
    (encode(&item) == bytes).then_some(item)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    /// The major type and the argument of the next head. Refuses an indefinite length (31) and the
    /// reserved values (28 to 30).
    fn head(&mut self) -> Option<(u8, u8, u64)> {
        let first = *self.take(1)?.first()?;
        let (major, info) = (first >> 5, first & 0x1f);
        let n = match info {
            0..=23 => u64::from(info),
            24 => u64::from(self.take(1)?[0]),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into().ok()?),
            _ => return None,
        };
        Some((major, info, n))
    }

    /// A length that fits in what is left: each byte or element takes at least one byte.
    fn length(&self, n: u64) -> Option<usize> {
        usize::try_from(n).ok().filter(|n| *n <= self.remaining())
    }

    fn item(&mut self, depth: usize) -> Option<Item> {
        if depth > MAX_DEPTH {
            return None;
        }
        let (major, info, n) = self.head()?;
        Some(match major {
            0 => Item::Uint(n),
            1 => Item::Neg(n),
            2 => {
                let len = self.length(n)?;
                Item::Bytes(self.take(len)?.to_vec())
            }
            3 => {
                let len = self.length(n)?;
                Item::Text(String::from_utf8(self.take(len)?.to_vec()).ok()?)
            }
            4 => {
                let len = self.length(n)?;
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(self.item(depth + 1)?);
                }
                Item::Array(items)
            }
            5 => {
                let len = self.length(n)?;
                let mut entries: Vec<(Item, Item)> = Vec::with_capacity(len);
                let mut last: Option<Vec<u8>> = None;
                for _ in 0..len {
                    let start = self.at;
                    let key = self.item(depth + 1)?;
                    let key_bytes = self.bytes[start..self.at].to_vec();
                    // Sorted and unique: each key's bytes strictly after the one before.
                    if last.as_ref().is_some_and(|last| *last >= key_bytes) {
                        return None;
                    }
                    last = Some(key_bytes);
                    let value = self.item(depth + 1)?;
                    entries.push((key, value));
                }
                Item::Map(entries)
            }
            // Major type 7 with no argument byte: 20 false, 21 true, 22 null. Every other simple
            // value, and every float, is refused. Major type 6 (a tag) is refused.
            7 => match info {
                20 => Item::Bool(false),
                21 => Item::Bool(true),
                22 => Item::Null,
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    /// RFC 8949 appendix A, the examples of the subset.
    #[test]
    fn it_writes_the_examples_of_rfc_8949() {
        for (item, want) in [
            (Item::int(0), "00"),
            (Item::int(23), "17"),
            (Item::int(24), "1818"),
            (Item::int(100), "1864"),
            (Item::int(1000), "1903e8"),
            (Item::int(1_000_000), "1a000f4240"),
            (Item::Uint(18_446_744_073_709_551_615), "1bffffffffffffffff"),
            (Item::int(-1), "20"),
            (Item::int(-10), "29"),
            (Item::int(-19), "32"),
            (Item::int(-100), "3863"),
            (Item::int(-1000), "3903e7"),
            (Item::int(i64::MIN), "3b7fffffffffffffff"),
            (Item::Bool(false), "f4"),
            (Item::Bool(true), "f5"),
            (Item::Null, "f6"),
            (Item::bytes(&[]), "40"),
            (Item::bytes(&[1, 2, 3, 4]), "4401020304"),
            (Item::text(""), "60"),
            (Item::text("a"), "6161"),
            (Item::text("\u{00fc}"), "62c3bc"),
            (Item::Array(vec![]), "80"),
            (
                Item::Array(vec![Item::int(1), Item::int(2), Item::int(3)]),
                "83010203",
            ),
            (Item::Map(vec![]), "a0"),
        ] {
            assert_eq!(encode(&item), hex(want), "{item:?}");
            assert_eq!(decode(&hex(want)), Some(item), "{want}");
        }
    }

    #[test]
    fn a_map_is_sorted_by_the_bytes_of_its_keys() {
        // 10 (0x0a) sorts before 100 (0x18 0x64), before -1 (0x20), before "z", before "aa".
        let map = Item::Map(vec![
            (Item::text("aa"), Item::Null),
            (Item::text("z"), Item::Null),
            (Item::int(-1), Item::Null),
            (Item::int(100), Item::Null),
            (Item::int(10), Item::Null),
        ]);
        let bytes = encode(&map);
        assert_eq!(bytes, hex("a50af61864f620f6617af6626161f6"));
        assert!(decode(&bytes).is_some());
    }

    #[test]
    fn anything_but_the_deterministic_form_is_refused() {
        for bad in [
            "1817",               // 23 in a one-byte argument: not the shortest head
            "190017",             // the same in two
            "5801aa",             // a length in a longer head than it needs
            "a2020101f6",         // keys out of order: 2 before 1
            "a20101 01f6",        // a duplicate key
            "f93c00",             // a half float
            "fa3f800000",         // a single float
            "fb3ff0000000000000", // a double
            "f7",                 // undefined
            "f0",                 // a simple value
            "f818",               // a simple value in one byte
            "c240",               // a tag (a bignum)
            "d24180",             // tag 18 in front of a COSE_Sign1
            "5f40ff",             // an indefinite byte string
            "9fff",               // an indefinite array
            "bfff",               // an indefinite map
            "1c",                 // a reserved argument
            "0000",               // a trailing byte
            "62c3",               // a short text
            "62fffe",             // text that is not UTF-8
            "45010203",           // a byte string longer than the input
            "9b00000000ffffffff", // an array longer than the input could hold
            "",
        ] {
            assert_eq!(decode(&hex(&bad.replace(' ', ""))), None, "{bad}");
        }
    }

    #[test]
    fn it_refuses_nesting_past_its_depth() {
        let mut item = Item::Null;
        for _ in 0..=MAX_DEPTH {
            item = Item::Array(vec![item]);
        }
        assert_eq!(decode(&encode(&item)), None);
        let Item::Array(inner) = item else {
            unreachable!()
        };
        let ok = inner.into_iter().next().unwrap();
        assert_eq!(decode(&encode(&ok)), Some(ok));
    }
}
