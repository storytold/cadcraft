//! Agents in the open window. While the person lets agents use CADCraft (with the suite's `AI-MCP`
//! flag the ArtCraft Launcher's switch, Settings › AI agents; without it Options › AI Agents › Let
//! AI agents use this window, [`agent_settings::consent`]), the app serves its control channel on loopback for them, with a token kept in its
//! settings folder, and publishes where in `agent-connection.json` beside it; `cadcraft-cli mcp`
//! reads that file on every tool call. When that turns off, the server stops and the file
//! goes, without a restart. The link, the switch and the Agents page are the framework's
//! (`craft_automation::agents`, `craft_automation::ui::agents`); CADCraft runs the requests through
//! its own control methods ([`crate::control::handle`]), held to the agent folders of Options › AI
//! Agents ([`Agents::roots`]), as the headless server is held to its automation roots.
//!
//! `cadcraft --control` manages its own server for the whole run instead; the Agents page then says
//! the launch options manage the connection.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use cadcraft_engine::agent_settings::{self, AgentSettings};
use cadcraft_engine::file_access::AutomationRoots;
use craft_automation::agents::{AgentLink, AgentLinkStatus, AgentSwitch, LinkProblem};
use craft_ui::runtime::windows::WindowHost;
use serde_json::{Value, json};

use crate::control::ControlRequest;

/// The agent link, the switch it follows, the agent settings and the requests of the server it runs.
pub struct Agents {
    link: Option<AgentLink>,
    switch: Option<AgentSwitch>,
    requests: Option<Receiver<craft_automation::ControlRequest>>,
    /// `--control` runs a server of its own: the page names the launch options.
    launch_flags: Option<u16>,
    /// Where the agent settings are saved; `None`: nowhere (no settings folder).
    settings_dir: Option<PathBuf>,
    settings: AgentSettings,
    /// CADCraft's own consent, which counts without the suite's `AI-MCP` flag
    /// ([`agent_settings::consent`]); read again now and then ([`Self::refresh_consent`]).
    consent: bool,
    /// When the consent was last read from the settings folder.
    consent_read: Option<Instant>,
    /// The person turned the consent off here but it couldn't be saved: it stays off in this window
    /// whatever the settings folder says.
    revoke_unsaved: bool,
    /// The default agent folder for an empty folder setting, `Documents/ArtCraft/Agents/CADCraft`.
    default_folder: Option<PathBuf>,
    /// What agent requests may read and write, from the settings' folders.
    roots: Arc<AutomationRoots>,
    /// Another CADCraft window with the same settings folder serves agents: this one waits, and
    /// takes over once that window has closed ([`Self::sync`]).
    other_window: bool,
    /// When the last look for another window was, and how often to look.
    looked: Option<Instant>,
    look_every: Duration,
    /// The app named in a connection this window publishes again ([`Self::sync`]).
    app: String,
    /// The AI Agents tab was shown in a pass with agent folders in force (an agent opened or drove
    /// it): until the person shows it afresh, nothing typed there is saved, also when a later pass
    /// commits it ([`Self::page_shown`]).
    page_tainted: bool,
    /// The frame the tab was last shown in.
    page_frame: Option<u64>,
}

/// How often a window that waits for another one looks whether that one has closed.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Whether another running CADCraft window has published the agent connection in `dir`: one this
/// window must not replace, or closing it would leave that window unreachable.
fn other_window_serves(dir: &Path) -> bool {
    use craft_control::agents::{PROBE_TIMEOUT, probe, read_connection};
    read_connection(dir).ok().flatten().is_some_and(|c| c.pid != std::process::id() && probe(c.port, PROBE_TIMEOUT))
}

