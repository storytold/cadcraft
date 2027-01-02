//! A line of text taken apart into the letters a reader sees, for text whose letters are each
//! placed on their own (text along an arc).

use crate::TextFont;

/// One letter: a grapheme cluster, so a mark stays on its letter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    pub text: String,
    pub underline: bool,
    pub overline: bool,
}

/// The letters of `value` in display order, left to right, its `%%` codes read as TEXT reads
/// them: right-to-left words run the other way, with their brackets turned. The letters of a joined
/// script come apart and take the shape each has by itself.
pub fn letters(value: &str) -> Vec<Letter> {
    let line = crate::mtext::Tracked::new(value);
    let levels = crate::bidi::char_levels(&line.text, crate::TEXT_BASE_RTL);
    let mut level = levels.iter().copied();
    let mut from = 0;
    let (mut out, mut at) = (Vec::new(), Vec::new());
    for cluster in line.clusters() {
        let to = from + cluster.len();
        let (underline, overline) = line.rules_in(from, to);
        from = to;
        let lv = level.next().unwrap_or(0);
        for _ in cluster.chars().skip(1) {
            level.next();
        }
        let rtl = lv % 2 == 1;
        let text = if rtl { cluster.chars().map(crate::bidi::mirror).collect() } else { cluster.to_string() };
        at.push(lv);
        out.push(Some(Letter { text, underline, overline }));
    }
    crate::bidi::reorder(&at).into_iter().filter_map(|i| out.get_mut(i).and_then(Option::take)).collect()
}

/// How far each of the `letters` moves the next one on in a line set in `font`: its width, with
/// the space the font puts between the two.
pub fn letter_advances(font: &TextFont, letters: &[Letter], height: f64, width_factor: f64) -> Vec<f64> {
    let clusters: Vec<&str> = letters.iter().map(|l| l.text.as_str()).collect();
    crate::mtext::advances(font, height, width_factor, &clusters)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(value: &str) -> Vec<String> {
        letters(value).into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn a_letter_keeps_its_marks_and_codes_are_one_letter() {
        assert_eq!(texts("e\u{301}a"), ["e\u{301}", "a"]);
        assert_eq!(texts("45%%d"), ["4", "5", "°"]);
        assert_eq!(letters("a%%ub%%uc").iter().map(|l| l.underline).collect::<Vec<_>>(), [false, true, false]);
        assert!(texts("").is_empty());
    }

    #[test]
    fn right_to_left_words_come_in_display_order() {
        assert_eq!(texts("a(אב)"), ["a", "(", "ב", "א", ")"]);
        assert_eq!(texts("א(ב)ג"), ["ג", "(", "ב", ")", "א"], "brackets inside a word turn with it");
    }
}
