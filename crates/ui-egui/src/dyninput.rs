//! Dynamic Input pointer input: the value boxes beside the cursor while a command asks for a point.
//!
//! The command-line text is the single source of truth; the boxes are a view of it:
//! - `40` is typing in the first box (X, or the distance for second and next points, which
//!   default to polar as in AutoCAD; DYNPIFORMAT = 1 makes them Cartesian). RECTANG's other
//!   corner is always X and Y (`Prompt::xy`), so `40` Tab `30` is a 40 by 30 rectangle.
//! - `40,` locks X = 40 and moves to Y; `40<` locks the distance and moves to the angle. A locked
//!   value holds the cursor.
//! - Tab types the separator for the format on show, so `40` Tab `90` reads `40<90`; Tab after the
//!   second value locks it too (both boxes show a lock and the cursor sits on the point) and wraps
//!   around to the first box, so the first value can be changed; Tab there moves on to the second
//!   box again. Typing and Backspace in the first box edit only the first value
//!   ([`type_in_first`], [`backspace_in_first`]); a separator typed there moves to the second box.
//! - Enter sends the entry with `@` in front when it is measured from the last point (relative is
//!   the default; DYNPICOORDS = 1 makes it absolute), and fills an empty box from the cursor. At
//!   TK's "Next point" a locked value applies to the point before the run holds the cursor on its
//!   axis, and Enter with a locked value fills the empty box from that point too.
//! - A plain number and Enter stays direct distance entry; `@`/`#` entries, keywords and command
//!   names go through untouched.
//!
//! - Down Arrow at a prompt with options (DYNPROMPT on) lists them at the cursor ([`OptionsMenu`]).
//!
//! Scripts, the control channel and MCP never pass through here, so they keep the plain
//! command-line rules.

use cadcraft_geom::Vec2;

/// How the boxes read the point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// X and Y.
    #[default]
    Cartesian,
    /// Distance and angle.
    Polar,
}

impl Format {
    /// The character that ends the first value.
    pub fn separator(self) -> char {
        match self {
            Format::Cartesian => ',',
            Format::Polar => '<',
        }
    }
}

/// The settings and prompt the boxes are working for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// The prompt's base point (the last point), if it has one.
    pub base: Option<Vec2>,
    /// DYNPIFORMAT = 1, or a prompt that asks for X and Y: second and next points start Cartesian
    /// instead of polar.
    pub cartesian: bool,
    /// DYNPICOORDS = 1: second and next points are absolute instead of relative.
    pub absolute: bool,
    /// The UCS the boxes read and show values in (the engine reads the sent text in it too).
    pub ucs: cadcraft_engine::ucs::UcsFrame,
}

impl Frame {
    /// The format the boxes show before a separator is typed.
    pub fn default_format(&self) -> Format {
        if self.base.is_some() && !self.cartesian { Format::Polar } else { Format::Cartesian }
    }
    /// Where the typed values are measured from, in UCS coordinates: the last point, or the UCS
    /// origin.
    pub fn origin(&self) -> Vec2 {
        match self.base {
            Some(b) if !self.absolute => self.ucs.to_ucs(b),
            _ => Vec2::ZERO,
        }
    }
    /// Whether values are offsets from the last point.
    pub fn relative(&self) -> bool {
        self.base.is_some() && !self.absolute
    }

    /// The live (X, Y) or (distance, angle in radians) of `cursor` (a world point), in the UCS.
    pub fn live(&self, format: Format, cursor: Vec2) -> (f64, f64) {
        let d = self.ucs.to_ucs(cursor) - self.origin();
        match format {
            Format::Cartesian => (d.x, d.y),
            Format::Polar => (d.len(), d.y.atan2(d.x)),
        }
    }
}

/// The command-line text read as a pointer-input entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<'a> {
    pub format: Format,
    /// Text in the first box (X or distance).
    pub first: &'a str,
    /// A separator was typed: the first box is done and the second box is active.
    pub split: bool,
    /// Text in the second box (Y or angle).
    pub second: &'a str,
}

impl Entry<'_> {
    /// The locked first value, once a separator follows it.
    pub fn first_locked(&self) -> Option<f64> {
        if self.split { cadcraft_engine::units::parse_distance(self.first) } else { None }
    }
    /// The value typed in the second box (radians for an angle).
    pub fn second_value(&self) -> Option<f64> {
        let t = self.second.trim();
        if t.is_empty() {
            return None;
        }
        match self.format {
            Format::Cartesian => cadcraft_engine::units::parse_distance(t),
            Format::Polar => cadcraft_engine::units::parse_angle(t),
        }
    }
}

/// Read `text` as a pointer-input entry, or `None` when it is something else (an explicit
/// `@`/`#` entry, a keyword, a command name, a 3D point).
pub fn parse<'a>(text: &'a str, frame: &Frame) -> Option<Entry<'a>> {
    let t = text.trim();
    if t.starts_with('@') || t.starts_with('#') {
        return None;
    }
    let entry = if let Some((a, b)) = t.split_once(',') {
        Entry { format: Format::Cartesian, first: a.trim(), split: true, second: b.trim() }
    } else if let Some((a, b)) = t.split_once('<') {
        Entry { format: Format::Polar, first: a.trim(), split: true, second: b.trim() }
    } else {
        Entry { format: frame.default_format(), first: t, split: false, second: "" }
    };
    let number_or_empty = |s: &str| s.is_empty() || cadcraft_engine::units::parse_distance(s).is_some();
    if !number_or_empty(entry.first) || entry.second.contains([',', '<']) {
        return None;
    }
    if !entry.second.is_empty() && entry.second_value().is_none() {
        return None;
    }
    Some(entry)
}

