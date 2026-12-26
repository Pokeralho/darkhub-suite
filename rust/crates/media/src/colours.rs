//! The colours of code: what is a comment, a text, a number or a word of the language. One reader for all the languages,
//! good for reading and not for judging the code.
use dh_core::theme::P;
use eframe::egui::Color32;
use std::ops::Range;

/// Larger texts stay in one colour: they are looked through again at each letter.
const MAX: usize = 300_000;
const WORDS: &str = " if else elif elseif then for foreach while do loop switch case default match when break continue return yield function fn func def lambda class struct enum union interface impl trait type record extends implements import from export package module mod use using namespace include const let var mut pub static public private protected internal override virtual abstract final void int long short float double char bool boolean byte string str auto unsigned size_t new delete this self super null none nil nullptr undefined true false async await try catch except finally throw throws raise with as in is not and or go defer chan map range select param begin process end echo set call goto exit rem setlocal enabledelayedexpansion where ";

/// Pieces of the text in order, with their colours. What is not in one has the usual colour.
pub fn of(s: &str, lang: &str, tint: Color32) -> Vec<(Range<usize>, Color32)> {
    let hash = matches!(lang, "python" | "powershell");
    let any_case = matches!(lang, "powershell" | "batch");
    let mut out = vec![];
    if lang.is_empty() || s.len() > MAX {
        return out;
    }
    let b = s.as_bytes();
    let after = |from: usize, end: &str| s.get(from..).and_then(|r| r.find(end)).map_or(s.len(), |n| from + n + end.len());
    let line = |from: usize| s[from..].find('\n').map_or(s.len(), |n| from + n);
    let mut i = 0;
    while i < b.len() {
        let rest = &b[i..];
        let start = || i == 0 || s[..i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty());
        let remark = lang == "batch" && (rest.starts_with(b"::") || rest.get(..4).is_some_and(|w| w.eq_ignore_ascii_case(b"rem "))) && start();
        let (end, colour) = if remark || hash && b[i] == b'#' || !hash && lang != "batch" && rest.starts_with(b"//") {
            (line(i), P.muted)
        } else if !hash && lang != "batch" && rest.starts_with(b"/*") {
            (after(i + 2, "*/"), P.muted)
        } else if lang == "powershell" && rest.starts_with(b"<#") {
            (after(i + 2, "#>"), P.muted)
        } else if lang == "python" && (rest.starts_with(b"\"\"\"") || rest.starts_with(b"'''")) {
            (after(i + 3, &s[i..i + 3]), P.lime)
        } else if b[i] == b'"' || b[i] == b'\'' && lang != "batch" || b[i] == b'`' && matches!(lang, "javascript" | "go") {
            let (q, mut j) = (b[i], i + 1);
            while j < b.len() && b[j] != q && (b[j] != b'\n' || q == b'`') {
                j += if b[j] == b'\\' && !any_case && j + 1 < b.len() && b[j + 1] != b'\n' { 2 } else { 1 };
            }
            // a lifetime of Rust, not a letter
            if q == b'\'' && lang == "rust" && rest.get(1) != Some(&b'\\') && s[i + 1..].chars().nth(1) != Some('\'') {
                i += 1;
                continue;
            }
            // an escaped letter may be longer than a byte
            let mut end = (j + usize::from(j < b.len() && b[j] == q)).min(b.len());
            while !s.is_char_boundary(end) {
                end += 1;
            }
            (end, P.lime)
        } else if b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 128 {
            let end = i + rest.iter().position(|c| !(c.is_ascii_alphanumeric() || *c == b'_' || *c >= 128)).unwrap_or(rest.len());
            let word = &s[i..end];
            let known = |w: &str| WORDS.split(' ').any(|k| k == w);
            if b[i].is_ascii_digit() {
                (end, P.sky)
            } else if word.len() > 1 && (known(word) || any_case && known(&word.to_ascii_lowercase()) || matches!(word, "True" | "False" | "None")) {
                (end, tint)
            } else {
                i = end;
                continue;
            }
        } else {
            i += 1;
            continue;
        };
        out.push((i..end, colour));
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_has_its_colours() {
        let of = |s: &'static str, lang: &str| of(s, lang, P.peach).into_iter().map(|(r, c)| (&s[r], c)).collect::<Vec<_>>();
        assert_eq!(of("for i in 10: # é um\nprint(\"é \\\" #\")", "python"), [("for", P.peach), ("in", P.peach), ("10", P.sky), ("# é um", P.muted), ("\"é \\\" #\"", P.lime)]);
        assert_eq!(of("fn f<'a>(x: &'a u8) { 'x' } /* é", "rust"), [("fn", P.peach), ("'x'", P.lime), ("/* é", P.muted)]);
        assert_eq!(of("REM oi\necho 'a\nIF 2", "batch"), [("REM oi", P.muted), ("echo", P.peach), ("IF", P.peach), ("2", P.sky)]);
        assert_eq!(of("const a = `x\ny`; ação2", "javascript"), [("const", P.peach), ("`x\ny`", P.lime)]);
        assert_eq!(of("\"\\é", "c"), [("\"\\é", P.lime)]);
        assert!(of("if 1", "").is_empty() && of("", "c").is_empty());
        for (l, x) in crate::examples::EXAMPLES {
            let mut at = 0;
            for (r, _) in super::of(x[2], l, P.peach) {
                assert!(r.start >= at && r.end > r.start);
                at = r.end;
            }
        }
    }
}
