//! HYPERLINK: give objects a link to a page, a file or a place in the drawing, change it, take it
//! away, or list the links there are. `properties.set` changes links the same way ([`LinkEdit`]).

mod open;

pub use open::{LinkTarget, go_to_place, link_target, link_target_of};

use cadcraft_doc::{Drawing, Handle, Hyperlink, MAX_XDATA_GROUPS, RawTag, check_hyperlink_text, hyperlink_in, set_hyperlink_in};
use serde_json::{Value, json};

use super::machines::{SelOutcome, SelectPhase};
use super::props::LeftOut;
use super::{CommandSpec, bad, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const NAME: &str = "hyperlink";

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new(NAME, "Hyperlink", run)
            .menu(&["Insert", "Hyperlink"])
            .alias(&["-hyperlink"])
            .key("Cmd+K")
            .params(
                "{handles? (default the selection), url?: the address of a page or a file, or \"#\" and a place in this drawing (a layout or a named view), \
                 location?: the place in the target, description?: the text shown for the link, remove?: true} → {changed, ignored, locked, message?}: \
                 what is not given stays as it is, null or \"\" clears it, and an object without a link takes only a call that gives an address or a place \
                 (`ignored` counts the objects that stay as they are). \
                 With none of these, → {count, links: [{handle, url, description, location}]}: the links of the objects, or, with nothing selected, \
                 of every object in the current space",
            )
            .interactive(|_| Ok(Box::<LinkM>::default()))
            .report_only_if(only_lists),
        open::spec(),
    ]
}

/// Whether the call `p` changes no link: it lists those there are.
fn only_lists(p: &Value) -> bool {
    LinkEdit::from_keys(p).is_ok_and(|edit| edit.is_empty()) && !matches!(p.get("remove"), Some(Value::Bool(true)))
}

/// A new address of a link.
#[derive(Clone, Debug, PartialEq)]
enum Address {
    /// A page or a file.
    Url(String),
    /// A place in the drawing itself: a layout or a named view.
    Here(String),
    /// None: the link goes, unless the same edit gives it a place in the drawing.
    None,
}

/// What to change of a link; what is `None` stays as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct LinkEdit {
    address: Option<Address>,
    location: Option<String>,
    description: Option<String>,
    /// `location` is for the links to a page or a file only: one to a place in the drawing is
    /// nothing but its place, and keeps it.
    location_away: bool,
}

/// What a [`LinkEdit`] did to an object.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Took {
    /// There is no link, before or after.
    Nothing,
    /// The link is the one it was.
    Same,
    Changed,
}

/// `text` without the spaces around it. A line break or another control character is none: it is
/// left for the check to refuse.
fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() && !c.is_control())
}

/// `text` without the spaces around it, checked.
fn checked(text: &str) -> std::result::Result<String, String> {
    let text = trimmed(text);
    check_hyperlink_text(text).map_err(|e| e.to_string())?;
    Ok(text.to_string())
}

impl Address {
    fn parse(text: &str) -> std::result::Result<Address, String> {
        // The # is no part of the text that is stored.
        if let Some(place) = trimmed(text).strip_prefix('#') {
            let place = checked(place)?;
            return if place.is_empty() {
                Err("a place in this drawing is a # and the name of a layout or a view".into())
            } else {
                Ok(Address::Here(place))
            };
        }
        let text = checked(text)?;
        Ok(if text.is_empty() { Address::None } else { Address::Url(text) })
    }
}

impl LinkEdit {
    const REMOVE: LinkEdit = LinkEdit { address: Some(Address::None), location: None, description: None, location_away: false };

