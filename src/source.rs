//! Turning byte offsets into human positions.

use alloc::vec::Vec;
use core::fmt;

/// The 1-based `(line, column)` of byte offset `byte` in `src`, for error
/// messages, linters and editors — pair it with
/// [`NodeRef::source_range`](crate::NodeRef::source_range) or
/// [`ParseError::position`](crate::ParseError::position).
///
/// Lines end at `\n`, `\r\n` (one break) or a lone `\r`. Columns count
/// `char`s (Unicode scalar values), not bytes. Never panics: an offset past
/// the end is clamped to the end, and one inside a multi-byte character to
/// that character's start. Runs in O(`byte`); for many lookups into one
/// input, build a [`LineIndex`] once instead.
///
/// ```
/// let src = "<ul>\r\n  <li>café\n  <li>x</ul>";
/// let dom = domq::parse(src);
/// let second = dom.find_by_tag("li").nth(1).unwrap();
/// let start = second.source_range().unwrap().start;
/// assert_eq!(domq::line_col(src, start), (3, 3));
/// assert_eq!(domq::line_col(src, 0), (1, 1));
///
/// let after_e = src.find('é').unwrap() + 'é'.len_utf8();
/// assert_eq!(domq::line_col(src, after_e), (2, 11)); // `é`: 2 bytes, 1 column
/// assert_eq!(domq::line_col(src, after_e - 1), (2, 10)); // mid-char: its start
/// assert_eq!(domq::line_col(src, usize::MAX), (3, 13)); // clamped to the end
/// ```
pub fn line_col(src: &str, byte: usize) -> (usize, usize) {
    let end = clamp(src, byte);
    let bytes = src.as_bytes();
    let mut line = 1;
    let mut line_start = 0;
    for i in 0..end {
        if breaks(bytes, i) {
            line += 1;
            line_start = i + 1;
        }
    }
    let column = src.get(line_start..end).map_or(0, |s| s.chars().count()) + 1;
    (line, column)
}

/// `byte` clamped to `src` and moved back to the start of its character.
fn clamp(src: &str, byte: usize) -> usize {
    let mut end = byte.min(src.len());
    while !src.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// Whether the byte at `i` ends a line: a `\n`, or a `\r` that is not the
/// first half of a `\r\n`.
fn breaks(bytes: &[u8], i: usize) -> bool {
    match bytes.get(i) {
        Some(b'\n') => true,
        Some(b'\r') => bytes.get(i + 1) != Some(&b'\n'),
        _ => false,
    }
}

/// Bytes per entry of [`LineIndex`]'s table of character counts.
const BLOCK: usize = 256;

/// A table of line starts for many offset → `(line, column)` lookups into
/// one source, such as positioning every [`Dom::errors`](crate::Dom::errors)
/// entry or every node of a document.
///
/// [`LineIndex::line_col`] gives exactly what [`line_col`] gives (lines end at
/// `\n`, `\r\n` or a lone `\r`; columns count `char`s; offsets are clamped,
/// never a panic), but in O(log lines) instead of O(`byte`): building the
/// index scans the source once and keeps 4 bytes per line, plus, for
/// non-ASCII sources, 4 bytes per 256 bytes of source so that columns on
/// long (say, minified) lines stay cheap to count.
///
/// ```
/// use domq::LineIndex;
///
/// let src = "<ul>\r\n  <li>café\n  <li>x</ul>";
/// let dom = domq::parse(src);
/// let index = LineIndex::new(src);
/// let starts: Vec<_> = dom
///     .find_by_tag("li")
///     .map(|li| index.line_col(li.source_range().unwrap().start))
///     .collect();
/// assert_eq!(starts, [(2, 3), (3, 3)]);
/// assert_eq!(index.line_col(src.find('é').unwrap() + 2), (2, 11)); // 1 column for `é`
/// assert_eq!(index.line_col(usize::MAX), domq::line_col(src, usize::MAX));
/// ```
#[derive(Clone)]
pub struct LineIndex<'a> {
    src: &'a str,
    /// The byte offset where each line starts (the first is 0). Empty for a
    /// source too long for `u32` offsets, where lookups use [`line_col`].
    lines: Vec<u32>,
    /// For a non-ASCII source, the number of `char`s before byte `i *`
    /// [`BLOCK`], for every `i` up to the length; empty for an ASCII one,
    /// where it is the byte offset.
    chars: Vec<u32>,
}

impl<'a> LineIndex<'a> {
    /// Index the lines of `src`, in O(its length).
    ///
    /// ```
    /// let index = domq::LineIndex::new("one\ntwo\r\nthree\rfour");
    /// assert_eq!(index.line_col(4), (2, 1));
    /// assert_eq!(index.line_col(9), (3, 1));
    /// assert_eq!(index.line_col(15), (4, 1));
    /// ```
    pub fn new(src: &'a str) -> LineIndex<'a> {
        let mut index = LineIndex {
            src,
            lines: Vec::new(),
            chars: Vec::new(),
        };
        if u32::try_from(src.len()).is_err() {
            return index;
        }
        // Every offset below fits in a `u32`: the source's length does.
        let bytes = src.as_bytes();
        index.lines.push(0);
        index.lines.extend(
            (0..bytes.len())
                .filter(|&i| breaks(bytes, i))
                .map(|i| i as u32 + 1),
        );
        if !src.is_ascii() {
            let mut count = 0;
            index.chars.push(0);
            for block in bytes.chunks(BLOCK) {
                count += block.iter().filter(|&&b| starts_char(b)).count() as u32;
                index.chars.push(count);
            }
        }
        index
    }

    /// The 1-based `(line, column)` of byte offset `byte`, as
    /// [`line_col`]`(src, byte)` gives it.
    ///
    /// ```
    /// let src = "a\r\nbé\rc";
    /// let index = domq::LineIndex::new(src);
    /// for byte in 0..=src.len() + 1 {
    ///     assert_eq!(index.line_col(byte), domq::line_col(src, byte));
    /// }
    /// assert_eq!(index.line_col(5), (2, 2)); // inside `é`: its start
    /// assert_eq!(index.line_col(6), (2, 3)); // after it
    /// ```
    pub fn line_col(&self, byte: usize) -> (usize, usize) {
        if self.lines.is_empty() {
            return line_col(self.src, byte);
        }
        let end = clamp(self.src, byte);
        // `lines[0]` is 0, so `line` is at least 1.
        let line = self.lines.partition_point(|&start| start as usize <= end);
        let start = self
            .lines
            .get(line.saturating_sub(1))
            .map_or(0, |&s| s as usize);
        let column = self
            .chars_before(end)
            .saturating_sub(self.chars_before(start))
            + 1;
        (line, column)
    }

    /// The number of `char`s in the source before byte `byte` (a char
    /// boundary, at most the length).
    fn chars_before(&self, byte: usize) -> usize {
        if self.chars.is_empty() {
            return byte;
        }
        let block = byte / BLOCK;
        let before = self.chars.get(block).map_or(0, |&n| n as usize);
        let bytes = self.src.as_bytes().get(block * BLOCK..byte).unwrap_or(&[]);
        before + bytes.iter().filter(|&&b| starts_char(b)).count()
    }
}

/// Whether `b` is the first byte of a UTF-8 character (not a continuation).
fn starts_char(b: u8) -> bool {
    b & 0xC0 != 0x80
}

/// Shows the source's length and line count, not the source.
impl fmt::Debug for LineIndex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineIndex")
            .field("len", &self.src.len())
            .field("lines", &self.lines.len())
            .finish()
    }
}
