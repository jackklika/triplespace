//! The first letter of a title or a name, upper-cased as MediaWiki does it.

/// `s` with its first letter upper-cased as MediaWiki's `Language::ucfirst` does with no
/// override configured: the letter's title case (PHP's `mb_convert_case` with
/// `MB_CASE_TITLE`), which is its upper case but for the letters below. Rust's
/// `to_uppercase` alone made `SS` of `ß` where MediaWiki makes `Ss`, so an adopted wiki's
/// page or account was not found by its name (0129 A13).
#[must_use]
pub(crate) fn ucfirst(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest = chars.as_str();
    let head: &str = match first {
        // Georgian has no title case: Mkhedruli stays as it is.
        // So do the three Greek letters already in title case.
        '\u{10D0}'..='\u{10FA}'
        | '\u{10FD}'..='\u{10FF}'
        | '\u{1FBC}'
        | '\u{1FCC}'
        | '\u{1FFC}' => return s.to_owned(),
        // The digraphs' title case is their middle form.
        '\u{01C4}'..='\u{01C6}' => "\u{01C5}",
        '\u{01C7}'..='\u{01C9}' => "\u{01C8}",
        '\u{01CA}'..='\u{01CC}' => "\u{01CB}",
        '\u{01F1}'..='\u{01F3}' => "\u{01F2}",
        // Greek with an iota subscript: the one letter with the iota adscript.
        '\u{1F80}'..='\u{1FAF}' => {
            let titled = char::from_u32(u32::from(first) | 8).unwrap_or(first);
            return std::iter::once(titled).chain(rest.chars()).collect();
        }
        '\u{00DF}' | '\u{1DF95}' => "\u{0053}\u{0073}",
        '\u{0587}' => "\u{0535}\u{0582}",
        '\u{1FB2}' => "\u{1FBA}\u{0345}",
        '\u{1FB3}' => "\u{1FBC}",
        '\u{1FB4}' => "\u{0386}\u{0345}",
        '\u{1FB7}' => "\u{0391}\u{0342}\u{0345}",
        '\u{1FC2}' => "\u{1FCA}\u{0345}",
        '\u{1FC3}' => "\u{1FCC}",
        '\u{1FC4}' => "\u{0389}\u{0345}",
        '\u{1FC7}' => "\u{0397}\u{0342}\u{0345}",
        '\u{1FF2}' => "\u{1FFA}\u{0345}",
        '\u{1FF3}' => "\u{1FFC}",
        '\u{1FF4}' => "\u{038F}\u{0345}",
        '\u{1FF7}' => "\u{03A9}\u{0342}\u{0345}",
        '\u{FB00}' => "\u{0046}\u{0066}",
        '\u{FB01}' => "\u{0046}\u{0069}",
        '\u{FB02}' => "\u{0046}\u{006C}",
        '\u{FB03}' => "\u{0046}\u{0066}\u{0069}",
        '\u{FB04}' => "\u{0046}\u{0066}\u{006C}",
        '\u{FB05}' | '\u{FB06}' => "\u{0053}\u{0074}",
        '\u{FB13}' => "\u{0544}\u{0576}",
        '\u{FB14}' => "\u{0544}\u{0565}",
        '\u{FB15}' => "\u{0544}\u{056B}",
        '\u{FB16}' => "\u{054E}\u{0576}",
        '\u{FB17}' => "\u{0544}\u{056D}",
        _ => return first.to_uppercase().chain(rest.chars()).collect(),
    };
    [head, rest].concat()
}
