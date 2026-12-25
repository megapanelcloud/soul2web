//! Text of players and plugins on its way into the log or a chat line.

/// `text` on one line, at most `most` characters of it: control characters, the chat's colour
/// sign and marks that turn the reading direction are written out, so that a name can neither
/// start a line of its own nor pass for something else.
pub fn shown(text: &str, most: usize) -> String {
    let mut out = String::new();
    for (count, c) in text.chars().enumerate() {
        if count == most {
            out.push('…');
            break;
        }
        let turns = matches!(c, '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c.is_control() || c == '§' || turns {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_breaks_out_of_its_line() {
        assert_eq!(shown("Steve", 16), "Steve");
        assert_eq!(shown("Jürgen 2", 16), "Jürgen 2");
        assert_eq!(shown("a\nb\u{1b}c", 16), "a\\u{a}b\\u{1b}c");
        assert_eq!(shown("§4a\u{202e}b", 16), "\\u{a7}4a\\u{202e}b");
        assert_eq!(shown("abcdef", 3), "abc…");
    }
}
