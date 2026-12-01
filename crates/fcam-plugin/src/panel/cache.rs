//! The jobs panel's rows kept ready in the design, for the design-changed listener.
//!
//! The listener has 1,000,000 fuel. Reading FCam's document and building the rows takes far more
//! for a job of a few dozen operations (about 180 fuel a byte to read and 40,000 a row). So every
//! FCam entry that changes FCam's document writes the rows it now shows as FCam's cache file
//! `panel` (`storage.put-blob`, part of the same undo step as the change), and the listener only
//! reads that file back and hands the cells over.
//!
//! The file names the length of the document it was made from. The listener compares it with the
//! document's length, which costs one byte to read; a file that does not fit (a design FCam
//! changed before it kept the file, or none at all) makes the listener build the rows the long
//! way. Rows that are stale for another reason still act on nothing: their operations' stamps no
//! longer fit ([`super::jobs`]).
//!
//! Format, little-endian: `FCP1`, the document's length (u64), the number of cells (u32), then
//! per cell its path (u16 length, UTF-8) and its value: a tag (0 none, 1 flag, 2 integer, 3
//! number, 4 text, 5 geometry reference) and the value (flag u8, integer i64, number f64, text
//! and reference u32 length and UTF-8).

use super::Cell;

/// The cache file's name in FCam's data.
pub(crate) const FILE: &str = "panel";

const MAGIC: &[u8; 4] = b"FCP1";

/// The file for `cells`, made from a document of `document_len` bytes.
pub(crate) fn encode(document_len: u64, cells: &[(String, Cell)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + cells.len() * 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&document_len.to_le_bytes());
    out.extend_from_slice(&u32::try_from(cells.len()).unwrap_or(u32::MAX).to_le_bytes());
    let text = |out: &mut Vec<u8>, t: &str| {
        out.extend_from_slice(&u32::try_from(t.len()).unwrap_or(u32::MAX).to_le_bytes());
        out.extend_from_slice(t.as_bytes());
    };
    for (path, cell) in cells {
        out.extend_from_slice(&u16::try_from(path.len()).unwrap_or(u16::MAX).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        match cell {
            Cell::None => out.push(0),
            Cell::Flag(b) => out.extend_from_slice(&[1, u8::from(*b)]),
            Cell::Integer(i) => {
                out.push(2);
                out.extend_from_slice(&i.to_le_bytes());
            }
            Cell::Number(x) => {
                out.push(3);
                out.extend_from_slice(&x.to_le_bytes());
            }
            Cell::Text(t) => {
                out.push(4);
                text(&mut out, t);
            }
            Cell::GeometryRef(r) => {
                out.push(5);
                text(&mut out, r);
            }
        }
    }
    out
}

/// The bytes before the cells: the magic, the document's length and the number of cells.
pub(crate) const HEADER: usize = 16;

/// The document length and the number of cells a cache file's first [`HEADER`] bytes give.
pub(crate) fn header(bytes: &[u8]) -> Option<(u64, usize)> {
    if bytes.get(..4)? != MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(bytes.get(4..12)?.try_into().ok()?);
    let count = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
    Some((len, count))
}

/// The document length and the cells of a cache file; `None` for one FCam did not write.
pub(crate) fn decode(bytes: &[u8]) -> Option<(u64, Vec<(String, Cell)>)> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != MAGIC {
        return None;
    }
    let document_len = u64::from_le_bytes(r.take(8)?.try_into().ok()?);
    let count = u32::from_le_bytes(r.take(4)?.try_into().ok()?) as usize;
    // Each cell takes at least 3 bytes: a count beyond that is not FCam's.
    if count > bytes.len() / 3 {
        return None;
    }
    let mut cells = Vec::with_capacity(count);
    for _ in 0..count {
        let len = u16::from_le_bytes(r.take(2)?.try_into().ok()?) as usize;
        let path = std::str::from_utf8(r.take(len)?).ok()?.to_owned();
        let cell = match r.take(1)?[0] {
            0 => Cell::None,
            1 => Cell::Flag(r.take(1)?[0] != 0),
            2 => Cell::Integer(i64::from_le_bytes(r.take(8)?.try_into().ok()?)),
            3 => Cell::Number(f64::from_le_bytes(r.take(8)?.try_into().ok()?)),
            4 => Cell::Text(r.text()?),
            5 => Cell::GeometryRef(r.text()?),
            _ => return None,
        };
        cells.push((path, cell));
    }
    (r.at == bytes.len()).then_some((document_len, cells))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let part = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(part)
    }

    fn text(&mut self) -> Option<String> {
        let len = u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize;
        Some(std::str::from_utf8(self.take(len)?).ok()?.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_file_reads_back_as_written_and_a_broken_one_is_not_read() {
        let cells = vec![
            ("/jobs/0/id".to_owned(), Cell::Text("[\"job\",\"Platte\"]".into())),
            ("/jobs/0/indent".to_owned(), Cell::Integer(-3)),
            ("/jobs/0/x".to_owned(), Cell::Number(2.5)),
            ("/jobs/0/f".to_owned(), Cell::Flag(true)),
            ("/jobs/0/n".to_owned(), Cell::None),
            ("/jobs/0/g".to_owned(), Cell::GeometryRef("face:3".into())),
            ("/jobs/0/ü".to_owned(), Cell::Text("Fräsen Ø6".into())),
        ];
        let bytes = encode(1234, &cells);
        assert_eq!(decode(&bytes), Some((1234, cells.clone())));
        assert_eq!(decode(&encode(0, &[])), Some((0, Vec::new())));
        // Cut short, one byte too many, another magic: not read.
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(decode(&longer), None);
        let mut other = bytes;
        other[3] = b'2';
        assert_eq!(decode(&other), None);
        assert_eq!(decode(b""), None);
    }
}