/// What Tab types: the separator for the format on show, when the first box is still active.
pub fn tab_separator(text: &str, frame: &Frame) -> Option<char> {
    parse(text, frame).filter(|e| !e.split).map(|e| e.format.separator())
}

/// Whether `text` is a pointer-input entry with a separator typed (both boxes are on show).
pub fn is_split(text: &str, frame: &Frame) -> bool {
    parse(text, frame).is_some_and(|e| e.split)
}

/// The text of a split entry around its separator: (first value, separator, second value), or
/// `None` when no separator is typed.
fn split_raw(text: &str) -> Option<(&str, char, &str)> {
    let at = text.find([',', '<'])?;
    let sep = text.get(at..)?.chars().next()?;
    Some((text.get(..at)?, sep, text.get(at + sep.len_utf8()..)?))
}

/// The result of typing in the first box once Tab has moved back to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstEdit {
    /// The new command-line text.
    pub text: String,
    /// A separator was typed: the first value is done and the second box is active again.
    pub done: bool,
}

/// Type `typed` in the first box of the split entry `text`: the characters go before the
/// separator and the second value is kept. A separator (`,` or `<`) ends the first value again,
/// picks the format, and anything typed after it goes to the second box. `None` when `text` has no
/// separator (the first box is the end of the text, so plain typing already edits it). A separator
/// that switches the format is refused when the second value does not read in the new format
/// (`40<N` to `,`: `N` is an angle, not a distance): the entry and the first box stay as they were.
pub fn type_in_first(text: &str, typed: &str, frame: &Frame) -> Option<FirstEdit> {
    let (first, sep0, second) = split_raw(text)?;
    let mut sep = sep0;
    let mut first = first.to_owned();
    let mut second = second.to_owned();
    let mut done = false;
    for c in typed.chars() {
        match c {
            ',' | '<' if !done => {
                sep = c;
                done = true;
            }
            _ if done => second.push(c),
            _ => first.push(c),
        }
    }
    let edited = format!("{first}{sep}{second}");
    if sep != sep0 && parse(&edited, frame).is_none() {
        return Some(FirstEdit { text: text.to_owned(), done: false });
    }
    Some(FirstEdit { text: edited, done })
}

/// Backspace in the first box of the split entry `text`: erase the first value's last character
/// and keep the separator and the second value (an empty first box stays empty). `None` when
/// `text` has no separator.
pub fn backspace_in_first(text: &str) -> Option<String> {
    let (first, sep, second) = split_raw(text)?;
    let mut first = first.trim_end().to_owned();
    first.pop();
    Some(format!("{first}{sep}{second}"))
}

/// Whether Tab locks the second value too: both values are typed.
pub fn can_lock_second(text: &str, frame: &Frame) -> bool {
    parse(text, frame).is_some_and(|e| e.split && e.first_locked().is_some() && e.second_value().is_some())
}

/// Whether the entry holds the cursor: a first value is locked, or Tab locked the second value
/// (`second_locked`) and it is still typed while the first box is empty (`<90` after the first
/// value was erased).
pub fn holds_cursor(entry: &Entry<'_>, second_locked: bool) -> bool {
    entry.first_locked().is_some() || (second_locked && entry.second_value().is_some())
}

/// Hold the cursor to the locked values: the first one once a separator follows it, and both
/// when Tab has locked the second one too (`second_locked`), which pins the cursor to the point.
/// With the first box empty, a locked second value alone holds the cursor: Y stays at the typed
/// value, or the cursor's distance is laid along the typed angle.
pub fn constrain(entry: &Entry<'_>, frame: &Frame, p: Vec2, second_locked: bool) -> Vec2 {
    // In UCS coordinates; `p` and the result are world points.
    let (o, u) = (frame.origin(), frame.ucs.to_ucs(p));
    let Some(v) = entry.first_locked() else {
        let held = match (second_locked, entry.second_value()) {
            (true, Some(w)) => match entry.format {
                Format::Cartesian => Vec2::new(u.x, o.y + w),
                Format::Polar => o + Vec2::from_angle(w) * (u - o).len(),
            },
            _ => return p,
        };
        return if held.is_finite() { frame.ucs.to_wcs(held) } else { p };
    };
    if second_locked && let Some(w) = entry.second_value() {
        let q = match entry.format {
            Format::Cartesian => o + Vec2::new(v, w),
            Format::Polar => o + Vec2::from_angle(w) * v,
        };
        if q.is_finite() {
            return frame.ucs.to_wcs(q);
        }
    }
    let q = match entry.format {
        Format::Cartesian => Vec2::new(o.x + v, u.y),
        Format::Polar => {
            let d = u - o;
            let l = d.len();
            let dir = if l > 1e-12 { d * (1.0 / l) } else { Vec2::X };
            o + dir * v
        }
    };
    frame.ucs.to_wcs(q)
}

/// The command-line text to send for a finished entry, or `None` to send the text as typed
/// (nothing split yet: a plain number stays direct distance entry). Empty boxes take the cursor's
/// value. Entries measured from the last point are sent with `@` when the prompt's base is the
/// session's last point (`last`, what `@` resolves against); otherwise, and for absolute entries,
/// the finished point is sent as `#x,y` (UCS coordinates), so what was previewed is exactly what
/// is placed.
pub fn complete(entry: &Entry<'_>, frame: &Frame, cursor: Vec2, last: Vec2) -> Option<String> {
    if !entry.split {
        return None;
    }
    let (live_first, live_second) = frame.live(entry.format, constrain(entry, frame, cursor, false));
    let first = entry.first_locked().unwrap_or(live_first);
    let second = entry.second_value().unwrap_or(live_second);
    if frame.relative() && frame.base == Some(last) {
        return Some(match entry.format {
            Format::Cartesian => format!("@{first},{second}"),
            // `<<`: degrees from the UCS X axis counterclockwise, as previewed, whatever
            // ANGBASE/ANGDIR say.
            Format::Polar => format!("@{first}<<{}", second.to_degrees()),
        });
    }
    let p = match entry.format {
        Format::Cartesian => frame.origin() + Vec2::new(first, second),
        Format::Polar => frame.origin() + Vec2::from_angle(second) * first,
    };
    p.is_finite().then(|| format!("#{},{}", p.x, p.y))
}