impl Default for Agents {
    /// No link: agents get no window (a Nightly build, the tests).
    fn default() -> Self {
        Agents {
            link: None,
            switch: None,
            requests: None,
            launch_flags: None,
            settings_dir: None,
            settings: AgentSettings::default(),
            consent: false,
            consent_read: None,
            revoke_unsaved: false,
            default_folder: None,
            roots: AutomationRoots::none(),
            other_window: false,
            looked: None,
            look_every: LOOK_EVERY,
            app: format!("CADCraft {}", cadcraft_engine::build_version()),
            page_tainted: false,
            page_frame: None,
        }
    }
}

impl Agents {
    /// The link the app runs while `switch` lets agents in, with the agent settings saved in
    /// `settings_dir`.
    pub fn new(link: AgentLink, switch: AgentSwitch, settings_dir: Option<PathBuf>) -> Self {
        let settings = settings_dir.as_deref().map(agent_settings::load).unwrap_or_default();
        let consent = settings_dir.as_deref().is_some_and(agent_settings::consent);
        Agents {
            link: Some(link),
            switch: Some(switch),
            settings_dir,
            settings,
            consent,
            default_folder: craft_control::agents::default_folder("CADCraft"),
            ..Agents::default()
        }
    }

    /// `cadcraft --control <port>` serves the control channel for the whole run: no agent link.
    pub fn managed_by_launch(port: u16, switch: AgentSwitch, settings_dir: Option<PathBuf>) -> Self {
        let settings = settings_dir.as_deref().map(agent_settings::load).unwrap_or_default();
        let consent = settings_dir.as_deref().is_some_and(agent_settings::consent);
        Agents { switch: Some(switch), launch_flags: Some(port), settings_dir, settings, consent, ..Agents::default() }
    }

    /// [`LOOK_EVERY`] replaced by `every` (tests).
    #[doc(hidden)]
    pub fn look_every(mut self, every: Duration) -> Self {
        self.look_every = every;
        self
    }

    /// The default agent folder replaced by `folder` (tests).
    #[doc(hidden)]
    pub fn with_default_folder(mut self, folder: Option<PathBuf>) -> Self {
        self.default_folder = folder;
        self
    }

    /// Where the link stands, for the Agents page and `ui.inspect`.
    pub fn status(&self) -> AgentLinkStatus {
        let mut status = self.link.as_ref().map(|link| link.status().clone()).unwrap_or_default();
        if let Some(port) = self.launch_flags {
            status.launch_flags = true;
            status.port = Some(port);
        } else if self.other_window && status.port.is_none() {
            status.problem =
                Some(LinkProblem::App("Another CADCraft window takes the agents; this one takes over when that window closes.".to_string()));
        }
        status
    }

    /// Whether this build takes agents in the window at all: a Nightly build doesn't (no switch, no
    /// link, no settings), so the AI Agents tab has nothing to set.
    pub fn in_this_build(&self) -> bool {
        self.switch.is_some()
    }

    /// The suite's `AI-MCP` flag: the Agents page points to the launcher's switch.
    pub fn mcp_flag(&self) -> bool {
        self.switch.as_ref().is_some_and(AgentSwitch::mcp_flag)
    }

    /// Whether agents may use CADCraft now: with the suite's `AI-MCP` flag the launcher's switch,
    /// without it Options › AI Agents › Let AI agents use this window ([`Self::consent`]).
    pub fn allowed(&self) -> bool {
        self.switch.as_ref().is_some_and(|switch| switch.allows(self.consent))
    }

    /// CADCraft's own consent to agents in the window, which counts without the suite's `AI-MCP`
    /// flag; off by default.
    pub fn consent(&self) -> bool {
        self.consent
    }

