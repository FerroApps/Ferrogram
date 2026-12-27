//! Web links in message text: which byte ranges of a plain-text message are
//! links, so the bubble can colour them and open them on click. Pure, no UI.
//!
//! Only links with an explicit `http://` / `https://` scheme or a `www.`
//! prefix are detected; bare domains (`example.com`) stay plain text to
//! avoid false positives. Opening still goes through `desktop::open_url`,
//! which accepts web links only.

use std::ops::Range;

/// A link found in a text: its byte range and the URL to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub url: String,
}

/// Every link in `text`, in order, non-overlapping.
pub fn find(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                if let Some(link) = in_token(text, s, i) {
                    out.push(link);
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// The link inside the whitespace-free token `text[from..to]`, if any.
fn in_token(text: &str, from: usize, to: usize) -> Option<Link> {
    let token = &text[from..to];
    let lower = token.to_ascii_lowercase();
    let (begin, www) = match (lower.find("https://"), lower.find("http://")) {
        (Some(a), Some(b)) => (a.min(b), false),
        (Some(a), None) | (None, Some(a)) => (a, false),
        (None, None) => {
            // `www.` only at the token start or after opening punctuation.
            let lead = token.len() - token.trim_start_matches(is_opener).len();
            (lower[lead..].starts_with("www.").then_some(lead)?, true)
        }
    };
    // A scheme glued to a word ("xhttps://") is not a link start.
    if token[..begin]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let end = begin + trimmed_len(&token[begin..]);
    let body = &token[begin..end];
    let host = if www {
        body
    } else {
        body.split_once("://").map_or("", |(_, h)| h)
    };
    if !host.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    let url = if www {
        format!("https://{body}")
    } else {
        body.to_string()
    };
    Some(Link {
        range: from + begin..from + end,
        url,
    })
}

fn is_opener(c: char) -> bool {
    matches!(c, '(' | '[' | '<' | '"' | '\'' | '«' | '¿' | '¡')
}

/// The length of `s` without trailing punctuation that ends the sentence
/// rather than the link; a closing bracket stays when the link opened it.
fn trimmed_len(s: &str) -> usize {
    let mut end = s.len();
    while let Some(c) = s[..end].chars().next_back() {
        let drop = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '»' | '>' => true,
            ')' => s[..end].matches('(').count() < s[..end].matches(')').count(),
            ']' => s[..end].matches('[').count() < s[..end].matches(']').count(),
            _ => false,
        };
        if !drop {
            break;
        }
        end -= c.len_utf8();
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(text: &str) -> Vec<&str> {
        find(text).into_iter().map(|l| &text[l.range]).collect()
    }

    #[test]
    fn finds_links_with_a_scheme_or_www() {
        let t = "see https://example.com/a?b=1 and www.example.org/x, HTTP://Example.net";
        assert_eq!(
            urls(t),
            [
                "https://example.com/a?b=1",
                "www.example.org/x",
                "HTTP://Example.net"
            ]
        );
        assert_eq!(find(t)[1].url, "https://www.example.org/x");
    }

    #[test]
    fn leaves_sentence_punctuation_and_brackets_out() {
        assert_eq!(urls("Look: https://example.com."), ["https://example.com"]);
        assert_eq!(urls("(https://example.com/a)"), ["https://example.com/a"]);
        assert_eq!(
            urls("https://en.wikipedia.org/wiki/Rust_(language)!"),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert_eq!(urls("«https://example.com»"), ["https://example.com"]);
    }

    #[test]
    fn ignores_text_that_only_looks_like_a_link() {
        assert!(find("https:// alone, xhttps://example.com, example.com, awww.x").is_empty());
        assert!(find("").is_empty());
    }

    #[test]
    fn ranges_are_byte_ranges_in_non_ascii_text() {
        let t = "ñandú 👍 https://example.com/ñ";
        let l = &find(t)[0];
        assert_eq!(&t[l.range.clone()], "https://example.com/ñ");
    }
}