/// The Dynamic Input options menu (DYNPROMPT): Down Arrow at a prompt with keywords lists them
/// at the cursor; the arrows move the highlight and Enter or a click sends the keyword. A list
/// taller than the room under the cursor shows a window of `fit` rows from `first`, with a scroll
/// bar; the arrows keep the highlight in view and the mouse wheel scrolls it.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsMenu {
    /// The prompt's keywords, as they were when the menu opened.
    pub keywords: Vec<String>,
    /// The highlighted keyword.
    pub index: usize,
    /// The first keyword on show.
    pub first: usize,
    /// How many rows fit on screen (set when the menu is drawn; all of them until then).
    pub fit: usize,
    /// Where the pointer was when the menu was last drawn: the row under it is highlighted only
    /// when it moves, so the arrow keys' choice holds while it rests on a row.
    pub pointer: Option<egui::Pos2>,
    /// Wheel points not yet worth a whole row (positive: up), kept across frames.
    pub wheel_rest: f32,
}

impl OptionsMenu {
    /// The menu for a prompt's keywords, or `None` when it has none.
    pub fn open(keywords: &[String]) -> Option<Self> {
        (!keywords.is_empty()).then(|| OptionsMenu {
            keywords: keywords.to_vec(),
            index: 0,
            first: 0,
            fit: keywords.len(),
            pointer: None,
            wheel_rest: 0.0,
        })
    }
    /// Move the highlight down (`step` = 1) or up (-1), wrapping around, and scroll it into view.
    pub fn step(&mut self, step: isize) {
        let n = self.keywords.len();
        if n > 0 {
            self.index = (self.index % n).checked_add_signed(step).unwrap_or(n - 1) % n;
            self.reveal();
        }
    }
    /// Set how many rows fit, keeping the window inside the list.
    pub fn set_fit(&mut self, fit: usize) {
        self.fit = fit.clamp(1, self.keywords.len().max(1));
        self.first = self.first.min(self.keywords.len().saturating_sub(self.fit));
    }
    /// Scroll the window so the highlighted row is on show.
    pub fn reveal(&mut self) {
        if self.index < self.first {
            self.first = self.index;
        } else if self.index >= self.first + self.fit {
            self.first = self.index + 1 - self.fit;
        }
    }
    /// Scroll the window by `rows` (negative: up), without moving past either end. The highlight
    /// moves with the window when it would leave it, onto the nearest row on show, so Enter never
    /// sends a keyword that is out of sight.
    pub fn scroll(&mut self, rows: isize) {
        let last = self.keywords.len().saturating_sub(self.fit);
        self.first = self.first.saturating_add_signed(rows).min(last);
        self.index = self.index.clamp(self.first, (self.first + self.fit).saturating_sub(1).max(self.first));
    }
    /// Scroll by wheel `points` (positive: up), a row for every `row_h` points. Movement short of a
    /// row is kept for the next call, so a trackpad's small steps add up; it is dropped when the
    /// wheel turns the other way.
    pub fn wheel(&mut self, points: f32, row_h: f32) {
        if points == 0.0 || !points.is_finite() || row_h <= 0.0 {
            return;
        }
        if self.wheel_rest * points < 0.0 {
            self.wheel_rest = 0.0;
        }
        self.wheel_rest += points;
        let rows = (self.wheel_rest / row_h).trunc();
        self.wheel_rest -= rows * row_h;
        if rows != 0.0 {
            self.scroll(-(rows as isize));
        }
    }
    /// Whether the list is longer than the window.
    pub fn scrolls(&self) -> bool {
        self.fit < self.keywords.len()
    }
    /// The highlighted keyword.
    pub fn current(&self) -> Option<&str> {
        self.keywords.get(self.index).map(String::as_str)
    }
    /// Whether the menu still belongs to a prompt with these keywords (it closes when the prompt
    /// moves on).
    pub fn fits(&self, keywords: &[String]) -> bool {
        self.keywords == keywords
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn second_point(base: Vec2) -> Frame {
        Frame { base: Some(base), cartesian: false, absolute: false, ..Frame::default() }
    }

    fn sent(text: &str, frame: &Frame, cursor: Vec2, last: Vec2) -> Option<Vec2> {
        let e = parse(text, frame)?;
        let t = complete(&e, frame, cursor, last)?;
        cadcraft_engine::prompt::parse_point(&t, last)
    }

    fn close(a: Option<Vec2>, b: Vec2) -> bool {
        a.is_some_and(|a| a.dist(b) < 1e-9)
    }

    #[test]
    fn rectangle_corner_with_comma_is_relative() {
        // Corner snapped at (0,60); `40,40` Enter -> (40,100).
        let base = Vec2::new(0.0, 60.0);
        let f = second_point(base);
        assert!(close(sent("40,40", &f, Vec2::ZERO, base), Vec2::new(40.0, 100.0)));
    }

    #[test]
    fn tab_types_the_separator_for_the_format_on_show() {
        let base = Vec2::new(10.0, 10.0);
        let polar = second_point(base);
        assert_eq!(tab_separator("40", &polar), Some('<'));
        // `40` Tab `90` Enter: 40 units straight up.
        assert!(close(sent("40<90", &polar, Vec2::ZERO, base), Vec2::new(10.0, 50.0)));
        // Already split: Tab types no second separator.
        assert_eq!(tab_separator("40<", &polar), None);
        let cart = Frame { cartesian: true, ..polar };
        assert_eq!(tab_separator("40", &cart), Some(','));
        // First point: always X then Y.
        assert_eq!(tab_separator("3", &Frame::default()), Some(','));
        // Not a number: Tab falls back to AutoComplete.
        assert_eq!(tab_separator("rec", &polar), None);
    }

    /// `sent` with the engine reading the text in the frame's UCS, as the command line does.
    fn sent_in(text: &str, frame: &Frame, cursor: Vec2, last: Vec2) -> Option<Vec2> {
        let e = parse(text, frame)?;
        let t = complete(&e, frame, cursor, last)?;
        let angles = cadcraft_engine::units::AngleSettings { ucs: frame.ucs.rotation(), ..Default::default() };
        cadcraft_engine::prompt::parse_point_in(&t, last, &angles, &frame.ucs)
    }

    #[test]
    fn the_boxes_read_and_show_values_in_the_ucs() {
        // The UCS at (100, 50) turned 90°: UCS X is world +Y.
        let ucs =
            cadcraft_engine::ucs::UcsFrame::WORLD.with_origin(cadcraft_geom::Vec3::new(100.0, 50.0, 0.0)).rotated_z(std::f64::consts::FRAC_PI_2);
        let first = Frame { ucs, ..Frame::default() };
        assert!(close(sent_in("10,0", &first, Vec2::ZERO, Vec2::ZERO), Vec2::new(100.0, 60.0)), "absolute: from the UCS origin");
        let base = Vec2::new(100.0, 60.0);
        let f = Frame { base: Some(base), ucs, ..Frame::default() };
        assert!(close(sent_in("5,0", &f, Vec2::ZERO, base), Vec2::new(100.0, 65.0)), "relative along the UCS axes");
        assert!(close(sent_in("10<0", &f, Vec2::ZERO, base), Vec2::new(100.0, 70.0)), "angles from the UCS X axis");
        assert!(close(sent_in("10<90", &f, Vec2::ZERO, base), Vec2::new(90.0, 60.0)));
        // Not relative to the last point: sent as `#x,y` in the UCS, placed where it was previewed.
        assert!(close(sent_in("5,0", &f, Vec2::ZERO, Vec2::new(-1.0, -1.0)), Vec2::new(100.0, 65.0)));
        let abs = Frame { absolute: true, cartesian: true, ..f };
        assert!(close(sent_in("10,5", &abs, Vec2::ZERO, base), Vec2::new(95.0, 60.0)));
        // The live values are the cursor's, measured in the UCS.
        let (x, y) = f.live(Format::Cartesian, Vec2::new(97.0, 70.0));
        assert!((x - 10.0).abs() < 1e-9 && (y - 3.0).abs() < 1e-9, "{x} {y}");
        let (d, a) = f.live(Format::Polar, Vec2::new(100.0, 70.0));
        assert!((d - 10.0).abs() < 1e-9 && a.abs() < 1e-9, "{d} {a}");
        // A locked value holds the cursor along the UCS axes, and Enter sends that point.
        let e = parse("3,", &f).unwrap();
        let held = constrain(&e, &f, Vec2::new(80.0, 99.0), false);
        assert!(close(Some(held), Vec2::new(80.0, 63.0)), "{held:?}");
        assert!(close(sent_in("3,", &f, Vec2::new(80.0, 99.0), base), Vec2::new(80.0, 63.0)));
        let e = parse("4<", &f).unwrap();
        assert!(close(Some(constrain(&e, &f, Vec2::new(100.0, 90.0), false)), Vec2::new(100.0, 64.0)));
        // A Tab-locked angle with the first box empty (#3201) is read from the UCS X axis too: the
        // cursor keeps its distance from the base and turns onto the typed angle.
        let e = parse("<90", &f).unwrap();
        assert!(close(Some(constrain(&e, &f, Vec2::new(100.0, 65.0), true)), Vec2::new(95.0, 60.0)));
    }

    #[test]
    fn a_locked_displacement_clicked_is_the_vector_enter_sends() {
        // The UCS at (100, 50) turned 90°, a displacement prompt (no base): `3,` locks X = 3.
        let ucs =
            cadcraft_engine::ucs::UcsFrame::WORLD.with_origin(cadcraft_geom::Vec3::new(100.0, 50.0, 0.0)).rotated_z(std::f64::consts::FRAC_PI_2);
        let f = Frame { ucs, ..Frame::default() };
        let cursor = Vec2::new(80.0, 99.0);
        let e = parse("3,", &f).unwrap();
        // A click holds the locked point in the world; the displacement is that point less the UCS origin.
        let clicked = constrain(&e, &f, cursor, false) - Vec2::new(100.0, 50.0);
        // Enter sends text the command line reads as a vector in the UCS (no origin added).
        let t = complete(&e, &f, cursor, Vec2::ZERO).unwrap();
        let angles = cadcraft_engine::units::AngleSettings { ucs: f.ucs.rotation(), ..Default::default() };
        let typed = cadcraft_engine::prompt::parse_point_in(&t, Vec2::ZERO, &angles, &f.ucs.with_origin(cadcraft_geom::Vec3::ZERO));
        assert!(close(typed, clicked), "Enter {typed:?} against the click {clicked:?}");
    }

    #[test]
    fn typing_in_the_first_box_keeps_the_second_value() {
        // #3201: back in the first box of `40<90`, Backspace twice and `50` gives `50<90`.
        let t = backspace_in_first("40<90");
        assert_eq!(t.as_deref(), Some("4<90"));
        let t = backspace_in_first("4<90");
        assert_eq!(t.as_deref(), Some("<90"));
        // An empty first box stays empty; the separator and the angle are not erased.
        assert_eq!(backspace_in_first("<90").as_deref(), Some("<90"));
        let f = second_point(Vec2::ZERO);
        let e = type_in_first("<90", "50", &f);
        assert_eq!(e, Some(FirstEdit { text: "50<90".into(), done: false }));
        // A separator ends the first value again; what follows goes to the second box.
        let e = type_in_first("50<90", ",3", &f);
        assert_eq!(e, Some(FirstEdit { text: "50,903".into(), done: true }));
        // Nothing split: plain typing already edits the first box.
        assert_eq!(type_in_first("40", "5", &f), None);
        assert_eq!(backspace_in_first("40"), None);
        assert!(is_split("40<", &second_point(Vec2::ZERO)));
        assert!(!is_split("40", &second_point(Vec2::ZERO)));
    }

    #[test]
    fn a_format_switch_that_breaks_the_second_value_is_refused() {
        // #3231 review: `40<N` keeps its bearing; `,` would make `40,N`, which reads as nothing.
        let f = second_point(Vec2::ZERO);
        let e = type_in_first("40<N", ",", &f);
        assert_eq!(e, Some(FirstEdit { text: "40<N".into(), done: false }));
        // A second value that reads in both formats still switches.
        let e = type_in_first("40<90", ",", &f);
        assert_eq!(e, Some(FirstEdit { text: "40,90".into(), done: true }));
    }

    #[test]
    fn first_point_is_absolute() {
        let f = Frame::default();
        assert!(close(sent("0,60", &f, Vec2::new(9.0, 9.0), Vec2::new(5.0, 5.0)), Vec2::new(0.0, 60.0)));
    }

    #[test]
    fn absolute_setting_measures_from_the_origin() {
        let f = Frame { base: Some(Vec2::new(5.0, 5.0)), cartesian: true, absolute: true, ..Frame::default() };
        assert!(close(sent("40,100", &f, Vec2::ZERO, Vec2::new(5.0, 5.0)), Vec2::new(40.0, 100.0)));
    }

    #[test]
    fn empty_box_takes_the_cursor() {
        let base = Vec2::new(1.0, 1.0);
        let f = second_point(base);
        // X locked at 3 (relative), Y from the cursor.
        assert!(close(sent("3,", &f, Vec2::new(-7.0, 9.0), base), Vec2::new(4.0, 9.0)));
        // Distance locked at 5, angle from the cursor (straight up).
        assert!(close(sent("5<", &f, Vec2::new(1.0, 100.0), base), Vec2::new(1.0, 6.0)));
    }

    #[test]
    fn locked_value_holds_the_cursor() {
        let base = Vec2::new(1.0, 1.0);
        let f = second_point(base);
        let e = parse("5<", &f).unwrap();
        assert!(close(Some(constrain(&e, &f, Vec2::new(1.0, 100.0), false)), Vec2::new(1.0, 6.0)));
        let e = parse("3,", &f).unwrap();
        assert_eq!(constrain(&e, &f, Vec2::new(-7.0, 9.0), false), Vec2::new(4.0, 9.0));
        // Still typing the first value: nothing is locked yet.
        let e = parse("3", &f).unwrap();
        assert_eq!(constrain(&e, &f, Vec2::new(-7.0, 9.0), false), Vec2::new(-7.0, 9.0));
    }

    #[test]
    fn tab_locks_the_second_value_and_pins_the_cursor() {
        let base = Vec2::new(1.0, 1.0);
        let f = second_point(base);
        // Only once both values are typed.
        assert!(!can_lock_second("5", &f));
        assert!(!can_lock_second("5<", &f));
        assert!(can_lock_second("5<90", &f));
        assert!(can_lock_second("3,4", &f));
        let e = parse("5<90", &f).unwrap();
        // Unlocked, the typed angle doesn't hold the cursor; locked, the cursor sits on the point.
        assert!(close(Some(constrain(&e, &f, Vec2::new(100.0, 1.0), false)), Vec2::new(6.0, 1.0)));
        assert!(close(Some(constrain(&e, &f, Vec2::new(100.0, 1.0), true)), Vec2::new(1.0, 6.0)));
        let e = parse("3,4", &f).unwrap();
        assert_eq!(constrain(&e, &f, Vec2::new(-7.0, 9.0), true), Vec2::new(4.0, 5.0));
    }

    #[test]
    fn a_locked_second_value_holds_the_cursor_with_the_first_box_empty() {
        // #3201: `40<90` locked by Tab, then the 40 erased: `<90` still holds the angle.
        let base = Vec2::new(1.0, 1.0);
        let f = second_point(base);
        let e = parse("<90", &f).unwrap();
        assert!(holds_cursor(&e, true));
        assert!(!holds_cursor(&e, false));
        // Pointer at (3,4) from the base: the live distance 5 is laid along 90 degrees.
        assert!(close(Some(constrain(&e, &f, Vec2::new(4.0, 5.0), true)), Vec2::new(1.0, 6.0)));
        // Not locked: a typed angle alone does not hold the cursor.
        assert_eq!(constrain(&e, &f, Vec2::new(4.0, 5.0), false), Vec2::new(4.0, 5.0));
        let e = parse(",7", &f).unwrap();
        assert_eq!(constrain(&e, &f, Vec2::new(4.0, 5.0), true), Vec2::new(4.0, 8.0));
        // Nothing typed in either box holds nothing.
        let e = parse("<", &f).unwrap();
        assert!(!holds_cursor(&e, true));
    }

    #[test]
    fn options_menu_cycles_the_keywords() {
        assert_eq!(OptionsMenu::open(&[]), None);
        let kws: Vec<String> = ["3P", "2P", "Ttr"].iter().map(|s| s.to_string()).collect();
        let mut m = OptionsMenu::open(&kws).unwrap();
        assert_eq!(m.current(), Some("3P"));
        m.step(1);
        assert_eq!(m.current(), Some("2P"));
        m.step(1);
        m.step(1);
        assert_eq!(m.current(), Some("3P"), "wraps past the last");
        m.step(-1);
        assert_eq!(m.current(), Some("Ttr"), "wraps before the first");
        assert!(m.fits(&kws));
        assert!(!m.fits(&kws[..2]));
    }

    #[test]
    fn a_long_menu_scrolls_to_keep_the_highlight_in_view() {
        let kws: Vec<String> = (0..30).map(|i| format!("K{i}")).collect();
        let mut m = OptionsMenu::open(&kws).unwrap();
        m.set_fit(10);
        assert!(m.scrolls());
        for _ in 0..12 {
            m.step(1);
        }
        assert_eq!((m.index, m.first), (12, 3), "row 13 is the last on show");
        m.step(-1);
        assert_eq!(m.first, 3, "moving inside the window does not scroll");
        // Up from the top wraps to the end, and the window follows.
        let mut m = OptionsMenu::open(&kws).unwrap();
        m.set_fit(10);
        m.step(-1);
        assert_eq!((m.index, m.first), (29, 20));
        // The wheel scrolls the window but stops at both ends, and the highlight stays on show:
        // it moves onto the nearest row when the window leaves it, and holds when it is still in.
        m.scroll(-50);
        assert_eq!((m.first, m.index), (0, 9));
        m.scroll(3);
        assert_eq!((m.first, m.index), (3, 9), "still in the window: the highlight holds");
        m.scroll(50);
        assert_eq!((m.first, m.index), (20, 20));
        assert!(m.index >= m.first && m.index < m.first + m.fit);
        // A short list does not scroll.
        let mut m = OptionsMenu::open(&kws[..4]).unwrap();
        m.set_fit(10);
        assert!(!m.scrolls() && m.fit == 4);
    }
    #[test]
    fn the_wheel_adds_up_small_steps_and_drops_them_when_it_turns() {
        let kws: Vec<String> = (0..30).map(|i| format!("K{i}")).collect();
        let row_h = 19.0;
        let mut m = OptionsMenu::open(&kws).unwrap();
        m.set_fit(10);
        // A trackpad's small steps: many of them make a few rows, not a row each.
        let steps = 20;
        for _ in 0..steps {
            m.wheel(-3.0, row_h);
        }
        assert!(m.first > 0 && m.first < steps / 2, "{} rows for {steps} small steps", m.first);
        // A wheel notch (40 points) still moves about two rows.
        let mut m = OptionsMenu::open(&kws).unwrap();
        m.set_fit(10);
        m.wheel(-40.0, row_h);
        assert!(m.first >= 2, "a notch moved {} rows", m.first);
        // Turning the other way drops what was short of a row: a row's worth back is a row back.
        let mut m = OptionsMenu::open(&kws).unwrap();
        m.set_fit(10);
        m.scroll(10);
        m.wheel(-15.0, row_h);
        assert_eq!(m.first, 10, "short of a row: no scroll yet");
        m.wheel(row_h, row_h);
        assert!(m.first < 10, "a row up once the wheel turns back");
    }

    #[test]
    fn plain_numbers_and_other_text_go_through_as_typed() {
        let f = second_point(Vec2::ZERO);
        // Direct distance entry.
        assert_eq!(parse("25", &f).and_then(|e| complete(&e, &f, Vec2::X, Vec2::ZERO)), None);
        for t in ["@40,40", "#0,0", "c", "rec", "1,2,3", "40,abc"] {
            assert!(parse(t, &f).and_then(|e| complete(&e, &f, Vec2::X, Vec2::ZERO)).is_none(), "{t}");
        }
    }

    #[test]
    fn relative_entries_use_at_only_when_the_base_is_the_last_point() {
        let base = Vec2::new(0.0, 60.0);
        let f = second_point(base);
        let e = parse("40,40", &f).unwrap();
        assert_eq!(complete(&e, &f, Vec2::ZERO, base).as_deref(), Some("@40,40"));
        // A prompt whose base is not the last point: send the finished point itself.
        let other_last = Vec2::new(500.0, 500.0);
        let t = complete(&e, &f, Vec2::ZERO, other_last).unwrap();
        assert!(t.starts_with('#'), "{t}");
        assert!(close(cadcraft_engine::prompt::parse_point(&t, other_last), Vec2::new(40.0, 100.0)));
        // Polar too.
        let e = parse("40<90", &f).unwrap();
        let t = complete(&e, &f, Vec2::ZERO, other_last).unwrap();
        assert!(close(cadcraft_engine::prompt::parse_point(&t, other_last), Vec2::new(0.0, 100.0)));
    }

    fn run_frame(app: &mut crate::CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        let m = egui::Modifiers::NONE;
        vec![
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m },
        ]
    }

