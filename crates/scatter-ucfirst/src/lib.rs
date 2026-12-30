//! The first letter of a title or a name, upper-cased as MediaWiki does it (22 §1.2 rule 14;
//! 0129 §2, A13, A14): one function, [`ucfirst`], which every crate that normalizes a title
//! or a name takes from here.
//!
//! ```
//! use scatter_ucfirst::ucfirst;
//!
//! assert_eq!(ucfirst("main page"), "Main page");
//! // The title case of a letter, not its upper case.
//! assert_eq!(ucfirst("ßtraße"), "Sstraße");
//! assert_eq!(ucfirst("ǆemal"), "ǅemal");
//! // Georgian has no title case.
//! assert_eq!(ucfirst("აბგ"), "აბგ");
//! ```

/// `s` with its first letter upper-cased as MediaWiki's `Language::ucfirst` does with no
/// override configured: the letter's title case (PHP's `mb_convert_case` with
/// `MB_CASE_TITLE`), which is its upper case but for the letters below. Rust's
/// `to_uppercase` alone made `SS` of `ß` where MediaWiki makes `Ss`, so an adopted wiki's
/// page or account was not found by its name (0129 A13).
#[must_use]
pub fn ucfirst(s: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::ucfirst;

    /// Every letter whose title case is not its upper case, with what PHP 8's
    /// `mb_convert_case(_, MB_CASE_TITLE)` makes of it.
    const TITLED: &[(u32, &str)] = &[
        (0xDF, "\u{0053}\u{0073}"),
        (0x1C4, "\u{01C5}"),
        (0x1C5, "\u{01C5}"),
        (0x1C6, "\u{01C5}"),
        (0x1C7, "\u{01C8}"),
        (0x1C8, "\u{01C8}"),
        (0x1C9, "\u{01C8}"),
        (0x1CA, "\u{01CB}"),
        (0x1CB, "\u{01CB}"),
        (0x1CC, "\u{01CB}"),
        (0x1F1, "\u{01F2}"),
        (0x1F2, "\u{01F2}"),
        (0x1F3, "\u{01F2}"),
        (0x587, "\u{0535}\u{0582}"),
        (0x10D0, "\u{10D0}"),
        (0x10D1, "\u{10D1}"),
        (0x10D2, "\u{10D2}"),
        (0x10D3, "\u{10D3}"),
        (0x10D4, "\u{10D4}"),
        (0x10D5, "\u{10D5}"),
        (0x10D6, "\u{10D6}"),
        (0x10D7, "\u{10D7}"),
        (0x10D8, "\u{10D8}"),
        (0x10D9, "\u{10D9}"),
        (0x10DA, "\u{10DA}"),
        (0x10DB, "\u{10DB}"),
        (0x10DC, "\u{10DC}"),
        (0x10DD, "\u{10DD}"),
        (0x10DE, "\u{10DE}"),
        (0x10DF, "\u{10DF}"),
        (0x10E0, "\u{10E0}"),
        (0x10E1, "\u{10E1}"),
        (0x10E2, "\u{10E2}"),
        (0x10E3, "\u{10E3}"),
        (0x10E4, "\u{10E4}"),
        (0x10E5, "\u{10E5}"),
        (0x10E6, "\u{10E6}"),
        (0x10E7, "\u{10E7}"),
        (0x10E8, "\u{10E8}"),
        (0x10E9, "\u{10E9}"),
        (0x10EA, "\u{10EA}"),
        (0x10EB, "\u{10EB}"),
        (0x10EC, "\u{10EC}"),
        (0x10ED, "\u{10ED}"),
        (0x10EE, "\u{10EE}"),
        (0x10EF, "\u{10EF}"),
        (0x10F0, "\u{10F0}"),
        (0x10F1, "\u{10F1}"),
        (0x10F2, "\u{10F2}"),
        (0x10F3, "\u{10F3}"),
        (0x10F4, "\u{10F4}"),
        (0x10F5, "\u{10F5}"),
        (0x10F6, "\u{10F6}"),
        (0x10F7, "\u{10F7}"),
        (0x10F8, "\u{10F8}"),
        (0x10F9, "\u{10F9}"),
        (0x10FA, "\u{10FA}"),
        (0x10FD, "\u{10FD}"),
        (0x10FE, "\u{10FE}"),
        (0x10FF, "\u{10FF}"),
        (0x1F80, "\u{1F88}"),
        (0x1F81, "\u{1F89}"),
        (0x1F82, "\u{1F8A}"),
        (0x1F83, "\u{1F8B}"),
        (0x1F84, "\u{1F8C}"),
        (0x1F85, "\u{1F8D}"),
        (0x1F86, "\u{1F8E}"),
        (0x1F87, "\u{1F8F}"),
        (0x1F88, "\u{1F88}"),
        (0x1F89, "\u{1F89}"),
        (0x1F8A, "\u{1F8A}"),
        (0x1F8B, "\u{1F8B}"),
        (0x1F8C, "\u{1F8C}"),
        (0x1F8D, "\u{1F8D}"),
        (0x1F8E, "\u{1F8E}"),
        (0x1F8F, "\u{1F8F}"),
        (0x1F90, "\u{1F98}"),
        (0x1F91, "\u{1F99}"),
        (0x1F92, "\u{1F9A}"),
        (0x1F93, "\u{1F9B}"),
        (0x1F94, "\u{1F9C}"),
        (0x1F95, "\u{1F9D}"),
        (0x1F96, "\u{1F9E}"),
        (0x1F97, "\u{1F9F}"),
        (0x1F98, "\u{1F98}"),
        (0x1F99, "\u{1F99}"),
        (0x1F9A, "\u{1F9A}"),
        (0x1F9B, "\u{1F9B}"),
        (0x1F9C, "\u{1F9C}"),
        (0x1F9D, "\u{1F9D}"),
        (0x1F9E, "\u{1F9E}"),
        (0x1F9F, "\u{1F9F}"),
        (0x1FA0, "\u{1FA8}"),
        (0x1FA1, "\u{1FA9}"),
        (0x1FA2, "\u{1FAA}"),
        (0x1FA3, "\u{1FAB}"),
        (0x1FA4, "\u{1FAC}"),
        (0x1FA5, "\u{1FAD}"),
        (0x1FA6, "\u{1FAE}"),
        (0x1FA7, "\u{1FAF}"),
        (0x1FA8, "\u{1FA8}"),
        (0x1FA9, "\u{1FA9}"),
        (0x1FAA, "\u{1FAA}"),
        (0x1FAB, "\u{1FAB}"),
        (0x1FAC, "\u{1FAC}"),
        (0x1FAD, "\u{1FAD}"),
        (0x1FAE, "\u{1FAE}"),
        (0x1FAF, "\u{1FAF}"),
        (0x1FB2, "\u{1FBA}\u{0345}"),
        (0x1FB3, "\u{1FBC}"),
        (0x1FB4, "\u{0386}\u{0345}"),
        (0x1FB7, "\u{0391}\u{0342}\u{0345}"),
        (0x1FBC, "\u{1FBC}"),
        (0x1FC2, "\u{1FCA}\u{0345}"),
        (0x1FC3, "\u{1FCC}"),
        (0x1FC4, "\u{0389}\u{0345}"),
        (0x1FC7, "\u{0397}\u{0342}\u{0345}"),
        (0x1FCC, "\u{1FCC}"),
        (0x1FF2, "\u{1FFA}\u{0345}"),
        (0x1FF3, "\u{1FFC}"),
        (0x1FF4, "\u{038F}\u{0345}"),
        (0x1FF7, "\u{03A9}\u{0342}\u{0345}"),
        (0x1FFC, "\u{1FFC}"),
        (0xFB00, "\u{0046}\u{0066}"),
        (0xFB01, "\u{0046}\u{0069}"),
        (0xFB02, "\u{0046}\u{006C}"),
        (0xFB03, "\u{0046}\u{0066}\u{0069}"),
        (0xFB04, "\u{0046}\u{0066}\u{006C}"),
        (0xFB05, "\u{0053}\u{0074}"),
        (0xFB06, "\u{0053}\u{0074}"),
        (0xFB13, "\u{0544}\u{0576}"),
        (0xFB14, "\u{0544}\u{0565}"),
        (0xFB15, "\u{0544}\u{056B}"),
        (0xFB16, "\u{054E}\u{0576}"),
        (0xFB17, "\u{0544}\u{056D}"),
    ];

    // 0129 §2; 22 §1.2 rule 14 (A13)
    #[test]
    fn a_first_letter_is_upper_cased_as_mediawiki_does() {
        for (c, want) in TITLED {
            let c = char::from_u32(*c).unwrap();
            assert_eq!(ucfirst(&format!("{c}x")), format!("{want}x"), "{c:?}");
        }
        assert_eq!(ucfirst("ßtraße"), "Sstraße");
        assert_eq!(ucfirst("éa"), "Éa");
        assert_eq!(ucfirst("abc"), "Abc");
        assert_eq!(ucfirst("Abc"), "Abc");
        assert_eq!(ucfirst(""), "");
    }
}
