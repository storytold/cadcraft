//! Fields of text objects, read from the extension dictionary the file kept for the text
//! ([`crate::foreign`]): the field code and the value cached when the file was saved. Only the
//! `CTAB` variable is evaluated (#2412): it names the layout being drawn or plotted, which a
//! cached value (the tab the file was saved on) cannot say for a title block drawn on many sheets.
//! Everything else keeps showing its cached text.

use crate::foreign::Foreign;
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
    /// The field of the text entity `entity`, if its extension dictionary holds one
    /// (`ACAD_FIELD` → `TEXT` → a `FIELD` object).
    pub fn text_field(&self, entity: Handle) -> Option<TextField> {
        let xdict = self.entities.get(&entity)?.xdict?;
        let object = |h: Handle| self.objects.iter().find(|o| o.handle == h);
        let entry = |tags: &[RawTag], key: &str| {
            let at = tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(key))?;
            tags.get(at + 1..)?.iter().find(|t| matches!(t.code, 350 | 360)).and_then(|t| Handle::parse_hex(t.value.trim()))
        };
        let fields = entry(&object(xdict)?.tags, "ACAD_FIELD")?;
        let field = object(entry(&object(fields)?.tags, "TEXT")?).filter(|o| o.kind.eq_ignore_ascii_case("FIELD"))?;
        let mut code = String::new();
        for t in field.tags.iter().take_while(|t| t.code != 90) {
            if matches!(t.code, 2 | 3) && code.len() < MAX_CODE {
                code.push_str(&t.value);
            }
        }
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
            let Some(o) = object(*child).filter(|o| o.kind.eq_ignore_ascii_case("FIELD")) else { continue };
            let mut inner = String::new();
            for t in o.tags.iter().take_while(|t| t.code != 90) {
                if matches!(t.code, 2 | 3) && inner.len() < MAX_CODE {
                    inner.push_str(&t.value);
                }
            }
            if !inner.is_empty() && !inner.contains("%<") {
                code = code.replace(&mark, &format!("%<{inner}>%"));
            }
        }
        let cached = field.tags.iter().find(|t| t.code == 301).map(|t| t.value.clone()).unwrap_or_default();
        (!code.is_empty()).then_some(TextField { code, cached })
    }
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
            rest = after.get(end + 2..)?;
        }
        out.push_str(rest);
        Some(out)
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
    // `%tc1`: upper case, `%tc2`: lower case (the file saved from `Model` caches `MODEL`).
    Some(if format.is_empty() {
        tab.to_string()
    } else if format.starts_with("\\f") && format.contains("%tc1") {
        tab.to_uppercase()
    } else if format.starts_with("\\f") && format.contains("%tc2") {
        tab.to_lowercase()
    } else if format.starts_with("\\f") {
        tab.to_string()
    } else {
        return None;
    })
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
    fn mtext_keeps_its_formatting() {
        let f = field("\\AcVar ctab \\f \"%tc1\"", "MODEL");
        assert_eq!(f.in_contents("{\\fArial|b1;MODEL}", "S1").as_deref(), Some("{\\fArial|b1;S1}"));
        assert_eq!(f.in_contents("{\\fArial|b1;other}", "S1"), None);
    }
}
