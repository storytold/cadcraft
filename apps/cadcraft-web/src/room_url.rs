//! The URL a page names its shared session with (`?room=…&live=…&token=…&actor=…&role=…`).
//!
//! The desktop app reads the same values from `CADCRAFT_LIVE_*`; a browser has no environment, so
//! the page carries them in its query. The token is only the page's first credential: a cabinet
//! that mints one per dial (the desktop's `CADCRAFT_CABINET_*`) is the host's side and does not
//! change the room here.
//!
//! Parsing is plain and testable off the browser: `location.search` reaches [`parse`] as a string.

/// What a page asked for: the room, the relay endpoint, the credential and this window's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The document the relay serves (`room`).
    pub room: String,
    /// The relay's WebSocket endpoint (`live`), e.g. `ws://127.0.0.1:8087/ws`.
    pub live: String,
    /// The cabinet's token (`token`); a page never shows it.
    pub token: String,
    /// This window's display name (`actor`), `Me` when absent.
    pub actor: String,
    /// The join's role hint (`role`): `edit` (default), `comment` or `view`. The relay stamps the
    /// real one from the credential.
    pub role: &'static str,
    /// The cabinet commit endpoint (`cabinet`), when a Save should publish instead of download.
    pub cabinet: Option<String>,
}

/// Why the query does not name a session the page can join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// `room` is absent: the page stays single-user and this is not an error the user sees.
    Single,
    /// `room` is named but a required value is missing.
    Missing(&'static str),
}

impl Config {
    /// Every value the page needs, or why it has not got them.
    pub fn from_query(query: &str) -> Result<Option<Config>, String> {
        match parse(query) {
            Ok(config) => Ok(config),
            Err(ConfigError::Single) => Ok(None),
            Err(ConfigError::Missing(name)) => Err(format!("the page names a room but no {name}")),
        }
    }
}

/// The query's own parse: `%`-decoding, `+` as a space in values, the last repeated key wins.
fn parse(query: &str) -> Result<Option<Config>, ConfigError> {
    let mut values: Vec<(String, String)> = Vec::new();
    for pair in query.trim_start_matches('?').split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        values.push((decode(key), decode(value)));
    }
    let get = |name: &str| values.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value.clone());
    let Some(room) = get("room").filter(|room| !room.trim().is_empty()) else {
        return Err(ConfigError::Single);
    };
    let live = get("live").filter(|live| !live.trim().is_empty()).ok_or(ConfigError::Missing("live"))?;
    let token = get("token").filter(|token| !token.trim().is_empty()).ok_or(ConfigError::Missing("token"))?;
    let actor = get("actor").filter(|actor| !actor.trim().is_empty()).unwrap_or_else(|| "Me".to_owned());
    let role = match get("role").as_deref() {
        Some("view") | Some("View") | Some("viewer") => "view",
        Some("comment") | Some("Comment") => "comment",
        _ => "edit",
    };
    let cabinet = get("cabinet").filter(|cabinet| !cabinet.trim().is_empty()).map(|cabinet| cabinet.trim().to_owned());
    Ok(Some(Config { room: room.trim().to_owned(), live: live.trim().to_owned(), token: token.trim().to_owned(), actor, role, cabinet }))
}

/// `%41` and `+`: the two escapes `URLSearchParams` applies to a query value.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len() => match (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                (Some(high), Some(low)) => {
                    out.push(high * 16 + low);
                    index += 2;
                }
                _ => out.push(b'%'),
            },
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The query alone decides: no `room` keeps the editor single-user, a room without its relay
    /// is reported, and the role is only the hint the client named.
    #[test]
    fn a_page_names_its_room_and_its_endpoint() {
        assert_eq!(parse("?cpu&sample"), Err(ConfigError::Single));
        assert_eq!(parse("?room=plan.dxf"), Err(ConfigError::Missing("live")));
        assert_eq!(parse("?room=plan.dxf&live=ws://h:1/ws"), Err(ConfigError::Missing("token")));
        let config = parse("?cpu&room=plan.dxf&live=ws://h:1/ws&token=t&actor=Ann%20B&role=view").unwrap().unwrap();
        assert_eq!(config.room, "plan.dxf");
        assert_eq!(config.live, "ws://h:1/ws");
        assert_eq!(config.token, "t");
        assert_eq!(config.actor, "Ann B");
        assert_eq!(config.role, "view");
        assert_eq!(config.cabinet, None);
        assert_eq!(
            parse("?room=p&live=w&token=t&cabinet=http://cabinet.local/commit").unwrap().unwrap().cabinet.as_deref(),
            Some("http://cabinet.local/commit")
        );
    }

    /// Defaults: an absent actor is `Me`, an unknown or absent role is an editor. The room and the
    /// endpoint are trimmed so a pasted query with spaces still works.
    #[test]
    fn the_actor_and_the_role_have_single_user_defaults() {
        let config = parse("room=%20plan.dxf%20&live=%20ws://h/ws%20&token=t%20").unwrap().unwrap();
        assert_eq!(config.room, "plan.dxf");
        assert_eq!(config.live, "ws://h/ws");
        assert_eq!(config.token, "t");
        assert_eq!(config.actor, "Me");
        assert_eq!(config.role, "edit");
        assert_eq!(parse("?room=p&live=w&token=t&role=owner").unwrap().unwrap().role, "edit");
    }

    /// The last value of a repeated key wins, as `URLSearchParams` does, so a page that appends to
    /// its own query keeps the newest room.
    #[test]
    fn the_last_value_of_a_repeated_key_wins() {
        let config = parse("?room=old&room=new&live=ws://h/ws&token=t").unwrap().unwrap();
        assert_eq!(config.room, "new");
    }

    /// The page's own entry point: no room keeps the editor single-user instead of an error, and
    /// a room without its relay or credential says which value is missing.
    #[test]
    fn a_page_without_a_room_stays_single_user() {
        assert_eq!(Config::from_query("?cpu&sample"), Ok(None));
        assert_eq!(Config::from_query("?room=plan.dxf"), Err("the page names a room but no live".to_owned()));
        assert!(Config::from_query("?room=plan.dxf&live=ws://h/ws&token=t").unwrap().is_some());
    }
}
