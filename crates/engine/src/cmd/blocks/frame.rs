//! FRAME: one setting for the frames of clipped references, raster images and wipeouts.
//!
//! It is the system variable FRAME, which the drawing doesn't store: it is read from XCLIPFRAME,
//! IMAGEFRAME and WIPEOUTFRAME, and setting it sets those three.

use serde_json::{Map, Value, json};

use crate::cmd::CommandSpec;
use crate::sysvars::{self, FRAME_MIXED, FRAME_VARS};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn frame_spec() -> CommandSpec {
    CommandSpec::new("frame", "Object Frames", run)
        .params(
            "{value?: 0 (frames of clipped references, images and wipeouts hidden) | 1 (shown and plotted) | 2 (shown, not plotted); \
             none: report; 3 changes nothing} → {FRAME (3: the three differ), XCLIPFRAME, IMAGEFRAME, WIPEOUTFRAME}",
        )
        .transparent()
        .interactive(|_| Ok(Box::new(FrameM)))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(v) = p.get("value") {
        sysvars::set(s, "FRAME", v)?;
        s.touch();
    }
    let report = ["FRAME"].into_iter().chain(FRAME_VARS);
    Ok(Value::Object(report.map(|n| (n.to_string(), sysvars::get(s, n).unwrap_or(Value::Null))).collect::<Map<_, _>>()))
}

struct FrameM;

impl Interactive for FrameM {
    fn name(&self) -> &'static str {
        "FRAME"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let current = sysvars::get(s, "FRAME").map_or_else(|| FRAME_MIXED.to_string(), |v| v.to_string());
        // A wrong entry is reported here, as SETVAR's value prompt does.
        Prompt::new("Enter new value for FRAME", Accept { number: true, ..Accept::TEXT }).kw(&["0", "1", "2"]).default(current)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let text = match i {
            Input::Enter => return Ok(Step::Done),
            Input::Text(t) | Input::Keyword(t) => t,
            Input::Cancel => return Ok(Step::Cancel),
            _ => return Ok(Step::Continue),
        };
        match run(s, &json!({ "value": text })) {
            Ok(_) => Ok(Step::Done),
            Err(e) => {
                s.echo(e.to_string());
                Ok(Step::Continue)
            }
        }
    }
}
