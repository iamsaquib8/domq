//! Content fingerprints for near-duplicate detection: [`Dom::fingerprint`],
//! [`simhash`] and [`hamming`].
//!
//! The algorithm is part of the API and does not change between releases
//! (a test pins its values): the same text gives the same fingerprint on
//! every platform and in every version. It depends on no Unicode tables,
//! which change with the compiler.

use crate::tree::Dom;

/// Words per shingle.
const SHINGLE: usize = 3;

/// 64-bit FNV-1a.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Dom {
    /// A 64-bit fingerprint of the page's main content, for finding near
    /// duplicates in a crawl: print views, copies with tracking parameters,
    /// syndicated articles, the same post under another template. Pages
    /// whose fingerprints are a few bits apart ([`hamming`]) carry nearly the
    /// same text.
    ///
    /// It is [`simhash`] of the text of [`Dom::main_content`], so the
    /// navigation, sidebars and footer around the article do not count; on a
    /// page without a main content element (see [`Dom::has_main_content`]),
    /// of the whole document's text. The hash is stable across platforms and
    /// releases, but a release that changes what `main_content` picks
    /// (listed under "Output changes" in the changelog) can change the
    /// fingerprints of the pages it affects.
    ///
    /// ```
    /// let article = "<article><h1>Arena trees</h1><p>An arena stores every node in one \
    ///     vector and links them by index, so traversal is cheap and removal is a flag. \
    ///     Nothing is reference-counted, and a whole tree is freed at once.</p></article>";
    /// let page = domq::parse(&format!("<nav><a href=/>Home</a></nav>{article}<footer>© 2026</footer>"));
    /// let print_view = domq::parse(article);
    /// let edited = domq::parse(&article.replace("is cheap", "is very cheap"));
    /// let other = domq::parse("<article><h1>Release notes</h1><p>This release adds link \
    ///     extraction, page metadata, tables as data and a reader mode for articles.</p></article>");
    ///
    /// // The navigation and footer do not count.
    /// assert_eq!(page.fingerprint(), print_view.fingerprint());
    /// // An edit moves a few bits (more in a text this short), another text
    /// // about half of them.
    /// let near = domq::hamming(page.fingerprint(), edited.fingerprint());
    /// let far = domq::hamming(page.fingerprint(), other.fingerprint());
    /// assert!(near < far && far > 20, "{near} {far}");
    /// ```
    pub fn fingerprint(&self) -> u64 {
        let text = match self.search::<false>().0 {
            Some(Some(main)) => main.to_text(),
            _ => self.to_text(),
        };
        simhash(&text)
    }
}

/// A 64-bit [simhash](https://en.wikipedia.org/wiki/SimHash) of `text`'s
/// words: texts that share most of their wording get fingerprints that
/// differ in few bits ([`hamming`]), unrelated texts about half of them.
/// [`Dom::fingerprint`] applies it to a page's main content; use it on any
/// other text (an element's [`to_text`](crate::NodeRef::to_text), a
/// document from elsewhere).
///
/// The algorithm, fixed so that fingerprints can be stored and compared
/// across platforms and releases:
///
/// 1. **Words.** A word is a run of ASCII letters and digits and non-ASCII
///    characters, lowercased in ASCII only (`Straße` and `STRAßE` are the
///    same word, `É` and `é` are not). Everything else separates words: ASCII
///    punctuation and whitespace, U+0080–U+00BF (no-break space, `«`, `©`,
///    …), `×`, `÷`, General Punctuation (U+2000–U+206F: dashes, quotes,
///    spaces), CJK Symbols and Punctuation (U+3000–U+303F) and the
///    punctuation of Halfwidth and Fullwidth Forms (U+FF00–U+FF0F,
///    U+FF1A–U+FF20, U+FF3B–U+FF40, U+FF5B–U+FF65). Each Hiragana, Katakana,
///    CJK ideograph and Hangul syllable (U+3040–U+30FF, U+3400–U+4DBF,
///    U+4E00–U+9FFF, U+AC00–U+D7AF, U+F900–U+FAFF, U+20000–U+3FFFF) is a word
///    of its own, since those scripts do not put spaces between words.
/// 2. **Shingles.** Every run of 3 consecutive words, written with one space
///    between them (with fewer than 3 words, all of them).
/// 3. **Hash.** Each shingle's UTF-8 bytes through 64-bit FNV-1a (offset
///    `0xcbf29ce484222325`, prime `0x100000001b3`), then the SplitMix64
///    finalizer (`z ^= z >> 30; z *= 0xbf58476d1ce4e5b9; z ^= z >> 27; z *=
///    0x94d049bb133111eb; z ^= z >> 31`, wrapping).
/// 4. **Vote.** Each of the 64 bits is 1 when more shingle hashes have it set
///    than clear (repeated shingles count each time).
///
/// A text without words is `0`.
///
/// ```
/// let a = domq::simhash("The quick brown fox jumps over the lazy dog.");
/// assert_eq!(a, domq::simhash("the QUICK brown fox -- jumps over the lazy dog"));
/// assert_eq!(a, 0x0d2d_bd69_8907_3266);
/// assert_eq!(domq::simhash("  ...  "), 0);
/// ```
pub fn simhash(text: &str) -> u64 {
    // One pass and no allocation: the words are byte ranges of `text`, and
    // each shingle is hashed from there as it completes. (Building a
    // lowercased copy in a `String` made both wasm modules about 830 bytes
    // bigger, 250 gzipped, though they never call this: another caller of
    // the vector growth paths they share changes how those inline.)
    let mut shingles = Shingles {
        text,
        votes: [0; 64],
        recent: [(0, 0); SHINGLE],
        words: 0,
    };
    let mut start = None;
    for (i, c) in text.char_indices() {
        let kind = char_kind(c);
        if kind != Kind::Letter
            && let Some(s) = start.take()
        {
            shingles.word((s, i));
        }
        match kind {
            Kind::Letter => {
                start.get_or_insert(i);
            }
            Kind::Word => shingles.word((i, i + c.len_utf8())),
            Kind::Separator => {}
        }
    }
    if let Some(s) = start {
        shingles.word((s, text.len()));
    }
    shingles.finish()
}

