//! IMAGEADJUST: the brightness, contrast and fade of attached images. The command runs the same
//! whether its values are typed or set in the Adjust Image window: the window reads and writes
//! the running command ([`ImageAdjust`]), the canvas shows its values before they are kept, and
//! the drawing changes once, when the command ends.

use cadcraft_doc::{EntityKind, Handle, Image};
use serde_json::{Value, json};

use super::super::machines::{SelOutcome, SelectPhase};
use super::super::props::LeftOut;
use super::super::{CommandSpec, bad, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const ID: &str = "imageadjust";

/// A brightness, contrast and fade, each 0..=100; `None` where there is no one value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageSettings {
    pub brightness: Option<u8>,
    pub contrast: Option<u8>,
    pub fade: Option<u8>,
}

impl ImageSettings {
    /// What an image has when it is attached.
    pub const DEFAULT: ImageSettings = ImageSettings { brightness: Some(50), contrast: Some(50), fade: Some(0) };

    fn of(i: &Image) -> Self {
        ImageSettings { brightness: Some(i.brightness.min(100)), contrast: Some(i.contrast.min(100)), fade: Some(i.fade.min(100)) }
    }
    /// These values, with those of `under` where there are none.
    pub fn over(self, under: Self) -> Self {
        ImageSettings { brightness: self.brightness.or(under.brightness), contrast: self.contrast.or(under.contrast), fade: self.fade.or(under.fade) }
    }
    /// The values that are the same in both.
    fn shared(self, o: Self) -> Self {
        let same = |a: Option<u8>, b| a.filter(|_| a == b);
        ImageSettings { brightness: same(self.brightness, o.brightness), contrast: same(self.contrast, o.contrast), fade: same(self.fade, o.fade) }
    }
    /// What the images `hs` have in common; nothing when none of them is left.
    pub(crate) fn common(s: &Session, hs: &[Handle]) -> Option<Self> {
        hs.iter().filter_map(|h| image(s, *h)).map(Self::of).reduce(Self::shared)
    }
    fn write(self, i: &mut Image) {
        for (new, to) in [(self.brightness, &mut i.brightness), (self.contrast, &mut i.contrast), (self.fade, &mut i.fade)] {
            if let Some(v) = new {
                *to = v.min(100);
            }
        }
    }
    fn json(self) -> Value {
        json!({ "brightness": self.brightness, "contrast": self.contrast, "fade": self.fade })
    }
}

/// The running IMAGEADJUST: what the Adjust Image window and the canvas show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageAdjust {
    /// The images it changes; empty while it asks for them.
    pub images: Vec<Handle>,
    /// What those images have in common in the drawing now ([`Session::image_adjust`] looks it up).
    pub shared: ImageSettings,
    /// What has been set so far; the images keep their own where there is no value.
    pub set: ImageSettings,
}

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new(ID, "Adjust...", run)
        .menu(&["Modify", "Object", "Image", "Adjust..."])
        .alias(&["iad", "-imageadjust"])
        .params(
            "{handles? (default: the selection), brightness?: 0-100 (50: the picture's own), contrast?: 0-100 (50: the picture's own), \
             fade?: 0-100 (100: only the background shows), reset?: true (50, 50 and 0 for those not given)} (no value: report) → {changed, \
             images: [{handle, name, brightness, contrast, fade}]}",
        )
        .interactive(|_| Ok(Box::new(ImageAdjustM::default())))
}

/// The value of an image setting: a whole number from 0 to 100, or one that rounds to it.
pub(crate) fn percent(v: &Value) -> Option<u8> {
    v.as_f64().filter(|x| (0.0..=100.0).contains(x)).map(|x| x.round() as u8)
}

fn setting(p: &Value, key: &str) -> Result<Option<u8>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => percent(v).map(Some).ok_or_else(|| bad(ID, format!("`{key}` is a number from 0 to 100"))),
    }
}