    /// Options › AI Agents › Let AI agents use this window changed: save it for `cadcraft-cli mcp`
    /// too. Refused as [`Self::set_settings`] is, so an agent can't let itself in. Turning it on
    /// counts only once saved, so the window and the CLI agree; turning it off counts here at once,
    /// also when it couldn't be saved.
    pub fn set_consent(&mut self, on: bool) -> Result<(), String> {
        self.may_save()?;
        let saved = match &self.settings_dir {
            Some(dir) => agent_settings::save_consent(dir, on).map_err(|e| format!("couldn't save the agent settings: {e}")),
            None => Err("couldn't save the agent settings: CADCraft has no settings folder".to_string()),
        };
        if on && saved.is_err() {
            return saved;
        }
        self.consent = on;
        self.revoke_unsaved = !on && saved.is_err();
        self.consent_read = Some(Instant::now());
        saved
    }

    /// Without the suite's `AI-MCP` flag: reads the consent saved in the settings folder again
    /// every [`LOOK_EVERY`], so this window stops taking agents once another CADCraft window with
    /// the same settings folder turned it off; while it is on, a frame comes that often to look.
    fn refresh_consent(&mut self, ctx: &egui::Context) {
        if self.link.is_none() || self.mcp_flag() {
            return;
        }
        let Some(dir) = self.settings_dir.as_deref() else { return };
        if self.consent_read.is_none_or(|at| at.elapsed() >= self.look_every) {
            self.consent_read = Some(Instant::now());
            self.consent = agent_settings::consent(dir) && !self.revoke_unsaved;
        }
        if self.consent {
            let since = self.consent_read.map_or(Duration::ZERO, |at| at.elapsed());
            ctx.request_repaint_after(self.look_every.saturating_sub(since));
        }
    }

