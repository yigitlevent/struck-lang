use super::*;

/// Every keyword, with its spelling. `true` and `false` are literals, not
/// keywords. A test checks this list against the list in 06 §15.16.
pub(crate) const KEYWORDS: &[(&str, Keyword)] = &[
    ("type", Keyword::Type),
    // Reserved for the nominal types extension; nothing parses it.
    ("nominal", Keyword::Nominal),
    ("schema", Keyword::Schema),
    ("const", Keyword::Const),
    ("table", Keyword::Table),
    ("trait", Keyword::Trait),
    ("impl", Keyword::Impl),
    ("for", Keyword::For),
    ("where", Keyword::Where),
    ("when", Keyword::When),
    ("from", Keyword::From),
    ("let", Keyword::Let),
    ("mut", Keyword::Mut),
    ("ref", Keyword::Ref),
    ("rec", Keyword::Rec),
    ("move", Keyword::Move),
    ("copy", Keyword::Copy),
    ("return", Keyword::Return),
    ("try", Keyword::Try),
    ("import", Keyword::Import),
    ("export", Keyword::Export),
    ("as", Keyword::As),
    ("if", Keyword::If),
    ("else", Keyword::Else),
    ("in", Keyword::In),
    ("is", Keyword::Is),
    ("while", Keyword::While),
    ("parallel", Keyword::Parallel),
    ("test", Keyword::Test),
    ("match", Keyword::Match),
    ("extern", Keyword::Extern),
    ("unsafe", Keyword::Unsafe),
    ("dyn", Keyword::Dyn),
    ("pub", Keyword::Pub),
    ("this", Keyword::This),
    ("Self", Keyword::Self_),
];

pub(super) fn keyword(text: &str) -> Option<Keyword> {
    KEYWORDS
        .iter()
        .find(|(spelling, _)| *spelling == text)
        .map(|(_, keyword)| *keyword)
}

pub(super) fn digit_value(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a' + 10) as u32),
        b'A'..=b'F' => Some((byte - b'A' + 10) as u32),
        _ => None,
    }
}
