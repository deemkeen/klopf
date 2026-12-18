//! The profile picture: your own, and the ones contacts send with their card.
//!
//! Only PNG, JPEG and WebP, told by their first bytes, never by a name or a type someone gives.
//! A picture fits into one frame with its card, so it may have at most [`MAX_BYTES`]. The web
//! UI shrinks a photo in the browser before it sends it; the CLI, the API and the MCP servers
//! take a picture that is small enough, and say so otherwise. A picture from an agent of
//! `klopf mcp` only waits for the person's OK, see [`propose`].

use data_encoding::BASE64;

use super::Shared;
use crate::store::keys;

/// The most a picture may have, so that it travels in base64 with its card in one frame.
pub const MAX_BYTES: usize = 45 * 1024;

/// The media types a picture may have.
const TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    #[error("The picture is empty.")]
    Empty,
    #[error(
        "The picture is larger than 45 KB. Choose it in the web UI, which makes it smaller, or make it 256 by 256 pixels."
    )]
    TooLarge,
    #[error("Klopf takes a PNG, JPEG or WebP picture.")]
    NotAPicture,
}

/// The media type of a picture Klopf takes, or why it does not.
pub fn check(bytes: &[u8]) -> Result<&'static str, Invalid> {
    if bytes.is_empty() {
        return Err(Invalid::Empty);
    }
    if bytes.len() > MAX_BYTES {
        return Err(Invalid::TooLarge);
    }
    let kind = infer::get(bytes).map(|t| t.mime_type()).unwrap_or_default();
    TYPES.iter().copied().find(|t| *t == kind).ok_or(Invalid::NotAPicture)
}

/// The own picture and its media type.
pub fn own(shared: &Shared) -> anyhow::Result<Option<(Vec<u8>, String)>> {
    let s = &shared.store;
    let (Some(b64), Some(kind)) = (s.setting(keys::PICTURE)?, s.setting(keys::PICTURE_TYPE)?) else {
        return Ok(None);
    };
    Ok(BASE64.decode(b64.as_bytes()).ok().filter(|b| !b.is_empty()).map(|b| (b, kind)))
}

/// The own picture as it travels with the card.
pub fn own_for_card(shared: &Shared) -> anyhow::Result<Option<String>> {
    Ok(own(shared)?.map(|(b, _)| BASE64.encode(&b)))
}

/// Sets or, with `None`, removes the own picture. A change raises the card version, so that
/// every linked contact gets it by itself.
pub fn set_own(shared: &Shared, bytes: Option<&[u8]>) -> anyhow::Result<Result<(), Invalid>> {
    let s = &shared.store;
    let before = own(shared)?;
    match bytes {
        Some(b) => {
            let kind = match check(b) {
                Ok(k) => k,
                Err(e) => return Ok(Err(e)),
            };
            if before.as_ref().is_some_and(|(old, _)| old.as_slice() == b) {
                return Ok(Ok(()));
            }
            s.set_setting(keys::PICTURE, &BASE64.encode(b))?;
            s.set_setting(keys::PICTURE_TYPE, kind)?;
        }
        None => {
            if before.is_none() {
                return Ok(Ok(()));
            }
            s.delete_setting(keys::PICTURE)?;
            s.delete_setting(keys::PICTURE_TYPE)?;
        }
    }
    let v: u32 = s.setting(keys::CARD_VERSION)?.and_then(|v| v.parse().ok()).unwrap_or(1);
    s.set_setting(keys::CARD_VERSION, &(v + 1).to_string())?;
    shared.wake_cards();
    shared.bump();
    Ok(Ok(()))
}

/// What an agent proposes: a picture, or none for removing it.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub agent: String,
    pub picture: Option<Vec<u8>>,
}

/// An agent proposes a new picture, or with `None` no picture. It waits for the person, who
/// decides in Klopf's conversation; a new proposal takes the place of the one before.
pub fn propose(shared: &Shared, agent: &str, bytes: Option<&[u8]>) -> anyhow::Result<Result<(), Invalid>> {
    let encoded = match bytes {
        Some(b) => match check(b) {
            Ok(_) => BASE64.encode(b),
            Err(e) => return Ok(Err(e)),
        },
        None => String::new(),
    };
    shared.store.set_setting(keys::PICTURE_PROPOSED, &encoded)?;
    shared.store.set_setting(keys::PICTURE_PROPOSED_BY, agent)?;
    shared.bump();
    Ok(Ok(()))
}

/// The proposal that waits, if any.
pub fn proposal(shared: &Shared) -> anyhow::Result<Option<Proposal>> {
    let s = &shared.store;
    let (Some(b64), Some(agent)) = (s.setting(keys::PICTURE_PROPOSED)?, s.setting(keys::PICTURE_PROPOSED_BY)?) else {
        return Ok(None);
    };
    let picture = match b64.as_str() {
        "" => None,
        b64 => match BASE64.decode(b64.as_bytes()) {
            Ok(b) if check(&b).is_ok() => Some(b),
            _ => return Ok(None),
        },
    };
    Ok(Some(Proposal { agent, picture }))
}

/// The person takes the proposal or declines it. False if none waits.
pub fn decide(shared: &Shared, take: bool) -> anyhow::Result<bool> {
    let Some(p) = proposal(shared)? else { return Ok(false) };
    shared.store.delete_setting(keys::PICTURE_PROPOSED)?;
    shared.store.delete_setting(keys::PICTURE_PROPOSED_BY)?;
    if take {
        // It was checked when it came.
        let _ = set_own(shared, p.picture.as_deref())?;
    }
    shared.bump();
    Ok(true)
}

/// A picture that came with a contact's card: kept only if Klopf takes it.
pub fn received(b64: Option<&str>) -> Option<(Vec<u8>, &'static str)> {
    let bytes = BASE64.decode(b64?.as_bytes()).ok()?;
    let kind = check(&bytes).ok()?;
    Some((bytes, kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];

    #[test]
    fn only_small_pictures_of_three_kinds() {
        assert_eq!(check(PNG), Ok("image/png"));
        assert_eq!(check(&[0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F']), Ok("image/jpeg"));
        assert_eq!(check(b""), Err(Invalid::Empty));
        assert_eq!(check(br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#), Err(Invalid::NotAPicture));
        assert_eq!(check(b"GIF89a......"), Err(Invalid::NotAPicture));
        let mut big = PNG.to_vec();
        big.resize(MAX_BYTES + 1, 0);
        assert_eq!(check(&big), Err(Invalid::TooLarge));
        assert!(received(Some("not base64!")).is_none());
        assert_eq!(received(Some(&BASE64.encode(PNG))).map(|(_, k)| k), Some("image/png"));
    }
}