    /// The keys `url`, `location` and `description` of `p`.
    fn from_keys(p: &Value) -> std::result::Result<LinkEdit, String> {
        let text = |key: &str| match p.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(String::new())),
            Some(Value::String(t)) => Ok(Some(t.clone())),
            Some(_) => Err(format!("`{key}` must be a text or null")),
        };
        let stored = |key: &str| text(key)?.map(|t| checked(&t)).transpose();
        let address = text("url")?.map(|t| Address::parse(&t)).transpose()?;
        let mut edit = LinkEdit { address, location: stored("location")?, description: stored("description")?, location_away: false };
        // The address is the place: an empty `location` beside it doesn't take it away again.
        if matches!(edit.address, Some(Address::Here(_))) && edit.location.take().is_some_and(|l| !l.is_empty()) {
            return Err("give a place in this drawing once: after the # of `url`, or as `location`".into());
        }
        Ok(edit)
    }

    /// The `hyperlink` of `properties.set`: an address, "" to take the link away, or the keys of
    /// the HYPERLINK command.
    pub(super) fn from_json(v: &Value) -> std::result::Result<LinkEdit, String> {
        match v {
            Value::String(t) => Ok(LinkEdit { address: Some(Address::parse(t)?), ..Default::default() }),
            Value::Object(o) => {
                if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "url" | "location" | "description")) {
                    return Err(format!("`hyperlink` has no `{k}`: it takes url, location and description"));
                }
                Self::from_keys(v)
            }
            _ => Err("`hyperlink` must be an address or {url?, location?, description?}".into()),
        }
    }

    fn is_empty(&self) -> bool {
        *self == LinkEdit::default()
    }

    /// The link an object with the link `old` has after the change.
    fn after(&self, old: Option<Hyperlink>) -> Option<Hyperlink> {
        let mut link = old.unwrap_or_default();
        match &self.address {
            None => {}
            Some(Address::Url(url)) => {
                if link.url.is_empty() {
                    // The place was one in this drawing.
                    link.location.clear();
                }
                link.url.clone_from(url);
            }
            Some(Address::Here(place)) => (link.url, link.location) = (String::new(), place.clone()),
            Some(Address::None) => (link.url, link.location) = Default::default(),
        }
        if let Some(l) = self.location.as_ref().filter(|_| !(self.location_away && link.url.is_empty())) {
            link.location.clone_from(l);
        }
        if let Some(t) = &self.description {
            link.description.clone_from(t);
        }
        (!link.is_empty()).then_some(link)
    }

    /// Change the link in an object's extended data. More data than a file holds for an object is
    /// refused.
    pub(super) fn apply(&self, xdata: &mut Vec<RawTag>) -> std::result::Result<Took, String> {
        let old = hyperlink_in(xdata);
        let new = self.after(old.clone());
        if new == old {
            return Ok(if old.is_some() { Took::Same } else { Took::Nothing });
        }
        let before = xdata.len();
        set_hyperlink_in(xdata, new.as_ref());
        if xdata.len() > before && xdata.len() > MAX_XDATA_GROUPS {
            return Err(format!("the object's extended data would exceed {MAX_XDATA_GROUPS} groups"));
        }
        Ok(Took::Changed)
    }
}

/// A link as JSON.
pub(super) fn link_json(link: &Hyperlink) -> Value {
    json!({ "url": link.url, "description": link.description, "location": link.location })
}

/// Change the links of `hs`; those that can't be edited or would stay the same are counted.
fn apply(s: &mut Session, hs: Vec<Handle>, edit: &LinkEdit) -> Result<Value> {
    let (free, left_out) = LeftOut::split(s, hs)?;
    let d = s.doc()?;
    let mut edits = Vec::new();
    for h in &free {
        let Some(e) = d.entity(*h) else { continue };
        let mut xdata = e.common.xdata.clone();
        edit.apply(&mut xdata).map_err(|m| bad(NAME, format!("{}: {m}", h.hex())))?;
        if xdata != e.common.xdata {
            edits.push((*h, xdata));
        }
    }
    let changed = edits.len();
    if changed > 0 {
        let d = s.doc_mut()?;
        for (h, xdata) in edits {
            d.modify_entity(h, |e| e.common.xdata = xdata)?;
        }
    }
    let mut r = json!({ "changed": changed, "ignored": free.len() - changed });
    left_out.add_to(&mut r, changed);
    Ok(r)
}

