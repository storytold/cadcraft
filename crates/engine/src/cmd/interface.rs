//! MENUBAR and TOOLBAR: show or hide the window's menu bar and tool bar from the command line, as
//! in AutoCAD. With the menu bar hidden on Windows and Linux (where it is the only menu), typing
//! these is the way back.
//!
//! The UI owns the bars: it reports what it shows in [`Session::bars_shown`] and applies
//! [`Session::bars_request`], which these commands set.
//!
//! RESTOREINTERFACE is CADCraft's own: the one command (and key, Cmd+Shift+F12) that brings the
//! menu bar and the default panels back from any state.

use serde_json::{Value, json};

use super::{CommandSpec, always, bad};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// The interface bars MENUBAR and TOOLBAR control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceBars {
    pub menubar: bool,
    pub toolbar: bool,
}

impl Default for InterfaceBars {
    fn default() -> Self {
        InterfaceBars { menubar: true, toolbar: true }
    }
}

/// A change MENUBAR, TOOLBAR or RESTOREINTERFACE asked for. MENUBAR and TOOLBAR set only their own
/// bar, so the UI leaves the other as it is (it may have been changed since).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarsRequest {
    pub menubar: Option<bool>,
    pub toolbar: Option<bool>,
    /// RESTOREINTERFACE: every bar and panel goes back to its default, before the two above apply.
    pub restore: bool,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("menubar", "Menu Bar", run_menubar)
            .params("{value?: 0|1} (1 shows the in-window menu bar, 0 hides it; without it, reports it)")
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(MenubarM))),
        CommandSpec::new("toolbar", "Tool Bar", run_toolbar)
            .alias(&["-toolbar"])
            .params("{show?: bool} (without it, reports it)")
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(ToolbarM))),
        CommandSpec::new("restoreinterface", "Restore Interface", run_restore)
            .menu(&["Window", "Restore Interface"])
            .key("Cmd+Shift+F12")
            .params("{} (menu bar, bars and panels back to their defaults; the drawing and other options stay)")
            .enabled(always)
            .noundo(),
    ]
}

fn set_menubar(s: &mut Session, on: bool) {
    s.bars_shown.menubar = on;
    s.bars_request.menubar = Some(on);
}

fn set_toolbar(s: &mut Session, show: bool) {
    s.bars_shown.toolbar = show;
    s.bars_request.toolbar = Some(show);
}

fn run_menubar(s: &mut Session, p: &Value) -> Result<Value> {
    let v = match p.get("value") {
        None | Some(Value::Null) => return Ok(json!({ "value": u8::from(s.bars_shown.menubar) })),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
            .filter(|v| *v <= 1)
            .ok_or_else(|| bad("menubar", "`value` must be 0 or 1"))?,
    };
    set_menubar(s, v == 1);
    Ok(json!({ "value": v }))
}

fn run_toolbar(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(show) = p.get("show").filter(|v| !v.is_null()) else { return Ok(json!({ "show": s.bars_shown.toolbar })) };
    let show = show.as_bool().ok_or_else(|| bad("toolbar", "`show` must be true or false"))?;
    set_toolbar(s, show);
    Ok(json!({ "show": show }))
}

fn run_restore(s: &mut Session, _: &Value) -> Result<Value> {
    s.bars_shown = InterfaceBars::default();
    s.bars_request = BarsRequest { restore: true, ..BarsRequest::default() };
    Ok(json!({
        "requested": true,
        "message": "Restore requested: the window's menu bar, bars, panels and Tool Sets go back to their defaults.\nThe drawing, undo history, keyboard shortcuts, aliases, profiles and other options are unchanged.",
    }))
}

/// Typed MENUBAR: "Enter new value for MENUBAR <1>:".
struct MenubarM;

impl Interactive for MenubarM {
    fn name(&self) -> &'static str {
        "MENUBAR"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // Read when asked: the window may apply a pending restore after the command starts.
        Prompt::new("Enter new value for MENUBAR", Accept::NUMBER).default(u8::from(s.bars_shown.menubar).to_string())
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Enter => Ok(Step::Done),
            Input::Text(t) => match run_menubar(s, &json!({ "value": t })) {
                Ok(_) => Ok(Step::Done),
                Err(_) => {
                    s.echo("Requires 0 or 1.");
                    Ok(Step::Continue)
                }
            },
            _ => Ok(Step::Continue),
        }
    }
}

/// Typed TOOLBAR: "Enter tool bar option [Show/Hide] <Show>:" (CADCraft has one tool bar).
struct ToolbarM;

impl Interactive for ToolbarM {
    fn name(&self) -> &'static str {
        "TOOLBAR"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Enter tool bar option", Accept::TEXT).kw(&["Show", "Hide"]).default("Show")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let word = match &i {
            Input::Enter => "show".to_string(),
            Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
            _ => return Ok(Step::Continue),
        };
        let show = if !word.is_empty() && "show".starts_with(&word) {
            true
        } else if !word.is_empty() && "hide".starts_with(&word) {
            false
        } else {
            s.echo("Invalid option keyword.");
            return Ok(Step::Continue);
        };
        run_toolbar(s, &json!({ "show": show }))?;
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn restoreinterface_asks_for_every_bar_and_panel_and_touches_nothing_else() {
        let mut s = Session::new();
        s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        s.execute("menubar", &json!({"value": 0})).unwrap();
        s.execute("toolbar", &json!({"show": false})).unwrap();
        let drawing = s.doc().unwrap().clone();
        let out = s.execute("restoreinterface", &json!({})).unwrap();
        // The engine has no window: it reports the request, not a restore.
        assert_eq!(out["requested"], true);
        assert!(out.get("restored").is_none());
        assert!(out["message"].as_str().is_some_and(|m| m.contains("unchanged")));
        assert_eq!(s.bars_shown, InterfaceBars::default());
        // The hidden bars' own requests are gone: the restore is the last word.
        assert_eq!(s.bars_request, BarsRequest { restore: true, ..BarsRequest::default() });
        assert_eq!(s.doc().unwrap(), &drawing);
        // It adds no undo step: U takes back the line.
        s.execute("u", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().model.iter().count(), 0);
    }
}
