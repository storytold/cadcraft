//! The app's live link (`collab` feature): the `craft-live` envelope over the socket from the
//! transport increment.
//!
//! The app only dials and names the room; the session itself lives in the front end
//! (`CadApp::start_live`/`resume_live`), so the same join, resume and resync path is exercised by
//! the UI's tests and by the app's own start. The endpoint, the token and the document come from
//! `CADCRAFT_LIVE_*`; without them the editor stays single-user, exactly as with the feature off.
//!
//! A cabinet that starts the app may instead pass its own endpoint (`CADCRAFT_CABINET_URL`) and
//! service token (`CADCRAFT_CABINET_TOKEN`) beside the room; every dial then mints a fresh join
//! token through [`Cabinet`] and uses that ticket as the socket's identity, so a reconnect never
//! carries an expired token. `CADCRAFT_LIVE_SESSION` names the cabinet session to mint for (the
//! room's document when it is absent), and the pre-minted `CADCRAFT_LIVE_TOKEN` is not needed.
//!
//! The token is never printed: a failed dial reports the link's own words, which do not carry it.

use cadcraft_collab_client::{Auth, Cabinet, LiveLink, LiveSocket, Token, now_ms};
use craft_live::{DocumentId, Role};

/// What the environment asks for: a relay endpoint, a credential and a room.
pub(crate) struct Config {
    pub url: String,
    token: String,
    pub document: DocumentId,
    pub actor: String,
    pub role: Role,
    /// The cabinet endpoint that mints fresh join tokens, when the host passed one.
    cabinet: Option<Cabinet>,
    /// The cabinet session to mint for; the document's name when the host named none.
    session: String,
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
///
/// With `CADCRAFT_CABINET_URL` and `CADCRAFT_CABINET_TOKEN` both set, the token is minted per
/// dial instead and `CADCRAFT_LIVE_TOKEN` is not read; only one of the two cabinet variables is a
/// configuration error the app reports rather than silently staying single-user.
pub(crate) fn config_from_env() -> Result<Option<Config>, String> {
    let Some(document) = std::env::var("CADCRAFT_LIVE_ROOM").ok().map(|document| document.trim().to_owned()).filter(|document| !document.is_empty())
    else {
        return Ok(None);
    };
    let url = std::env::var("CADCRAFT_LIVE_URL").ok().map(|url| url.trim().to_owned()).filter(|url| !url.is_empty());
    let Some(url) = url else {
        return Ok(None);
    };
    let cabinet_url = std::env::var("CADCRAFT_CABINET_URL").ok().map(|url| url.trim().to_owned()).filter(|url| !url.is_empty());
    let cabinet_service = std::env::var("CADCRAFT_CABINET_TOKEN").ok().map(|token| token.trim().to_owned()).filter(|token| !token.is_empty());
    let cabinet = match (cabinet_url, cabinet_service) {
        (Some(url), Some(service)) => Some(Cabinet::new(url, Token::new(service))),
        (Some(_), None) => return Err("CADCRAFT_CABINET_URL needs CADCRAFT_CABINET_TOKEN beside it".to_owned()),
        (None, Some(_)) => return Err("CADCRAFT_CABINET_TOKEN needs CADCRAFT_CABINET_URL beside it".to_owned()),
        (None, None) => None,
    };
    let token = std::env::var("CADCRAFT_LIVE_TOKEN").ok().map(|token| token.trim().to_owned()).filter(|token| !token.is_empty());
    let token = if cabinet.is_some() {
        String::new()
    } else {
        match token {
            Some(token) => token,
            None => return Ok(None),
        }
    };
    let actor = std::env::var("CADCRAFT_LIVE_ACTOR").ok().filter(|actor| !actor.trim().is_empty()).unwrap_or_else(|| "Me".to_owned());
    let role = match std::env::var("CADCRAFT_LIVE_ROLE").as_deref() {
        Ok("view") | Ok("View") | Ok("viewer") => Role::View,
        Ok("comment") | Ok("Comment") => Role::Comment,
        _ => Role::Edit,
    };
    let session = std::env::var("CADCRAFT_LIVE_SESSION")
        .ok()
        .map(|session| session.trim().to_owned())
        .filter(|session| !session.is_empty())
        .unwrap_or_else(|| document.clone());
    Ok(Some(Config { url, token, document: DocumentId::new(document), actor, role, cabinet, session }))
}

/// Dial the relay: the auth frame goes first, as on the request seam, and the returned link
/// carries the contract's calls.
pub(crate) fn link(config: &Config) -> Result<Box<dyn LiveLink>, String> {
    let auth = match &config.cabinet {
        Some(cabinet) => {
            let ticket = cabinet.join_token(&config.session).map_err(|error| format!("cabinet: {error}"))?;
            ticket.auth(now_ms(), config.actor.clone(), config.document_name()).map_err(|error| error.to_string())?
        }
        None => Auth::new(Token::new(config.token.clone()), config.actor.clone(), config.document_name()),
    };
    let socket = LiveSocket::connect(&config.url, auth).map_err(|error| error.to_string())?;
    Ok(Box::new(socket))
}