/// The links of `hs`, or of every object in the current space.
fn list(s: &Session, hs: &[Handle], all: bool) -> Result<Value> {
    let d = s.doc()?;
    let mut links = Vec::new();
    let mut add = |h: Handle, link: Option<Hyperlink>| {
        if let Some(link) = link {
            let mut v = link_json(&link);
            v["handle"] = json!(h.hex());
            links.push(v);
        }
    };
    if all {
        d.space(&s.space()).into_iter().flat_map(|st| st.iter()).for_each(|e| add(e.handle, e.common.hyperlink()));
    } else {
        for h in hs {
            add(*h, d.entity(*h).ok_or(cadcraft_doc::DocError::NoEntity(*h))?.common.hyperlink());
        }
    }
    Ok(json!({ "count": links.len(), "links": links }))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let mut edit = LinkEdit::from_keys(p).map_err(|m| bad(NAME, m))?;
    match p.get("remove") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) if edit.is_empty() => edit = LinkEdit::REMOVE,
        Some(Value::Bool(true)) => return Err(bad(NAME, "`remove` takes the link away: give no `url`, `location` or `description` with it")),
        Some(_) => return Err(bad(NAME, "`remove` must be true or false")),
    }
    if edit.is_empty() {
        let named = ["handles", "handle"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
        return list(s, &hs, hs.is_empty() && !named);
    }
    if hs.is_empty() {
        return Err(bad(NAME, "no objects: give `handles` or select some"));
    }
    apply(s, hs, &edit)
}

// ---------------- at the command line ----------------

/// What the objects have of one text of their links.
#[derive(Clone, Debug, Default, PartialEq)]
enum Shared {
    /// None has it.
    #[default]
    Unset,
    All(String),
    Varies,
}

impl Shared {
    fn of(texts: impl Iterator<Item = String>) -> Shared {
        let mut texts = texts.peekable();
        let Some(first) = texts.peek().cloned() else { return Shared::Unset };
        match texts.all(|t| t == first) {
            false => Shared::Varies,
            true if first.is_empty() => Shared::Unset,
            true => Shared::All(first),
        }
    }

    /// The answer Enter gives: what is there.
    fn or(&self, none: &str) -> String {
        match self {
            Shared::Unset => none.to_string(),
            Shared::All(t) => t.clone(),
            Shared::Varies => crate::properties::VARIES.to_string(),
        }
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Select,
    Address,
    Place,
    Text,
}

/// Select objects, then the address, the place in the target and the text shown for the link; Enter
/// keeps what is there.
#[derive(Default)]
struct LinkM {
    sel: SelectPhase,
    stage: Stage,
    hs: Vec<Handle>,
    linked: bool,
    address: Shared,
    location: Shared,
    description: Shared,
    edit: LinkEdit,
}

impl LinkM {
    /// The objects are chosen: ask for the address, unless none can be edited.
    fn chosen(&mut self, s: &mut Session, hs: Vec<Handle>) -> Result<Step> {
        let (free, left_out) = LeftOut::split(s, hs)?;
        if let Some(note) = left_out.note(free.len()) {
            s.echo(note);
        }
        if free.is_empty() {
            return Ok(Step::Done);
        }
        self.hs = free;
        let links = self.links(s)?;
        self.linked = links.iter().any(Option::is_some);
        self.address = Shared::of(links.iter().map(|l| l.as_ref().map(Hyperlink::address).unwrap_or_default()));
        self.stage = Stage::Address;
        Ok(Step::Continue)
    }

    /// The objects that are still there: some may have been erased since they were chosen.
    fn live(&self, d: &Drawing) -> Vec<Handle> {
        self.hs.iter().copied().filter(|h| d.entity(*h).is_some()).collect()
    }

    /// The links the objects have with what was answered so far. Those erased are passed over.
    fn links(&self, s: &Session) -> Result<Vec<Option<Hyperlink>>> {
        let d: &Drawing = s.doc()?;
        Ok(self.hs.iter().filter_map(|h| d.entity(*h)).map(|e| self.edit.after(e.common.hyperlink())).collect())
    }

    /// Take `edit` as what was answered so far, unless an object has no room for it: that is
    /// refused here, where another answer can be given.
    fn take(&mut self, s: &mut Session, edit: LinkEdit) -> Result<bool> {
        let d = s.doc()?;
        // Those locked meanwhile are left out in the end, so they need no room.
        let (free, _) = LeftOut::split(s, self.live(d))?;
        let full = free.iter().filter_map(|h| d.entity(*h)).find_map(|e| {
            let why = edit.apply(&mut e.common.xdata.clone()).err()?;
            Some(format!("{}: {why}", e.handle.hex()))
        });
        if let Some(why) = full {
            s.refuse(why);
            return Ok(false);
        }
        self.edit = edit;
        Ok(true)
    }

