use std::sync::Arc;

use cadcraft_doc::{Block, EntityKind, Handle};
use cadcraft_geom::Vec2;
use serde_json::json;

use super::super::{Accept, AttAsk, Input, InsStage, InsertM, Interactive, Prompt, Step, attribs, nonzero};
use super::{
    Look, Placement, Result, STARTER, Sample, Session, Trouble, Unit, area_field, bad, check_placement_tags, decoded, definition, local_block,
    outline_in, place, preview_area, starter,
};

#[derive(Default)]
enum Ask {
    #[default]
    Block,
    Height,
    Field,
    Unit,
    UnitAfterAttributes,
    Outline,
    Insert,
}

#[derive(Default)]
pub(super) struct RoomTagM {
    ask: Ask,
    block: Option<Arc<Block>>,
    /// The table key `block` was chosen by: the block's own name can be spelt unlike it.
    key: String,
    /// The block `block` takes its attribute defaults from, as it was when chosen.
    parent: Option<Arc<Block>>,
    draft: bool,
    field: String,
    unit: Option<Unit>,
    outline: Option<Handle>,
    insert: InsertM,
}

fn block_default(s: &Session) -> String {
    if let Ok(d) = s.doc() {
        let local = |key: &str, b: &Block| local_block(b) && definition(d, key).is_some_and(|defs| local_block(defs));
        if let Some((key, _)) = crate::cmd::blocks::block_entry(d, &s.room_label_defaults.block).filter(|(key, b)| local(key, b)) {
            return key.clone();
        }
        if let Some((key, _)) =
            d.blocks.iter().find(|(key, b)| !b.anonymous && local(key, b) && attribs::attdefs(b).iter().any(|a| a.tag.eq_ignore_ascii_case("AREA")))
        {
            return key.clone();
        }
    }
    STARTER.into()
}

/// The attributes asked for a label of `b`: all but `field`, which takes the area, none asked twice.
fn asked(b: &Block, field: &str) -> Vec<AttAsk> {
    AttAsk::of(b).into_iter().filter(|a| !a.tag.eq_ignore_ascii_case(field)).map(|a| AttAsk { verify: false, ..a }).collect()
}

fn height_default(s: &Session) -> f64 {
    s.try_doc().map_or(0.2, |d| d.header.f64("TEXTSIZE", 0.2))
}

fn answer(input: Input, default: impl FnOnce() -> String) -> Option<String> {
    match input {
        Input::Enter => Some(default()),
        Input::Text(text) | Input::Keyword(text) => Some(text.trim().to_string()),
        _ => None,
    }
}

