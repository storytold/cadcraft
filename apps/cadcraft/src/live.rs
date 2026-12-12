//! The app's live link (`collab` feature): the `craft-live` envelope over the socket from the
//! transport increment.
//!
//! The app only dials and names the room; the session itself lives in the front end
//! (`CadApp::start_live`/`resume_live`), so the same join, resume and resync path is exercised by
//! the UI's tests and by the app's own start. The endpoint, the token and the document come from
//! `CADCRAFT_LIVE_*`; without all three the editor stays single-user, exactly as with the
//! feature off.
//!
//! The token is never printed: a failed dial reports the link's own words, which do not carry it.

use cadcraft_collab_client::{Auth, LiveLink, LiveSocket, Token};
use craft_live::{DocumentId, Role};

/// What the environment asks for: a relay endpoint, a cabinet-issued token and a room.
pub(crate) struct Config {
    pub url: String,
    pub token: String,
    pub document: DocumentId,
    pub actor: String,
    pub role: Role,
}

impl Config {
    /// The document as the wire spells it.
    pub fn document_name(&self) -> &str {
        self.document.as_str()
    }
}

/// The room the environment names, or `None` when the app should stay single-user.
///
/// `CADCRAFT_LIVE_ROOM` is the document; `CADCRAFT_LIVE_URL` and `CADCRAFT_LIVE_TOKEN` are the
/// endpoint and the credential. `CADCRAFT_LIVE_ACTOR` is this window's name and
/// `CADCRAFT_LIVE_ROLE` is `edit` (default), `comment` or `view`.
pub(crate) fn config_from_env() -> Option<Config> {
    let document = std::env::var("CADCRAFT_LIVE_ROOM").ok()?;
    let document = document.trim();
    let url = std::env::var("CADCRAFT_LIVE_URL").ok()?;
    let url = url.trim();
    let token = std::env::var("CADCRAFT_LIVE_TOKEN").ok()?;
    let token = token.trim();
    if document.is_empty() || url.is_empty() || token.is_empty() {
        return None;
    }
    let actor = std::env::var("CADCRAFT_LIVE_ACTOR").ok().filter(|actor| !actor.trim().is_empty()).unwrap_or_else(|| "Me".to_owned());
    let role = match std::env::var("CADCRAFT_LIVE_ROLE").as_deref() {
        Ok("view") | Ok("View") | Ok("viewer") => Role::View,
        Ok("comment") | Ok("Comment") => Role::Comment,
        _ => Role::Edit,
    };
    Some(Config { url: url.to_owned(), token: token.to_owned(), document: DocumentId::new(document.to_owned()), actor, role })
}

/// Dial the relay: the auth frame goes first, as on the request seam, and the returned link
/// carries the contract's calls.
pub(crate) fn link(config: &Config) -> Result<Box<dyn LiveLink>, String> {
    let auth = Auth::new(Token::new(config.token.clone()), config.actor.clone(), config.document_name());
    let socket = LiveSocket::connect(&config.url, auth).map_err(|error| error.to_string())?;
    Ok(Box::new(socket))
}