    /// The address is answered: what Enter keeps at the next prompts, and which one is next.
    fn addressed(&mut self, s: &Session) -> Result<()> {
        let links = self.links(s)?;
        // The place in the drawing itself is a part of the address: only a page or a file has
        // places of its own to ask for.
        let away = || links.iter().flatten().filter(|l| !l.url.is_empty());
        self.location = Shared::of(away().map(|l| l.location.clone()));
        self.description = Shared::of(links.iter().flatten().map(|l| l.description.clone()));
        self.stage = if away().next().is_some() { Stage::Place } else { Stage::Text };
        Ok(())
    }

    fn finish(&self, s: &mut Session, edit: &LinkEdit) -> Result<Step> {
        let r = apply(s, self.live(s.doc()?), edit)?;
        // Those left out when they were chosen were told of then: these were locked since.
        if let Some(note) = r["message"].as_str() {
            s.echo(note);
        }
        s.echo(match (r["changed"].as_u64().unwrap_or(0), edit == &LinkEdit::REMOVE) {
            (0, _) => "No hyperlinks changed.".to_string(),
            (1, false) => "1 hyperlink set.".to_string(),
            (n, false) => format!("{n} hyperlinks set."),
            (1, true) => "1 hyperlink removed.".to_string(),
            (n, true) => format!("{n} hyperlinks removed."),
        });
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }

    /// One answer to the prompt of the stage: `None` is Enter.
    fn answer(&mut self, s: &mut Session, text: Option<&str>) -> Result<Step> {
        // A period clears a text, as an empty answer keeps it.
        let clears = |t: &str| if trimmed(t) == "." { String::new() } else { t.to_string() };
        match self.stage {
            Stage::Select => {}
            Stage::Address => {
                match text.map(Address::parse) {
                    None if !self.linked => return self.finish(s, &LinkEdit::default()),
                    None | Some(Ok(Address::None)) => {}
                    Some(Ok(a)) => {
                        if !self.take(s, LinkEdit { address: Some(a), ..Default::default() })? {
                            return Ok(Step::Continue);
                        }
                    }
                    Some(Err(m)) => {
                        s.refuse(m);
                        return Ok(Step::Continue);
                    }
                }
                self.addressed(s)?;
            }
            Stage::Place | Stage::Text => {
                let new = match text.map(|t| checked(&clears(t))).transpose() {
                    Ok(new) => new,
                    Err(m) => {
                        s.refuse(m);
                        return Ok(Step::Continue);
                    }
                };
                if matches!(self.stage, Stage::Text) {
                    self.edit.description = new;
                    return self.finish(s, &self.edit);
                }
                if self.take(s, LinkEdit { location: new, location_away: true, ..self.edit.clone() })? {
                    self.stage = Stage::Text;
                }
            }
        }
        Ok(Step::Continue)
    }
}

impl Interactive for LinkM {
    fn holds_object(&self) -> bool {
        !matches!(self.stage, Stage::Select) || !self.sel.picked.is_empty()
    }
    fn holds_point(&self) -> bool {
        self.holds_object()
    }
    fn name(&self) -> &'static str {
        "HYPERLINK"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done { self.chosen(s, self.sel.picked.clone()) } else { Ok(Step::Continue) }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            Stage::Select => self.sel.prompt(),
            Stage::Address => {
                let p = Prompt::new("Enter link address (#name for a layout or view)", Accept::TEXT);
                let p = if self.linked { p.kw(&["Remove"]).whole_line() } else { p };
                if self.address == Shared::Unset { p } else { p.default(self.address.or("")) }
            }
            Stage::Place => Prompt::new("Enter place in the target (. for none)", Accept::TEXT).default(self.location.or("none")),
            Stage::Text => Prompt::new("Enter text to show for the link (. for none)", Accept::TEXT).default(self.description.or("none")),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(self.stage, Stage::Select) {
            return Ok(match self.sel.feed(s, &i)? {
                SelOutcome::More => Step::Continue,
                SelOutcome::Empty => Step::Done,
                SelOutcome::Done(hs) => return self.chosen(s, hs),
            });
        }
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Keyword(k) if k == "Remove" => self.finish(s, &LinkEdit::REMOVE),
            Input::Enter => self.answer(s, None),
            Input::Keyword(t) | Input::Text(t) => self.answer(s, Some(&t)),
            _ => Ok(Step::Continue),
        }
    }
}
