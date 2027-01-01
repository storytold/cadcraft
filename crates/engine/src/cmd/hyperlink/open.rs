//! Where a link leads, and going there. A link comes with the drawing, so it is not trusted: a place
//! in the drawing is shown at once, but a page or another drawing is only named here, for the
//! window to ask about first, and nothing else is opened at all.

use std::path::{Path, PathBuf};

use cadcraft_doc::Hyperlink;
use serde_json::{Value, json};

use crate::cmd::{CommandSpec, bad, targets};
use crate::{EngineError, Result, Session};

const NAME: &str = "hyperlink.open";

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new(NAME, "Open Hyperlink...", run)
        .menu(&["Insert", "Open Hyperlink..."])
        .params(
            "{handle? (default the selection)} → {opened, kind: place | page | drawing | other, address, place?, message}: a link to a place in this drawing \
             shows that layout or view (`opened` is true). Any other link is not opened (`opened` is false): `address` is the web or mail \
             address, or the full name of the drawing, to open once you trust it; `other` is one CADCraft doesn't open, and `message` says why. \
             In the app, the menu asks before it opens a page or a drawing",
        )
        .noundo()
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// A layout or a named view of the drawing that has the link.
    Place(String),
    /// A web page or a mail address, as a URI.
    Page(String),
    /// Another drawing, by its full path, and the layout or view of it to show (may be empty).
    Drawing(PathBuf, String),
    /// Something CADCraft doesn't open: the address, and why.
    Other(String, String),
}

/// The drawing files a link opens. Not whatever the app can open: a LISP file would run.
fn is_drawing(path: &Path) -> bool {
    path.extension().is_some_and(|x| ["dwg", "dxf", "dwt"].iter().any(|d| x.eq_ignore_ascii_case(d)))
}

/// Where `link` leads, from a drawing saved at `document` whose relative links start at `base`
/// (HYPERLINKBASE; empty: the drawing's folder). No file is read.
pub fn link_target(link: &Hyperlink, document: Option<&Path>, base: &str) -> LinkTarget {
    let place = link.location.trim();
    if link.url.trim().is_empty() {
        return LinkTarget::Place(place.to_string());
    }
    // A place on a page is its fragment.
    let join = |address: &str| {
        let mail = address.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("mailto:"));
        if mail || place.is_empty() || address.contains('#') { address.to_string() } else { format!("{address}#{place}") }
    };
    let page = |address: &str| cadcraft_doc::web_address(&join(address)).map(LinkTarget::Page);
    // Whether `address` is written as a web or mail address whose whole, with its place, is
    // longer than `web_address` takes (a `www.` address gets `https://` in front first).
    let too_long_page = |address: &str| {
        let starts = |p: &str| address.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
        let added = if starts("www.") { "https://".len() } else { 0 };
        (["http://", "https://", "mailto:", "www."].iter().any(|p| starts(p))) && join(address).len() + added > cadcraft_doc::MAX_WEB_ADDRESS
    };
    let url = link.url.trim();
    if let Some(page) = page(url) {
        return page;
    }
    // Before the base is put in front: a `www.` address has no `:` and would count as relative.
    if too_long_page(url) {
        return LinkTarget::Other(join(url), "The address is too long to open.".into());
    }
    // A relative link starts at the base; the base is the drawing's own word, and no more trusted.
    let base = base.trim();
    let relative = !url.contains(':') && !url.starts_with(['/', '\\']);
    let stored = if relative && !base.is_empty() { format!("{}/{url}", base.trim_end_matches(['/', '\\'])) } else { url.to_string() };
    if let Some(page) = page(&stored) {
        return page;
    }
    if stored.len() > cadcraft_doc::MAX_WEB_ADDRESS || too_long_page(&stored) {
        // A page whose address is too long with its place is no file path either.
        let stored = if too_long_page(&stored) { join(&stored) } else { stored };
        return LinkTarget::Other(stored, "The address is too long to open.".into());
    }
    match crate::doc_path::resolve(&stored, document) {
        Ok(path) if is_drawing(&path) => LinkTarget::Drawing(path, place.to_string()),
        Ok(path) => {
            LinkTarget::Other(path.to_string_lossy().into_owned(), "CADCraft opens links to drawings, web pages and mail addresses only.".into())
        }
        Err(crate::doc_path::Refused::Invalid) if document.is_none() => {
            LinkTarget::Other(stored, "The drawing isn't saved, so the link has no folder to start from.".into())
        }
        Err(why) => LinkTarget::Other(stored, format!("The link isn't opened: {why}.")),
    }
}

/// Where the link of the objects `hs` leads: they must have one link between them.
pub fn link_target_of(s: &Session, hs: &[cadcraft_doc::Handle]) -> Result<LinkTarget> {
    let d = s.doc()?;
    let mut links: Vec<Hyperlink> = Vec::new();
    for h in hs {
        let e = d.entity(*h).ok_or(cadcraft_doc::DocError::NoEntity(*h))?;
        if let Some(l) = e.common.hyperlink()
            && !links.iter().any(|x| (&x.url, &x.location) == (&l.url, &l.location))
        {
            links.push(l);
        }
        if links.len() > 1 {
            return Err(EngineError::Other("The objects have different hyperlinks. Select one of them.".into()));
        }
    }
    let link = links.first().ok_or_else(|| EngineError::Other("Select an object that has a hyperlink.".into()))?;
    let document = s.state()?.path.clone();
    Ok(link_target(link, document.as_deref().map(Path::new), &d.header.str("HYPERLINKBASE", "")))
}

/// Show the layout or, when there is none of that name, the named view `place` of the drawing.
pub fn go_to_place(s: &mut Session, place: &str) -> Result<()> {
    let d = s.doc()?;
    let layout = if place.eq_ignore_ascii_case("Model") { Some("Model".to_string()) } else { d.layout(place).map(|l| l.name.clone()) };
    let view = d.views.iter().any(|v| v.name.eq_ignore_ascii_case(place));
    let (id, params) = match layout {
        Some(name) => ("layout.set", json!({ "name": name })),
        None if view => ("view", json!({ "option": "restore", "name": place })),
        None => return Err(EngineError::Other(format!("This drawing has no layout or view named \"{place}\"."))),
    };
    // As its own command: a view can put layers back too, which is an undo step.
    s.execute(id, &params).map(|_| ())
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    if hs.is_empty() {
        return Err(bad(NAME, "no object: give `handle` or select one"));
    }
    Ok(match link_target_of(s, &hs)? {
        LinkTarget::Place(place) => {
            go_to_place(s, &place)?;
            json!({ "opened": true, "kind": "place", "address": format!("#{place}"), "message": format!("{place} shown.") })
        }
        LinkTarget::Page(address) => {
            json!({ "opened": false, "kind": "page", "message": format!("The link leads to {address}. It was not opened."), "address": address })
        }
        LinkTarget::Drawing(path, place) => {
            let address = path.to_string_lossy();
            json!({ "opened": false, "kind": "drawing", "address": address, "place": place, "message": format!("The link leads to {address}. It was not opened.") })
        }
        LinkTarget::Other(address, why) => json!({ "opened": false, "kind": "other", "address": address, "message": why }),
    })
}