/// The shingles of [`simhash`], voted on as the words come.
struct Shingles<'t> {
    text: &'t str,
    /// Per bit: hashes with it set minus hashes with it clear.
    votes: [i64; 64],
    /// The last `SHINGLE` words, as byte ranges of `text`, oldest first.
    recent: [(usize, usize); SHINGLE],
    words: usize,
}

impl Shingles<'_> {
    fn word(&mut self, range: (usize, usize)) {
        let [_, b, c] = self.recent;
        self.recent = [b, c, range];
        self.words += 1;
        if self.words >= SHINGLE {
            self.vote(SHINGLE);
        }
    }

    /// Vote with the shingle of the last `count` words.
    fn vote(&mut self, count: usize) {
        let bytes = self.text.as_bytes();
        let words = self
            .recent
            .get(SHINGLE.saturating_sub(count)..)
            .unwrap_or(&[]);
        let mut hash = FNV_OFFSET;
        for (i, &(start, end)) in words.iter().enumerate() {
            if i > 0 {
                hash = fnv1a(hash, b' ');
            }
            for &b in bytes.get(start..end).unwrap_or(&[]) {
                hash = fnv1a(hash, b.to_ascii_lowercase());
            }
        }
        let hash = mix(hash);
        for (bit, v) in self.votes.iter_mut().enumerate() {
            if (hash >> bit) & 1 == 1 {
                *v += 1;
            } else {
                *v -= 1;
            }
        }
    }

    fn finish(mut self) -> u64 {
        match self.words {
            0 => return 0,
            // Fewer words than a shingle: one shingle of all of them.
            n if n < SHINGLE => self.vote(n),
            _ => {}
        }
        let mut fingerprint = 0;
        for (bit, &v) in self.votes.iter().enumerate() {
            if v > 0 {
                fingerprint |= 1 << bit;
            }
        }
        fingerprint
    }
}

/// How many bits differ between two fingerprints ([`Dom::fingerprint`],
/// [`simhash`]): 0 for the same text, a few for near duplicates, around 32
/// for unrelated texts. A common threshold for "near duplicate" is 3 to 6
/// for long articles; short texts move more bits per edited word.
///
/// ```
/// assert_eq!(domq::hamming(0b1011, 0b0010), 2);
/// assert_eq!(domq::hamming(u64::MAX, 0), 64);
/// ```
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Part of a word.
    Letter,
    /// A word on its own (a CJK character).
    Word,
    /// Between words.
    Separator,
}

/// How [`simhash`] reads a character (fixed ranges, no Unicode tables).
fn char_kind(c: char) -> Kind {
    if c.is_ascii() {
        return if c.is_ascii_alphanumeric() {
            Kind::Letter
        } else {
            Kind::Separator
        };
    }
    match u32::from(c) {
        0x80..=0xBF
        | 0xD7
        | 0xF7
        | 0x2000..=0x206F
        | 0x3000..=0x303F
        | 0xFF00..=0xFF0F
        | 0xFF1A..=0xFF20
        | 0xFF3B..=0xFF40
        | 0xFF5B..=0xFF65 => Kind::Separator,
        0x3040..=0x30FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF
        | 0x2_0000..=0x3_FFFF => Kind::Word,
        _ => Kind::Letter,
    }
}

/// One byte into a 64-bit FNV-1a hash.
fn fnv1a(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
}

/// The SplitMix64 finalizer: spreads FNV's bits over the whole word.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
