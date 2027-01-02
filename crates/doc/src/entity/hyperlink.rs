//! The hyperlink of an object: where it leads and what is said about it. Drawing files keep it as
//! extended data of the application `PE_URL`: the address, then, in a list, the text shown for the
//! link and the place in the target (a sheet or a named view), which may be missing. What
//! else is in that data is kept as it is.
//!
//! The layout of the data is the one in the public description of DXF hyperlinks in the ezdxf
//! documentation and in drawing files its users posted:
//! `1001 PE_URL, 1000 <address>, 1002 {, 1000 <text>, 1000 <place>, 1002 }`.

use super::xdata::{MAX_XDATA_STRING, XdataError, set_xdata_app, xdata_of};
use super::{Common, RawTag};

/// The application whose extended data holds an object's hyperlink.
pub const HYPERLINK_APP: &str = "PE_URL";

/// Where an object leads to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hyperlink {
    /// The address of a page or a file; empty for a place in the drawing itself.
    pub url: String,
    /// The text shown for the link; may be empty.
    pub description: String,
    /// The place in the target: a sheet or a named view; may be empty.
    pub location: String,
}

impl Hyperlink {
    /// Whether it leads nowhere.
    pub fn is_empty(&self) -> bool {
        self.url.is_empty() && self.location.is_empty()
    }

    /// The address on one line: a place in the drawing itself has a `#` before it.
    pub fn address(&self) -> String {
        if self.url.is_empty() && !self.location.is_empty() { format!("#{}", self.location) } else { self.url.clone() }
    }
}

/// Check one text of a hyperlink that comes from outside: no longer than a file holds, and no line
/// breaks or other control characters.
pub fn check_hyperlink_text(text: &str) -> Result<(), XdataError> {
    if text.len() > MAX_XDATA_STRING {
        return Err(XdataError(format!("a text of a hyperlink may have at most {MAX_XDATA_STRING} bytes")));
    }
    if text.chars().any(char::is_control) {
        return Err(XdataError("a text of a hyperlink may not hold a line break or another control character".into()));
    }
    Ok(())
}

/// The places in `groups` (the data of [`HYPERLINK_APP`]) of the address, the text and the place,
/// and of the list the last two are in.
#[derive(Default)]
struct Places {
    url: Option<usize>,
    list: Option<usize>,
    description: Option<usize>,
    location: Option<usize>,
}

impl Places {
    fn of(groups: &[RawTag]) -> Places {
        let mut out = Places::default();
        let mut depth = 0usize;
        for (i, t) in groups.iter().enumerate() {
            match (t.code, t.value.trim()) {
                (1002, "{") => {
                    depth += 1;
                    if depth == 1 && out.list.is_none() {
                        out.list = Some(i);
                    }
                }
                (1002, "}") => {
                    depth = depth.saturating_sub(1);
                    // Only the first list is the link's.
                    if depth == 0 {
                        break;
                    }
                }
                (1000, _) if depth == 0 && out.url.is_none() => out.url = Some(i),
                (1000, _) if depth == 1 && out.description.is_none() => out.description = Some(i),
                (1000, _) if depth == 1 && out.location.is_none() => out.location = Some(i),
                _ => {}
            }
        }
        out
    }
}

/// The hyperlink in an object's extended data.
pub fn hyperlink_in(xdata: &[RawTag]) -> Option<Hyperlink> {
    let groups = xdata_of(xdata, HYPERLINK_APP)?;
    let at = Places::of(groups);
    let text = |i: Option<usize>| i.and_then(|i| groups.get(i)).map(|t| t.value.trim().to_string()).unwrap_or_default();
    let link = Hyperlink { url: text(at.url), description: text(at.description), location: text(at.location) };
    (!link.is_empty()).then_some(link)
}

/// Put `link` in an object's extended data, or take the one there away (`None`, or one that leads
/// nowhere). Its texts are taken as given: check them with [`check_hyperlink_text`] first when they
/// come from outside. A text that reads the same as the one there stays as it is written, spaces
/// included, and other data [`HYPERLINK_APP`] has on the object, in the same run or another, stays
/// with the link; with the link taken away it goes too.
pub fn set_hyperlink_in(xdata: &mut Vec<RawTag>, link: Option<&Hyperlink>) {
    let Some(link) = link.filter(|l| !l.is_empty()) else {
        set_xdata_app(xdata, HYPERLINK_APP, None);
        return;
    };
    let tag = |code: i32, value: &str| RawTag { code, value: value.to_string() };
    // The first run is the link's.
    let starts = |t: &RawTag| t.code == 1001 && t.value.trim().eq_ignore_ascii_case(HYPERLINK_APP);
    let run = xdata.iter().position(starts).map(|app| {
        let rest = xdata.iter().skip(app + 1);
        app + 1..app + 1 + rest.take_while(|t| t.code != 1001).count()
    });
    let old = run.clone().and_then(|r| xdata.get(r)).unwrap_or_default();
    let at = Places::of(old);
    let text = |was: Option<usize>, new: &str| {
        let was = was.and_then(|i| old.get(i)).filter(|t| t.value.trim() == new);
        was.cloned().unwrap_or_else(|| tag(1000, new))
    };
    let mut texts = Vec::new();
    // A text is known by its place in the list: one that is taken away leaves an empty one, or
    // what follows it would be read in its stead.
    let location = !link.location.is_empty() || at.location.is_some();
    if location || !link.description.is_empty() || at.description.is_some() {
        texts.push(text(at.description, &link.description));
    }
    if location {
        texts.push(text(at.location, &link.location));
    }
    let mut new = vec![text(at.url, &link.url)];
    let gone = [at.url, at.description, at.location];
    for (i, t) in old.iter().enumerate().filter(|(i, _)| !gone.contains(&Some(*i))) {
        new.push(t.clone());
        if at.list == Some(i) {
            new.append(&mut texts);
        }
    }
    if !texts.is_empty() {
        new.push(tag(1002, "{"));
        new.append(&mut texts);
        new.push(tag(1002, "}"));
    }
    match run {
        Some(run) => drop(xdata.splice(run, new)),
        None => set_xdata_app(xdata, HYPERLINK_APP, Some(&new)),
    }
}