    /// Whether the person may save the agent settings now ([`Self::set_settings`]).
    fn may_save(&self) -> Result<(), String> {
        if self.page_tainted {
            return Err(
                "An AI agent used the AI Agents settings while they were open, so changes made there aren't saved; close Options, open it again and make the change yourself".to_string(),
            );
        }
        if cadcraft_engine::file_access::current().is_some() {
            return Err(
                "The AI Agents settings can't be saved while an AI agent's work is running in CADCraft; save them again once it has finished"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// The agent settings of Options › AI Agents.
    pub fn settings(&self) -> &AgentSettings {
        &self.settings
    }

    /// Options › AI Agents changed: save the settings for `cadcraft-cli mcp` too. The next
    /// [`Self::sync`] applies them (another port, other folders). No command reaches this, and
    /// while agent folders are in force (an agent request, or the frames that handle input an agent
    /// queued, `CadApp::agent_input_roots`) it refuses, so an agent can't widen its own folders by
    /// clicking and typing in the tab either.
    pub fn set_settings(&mut self, settings: AgentSettings) -> Result<(), String> {
        self.may_save()?;
        let saved = match &self.settings_dir {
            Some(dir) => agent_settings::save(dir, &settings).map_err(|e| format!("couldn't save the agent settings: {e}")),
            None => Err("couldn't save the agent settings: CADCraft has no settings folder".to_string()),
        };
        self.settings = settings;
        saved
    }

    /// The AI Agents tab is shown in `frame`. Shown in a pass with agent folders in force (an agent
    /// request or input), it stays tainted, refusing every save, until the person shows it afresh
    /// (after a frame it wasn't shown in) with no agent folders in force.
    pub(crate) fn page_shown(&mut self, frame: u64) {
        let afresh = self.page_frame.is_none_or(|last| frame > last.saturating_add(1));
        self.page_frame = Some(frame);
        if cadcraft_engine::file_access::current().is_some() {
            self.page_tainted = true;
        } else if afresh {
            self.page_tainted = false;
        }
    }

    /// What agent requests may read and write.
    pub fn roots(&self) -> Arc<AutomationRoots> {
        Arc::clone(&self.roots)
    }

    /// `ui.inspect`'s `agents`: the link's status, the flag and the switch.
    pub fn inspect(&self) -> Value {
        let mut v = serde_json::to_value(self.status()).unwrap_or_default();
        v["mcpFlag"] = json!(self.mcp_flag());
        v["allowed"] = json!(self.allowed());
        v
    }

    /// Once per frame: brings the link in line with the switch and Options › AI Agents (start, move,
    /// stop, or nothing while neither changed), rebuilds the folders agent requests are held to when
    /// that changed, then hands over the requests its server received as the app's own control
    /// requests. A request whose client already gave up is dropped.
    pub(crate) fn sync(&mut self, ctx: &egui::Context) -> Vec<ControlRequest> {
        self.refresh_consent(ctx);
        let allowed = self.allowed();
        let Some(link) = self.link.as_mut() else { return Vec::new() };
        // Before this window starts serving agents: another window that already does keeps the
        // connection, and this one looks again now and then to take over once it has closed.
        if allowed && link.status().port.is_none() {
            let due = self.looked.is_none_or(|at| at.elapsed() >= self.look_every);
            if due {
                self.looked = Some(Instant::now());
                self.other_window = self.settings_dir.as_deref().is_some_and(other_window_serves);
            }
            if self.other_window {
                ctx.request_repaint_after(self.look_every);
                return Vec::new();
            }
        }
        let update = link.sync(allowed.then_some(&self.settings), &WindowHost::of(ctx));
        if update.changed {
            let folders = self.settings.folders_with(self.default_folder.as_deref());
            let (roots, problem) = agent_settings::roots(folders.read.as_deref(), folders.write.as_deref());
            self.roots = roots;
            if let Some(problem) = problem {
                log::warn!("agent folders: {problem}");
                link.note(LinkProblem::App(format!("Agents can't use a folder: {problem}")));
            }
        }
        // After the sync, so the frame that starts the server schedules its first check too.
        // While serving: two windows that started at the same moment may both serve, and the
        // connection names only one. If that one has closed (no file, or one nothing answers on),
        // this window publishes its own again, so agents still find an open window.
        if let (true, Some(port), Some(dir)) = (allowed, self.link.as_ref().and_then(|l| l.status().port), self.settings_dir.as_deref()) {
            if self.looked.is_none_or(|at| at.elapsed() >= self.look_every) {
                self.looked = Some(Instant::now());
                let ours = craft_control::agents::read_connection(dir).ok().flatten().is_some_and(|c| c.pid == std::process::id() && c.port == port);
                if !ours && !other_window_serves(dir) {
                    let connection = craft_control::agents::Connection::new(port, dir.join(craft_control::agents::TOKEN_FILE), self.app.clone());
                    if let Err(e) = craft_control::agents::write_connection(dir, &connection) {
                        log::warn!("couldn't publish the agent connection again: {e}");
                    }
                }
            }
            // The next look runs even while nothing else draws a frame.
            let since = self.looked.map_or(Duration::ZERO, |at| at.elapsed());
            ctx.request_repaint_after(self.look_every.saturating_sub(since));
        }
        if update.stopped {
            self.requests = None;
        }
        if let Some(requests) = update.requests {
            self.requests = Some(requests);
        }
        let Some(requests) = &self.requests else { return Vec::new() };
        requests.try_iter().filter(|req| req.dispatch.start()).map(|req| ControlRequest::with_reply(req.method, req.params, req.reply)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_automation::agents::{TOKEN_FILE, read_connection};
    use craft_automation::client::ControlClient;
    use std::time::{Duration, Instant};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cadcraft-agents-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The link follows the launcher's switch without a restart: on, it listens and publishes the
    /// connection, and a client's request reaches the app as one of its own control requests, its
    /// reply going back to that client; off, it stops and the connection file goes.
    #[test]
    fn the_link_follows_the_switch_and_hands_requests_to_the_app() {
        let dir = temp("switch");
        let ctx = egui::Context::default();
        let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
        let mut agents = Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(dir.join("agents")));
        assert!(agents.sync(&ctx).is_empty());
        let port = agents.status().port.expect("listening while the switch allows");
        assert!(read_connection(&dir).unwrap().is_some_and(|c| c.port == port));

        let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap().trim().to_string();
        let client = std::thread::spawn(move || {
            ControlClient::connect(([127, 0, 0, 1], port).into(), &token).map_err(|e| format!("{e:?}"))?.call("ping", json!({}))
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        let req = loop {
            if let Some(req) = agents.sync(&ctx).pop() {
                break req;
            }
            assert!(Instant::now() < deadline, "the request never reached the app");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(req.method, "ping");
        req.reply.send(json!({"ok": true, "result": "pong"})).unwrap();
        assert_eq!(client.join().unwrap(), Ok(json!("pong")));

        agents.switch = Some(AgentSwitch::fixed(true, false));
        agents.sync(&ctx);
        assert_eq!(agents.status().port, None, "stopped when the switch turned off");
        assert!(read_connection(&dir).unwrap().is_none(), "and its connection file is gone");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Without the suite's flag the window follows the consent saved in the settings folder: turned
    /// off there (by another window), it stops serving without a restart.
    #[test]
    fn the_window_stops_when_the_saved_consent_turns_off() {
        let dir = temp("consent-off");
        let ctx = egui::Context::default();
        agent_settings::save_consent(&dir, true).unwrap();
        let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
        let mut agents = Agents::new(link, AgentSwitch::fixed(false, false), Some(dir.clone()))
            .with_default_folder(Some(dir.join("agents")))
            .look_every(Duration::ZERO);
        agents.sync(&ctx);
        assert!(agents.status().port.is_some(), "serving while the saved consent is on");
        agent_settings::save_consent(&dir, false).unwrap();
        agents.sync(&ctx);
        assert_eq!(agents.status().port, None, "stopped once another window turned it off");
        assert!(!agents.consent());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Turning the consent on counts only once saved; turning it off counts at once.
    #[test]
    fn an_unsaved_consent_does_not_let_agents_in() {
        let mut agents = Agents::new(AgentLink::new(None, "CADCraft test"), AgentSwitch::fixed(false, false), None);
        assert!(agents.set_consent(true).is_err(), "no settings folder to save it in");
        assert!(!agents.consent() && !agents.allowed());
        agents.consent = true;
        assert!(agents.set_consent(false).is_err());
        assert!(!agents.consent(), "off here although it couldn't be saved");
    }

    /// A second window with the same settings folder doesn't replace the first one's connection
    /// (closing it would leave the first unreachable); it takes over once the first has closed.
    #[test]
    fn a_second_window_waits_for_the_first_and_takes_over() {
        let dir = temp("two-windows");
        let ctx = egui::Context::default();
        let window = || {
            Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(true, true), Some(dir.clone()))
                .with_default_folder(Some(dir.join("agents")))
                .look_every(Duration::ZERO)
        };
        let mut first = window();
        first.sync(&ctx);
        let port = first.status().port.expect("the first window serves agents");
        // The second window runs in this process too: name another process in the first's file.
        let mut published = read_connection(&dir).unwrap().unwrap();
        published.pid = std::process::id().wrapping_add(1);
        craft_control::agents::write_connection(&dir, &published).unwrap();
        let mut second = window();
        second.sync(&ctx);
        assert_eq!(second.status().port, None, "the second waits");
        assert!(second.status().problem.is_some(), "and says why");
        assert_eq!(read_connection(&dir).unwrap().map(|c| c.port), Some(port), "the first's connection stays");
        drop(first);
        let _ = std::fs::remove_file(dir.join(craft_control::agents::CONNECTION_FILE));
        second.sync(&ctx);
        let taken = second.status().port.expect("the second takes over once the first has closed");
        assert_eq!(read_connection(&dir).unwrap().map(|c| c.port), Some(taken));
        drop(second);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two windows that started at the same moment both serve; when the one the connection names
    /// closes, the other publishes its own connection again.
    #[test]
    fn the_window_left_publishes_again_after_a_race() {
        let dir = temp("race");
        let ctx = egui::Context::default();
        let window = || {
            Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(true, true), Some(dir.clone()))
                .with_default_folder(Some(dir.join("agents")))
                .look_every(Duration::ZERO)
        };
        let (mut first, mut second) = (window(), window());
        first.sync(&ctx);
        let first_port = first.status().port.unwrap();
        // The race: the second checked before the first published, so it serves too and replaces the file.
        let _ = std::fs::remove_file(dir.join(craft_control::agents::CONNECTION_FILE));
        second.sync(&ctx);
        let second_port = second.status().port.unwrap();
        assert_eq!(read_connection(&dir).unwrap().map(|c| c.port), Some(second_port));
        drop(second);
        assert!(read_connection(&dir).unwrap().is_none(), "the closed window took its connection with it");
        first.sync(&ctx);
        assert_eq!(read_connection(&dir).unwrap().map(|c| c.port), Some(first_port), "the window left publishes again");
        drop(first);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A serving window asks for a frame by its next look, so it publishes again after the other
    /// window closed even when nothing else in the app draws.
    #[test]
    fn a_serving_window_schedules_its_next_look() {
        let dir = temp("schedule");
        let ctx = egui::Context::default();
        let every = Duration::from_secs(30);
        let mut agents = Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(true, true), Some(dir.clone()))
            .with_default_folder(Some(dir.join("agents")))
            .look_every(every);
        // Idle frames first: a fresh context asks for a few of its own.
        let delay = |out: &mut egui::FullOutput| {
            out.textures_delta.clear();
            out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay)
        };
        let mut idle = Duration::ZERO;
        for _ in 0..4 {
            idle = delay(&mut ctx.run_ui(egui::RawInput::default(), |_| {}));
        }
        assert_eq!(idle, Duration::MAX, "the warmed-up idle context asks for no frame");
        // The frame that starts the server schedules the first look, with no other frames run.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            agents.sync(ui.ctx());
        });
        assert!(agents.status().port.is_some());
        let first = delay(&mut out);
        assert!(first <= every, "the startup frame schedules the first look: {first:?}");
        // And each later idle frame the next one.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            agents.sync(ui.ctx());
        });
        let next = delay(&mut out);
        assert!(next <= every, "the next look is scheduled: {next:?}");
        drop(agents);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The AI Agents tab an agent opened or drove saves nothing, also from a later pass with no
    /// agent folders in force (a field committing on focus loss), until the person shows it afresh.
    #[test]
    fn a_tab_an_agent_used_saves_nothing_until_shown_afresh() {
        let dir = temp("taint");
        let mut agents = Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(true, true), Some(dir.clone()));
        let mut wider = agents.settings().clone();
        wider.read_root = "/".into();
        agents.page_shown(1);
        let roots = AutomationRoots::none();
        cadcraft_engine::file_access::confine(Some(&roots), || agents.page_shown(2));
        agents.page_shown(3);
        assert!(agents.set_settings(wider.clone()).is_err(), "a later unconfined pass of the same showing");
        assert_ne!(agent_settings::load(&dir), wider);
        agents.page_shown(6);
        agents.set_settings(wider.clone()).unwrap();
        assert_eq!(agent_settings::load(&dir), wider, "shown afresh by the person");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// While agent folders are in force (an agent's request or input), the agent settings can't be
    /// changed, also not through the Options tab.
    #[test]
    fn agents_cannot_change_the_agent_settings() {
        let dir = temp("refuse");
        let mut agents = Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(true, true), Some(dir.clone()));
        let mut wider = agents.settings().clone();
        wider.write_root = "/".into();
        let roots = AutomationRoots::none();
        assert!(cadcraft_engine::file_access::confine(Some(&roots), || agents.set_settings(wider.clone())).is_err());
        assert_ne!(agents.settings(), &wider);
        assert_ne!(agent_settings::load(&dir), wider, "nothing saved");
        agents.set_settings(wider.clone()).unwrap();
        assert_eq!(agent_settings::load(&dir), wider, "the person can");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An agent can't let itself into the window: turning on CADCraft's own consent from an agent's
    /// request or input (agent folders in force), or later from the tab it opened, is refused and
    /// saves nothing; the person can.
    #[test]
    fn agents_cannot_give_themselves_consent() {
        let dir = temp("refuse-consent");
        let mut agents = Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(false, false), Some(dir.clone()));
        let roots = AutomationRoots::none();
        assert!(cadcraft_engine::file_access::confine(Some(&roots), || agents.set_consent(true)).is_err());
        cadcraft_engine::file_access::confine(Some(&roots), || agents.page_shown(1));
        assert!(agents.set_consent(true).is_err(), "a later pass of the tab the agent opened");
        assert!(!agents.consent() && !agents.allowed() && !agent_settings::consent(&dir), "nothing changed or saved");
        agents.page_shown(5);
        agents.set_consent(true).unwrap();
        assert!(agents.allowed() && agent_settings::consent(&dir), "the person can");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Without the suite's `AI-MCP` flag, nothing listens until the person turns on Let AI agents
    /// use this window: then the window serves agents (on any free port while Control Port is 0)
    /// and publishes the connection `cadcraft-cli mcp` finds, as with the launcher's switch, and the
    /// consent is saved for the CLI and the next launch. Allow Agent Control off still refuses.
    #[test]
    fn without_the_flag_the_apps_consent_lets_agents_in() {
        let dir = temp("no-flag");
        let ctx = egui::Context::default();
        let new = || Agents::new(AgentLink::new(Some(dir.clone()), "CADCraft test"), AgentSwitch::fixed(false, false), Some(dir.clone()));
        let mut agents = new();
        agents.sync(&ctx);
        assert_eq!(agents.status().port, None, "off by default");
        assert!(read_connection(&dir).unwrap().is_none());

        agents.set_consent(true).unwrap();
        agents.sync(&ctx);
        let port = agents.status().port;
        assert!(port.is_some(), "{:?}", agents.status());
        assert_eq!(read_connection(&dir).unwrap().map(|c| c.port), port, "published for the CLI");
        assert!(agent_settings::consent(&dir) && new().consent(), "saved for the CLI and the next launch");

        let mut refused = agents.settings().clone();
        refused.allow_agent_control = false;
        agents.set_settings(refused).unwrap();
        assert!(agent_settings::consent(&dir), "saving the settings keeps the consent");
        agents.sync(&ctx);
        assert_eq!(agents.status().port, None, "Allow Agent Control off refuses agents");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Agent requests are held to the agent folders, and a new folder in Options › AI Agents applies
    /// while the link runs; what the dialog saves is what `cadcraft-cli mcp` reads.
    #[test]
    fn agent_requests_are_held_to_the_agent_folders() {
        use cadcraft_engine::file_access::{check_read, check_write, confine};
        let dir = temp("folders");
        let (inbox, other) = (dir.join("inbox"), dir.join("other"));
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ctx = egui::Context::default();
        let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
        let mut agents = Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(inbox.clone()));
        agents.sync(&ctx);
        let roots = agents.roots();
        confine(Some(&roots), || {
            assert!(check_write(inbox.join("plan.dxf")).is_ok(), "the default agent folder");
            assert!(check_read(other.join("plan.dxf")).is_err(), "nothing outside it");
        });

        let mut settings = agents.settings().clone();
        settings.write_root = other.display().to_string();
        agents.set_settings(settings.clone()).unwrap();
        agents.sync(&ctx);
        let roots = agents.roots();
        confine(Some(&roots), || assert!(check_write(other.join("plan.dxf")).is_ok(), "the new write folder applies at once"));
        assert_eq!(agent_settings::load(&dir), settings);
        drop(agents);
        let _ = std::fs::remove_dir_all(dir);
    }
}
