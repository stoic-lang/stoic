//! How many columns text takes in a terminal, for lining up `stoic tests`.
//!
//! The rule, without a Unicode width table: a character takes one column,
//! except a wide East Asian one or an emoji, which takes two, and a
//! combining mark or zero-width character, which takes none. "Wide" is the
//! common blocks below (Hangul Jamo, CJK and its punctuation, kana, Hangul
//! syllables, CJK compatibility, fullwidth forms, emoji and the CJK
//! extension planes). Anything rarer counts as one column, so at worst a
//! line is a column out, never wrong in a way that matters.

/// The columns `s` takes; see the module docs.
pub fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    let c = c as u32;
    if ZERO.iter().any(|&(lo, hi)| (lo..=hi).contains(&c)) {
        0
    } else if WIDE.iter().any(|&(lo, hi)| (lo..=hi).contains(&c)) {
        2
    } else {
        1
    }
}

/// Combining marks and zero-width characters.
const ZERO: &[(u32, u32)] = &[
    (0x0300, 0x036F), // combining diacritical marks
    (0x200B, 0x200F), // zero-width space, joiners, direction marks
    (0x20D0, 0x20FF), // combining marks for symbols
    (0xFE00, 0xFE0F), // variation selectors
    (0xFE20, 0xFE2F), // combining half marks
];

/// Characters a terminal shows two columns wide.
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),   // Hangul Jamo initial consonants
    (0x2E80, 0x303E),   // CJK radicals, Kangxi, CJK symbols and punctuation
    (0x3041, 0x33FF),   // kana, Bopomofo, Hangul compatibility, CJK compatibility
    (0x3400, 0x4DBF),   // CJK extension A
    (0x4E00, 0x9FFF),   // CJK unified ideographs
    (0xA000, 0xA4CF),   // Yi
    (0xAC00, 0xD7A3),   // Hangul syllables
    (0xF900, 0xFAFF),   // CJK compatibility ideographs
    (0xFE30, 0xFE4F),   // CJK compatibility forms
    (0xFF00, 0xFF60),   // fullwidth forms
    (0xFFE0, 0xFFE6),   // fullwidth signs
    (0x1F300, 0x1F64F), // pictographs, emoticons
    (0x1F900, 0x1F9FF), // supplemental symbols and pictographs
    (0x20000, 0x3FFFD), // CJK extensions B and later
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns() {
        for (s, want) in [
            ("", 0),
            ("ab", 2),
            ("über", 4),
            ("日本", 4),
            ("f_u_accepts_日本", 16),
            ("한국", 4),
            ("ＡＢ", 4), // fullwidth
            ("ｶﾀ", 2),   // halfwidth katakana
            ("e\u{301}", 1),
            ("🙂", 2),
            ("Ω", 1),
        ] {
            assert_eq!(display_width(s), want, "{s:?}");
        }
    }
}