/// Longest address [`web_address`] accepts, in bytes.
pub const MAX_WEB_ADDRESS: usize = 2048;

/// A link target as a URI: 7-bit printable ASCII, other bytes percent-encoded. `None` unless
/// [`craft_pdf::safe_url`] accepts it (web links with a host, mail links with an address):
/// links to files, network shares, scripts and other apps are none. A web address written
/// without a scheme (`www.example.com/plan`) links over `https://`; any other target without one
/// (`example.com:8080/x`, `sheet2.pdf`) and other schemes (`ftp:`, `tel:`) are left out.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let url = match url.get(..4) {
        Some(start) if start.eq_ignore_ascii_case("www.") => format!("https://{url}"),
        _ => url.to_owned(),
    };
    if url.is_empty() || url.len() > MAX_WEB_ADDRESS || !craft_pdf::safe_url(&url) {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        match b {
            0x21..=0x7E => out.push(char::from(b)),
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Some(out)
}

impl Common {
    /// The object's hyperlink.
    pub fn hyperlink(&self) -> Option<Hyperlink> {
        hyperlink_in(&self.xdata)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(tags: &[(i32, &str)]) -> Vec<RawTag> {
        tags.iter().map(|(code, value)| RawTag { code: *code, value: (*value).to_string() }).collect()
    }

    fn link(url: &str, description: &str, location: &str) -> Hyperlink {
        Hyperlink { url: url.into(), description: description.into(), location: location.into() }
    }

    /// What is set is read back the same, and is data a file may hold.
    #[test]
    fn a_link_is_read_back_as_set() {
        for l in [link("u", "", ""), link("u", "d", ""), link("u", "", "p"), link("u", "d", "p"), link("", "d", "p"), link("", "", "p")] {
            let mut x = data(&[(1001, "ACME"), (1000, "u2"), (1002, "{"), (1000, "d2"), (1002, "}")]);
            let others = x.clone();
            set_hyperlink_in(&mut x, Some(&l));
            assert_eq!(hyperlink_in(&x).as_ref(), Some(&l));
            assert_eq!(super::super::check_xdata_groups(xdata_of(&x, HYPERLINK_APP).unwrap_or_default()), Ok(()));
            set_hyperlink_in(&mut x, None);
            assert_eq!(x, others, "another application's data stays");
        }
    }

    /// Changing a link keeps the groups that are no part of what is known of it.
    #[test]
    fn what_is_not_known_of_a_link_stays() {
        let flags = [(1002, "{"), (1071, "1"), (1002, "}")];
        let mut tags = vec![(1001, "pe_url"), (1000, "u"), (1002, "{"), (1000, "d"), (1000, "p"), (1000, "third")];
        tags.extend(flags);
        tags.extend([(1002, "}"), (1002, "{"), (1000, "more"), (1002, "}")]);
        let mut x = data(&tags);
        assert_eq!(hyperlink_in(&x), Some(link("u", "d", "p")));
        for l in [link("v", "e", ""), link("v", "", ""), link("w", "f", "q")] {
            set_hyperlink_in(&mut x, Some(&l));
            assert_eq!(hyperlink_in(&x).as_ref(), Some(&l));
            assert!(x.windows(3).any(|w| w == data(&flags)), "{x:?}");
            assert!(["third", "more"].iter().all(|v| x.iter().any(|t| t.value == *v)));
        }
    }

    /// Changing one text of a link leaves the others as written, spaces included, and leaves what
    /// the application has in a second run; taking the link away leaves none.
    #[test]
    fn what_is_not_changed_of_a_link_stays_as_written() {
        let second = [(1001, "Pe_Url"), (1000, "other"), (1071, "7")];
        let mut tags = vec![(1001, "PE_URL"), (1000, " u "), (1002, "{"), (1000, " Door 7 "), (1000, " p "), (1002, "}")];
        tags.extend([(1001, "ACME"), (1000, "x")]);
        tags.extend(second);
        let mut x = data(&tags);
        set_hyperlink_in(&mut x, Some(&link("v", "Door 7", "p")));
        tags[1].1 = "v";
        assert_eq!(x, data(&tags));
        set_hyperlink_in(&mut x, None);
        assert_eq!((hyperlink_in(&x), x), (None, data(&[(1001, "ACME"), (1000, "x")])));
    }

    /// Data that is no link, or a broken one, reads as what is there and never fails.
    #[test]
    fn broken_data_is_read_as_far_as_it_goes() {
        for (tags, want) in [
            (&[][..], None),
            (&[(1001, "PE_URL")], None),
            (&[(1001, "PE_URL"), (1000, " ")], None),
            (&[(1001, "PE_URL"), (1002, "}"), (1002, "}"), (1000, "u")], None),
            (&[(1001, "PE_URL"), (1000, "u"), (1002, "{"), (1002, "{"), (1000, "x")], Some(link("u", "", ""))),
            (&[(1001, "PE_URL"), (1000, "u"), (1001, "ACME"), (1002, "{"), (1000, "x")], Some(link("u", "", ""))),
        ] {
            assert_eq!(hyperlink_in(&data(tags)), want, "{tags:?}");
        }
    }
}