fn image(s: &Session, h: Handle) -> Option<&Image> {
    match &s.try_doc()?.entity(h)?.kind {
        EntityKind::Image(i) => Some(i),
        _ => None,
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let mut set = ImageSettings { brightness: setting(p, "brightness")?, contrast: setting(p, "contrast")?, fade: setting(p, "fade")? };
    match p.get("reset") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => set = set.over(ImageSettings::DEFAULT),
        Some(_) => return Err(bad(ID, "`reset` is true or false")),
    }
    let mut images = targets(s, p)?;
    images.retain(|h| image(s, *h).is_some());
    if images.is_empty() {
        return Err(bad(ID, "select one or more images"));
    }
    let (free, left_out) = LeftOut::split_images(s, images.clone())?;
    // Only the images that change: with none, the drawing takes no undo step.
    let differs = |i: &Image| set.over(ImageSettings::of(i)) != ImageSettings::of(i);
    let free: Vec<Handle> = free.into_iter().filter(|h| image(s, *h).is_some_and(differs)).collect();
    if !free.is_empty() {
        let d = s.doc_mut()?;
        for h in &free {
            d.modify_entity(*h, |e| {
                if let EntityKind::Image(i) = &mut e.kind {
                    set.write(i);
                }
            })?;
        }
    }
    let shown: Vec<Value> = images
        .iter()
        .filter_map(|h| {
            let i = image(s, *h)?;
            let mut v = json!({ "handle": h.hex(), "name": i.name });
            if let (Some(o), Value::Object(settings)) = (v.as_object_mut(), ImageSettings::of(i).json()) {
                o.extend(settings);
            }
            Some(v)
        })
        .collect();
    let mut r = json!({ "changed": free.len(), "images": shown });
    if set != ImageSettings::default() {
        left_out.add_to(&mut r, free.len());
    }
    Ok(r)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Ask {
    #[default]
    Setting,
    Brightness,
    Contrast,
    Fade,
}

const SETTINGS: [&str; 5] = ["Brightness", "Contrast", "Fade", "Reset", "eXit"];

/// IMAGEADJUST at the command line: select images, then set values until Enter keeps them.
#[derive(Default)]
struct ImageAdjustM {
    sel: SelectPhase,
    state: ImageAdjust,
    ask: Ask,
}

impl ImageAdjustM {
    /// Take the images among `hs` that can be edited. Without any, objects are asked for again.
    fn take(&mut self, s: &mut Session, hs: Vec<Handle>) -> Result<()> {
        let (images, left_out) = LeftOut::split_images(s, hs)?;
        let mut note = json!({});
        left_out.add_to(&mut note, images.len());
        if let Some(m) = note.get("message").and_then(Value::as_str) {
            s.echo(m.to_string());
        }
        let Some(shared) = ImageSettings::common(s, &images) else {
            s.echo("No image selected.");
            self.sel = SelectPhase::default();
            return Ok(());
        };
        let show = |v: Option<u8>| v.map_or_else(|| crate::properties::VARIES.to_string(), |v| v.to_string());
        s.echo(format!(
            "Current settings: Brightness = {}  Contrast = {}  Fade = {}",
            show(shared.brightness),
            show(shared.contrast),
            show(shared.fade)
        ));
        self.state = ImageAdjust { images, ..ImageAdjust::default() };
        Ok(())
    }
    /// The setting being asked for: its name, value and place.
    fn asked(&mut self) -> Option<&mut Option<u8>> {
        let set = &mut self.state.set;
        match self.ask {
            Ask::Setting => None,
            Ask::Brightness => Some(&mut set.brightness),
            Ask::Contrast => Some(&mut set.contrast),
            Ask::Fade => Some(&mut set.fade),
        }
    }
    fn finish(&self, s: &mut Session) -> Result<Step> {
        if self.state.set != ImageSettings::default() {
            let mut p = self.state.set.json();
            if let Some(o) = p.as_object_mut() {
                // An image erased while the command ran is passed over.
                let left: Vec<String> = self.state.images.iter().filter(|h| image(s, **h).is_some()).map(|h| h.hex()).collect();
                if left.is_empty() {
                    return Ok(Step::Done);
                }
                o.insert("handles".into(), json!(left));
            }
            // What was locked since the images were picked is left as it was: say so.
            let r = run(s, &p)?;
            if let Some(m) = r.get("message").and_then(Value::as_str) {
                s.echo(m.to_string());
            }
        }
        Ok(Step::Done)
    }
}

impl Interactive for ImageAdjustM {
    fn name(&self) -> &'static str {
        "IMAGEADJUST"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.take(s, self.sel.picked.clone())?;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.state.images.is_empty() {
            return if self.sel.removing { self.sel.prompt() } else { Prompt::new("Select images", Accept::SELECT) };
        }
        let shown = self.state.set.over(ImageSettings::common(s, &self.state.images).unwrap_or_default());
        let (message, value) = match self.ask {
            Ask::Setting => return Prompt::new("Enter an image setting to change", Accept::TEXT).kw(&SETTINGS).default("eXit"),
            Ask::Brightness => ("Enter brightness (0 to 100)", shown.brightness),
            Ask::Contrast => ("Enter contrast (0 to 100)", shown.contrast),
            Ask::Fade => ("Enter fade (0 to 100)", shown.fade),
        };
        // Images with different values have no default: Enter leaves each its own.
        let p = Prompt::new(message, Accept::NUMBER);
        match value {
            Some(v) => p.default(v.to_string()),
            None => p.default(crate::properties::VARIES),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.state.images.is_empty() {
            if matches!(i, Input::Cancel) {
                return Ok(Step::Cancel);
            }
            return Ok(match self.sel.feed(s, &i)? {
                SelOutcome::More => Step::Continue,
                SelOutcome::Empty => Step::Done,
                SelOutcome::Done(hs) => {
                    let said = s.log_mark();
                    self.take(s, hs)?;
                    if self.state.images.is_empty() {
                        s.fail_line(&s.log_since(said).join(" "));
                    }
                    Step::Continue
                }
            });
        }
        let text = match i {
            Input::Cancel => return Ok(Step::Cancel),
            Input::Enter if self.ask == Ask::Setting => return self.finish(s),
            Input::Enter => {
                self.ask = Ask::Setting;
                return Ok(Step::Continue);
            }
            Input::Keyword(t) | Input::Text(t) => t,
            _ => return Ok(Step::Continue),
        };
        // The window's OK ends the command wherever its prompts are.
        if text == "eXit" {
            return self.finish(s);
        }
        if let Some(to) = self.asked() {
            match crate::cmd::machines::number(&text).and_then(|v| percent(&json!(v))) {
                Some(v) => {
                    *to = Some(v);
                    self.ask = Ask::Setting;
                }
                None => s.echo("Enter a number from 0 to 100."),
            }
            return Ok(Step::Continue);
        }
        match text.as_str() {
            "Brightness" => self.ask = Ask::Brightness,
            "Contrast" => self.ask = Ask::Contrast,
            "Fade" => self.ask = Ask::Fade,
            "Reset" => self.state.set = ImageSettings::DEFAULT,
            _ => s.echo("Choose one of the options."),
        }
        Ok(Step::Continue)
    }
    fn image_adjust(&self) -> Option<ImageAdjust> {
        Some(self.state.clone())
    }
    fn set_image_adjust(&mut self, set: ImageSettings) {
        if !self.state.images.is_empty() {
            self.state.set = set;
        }
    }
}
