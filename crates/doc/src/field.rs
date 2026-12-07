//! Fields of text objects, read from the extension dictionary the file kept for the text
//! ([`crate::foreign`]): the field code and the value cached when the file was saved. Only the
//! `CTAB` variable is evaluated (#2412): it names the layout being drawn or plotted, which a
//! cached value (the tab the file was saved on) cannot say for a title block drawn on many sheets.
//! Everything else keeps showing its cached text.

use crate::foreign::{Foreign, ForeignObject};
use crate::{Handle, RawTag};

/// The longest field code read (a field's code is one string of a few hundred characters).
const MAX_CODE: usize = 64 * 1024;
/// The most child fields of one field read.
const MAX_CHILDREN: usize = 64;

/// A text's field as the file stored it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextField {
    /// The field code (DXF group 2, with its continuation groups 3): `\AcVar ctab \f "%tc1"`, or
    /// text with `%<\AcVar ctab>%` fields in it.
    pub code: String,
    /// The text the field showed when the file was saved (group 301).
    pub cached: String,
}

impl Foreign {
    /// The object with handle `h`: through the handle index built on the first lookup (a lookup
    /// for each text of a drawing must not scan the objects), else by scanning for it.
    fn object(&self, h: Handle) -> Option<&ForeignObject> {
        let index = self.object_index.0.get_or_init(|| {
            let mut m = std::collections::HashMap::with_capacity(self.objects.len());
            for (i, o) in self.objects.iter().enumerate() {
                m.entry(o.handle).or_insert(i);
            }
            m
        });
        index.get(&h).and_then(|&i| self.objects.get(i)).filter(|o| o.handle == h).or_else(|| self.objects.iter().find(|o| o.handle == h))
    }

    /// The field of the text entity `entity`, if its extension dictionary holds one
    /// (`ACAD_FIELD` -> `TEXT` -> a `FIELD` object).
    pub fn text_field(&self, entity: Handle) -> Option<TextField> {
        self.field_in(self.entities.get(&entity)?.xdict?)
    }

    /// The field of the attribute with tag `tag` of block reference `insert`, `nth` among the
    /// reference's attributes with that tag (the attribute's own handle is new on every save, so
    /// the file's attributes are kept by this identity).
    pub fn attrib_field(&self, insert: Handle, tag: &str, nth: usize) -> Option<TextField> {
        let key = format!("{}/{}/{nth}", insert.hex(), tag.trim().to_ascii_uppercase());
        self.field_in(self.records.get(&("ATTRIB".to_string(), key))?.xdict?)
    }

    fn field_in(&self, xdict: Handle) -> Option<TextField> {
        let entry = |tags: &[RawTag], key: &str| {
            let at = tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(key))?;
            tags.get(at + 1..)?.iter().find(|t| matches!(t.code, 350 | 360)).and_then(|t| Handle::parse_hex(t.value.trim()))
        };
        let fields = entry(&self.object(xdict)?.tags, "ACAD_FIELD")?;
        let field = self.object(entry(&self.object(fields)?.tags, "TEXT")?).filter(|o| o.kind.eq_ignore_ascii_case("FIELD"))?;
        let mut code = code_of(field);
        // What the text showed when it was saved: the field's own cached text, which a compound
        // field leaves empty (its children hold theirs), else its code with each child's text.
        let own = field.tags.iter().find(|t| t.code == 301).map(|t| t.value.as_str()).unwrap_or_default();
        if own.len() > MAX_CODE {
            return None;
        }
        let mut cached = code.clone();
        // A compound field (`%<\_FldIdx 0>%`) names its child fields by index: the 360 handles
        // between the child count (90) and the next numeric group (97), in order.
        let children: Vec<Handle> = field
            .tags
            .iter()
            .skip_while(|t| t.code != 90)
            .skip(1)
            .take_while(|t| t.code != 97)
            .filter(|t| t.code == 360)
            .filter_map(|t| Handle::parse_hex(t.value.trim()))
            .take(MAX_CHILDREN)
            .collect();
        for (i, child) in children.iter().enumerate() {
            let mark = format!("%<\\_FldIdx {i}>%");
            if !code.contains(&mark) {
                continue;
            }
            // A child that is not a plain field keeps its index mark, which no evaluation matches.
            let Some(o) = self.object(*child).filter(|o| o.kind.eq_ignore_ascii_case("FIELD")) else { continue };
            let inner = code_of(o);
            let shown = o.tags.iter().find(|t| t.code == 301).map(|t| t.value.as_str()).unwrap_or_default();
            if !inner.is_empty() && !inner.contains("%<") {
                // A child that would grow the field past the limit leaves the text as cached.
                code = expand(&code, &mark, &format!("%<{inner}>%"))?;
                cached = expand(&cached, &mark, shown)?;
            }
        }
        let cached = if own.is_empty() { cached } else { own.to_string() };
        (!code.is_empty()).then_some(TextField { code, cached })
    }
}

/// A field object's code: its groups 2 and 3 before the child count (90), at most [`MAX_CODE`].
fn code_of(field: &ForeignObject) -> String {
    let mut code = String::new();
    for t in field.tags.iter().take_while(|t| t.code != 90) {
        if matches!(t.code, 2 | 3) && code.len() < MAX_CODE {
            code.push_str(&t.value);
        }
    }
    code
}