    #[test]
    fn down_arrow_lists_the_options_and_enter_or_a_click_picks_one() {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        let hover = vec![egui::Event::PointerMoved(center)];
        app.cmdline("circle");
        let kws = app.session.current_prompt().unwrap().keywords;
        assert!(kws.len() >= 2, "{kws:?}");
        run_frame(&mut app, &ctx, hover.clone());
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        assert_eq!(app.cmd.options.as_ref().and_then(|m| m.current()), kws.first().map(String::as_str));
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        assert_eq!(app.cmd.options.as_ref().map(|m| m.index), Some(1));
        // Escape closes the menu and leaves the command running.
        run_frame(&mut app, &ctx, key(egui::Key::Escape));
        assert!(app.cmd.options.is_none() && app.session.running.is_some());
        // Down, Down, Enter: the second option answers the prompt.
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, key(egui::Key::Enter));
        assert!(app.cmd.options.is_none());
        let after = app.session.current_prompt().map(|p| p.message).unwrap_or_default();
        assert!(app.session.running.is_some(), "the option leads to its next prompt");
        assert_ne!(after, "", "{after}");

        // A click on a row picks it.
        app.session.cancel();
        app.cmdline("circle");
        run_frame(&mut app, &ctx, hover);
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, Vec::new());
        let (row, kw) = app.cmd.option_rows.get(1).cloned().expect("the menu is drawn at the cursor");
        assert_eq!(Some(&kw), kws.get(1));
        let at = row.center();
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.cmd.options.is_none());
        assert_eq!(app.session.current_prompt().map(|p| p.message), Some(after), "same option, same next prompt");
        assert!(app.session.doc().unwrap().model.iter().next().is_none(), "the click placed no point");

        // DYNPROMPT = 0: Down Arrow is left to the history.
        app.session.cancel();
        app.session.settings.dynprompt = false;
        app.cmdline("circle");
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        assert!(app.cmd.options.is_none());
    }

    /// A long menu opened with the pointer at `at(drawing area)` stays inside the drawing area, the highlighted row on show wherever the arrows take it, and a
    /// click on its scroll bar keeps it open and places no point.
    fn long_menu_stays_in_the_drawing_area(at: impl Fn(egui::Rect) -> egui::Pos2) {
        long_menu_with_keywords_stays_in_the_drawing_area(at, (0..40).map(|i| format!("K{i:02}")).collect());
    }

    /// [`long_menu_stays_in_the_drawing_area`] with these 40 keywords, the last of them `K39`.
    fn long_menu_with_keywords_stays_in_the_drawing_area(at: impl Fn(egui::Rect) -> egui::Pos2, kws: Vec<String>) {
        assert_eq!(kws.last().map(String::as_str), Some("K39"));
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let area = app.canvas.rect.expect("the canvas is laid out");
        app.cmdline(&format!("(defun c:many () (initget \"{}\") (getkword \"Pick [{}]: \"))", kws.join(" "), kws.join("/")));
        app.cmdline("many");
        let pointer = at(area);
        let hover = vec![egui::Event::PointerMoved(pointer)];
        run_frame(&mut app, &ctx, hover.clone());
        assert!(app.canvas.cursor.is_some(), "the pointer at {pointer:?} is on the drawing");
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, hover.clone());
        let in_area = |app: &crate::CadApp| {
            let menu = app.cmd.option_rows.iter().find(|(_, k)| k.is_empty()).map(|(r, _)| *r).expect("the menu is drawn");
            assert!(area.contains_rect(menu), "menu {menu:?} outside the drawing area {area:?}");
            let m = app.cmd.options.clone().expect("the menu is open");
            let current = m.current().unwrap().to_string();
            let row = app.cmd.option_rows.iter().find(|(_, k)| *k == current).map(|(r, _)| *r);
            assert!(row.is_some_and(|r| area.contains_rect(r)), "{current} is not on show: {row:?}");
            (m, menu)
        };
        let (m, _) = in_area(&app);
        assert!(m.scrolls() && m.fit >= 3, "fit {}", m.fit);
        // Up wraps to the last keyword, and the window follows it.
        run_frame(&mut app, &ctx, key(egui::Key::ArrowUp));
        run_frame(&mut app, &ctx, hover.clone());
        let (m, menu) = in_area(&app);
        assert_eq!(m.current(), Some("K39"));
        // A click on the scroll bar, at the menu's right edge: still open, nothing picked, no point placed.
        let bar = egui::pos2(menu.right() - 4.0, menu.center().y);
        assert!(area.contains(bar), "the scroll bar is reachable");
        let click =
            |pressed| egui::Event::PointerButton { pos: bar, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(bar)]);
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.cmd.options.is_some(), "the menu stays open");
        assert!(app.session.current_prompt().is_some_and(|p| p.message.starts_with("Pick")), "no keyword was sent");
        assert!(app.session.doc().unwrap().model.iter().next().is_none());
    }

    /// A short menu opened near the right edge, where it is moved left over the pointer: the arrow
    /// keys' highlight holds while the pointer rests on a row, Enter sends that keyword, and moving
    /// the pointer onto a row highlights it again.
    #[test]
    fn arrows_keep_their_highlight_while_the_pointer_rests_on_the_menu() {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let area = app.canvas.rect.expect("the canvas is laid out");
        app.cmdline("(defun c:few () (initget \"K00 K01 K02 K03\") (setq *picked* (getkword \"Pick [K00/K01/K02/K03]: \")) (princ))");
        app.cmdline("few");
        let at = egui::pos2(area.right() - 20.0, area.top() + area.height() * 0.3);
        let rest = || vec![egui::Event::PointerMoved(at)];
        run_frame(&mut app, &ctx, rest());
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, rest());
        assert!(app.cmd.on_options_menu(at), "the menu covers the pointer");
        for _ in 0..2 {
            run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
            run_frame(&mut app, &ctx, rest());
        }
        for _ in 0..3 {
            run_frame(&mut app, &ctx, Vec::new());
        }
        assert_eq!(app.cmd.options.as_ref().and_then(|m| m.current()), Some("K02"));
        // Moving the pointer onto a row highlights it.
        let k01 = app.cmd.option_rows.iter().find(|(_, k)| k == "K01").map(|(r, _)| r.center()).unwrap();
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(k01)]);
        run_frame(&mut app, &ctx, Vec::new());
        assert_eq!(app.cmd.options.as_ref().and_then(|m| m.current()), Some("K01"));
        // The arrows again, the pointer at rest: Enter sends the keyword they chose.
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, Vec::new());
        run_frame(&mut app, &ctx, key(egui::Key::Enter));
        run_frame(&mut app, &ctx, Vec::new());
        app.cmdline("(princ *picked*)");
        assert!(app.session.log.iter().any(|l| l.trim() == "K02"), "{:?}", app.session.log.iter().rev().take(4).collect::<Vec<_>>());
    }

    /// One wheel notch with `keywords` in the options menu and the pointer on its first row: the
    /// view height before over after, once the zoom has played out, and the menu then.
    fn wheel_on_menu(keywords: usize) -> (f64, OptionsMenu) {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.system_animations = Some(false);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let area = app.canvas.rect.expect("the canvas is laid out");
        let kws: Vec<String> = (0..keywords).map(|i| format!("K{i:02}")).collect();
        app.cmdline(&format!("(defun c:many () (initget \"{}\") (getkword \"Pick [{}]: \"))", kws.join(" "), kws.join("/")));
        app.cmdline("many");
        // Near the top, so that a long menu opens below and scrolls.
        let hover = vec![egui::Event::PointerMoved(egui::pos2(area.left() + area.width() * 0.3, area.top() + 40.0))];
        run_frame(&mut app, &ctx, hover.clone());
        run_frame(&mut app, &ctx, key(egui::Key::ArrowDown));
        run_frame(&mut app, &ctx, hover);
        let row = app.cmd.option_rows.iter().find(|(_, k)| k == "K00").map(|(r, _)| r.center()).expect("the menu is drawn");
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(row)]);
        run_frame(&mut app, &ctx, Vec::new());
        let height = |app: &crate::CadApp| app.session.state().map(|s| s.view().height).unwrap();
        let before = height(&app);
        let notch = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        run_frame(&mut app, &ctx, vec![notch]);
        for _ in 0..30 {
            run_frame(&mut app, &ctx, Vec::new());
        }
        assert!(app.cmd.options.is_some(), "the menu stays open");
        (before / height(&app), app.cmd.options.clone().unwrap())
    }

    /// The wheel over a short options menu, which has nothing to scroll, zooms the drawing as it did
    /// before menus scrolled; over a long one it scrolls the menu and leaves the view alone.
    #[test]
    fn the_wheel_zooms_over_a_short_menu_and_scrolls_a_long_one() {
        let (zoom, m) = wheel_on_menu(3);
        assert!((zoom - 1.0).abs() > 1e-6, "a short menu: the drawing zooms ({zoom})");
        assert_eq!(m.first, 0);
        let (zoom, m) = wheel_on_menu(40);
        assert!((zoom - 1.0).abs() < 1e-9, "a long menu: the view stays ({zoom})");
        assert!(m.first > 0, "a long menu scrolls");
        // The highlight was on the first row, which scrolled out: it moved onto a row on show, so
        // Enter cannot send a keyword out of sight.
        assert!((m.first..m.first + m.fit).contains(&m.index), "index {} outside rows {}..{}", m.index, m.first, m.first + m.fit);
    }

    /// A wheel turn in the frame the menu opens, with the pointer where the menu appears (near the
    /// right edge, where the menu is moved left over the pointer): the turn zooms the drawing or
    /// scrolls the menu, never both, and is not lost.
    #[test]
    fn a_wheel_turn_as_a_long_menu_opens_zooms_or_scrolls_not_both() {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.system_animations = Some(false);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let area = app.canvas.rect.expect("the canvas is laid out");
        let kws: Vec<String> = (0..80).map(|i| format!("K{i:02}")).collect();
        app.cmdline(&format!("(defun c:many () (initget \"{}\") (getkword \"Pick [{}]: \"))", kws.join(" "), kws.join("/")));
        app.cmdline("many");
        let at = egui::pos2(area.right() - 20.0, area.top() + 40.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let height = |app: &crate::CadApp| app.session.state().map(|s| s.view().height).unwrap();
        let before = height(&app);
        let mut events = key(egui::Key::ArrowDown);
        events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        run_frame(&mut app, &ctx, events);
        for _ in 0..30 {
            run_frame(&mut app, &ctx, Vec::new());
        }
        let m = app.cmd.options.clone().expect("the menu is open");
        assert!(m.scrolls() && app.cmd.on_options_menu(at), "a long menu under the pointer");
        let zoomed = (before / height(&app) - 1.0).abs() > 1e-9;
        let scrolled = m.first > 0;
        assert!(!(zoomed && scrolled), "the turn both zoomed and scrolled the menu");
        assert!(zoomed || scrolled, "the turn was lost");
    }

    /// Near the bottom, left of the floating command line (which takes the pointer at the bottom
    /// centre).
    #[test]
    fn a_long_menu_opened_near_the_bottom_stays_in_the_drawing_area() {
        long_menu_stays_in_the_drawing_area(|a| egui::pos2(a.left() + a.width() * 0.15, a.bottom() - 30.0));
    }

    /// Near the bottom-right corner, where the tooltip's left edge leaves no room for the menu.
    #[test]
    fn a_long_menu_opened_near_the_bottom_right_stays_in_the_drawing_area() {
        long_menu_stays_in_the_drawing_area(|a| egui::pos2(a.right() - 10.0, a.bottom() - 30.0));
    }

    /// A keyword wider than the drawing area: the menu is cut to the area's width, its label ends
    /// in "…", and the scroll bar stays reachable.
    #[test]
    fn a_menu_with_a_very_long_keyword_stays_in_the_drawing_area() {
        let mut kws: Vec<String> = (0..40).map(|i| format!("K{i:02}")).collect();
        kws[0] = format!("K{}", "W".repeat(400));
        long_menu_with_keywords_stays_in_the_drawing_area(|a| egui::pos2(a.left() + a.width() * 0.15, a.bottom() - 30.0), kws);
    }

    #[test]
    fn empty_text_is_an_empty_entry() {
        let f = second_point(Vec2::ZERO);
        let e = parse("", &f).unwrap();
        assert_eq!((e.format, e.split), (Format::Polar, false));
    }
}
