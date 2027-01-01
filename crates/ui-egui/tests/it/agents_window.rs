//! Agents in the open window: a request through the agent link runs in the app, held to the agent
//! folders of Options › AI Agents.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_ui_egui::agents::Agents;
use cadcraft_ui_egui::{CadApp, Services};
use craft::automation::agents::{AgentLink, AgentSwitch, TOKEN_FILE};
use craft::automation::client::ControlClient;
use serde_json::json;

/// A file an agent asks the window to write outside its folders is refused, one inside them is
/// written: the agent link's requests run inside the agent folders, as headless ones do.
#[test]
fn a_window_request_is_held_to_the_agent_folders() {
    let dir = std::env::temp_dir().join(format!("cadcraft-agents-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("agents");
    std::fs::create_dir_all(&folder).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
    app.agents = Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(folder.clone()));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    let port = app.agents.status().port.expect("the window takes agents while the switch allows");
    let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap().trim().to_string();

    let (outside, inside): (PathBuf, PathBuf) = (dir.join("outside.png"), folder.join("inside.png"));
    let paths = (outside.to_string_lossy().into_owned(), inside.to_string_lossy().into_owned());
    let agent = std::thread::spawn(move || {
        let mut client = ControlClient::connect(([127, 0, 0, 1], port).into(), &token).map_err(|e| format!("{e:?}"))?;
        Ok::<_, String>((client.call("ui.render", json!({"path": paths.0})), client.call("ui.render", json!({"path": paths.1}))))
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while !agent.is_finished() {
        assert!(Instant::now() < deadline, "the window never answered");
        app.logic(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let (refused, written) = agent.join().unwrap().unwrap();
    let refused = refused.unwrap_err();
    assert!(refused.contains("outside the write root"), "{refused}");
    assert!(!outside.exists());
    written.unwrap();
    assert!(inside.is_file());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
