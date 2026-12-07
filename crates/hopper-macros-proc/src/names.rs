//! A name as the program means it.
//!
//! Rust takes a word it keeps behind `r#`: `pub r#type: u8`. The prefix is
//! how the source spells the name and no part of the name. So a name that
//! leaves the source is written without it: a manifest row, the text a
//! layout id hashes, a constant made from the name, a seed a client reads.
//! Where the macro writes the identifier back into Rust it keeps the
//! identifier it was given, prefix and all.

use syn::ext::IdentExt;
use syn::Ident;

/// `ident` as text, without a raw prefix.
pub(crate) fn plain(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// Source text with every raw identifier in it written plain: a seed
/// expression or an address as the manifest carries it, which a client
/// reads for the accounts and arguments it names.
///
/// A raw prefix is `r#` where an identifier starts and another follows.
/// A raw string, `r#"text"#`, has a quote after the `#`, and `br#"text"#`
/// has the `r` inside a word, so neither is touched.
pub(crate) fn plain_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let word = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < bytes.len() {
        let starts_a_word = at == 0 || !word(bytes[at - 1]);
        let raw = starts_a_word
            && bytes[at] == b'r'
            && bytes.get(at + 1) == Some(&b'#')
            && bytes
                .get(at + 2)
                .is_some_and(|next| *next == b'_' || next.is_ascii_alphabetic());
        if raw {
            at += 2;
            continue;
        }
        // Text is copied a character at a time, so one that is not ASCII
        // stays whole.
        let ch = text[at..].chars().next().expect("inside the text");
        out.push(ch);
        at += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::Span;

    #[test]
    fn a_raw_identifier_is_the_name_after_the_prefix() {
        let raw = Ident::new_raw("type", Span::call_site());
        assert_eq!(raw.to_string(), "r#type");
        assert_eq!(plain(&raw), "type");
        assert_eq!(plain(&Ident::new("amount", Span::call_site())), "amount");
    }

    #[test]
    fn text_loses_the_prefix_of_each_raw_identifier_and_nothing_else() {
        assert_eq!(plain_text("r#where"), "where");
        assert_eq!(
            plain_text("& r#break . to_le_bytes ()"),
            "& break . to_le_bytes ()"
        );
        assert_eq!(
            plain_text("r#match.r#where.as_array()"),
            "match.where.as_array()"
        );
        // A word that ends in `r`, a raw string and a raw byte string.
        assert_eq!(plain_text("keeper#x"), "keeper#x");
        assert_eq!(plain_text("r#\"box\"#"), "r#\"box\"#");
        assert_eq!(plain_text("br#\"box\"#.as_ref()"), "br#\"box\"#.as_ref()");
        assert_eq!(plain_text("b\"caf\u{e9}\", r#in"), "b\"caf\u{e9}\", in");
        assert_eq!(plain_text(""), "");
    }
}
