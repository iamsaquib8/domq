//! A token estimate for text bound for a language model
//! ([`estimated_tokens`]).

/// About how many tokens a language model's tokenizer splits `text` into: a
/// heuristic for budgeting a context window, not a tokenizer. Deterministic,
/// linear in the text and without a vocabulary to ship.
///
/// It counts characters: **four per token** for ASCII (where a run of
/// whitespace counts as one character), **three per token** for other
/// characters (accented letters, Cyrillic, Greek, Arabic, emoji, …) and **one
/// token** for each Chinese or Japanese character and Korean syllable, then
/// rounds up:
///
/// ```text
/// tokens = ceil(ascii / 4 + other / 3 + cjk)
/// ```
///
/// Four characters a token is the usual rule of thumb for English with
/// byte-pair tokenizers (GPT's `cl100k` and `o200k`, Claude's, Llama's),
/// which themselves differ by 10–20% on the same text. Expect the estimate
/// to be within about a quarter of a real count on English prose and
/// Markdown, and further off on code, long numbers, base64, long URLs and
/// emoji, which take more tokens than their length suggests. It was not
/// fitted to any one tokenizer: budget with headroom, and count with the
/// model's own tokenizer when a limit is hard.
///
/// ```
/// use domq::estimated_tokens;
///
/// assert_eq!(estimated_tokens(""), 0);
/// assert_eq!(estimated_tokens("Hello, world!"), 4); // 13 ASCII characters
/// assert_eq!(estimated_tokens("a    b\n\n\nc"), 2); // whitespace runs count once
/// assert_eq!(estimated_tokens("日本語"), 3); // one per CJK character
/// assert_eq!(estimated_tokens("Привет"), 2); // three characters a token
///
/// # #[cfg(feature = "markdown")] {
/// let md = domq::parse("<h1>Title</h1><p>Some text.</p>").to_markdown();
/// assert_eq!(estimated_tokens(&md), 5); // "# Title\n\nSome text."
/// # }
/// ```
pub fn estimated_tokens(text: &str) -> usize {
    // In twelfths of a token: 3 for ASCII, 4 for other characters, 12 for CJK.
    let mut twelfths: usize = 0;
    let mut space = false;
    for c in text.chars() {
        let cost = if c.is_whitespace() {
            if space {
                continue;
            }
            space = true;
            3
        } else {
            space = false;
            if c.is_ascii() {
                3
            } else if is_cjk(c) {
                12
            } else {
                4
            }
        };
        twelfths = twelfths.saturating_add(cost);
    }
    twelfths.div_ceil(12)
}

/// Chinese, Japanese and Korean characters, written without spaces between
/// words: CJK ideographs, kana and Hangul syllables.
pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}'     // Hiragana, Katakana
        | '\u{3400}'..='\u{4dbf}'   // CJK Extension A
        | '\u{4e00}'..='\u{9fff}'   // CJK Unified Ideographs
        | '\u{ac00}'..='\u{d7af}'   // Hangul syllables
        | '\u{f900}'..='\u{faff}'   // CJK Compatibility Ideographs
        | '\u{20000}'..='\u{3134f}' // CJK Extensions B–H
    )
}

/// The number of words in `text`: runs between whitespace that hold a letter
/// or a digit, where each CJK character counts as a word of its own, as word
/// processors count them (the `word_count` of
/// [`Metadata::to_markdown_document`](crate::Metadata) and of
/// [`Article`](crate::Article)).
pub(crate) fn word_count(text: &str) -> usize {
    text.split(char::is_whitespace)
        .map(|run| {
            let cjk = run.chars().filter(|&c| is_cjk(c)).count();
            let other = run.chars().any(|c| c.is_alphanumeric() && !is_cjk(c));
            cjk + usize::from(other)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_up_by_script() {
        assert_eq!(estimated_tokens("a"), 1);
        assert_eq!(estimated_tokens("abcd"), 1);
        assert_eq!(estimated_tokens("abcde"), 2);
        assert_eq!(estimated_tokens("   "), 1);
        assert_eq!(estimated_tokens("ééé"), 1);
        assert_eq!(estimated_tokens("éééé"), 2);
        assert_eq!(estimated_tokens("한국어"), 3);
        assert_eq!(estimated_tokens("ひらがなカタカナ"), 8);
        // Mixed: 4 ASCII (1) + 3 other (1) + 2 CJK (2).
        assert_eq!(estimated_tokens("abcdäöü中文"), 4);
    }

    #[test]
    fn whitespace_runs_count_once() {
        assert_eq!(
            estimated_tokens("word\n\n\n\n    word"),
            estimated_tokens("word word")
        );
        assert_eq!(estimated_tokens("\u{3000}\u{a0} \t"), 1);
    }
}
