//! MTEXT inline-format helpers shared by the crates above the geometry layer.

/// Whether an MTEXT's contents show nothing: empty, or only spaces, paragraph breaks and formatting
/// codes. Text without codes is checked as it is, without allocating.
pub fn is_blank_mtext(s: &str) -> bool {
    let blank = |s: &str| s.chars().all(char::is_whitespace);
    blank(s) || (s.contains(['\\', '{', '}']) && blank(&plain_mtext(s)))
}

/// Strip MTEXT formatting codes to plain text with `\n` paragraph breaks.
/// Stacked fractions `\S1/2;` become `1/2`; `\~` is a space; braces are dropped.
pub fn plain_mtext(s: &str) -> String {
    let s = craft_dxf::mtext::unescape_codes(s);
    let s = s.as_ref();
    let mut out = String::with_capacity(s.len());
    use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};
    for token in Tokens::new(s, StackMode::Plain) {
        match token {
            Token::Control('P' | 'N') => out.push('\n'),
            Token::Control('~') => out.push(' '),
            Token::Control(c @ ('\\' | '{' | '}')) => out.push(c),
            Token::Stack(raw) => {
                let stack: String = raw.chars().map(|c| if matches!(c, '^' | '#') { '/' } else { c }).collect();
                if out.chars().last().is_some_and(|c| c.is_ascii_digit()) && stack.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                out.push_str(stack.trim_end_matches('/'));
            }
            // An unknown code or a malformed `\U+` / `\M+` is shown as typed, as AutoCAD shows it:
            // keep the backslash and read the code as text. A trailing lone backslash is dropped.
            Token::Unknown(c) => {
                out.push('\\');
                if c != '\r' {
                    out.push(c);
                }
            }
            Token::Char('\r') => {}
            Token::Char(c) => out.push(c),
            _ => {}
        }
    }
    out
}