impl RoomTagM {
    fn design<'a>(&'a self, s: &'a Session) -> Result<(&'a Block, Look)> {
        let b = self.block.as_deref().ok_or_else(|| bad("roomtag", "choose a room label block"))?;
        let d = s.doc()?;
        let defs = if self.draft { b } else { definition(d, &self.key).map_or(b, Arc::as_ref) };
        Ok((defs, Look::of_block(d, b, defs)))
    }

    fn remembered<'a>(&self, s: &'a Session) -> Option<&'a super::BlockDefaults> {
        self.block.as_ref().and_then(|_| s.room_label_defaults.by_block.get(&self.key))
    }

    fn field_default(&self, s: &Session) -> String {
        self.remembered(s)
            .map(|r| r.field.clone())
            .unwrap_or_else(|| self.design(s).ok().and_then(|(_, look)| look.default("AREA").map(|_| "AREA".into())).unwrap_or_default())
    }

    fn choose_field(&mut self, s: &Session, name: Option<&str>) -> Result<()> {
        let (defs, look) = self.design(s)?;
        let b = self.block.as_ref().ok_or_else(|| bad("roomtag", "choose a room label block"))?;
        let field = area_field(&look, b, defs, name).map_err(|e| bad("roomtag", e))?;
        let reading = preview_area(s.doc()?, b, &look, &field, None, 0.0, |_| false);
        self.field = field;
        self.ask = if matches!(reading, Err(Trouble::BothUnits)) { Ask::Unit } else { Ask::Outline };
        Ok(())
    }

    fn choose_block(&mut self, s: &mut Session, key: String, b: Arc<Block>) -> Result<()> {
        let d = s.doc()?;
        let defs = if self.draft { b.as_ref() } else { definition(d, &key).map_or(b.as_ref(), Arc::as_ref) };
        if !local_block(&b) || !local_block(defs) {
            return Err(bad("roomtag", Trouble::ExternalBlock.text()));
        }
        check_placement_tags(&b, defs).map_err(|why| bad("roomtag", why))?;
        let look = Look::of_block(d, &b, defs);
        let fields: Vec<&str> =
            look.fields.iter().map(|(tag, ..)| tag.as_str()).filter(|tag| area_field(&look, &b, defs, Some(tag)).is_ok()).collect();
        if fields.is_empty() {
            if look.fields.iter().any(|(_, _, sample)| matches!(Sample::new(sample), Err(Trouble::UnsupportedUnit))) {
                return Err(bad("roomtag", Trouble::UnsupportedUnit.text()));
            }
            return Err(bad("roomtag", format!("block \"{}\" has no attribute usable to show the area", b.name)));
        }
        // The next prompt asks which attribute takes the area; one with an unusable default says why when chosen.
        let hint = format!("Enter the attribute that takes the area ({}).", fields.join(", "));
        self.parent = definition(d, &key).cloned();
        self.block = Some(b);
        self.key = key;
        self.ask = Ask::Field;
        if self.choose_field(s, None).is_err() {
            s.echo(hint);
        }
        Ok(())
    }

    fn start_insertion(&mut self, s: &mut Session, h: Handle) -> Result<()> {
        let room = outline_in(s, h)?;
        let b = self.block.as_ref().ok_or_else(|| bad("roomtag", "choose a room label block"))?;
        let (_, look) = self.design(s)?;
        // The reference takes the attributes of the block it draws; the reading takes the defaults of the one it came from.
        let prompts = asked(b, &self.field);
        let scale = s.room_label_defaults.scale.unwrap_or(Vec2::new(1.0, 1.0));
        let d = s.doc()?;
        let area = room.area().abs();
        match preview_area(d, b, &look, &self.field, self.unit, area, |_| false) {
            Ok(reading) => {
                let text = decoded(&reading.text);
                let text_units = super::units_in(&text);
                if text_units.len() != 1 || reading.unit.is_none_or(|u| !text_units.contains(&u)) {
                    s.echo(format!("{} will read: {text} ({})", self.field, reading.unit_label()));
                } else {
                    s.echo(format!("{} will read: {text}", self.field));
                }
            }
            Err(Trouble::NoUnits | Trouble::UnsupportedUnit)
                // Test whether a valid reading is possible after the editable answers and any later unit choice.
                if preview_area(d, b, &look, &self.field, self.unit.or(Some(Unit::M2)), area, |tag| {
                    prompts.iter().any(|a| a.tag.eq_ignore_ascii_case(tag))
                })
                .is_ok() =>
            {
                s.echo("The area unit will be checked after entering attributes.");
            }
            Err(t) => return Err(bad("roomtag", t.text())),
        }
        self.outline = Some(h);
        self.insert = InsertM {
            stage: InsStage::Point,
            name: (!self.draft).then(|| self.key.clone()),
            collect_only: true,
            scale: Some(scale),
            rotation: Some(0.0),
            attdefs: prompts,
            ..Default::default()
        };
        self.ask = Ask::Insert;
        Ok(())
    }

    fn finish_insertion(&mut self, s: &mut Session) -> Result<Step> {
        let b = self.block.as_ref().ok_or_else(|| bad("roomtag", "choose a room label block"))?;
        // The answers belong to the block they were asked for: one changed since (a JSON call while
        // ROOMTAG asks) would drop them or give them to other attributes, a change to it or to the
        // block it takes its defaults from (the area's sample, a constant or Preset text) can change
        // the unit they show the area in, and a draft would replace a block made since.
        let d = s.doc()?;
        let now = d.block(&self.key);
        let changed = if self.draft {
            now.is_some()
        } else {
            let same = |now: Option<&Arc<Block>>, then: Option<&Arc<Block>>| now.zip(then).is_some_and(|(now, then)| Arc::ptr_eq(now, then));
            !same(now, Some(b)) || !same(definition(d, &self.key), self.parent.as_ref())
        };
        if changed {
            s.echo(format!("Block \"{}\" changed while its attribute values were entered; no room label was placed.", b.name));
            return Ok(Step::Cancel);
        }
        let scale = self.insert.scale.unwrap_or(Vec2::new(1.0, 1.0));
        let p = json!({
            "block": self.key,
            "outline": self.outline.map(Handle::hex),
            "at": self.insert.at.map(|a| [a.x, a.y]),
            "attribs": self.insert.attdefs.iter().filter_map(|a| a.value.as_ref().map(|v| (a.tag.clone(), json!(v)))).collect::<serde_json::Map<_, _>>(),
            "areaTag": self.field,
            "unit": self.unit.map(Unit::label),
            "scale": [scale.x, scale.y],
            "rotation": self.insert.rotation.unwrap_or(0.0).to_degrees()
        });
        match place(s, &p, self.draft.then_some(b.as_ref()), true) {
            Ok(Placement::Placed(_)) => Ok(Step::Done),
            Ok(Placement::ChooseUnit) => {
                s.echo(format!("{}: choose m² or ft² to place it.", super::Trouble::BothUnits.text()));
                self.ask = Ask::UnitAfterAttributes;
                Ok(Step::Continue)
            }
            Err(e) => {
                self.ask = Ask::Insert;
                self.insert.stage = InsStage::Point;
                self.insert.at = None;
                for a in &mut self.insert.attdefs {
                    a.value = None;
                }
                self.insert.asked = 0;
                Err(e)
            }
        }
    }
}