/// `text` with every `mark` replaced by `with`; `None` when that would pass [`MAX_CODE`] (the
/// size is worked out first, as the marks may be many and `with` long).
fn expand(text: &str, mark: &str, with: &str) -> Option<String> {
    let size = text.len().checked_add(text.matches(mark).count().checked_mul(with.len())?)?;
    (size <= MAX_CODE).then(|| text.replace(mark, with))
}

impl TextField {
    /// The text the field shows on the layout named `tab` (`Model` for model space), or `None`
    /// when the field is anything but literal text and `CTAB` variables: then its cached text
    /// stays.
    pub fn text_on(&self, tab: &str) -> Option<String> {
        let code = self.code.trim();
        // A field that is the whole text carries no `%<` `>%` marks.
        if !code.contains("%<") {
            return ctab(code, tab);
        }
        let mut out = String::new();
        let mut rest = self.code.as_str();
        while let Some(start) = rest.find("%<") {
            out.push_str(rest.get(..start)?);
            let after = rest.get(start + 2..)?;
            let end = after.find(">%")?;
            out.push_str(&ctab(after.get(..end)?.trim(), tab)?);
            if out.len() > MAX_CODE {
                return None;
            }
            rest = after.get(end + 2..)?;
        }
        out.push_str(rest);
        (out.len() <= MAX_CODE).then_some(out)
    }

    /// The text to show for a text whose value is `value`, on `tab`: the field's, while the
    /// value is still the one the field cached. A text edited since keeps what it was edited to.
    pub fn text_for(&self, value: &str, tab: &str) -> Option<String> {
        if self.cached.is_empty() || value != self.cached {
            return None;
        }
        self.text_on(tab)
    }

    /// `contents` (an MTEXT's, with its formatting codes) with the cached text replaced by the
    /// text on `tab`; `None` when nothing is to change.
    pub fn in_contents(&self, contents: &str, tab: &str) -> Option<String> {
        let shown = self.text_on(tab)?;
        (!self.cached.is_empty() && self.cached != shown && contents.contains(&self.cached)).then(|| contents.replacen(&self.cached, &shown, 1))
    }
}

/// A `\AcVar ctab [\f "format"]` field expression on `tab`.
fn ctab(expr: &str, tab: &str) -> Option<String> {
    let rest = expr.strip_prefix("\\AcVar")?.trim_start();
    let name_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    if !rest.get(..name_end)?.eq_ignore_ascii_case("ctab") {
        return None;
    }
    let format = rest.get(name_end..)?.trim();
    // `%tc1`: upper case, `%tc2`: lower case (the file saved from `Model` caches `MODEL`); any
    // other format is not known, so the field keeps its cached text.
    if format.is_empty() {
        Some(tab.to_string())
    } else if format.starts_with("\\f") && format.contains("%tc1") {
        Some(tab.to_uppercase())
    } else if format.starts_with("\\f") && format.contains("%tc2") {
        Some(tab.to_lowercase())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::TextField;

    fn field(code: &str, cached: &str) -> TextField {
        TextField { code: code.into(), cached: cached.into() }
    }

    #[test]
    fn ctab_follows_the_tab_and_its_case_format() {
        assert_eq!(field("\\AcVar ctab \\f \"%tc1\"", "MODEL").text_on("Sheet-01").as_deref(), Some("SHEET-01"));
        assert_eq!(field("\\AcVar CTAB \\f \"%tc2\"", "model").text_on("Sheet-01").as_deref(), Some("sheet-01"));
        assert_eq!(field("\\AcVar ctab", "Model").text_on("A1").as_deref(), Some("A1"));
        assert_eq!(field("Sheet %<\\AcVar ctab \\f \"%tc1\">% of 2", "Sheet MODEL of 2").text_on("a").as_deref(), Some("Sheet A of 2"));
    }

    #[test]
    fn other_fields_keep_their_cached_text() {
        assert_eq!(field("\\AcVar Filename \\f \"%fn2\"", "x").text_on("A"), None);
        assert_eq!(field("%<\\AcVar ctab>% %<\\AcVar Date>%", "x").text_on("A"), None);
        assert_eq!(field("%<\\AcVar ctab", "x").text_on("A"), None);
        assert_eq!(field("", "x").text_on("A"), None);
    }

    #[test]
    fn an_unknown_format_keeps_the_cached_text() {
        assert_eq!(field("\\AcVar ctab \\f \"%xx9\"", "MODEL").text_on("A"), None);
    }

    #[test]
    fn an_edited_value_is_not_replaced() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        assert_eq!(f.text_for("MODEL", "S1").as_deref(), Some("S1"));
        assert_eq!(f.text_for("MY TITLE", "S1"), None);
    }

    #[test]
    fn mtext_keeps_its_formatting() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        assert_eq!(f.in_contents("{\\fArial|b1;MODEL}", "S1").as_deref(), Some("{\\fArial|b1;S1}"));
        assert_eq!(f.in_contents("{\\fArial|b1;other}", "S1"), None);
    }
}
