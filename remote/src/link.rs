use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::channel::Key;

const SCHEME: &str = "localstudio";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Access {
    pub id: String,
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingLink {
    pub key: Key,
    pub name: String,
    pub code: String,
    pub routes: Vec<String>,
    pub access: Option<Access>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    NotALink,
    NoKey,
    NoCode,
    NoRoute,
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotALink => "This is not a Local Studio pairing link.",
            Self::NoKey => "The pairing link has no host key. Copy the whole link.",
            Self::NoCode => "The pairing link has no code. Copy the whole link.",
            Self::NoRoute => "The pairing link names no address to reach the host at.",
        })
    }
}

impl std::error::Error for LinkError {}

#[must_use]
pub fn key_text(key: &Key) -> String {
    URL_SAFE_NO_PAD.encode(key)
}

#[must_use]
pub fn parse_key(text: &str) -> Option<Key> {
    URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()
}

impl fmt::Display for PairingLink {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("k", &key_text(&self.key)).append_pair("c", &self.code).append_pair("n", &self.name);
        for route in &self.routes {
            query.append_pair("u", route);
        }
        if let Some(access) = &self.access {
            query.append_pair("i", &access.id).append_pair("s", &access.secret);
        }
        write!(formatter, "{SCHEME}://pair?{}", query.finish())
    }
}

impl std::str::FromStr for PairingLink {
    type Err = LinkError;

    fn from_str(text: &str) -> Result<Self, LinkError> {
        let url = Url::parse(text.trim()).ok().ok_or(LinkError::NotALink)?;
        if url.scheme() != SCHEME || url.host_str() != Some("pair") {
            return Err(LinkError::NotALink);
        }
        let (mut key, mut code, mut name, mut routes) = (None, None, String::new(), Vec::new());
        let (mut id, mut secret) = (None, None);
        for (field, value) in url.query_pairs() {
            match field.as_ref() {
                "k" => key = parse_key(&value),
                "c" => code = Some(value.into_owned()),
                "n" => name = value.into_owned(),
                "u" => routes.extend(route(&value)),
                "i" => id = Some(value.into_owned()),
                "s" => secret = Some(value.into_owned()),
                _ => {}
            }
        }
        if routes.is_empty() {
            return Err(LinkError::NoRoute);
        }
        Ok(Self {
            key: key.ok_or(LinkError::NoKey)?,
            code: code.filter(|code| !code.is_empty()).ok_or(LinkError::NoCode)?,
            name,
            routes,
            access: id.zip(secret).map(|(id, secret)| Access { id, secret }),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Offer {
    pub name: String,
    pub routes: Vec<String>,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn read_link(link: &str) -> Option<Offer> {
    link.parse::<PairingLink>().ok().map(|link| Offer { name: link.name, routes: link.routes })
}

#[must_use]
pub fn route(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    let url = Url::parse(text).ok()?;
    url.host_str()?;
    match url.scheme() {
        "ws" | "wss" => Some(text.to_owned()),
        "http" => text.strip_prefix("http").map(|rest| format!("ws{rest}")),
        "https" => text.strip_prefix("https").map(|rest| format!("wss{rest}")),
        _ => None,
    }
}