impl Interactive for RoomTagM {
    fn name(&self) -> &'static str {
        "ROOMTAG"
    }

    fn prompt(&self, s: &Session) -> Prompt {
        match self.ask {
            Ask::Block => Prompt::new("Choose a room label block", Accept::TEXT).kw(&["Starter"]).takes_block().default(block_default(s)),
            Ask::Height => Prompt::new("Specify text height", Accept::NUMBER).default(height_default(s).to_string()),
            Ask::Field => {
                let p = Prompt::new("Enter the area attribute tag", Accept::TEXT);
                let default = self.field_default(s);
                if default.is_empty() { p } else { p.default(default) }
            }
            Ask::Unit | Ask::UnitAfterAttributes => {
                let p = Prompt::new("Choose the area unit", Accept::TEXT).kw(&["m²", "ft²"]);
                if let Some(unit) = self.remembered(s).and_then(|r| r.unit) { p.default(unit.label()) } else { p }
            }
            Ask::Outline => Prompt::new("Select a closed room outline", Accept { text: true, ..Accept::POINT }),
            Ask::Insert if self.insert.stage == InsStage::Point => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Scale", "Rotate"]),
            Ask::Insert => self.insert.prompt(s),
        }
    }

    fn preview(&self, s: &Session, cursor: Vec2) -> Vec<EntityKind> {
        if !matches!(self.ask, Ask::Insert) {
            return Vec::new();
        }
        match self.block.as_deref() {
            // A draft is made only when the label is placed: its objects are drawn where the reference puts them.
            Some(draft) if self.draft => {
                // The draft is made for this drawing: it has no units to convert.
                let m = self.insert.reference_at(draft, cursor, 1.0).transform(draft.base.xy());
                // As for a block in the drawing, the reference draws the attributes, not their definitions.
                let shown = draft.entities.iter().filter(|e| !matches!(e.kind, EntityKind::AttDef(_)));
                shown
                    .map(|e| {
                        let mut k = e.kind.clone();
                        k.transform(&m);
                        k
                    })
                    .collect()
            }
            // The reference names the entry chosen: the block's own name can be another block's key.
            _ => {
                let mut shown = self.insert.preview(s, cursor);
                for k in &mut shown {
                    if let EntityKind::Insert(i) = k {
                        i.block.clone_from(&self.key);
                    }
                }
                shown
            }
        }
    }

    fn input(&mut self, s: &mut Session, input: Input) -> Result<Step> {
        match self.ask {
            Ask::Block => {
                let Some(name) = answer(input, || block_default(s)) else { return Ok(Step::Continue) };
                if let Some((key, b)) = crate::cmd::blocks::block_entry(s.doc()?, &name).map(|(k, b)| (k.clone(), b.clone())) {
                    self.choose_block(s, key, b)?;
                } else if name.eq_ignore_ascii_case(STARTER) {
                    self.ask = Ask::Height;
                } else {
                    return Err(bad("roomtag", format!("block \"{name}\" not found")));
                }
            }
            Ask::Height => {
                let Some(h) = answer(input, || height_default(s).to_string()) else { return Ok(Step::Continue) };
                let height = nonzero(&h, "Specify a positive text height.")?;
                if !height.is_finite() || height <= 0.0 {
                    return Err(bad("roomtag", "Specify a positive text height."));
                }
                self.draft = true;
                let b = starter(s, height);
                self.choose_block(s, b.name.clone(), Arc::new(b))?;
            }
            Ask::Field => {
                let Some(name) = answer(input, || self.field_default(s)) else { return Ok(Step::Continue) };
                self.choose_field(s, Some(&name))?;
            }
            Ask::Unit | Ask::UnitAfterAttributes => {
                let Some(unit) = answer(input, || self.remembered(s).and_then(|r| r.unit).map_or("", Unit::label).into()) else {
                    return Ok(Step::Continue);
                };
                let Some(chosen) = super::whole_unit(&unit) else {
                    // A script or routine would go on answering with its next lines, commands included.
                    if !s.person_input() {
                        s.echo(format!("No room label placed: \"{unit}\" is not m² or ft²; answer the unit question with m² or ft²."));
                        return Ok(Step::Cancel);
                    }
                    return Err(bad("roomtag", "Choose m² or ft²."));
                };
                self.unit = Some(chosen);
                if matches!(self.ask, Ask::UnitAfterAttributes) {
                    return self.finish_insertion(s);
                }
                self.ask = Ask::Outline;
            }
            Ask::Outline => {
                let h = match input {
                    Input::Pick(handles) => handles.first().copied(),
                    Input::Point(p) => s.pick_object(&s.space(), p, crate::cmd::curves::pick_aperture(s))?,
                    Input::Text(text) => Handle::parse_hex(text.trim()),
                    _ => None,
                };
                self.start_insertion(s, h.ok_or_else(|| bad("roomtag", "Pick a closed room outline or enter its handle."))?)?;
            }
            Ask::Insert => {
                if self.insert.input(s, input)? == Step::Done {
                    return self.finish_insertion(s);
                }
            }
        }
        Ok(Step::Continue)
    }
}
