//! Open PINs (SPEC-STAGE2, "Verifying a contact with a PIN").
//!
//! A contact's PIN is a row of `pins`, keyed by the other device. An invite's PIN is a column
//! of its invite: the device is not known before someone knocks with it. A knock with the
//! invite reserves it for that device for 10 minutes, and only then is it open to that device.
//! The PIN never leaves the store but to the PIN check.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{LinkedVia, Store, contacts::upsert_accepted};
use crate::proto::msg::Card;

/// Three wrong tries end a PIN, and with it its invite.
pub const MAX_TRIES: u32 = 3;

/// The PIN the other device may check against now.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenPin {
    pub pin: String,
    /// The invite the PIN belongs to, by its secret's hash. `None` for a contact's PIN.
    pub invite: Option<String>,
    pub tries: u32,
}

impl std::fmt::Debug for OpenPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenPin").field("invite", &self.invite.is_some()).field("tries", &self.tries).finish()
    }
}

/// What a knock with an invite that has a PIN found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reserve {
    /// Reserved for this device until the time given.
    Reserved,
    /// Another device holds the reservation.
    Taken,
    /// Not an open invite with a PIN: unknown, used, expired, ended, or without PIN.
    NoPin,
}

/// An invite whose PIN failed, or that a device without the PIN check tried to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteNotice {
    pub key: String,
    pub at: String,
    /// The name on the card of the device that needs to update. `None` for a failed PIN.
    pub outdated_name: Option<String>,
}

impl Store {
    /// Stores an invite with a PIN.
    pub fn add_invite_with_pin(&self, secret_hash: &str, pin: &str, created_at: &str, expires_at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO invites (secret_hash, created_at, expires_at, pin) VALUES (?1, ?2, ?3, ?4)",
            params![secret_hash, created_at, expires_at, pin],
        )?;
        Ok(())
    }

    /// Whether the invite is open and needs a PIN.
    pub fn invite_needs_pin(&self, secret_hash: &str, now: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM invites WHERE secret_hash = ?1 AND pin IS NOT NULL AND used_at IS NULL
                   AND failed_at IS NULL AND expires_at > ?2",
                params![secret_hash, now],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Reserves an open invite with a PIN for `device_id` until `until`. The same device may
    /// renew its reservation; another one may take it once it has run out.
    pub fn reserve_invite(
        &self,
        secret_hash: &str,
        device_id: &str,
        card: &Card,
        until: &str,
        now: &str,
    ) -> Result<Reserve> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let row: Option<(Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT reserved_by, reserved_until FROM invites WHERE secret_hash = ?1 AND pin IS NOT NULL
                   AND used_at IS NULL AND failed_at IS NULL AND expires_at > ?2",
                params![secret_hash, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((by, by_until)) = row else { return Ok(Reserve::NoPin) };
        if let (Some(by), Some(by_until)) = (by, by_until)
            && by != device_id
            && by_until.as_str() > now
        {
            return Ok(Reserve::Taken);
        }
        tx.execute(
            "UPDATE invites SET reserved_by = ?2, reserved_until = ?3, reserved_card = ?4 WHERE secret_hash = ?1",
            params![secret_hash, device_id, until, serde_json::to_string(card)?],
        )?;
        tx.commit()?;
        Ok(Reserve::Reserved)
    }

    /// The PIN open to `device_id` now: its contact PIN, else an invite it has reserved.
    pub fn open_pin(&self, device_id: &str, now: &str) -> Result<Option<OpenPin>> {
        let conn = self.conn();
        let contact: Option<OpenPin> = conn
            .query_row(
                "SELECT pin, tries FROM pins WHERE device_id = ?1 AND expires_at > ?2 AND tries < ?3",
                params![device_id, now, MAX_TRIES],
                |r| Ok(OpenPin { pin: r.get(0)?, invite: None, tries: r.get(1)? }),
            )
            .optional()?;
        if contact.is_some() {
            return Ok(contact);
        }
        Ok(conn
            .query_row(
                "SELECT pin, secret_hash, pin_tries FROM invites
                 WHERE reserved_by = ?1 AND reserved_until > ?2 AND pin IS NOT NULL AND used_at IS NULL
                   AND failed_at IS NULL AND expires_at > ?2 AND pin_tries < ?3
                 ORDER BY reserved_until DESC LIMIT 1",
                params![device_id, now, MAX_TRIES],
                |r| Ok(OpenPin { pin: r.get(0)?, invite: Some(r.get(1)?), tries: r.get(2)? }),
            )
            .optional()?)
    }

    /// Opens a PIN for a contact, replacing an older one.
    pub fn set_contact_pin(&self, device_id: &str, pin: &str, expires_at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO pins (device_id, pin, invite_hash, tries, expires_at) VALUES (?1, ?2, NULL, 0, ?3)
             ON CONFLICT (device_id) DO UPDATE SET pin = excluded.pin, invite_hash = NULL, tries = 0,
                                                   expires_at = excluded.expires_at",
            params![device_id, pin, expires_at],
        )?;
        Ok(())
    }

    /// When the contact's open PIN runs out, if it has one.
    pub fn contact_pin_expiry(&self, device_id: &str, now: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT expires_at FROM pins WHERE device_id = ?1 AND expires_at > ?2 AND tries < ?3",
                params![device_id, now, MAX_TRIES],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Counts a wrong try of the PIN open to `device_id`. Returns the tries now, or `None` if no
    /// PIN is open. The third ends the PIN, and an invite with it.
    pub fn pin_wrong(&self, device_id: &str, pin: &OpenPin, now: &str) -> Result<Option<u32>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let tries: Option<u32> = match &pin.invite {
            None => {
                let tries: Option<u32> = tx
                    .query_row(
                        "UPDATE pins SET tries = tries + 1 WHERE device_id = ?1 RETURNING tries",
                        [device_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if tries.is_some_and(|t| t >= MAX_TRIES) {
                    tx.execute("DELETE FROM pins WHERE device_id = ?1", [device_id])?;
                }
                tries
            }
            Some(hash) => {
                let tries: Option<u32> = tx
                    .query_row(
                        "UPDATE invites SET pin_tries = pin_tries + 1 WHERE secret_hash = ?1 AND used_at IS NULL
                         RETURNING pin_tries",
                        [hash],
                        |r| r.get(0),
                    )
                    .optional()?;
                if tries.is_some_and(|t| t >= MAX_TRIES) {
                    tx.execute(
                        "UPDATE invites SET failed_at = ?2, reserved_by = NULL, reserved_until = NULL
                         WHERE secret_hash = ?1",
                        params![hash, now],
                    )?;
                }
                tries
            }
        };
        tx.commit()?;
        Ok(tries)
    }

    /// The PIN check with `device_id` succeeded: the PIN is used up and the contact verified.
    /// For an invite, the device is stored as accepted with the card of its knock, and the
    /// invite is marked used, in the same transaction. Returns false if the PIN is no longer
    /// open, and then nothing changed.
    pub fn pin_done(&self, device_id: &str, pin: &OpenPin, now: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        match &pin.invite {
            None => {
                if tx.execute("DELETE FROM pins WHERE device_id = ?1 AND tries < ?2", params![device_id, MAX_TRIES])?
                    != 1
                {
                    return Ok(false);
                }
                let n = tx.execute(
                    "UPDATE contacts SET verified_at = ?2, updated_at = ?2 WHERE device_id = ?1 AND state = 'accepted'",
                    params![device_id, now],
                )?;
                if n != 1 {
                    return Ok(false);
                }
            }
            Some(hash) => {
                let card: Option<Option<String>> = tx
                    .query_row(
                        "UPDATE invites SET used_at = ?2, used_by = ?3
                         WHERE secret_hash = ?1 AND reserved_by = ?3 AND used_at IS NULL AND failed_at IS NULL
                           AND expires_at > ?2
                         RETURNING reserved_card",
                        params![hash, now, device_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(card) = card else { return Ok(false) };
                let card: Option<Card> = card.and_then(|c| serde_json::from_str(&c).ok());
                upsert_accepted(&tx, device_id, card.as_ref(), Some(LinkedVia::Invite))?;
                tx.execute("UPDATE contacts SET verified_at = ?2 WHERE device_id = ?1", params![device_id, now])?;
                tx.execute("DELETE FROM pins WHERE device_id = ?1", [device_id])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Marks a contact as verified. The side that typed the PIN does this when B's `result`
    /// arrives.
    pub fn set_verified(&self, device_id: &str, now: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE contacts SET verified_at = ?2, updated_at = ?2 WHERE device_id = ?1 AND state = 'accepted'",
            params![device_id, now],
        )?;
        Ok(n == 1)
    }

    /// Notes that a device without the feature `pin` knocked with an invite that needs one.
    pub fn invite_outdated(&self, secret_hash: &str, name: &str, now: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE invites SET outdated_name = ?2, outdated_at = ?3 WHERE secret_hash = ?1 AND used_at IS NULL",
            params![secret_hash, name, now],
        )?;
        Ok(())
    }

    /// Invites that ended after three wrong PINs, or that a device without the PIN check tried
    /// to use, at or after `since`, newest first.
    pub fn invite_notices_since(&self, since: &str) -> Result<Vec<InviteNotice>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT secret_hash, failed_at, NULL FROM invites WHERE failed_at >= ?1
             UNION ALL
             SELECT secret_hash, outdated_at, outdated_name FROM invites
              WHERE outdated_at >= ?1 AND used_at IS NULL AND failed_at IS NULL
             ORDER BY 2 DESC LIMIT 5",
        )?;
        let rows = stmt
            .query_map([since], |r| {
                Ok(InviteNotice {
                    key: super::invite_key(&r.get::<_, String>(0)?),
                    at: r.get(1)?,
                    outdated_name: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Deletes contact PINs that ran out.
    pub fn expire_pins(&self, now: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM pins WHERE expires_at <= ?1 OR tries >= ?2", params![now, MAX_TRIES])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ContactState;

    const NOW: &str = "2026-12-07T10:00:00Z";
    const LATER: &str = "2026-12-07T10:05:00Z";
    const RESERVED: &str = "2026-12-07T10:10:00Z";
    const AFTER_RESERVATION: &str = "2026-12-07T10:11:00Z";
    const INVITE_END: &str = "2026-12-08T10:00:00Z";

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("klopf.db")).unwrap();
        (dir, store)
    }

    fn card(name: &str) -> Card {
        Card { name: name.into(), device: "Laptop".into(), card_version: 1 }
    }

    #[test]
    fn an_invite_pin_is_open_only_to_the_device_that_reserved_it() {
        let (_d, s) = store();
        s.add_invite_with_pin("h", "482913", NOW, INVITE_END).unwrap();
        s.add_invite("plain", NOW, INVITE_END).unwrap();
        assert!(s.invite_needs_pin("h", NOW).unwrap());
        assert!(!s.invite_needs_pin("plain", NOW).unwrap());
        assert_eq!(s.reserve_invite("plain", "anna", &card("Anna"), RESERVED, NOW).unwrap(), Reserve::NoPin);

        assert_eq!(s.open_pin("anna", NOW).unwrap(), None, "not before a knock");
        assert_eq!(s.reserve_invite("h", "anna", &card("Anna"), RESERVED, NOW).unwrap(), Reserve::Reserved);
        let open = s.open_pin("anna", NOW).unwrap().unwrap();
        assert_eq!((open.pin.as_str(), open.invite.as_deref(), open.tries), ("482913", Some("h"), 0));
        assert_eq!(s.open_pin("mallory", NOW).unwrap(), None);

        // Another device cannot take it while it is reserved, but can after.
        assert_eq!(s.reserve_invite("h", "mallory", &card("M"), RESERVED, LATER).unwrap(), Reserve::Taken);
        assert_eq!(s.reserve_invite("h", "anna", &card("Anna"), RESERVED, LATER).unwrap(), Reserve::Reserved);
        assert_eq!(s.open_pin("anna", AFTER_RESERVATION).unwrap(), None, "the reservation ran out");
        assert_eq!(
            s.reserve_invite("h", "mallory", &card("M"), "2026-12-07T10:21:00Z", AFTER_RESERVATION).unwrap(),
            Reserve::Reserved
        );
        assert_eq!(s.open_pin("anna", AFTER_RESERVATION).unwrap(), None);
        // The debug form shows no PIN.
        assert!(!format!("{open:?}").contains("482913"));
    }

    #[test]
    fn three_wrong_tries_end_an_invite() {
        let (_d, s) = store();
        s.add_invite_with_pin("h", "482913", NOW, INVITE_END).unwrap();
        s.reserve_invite("h", "anna", &card("Anna"), RESERVED, NOW).unwrap();
        for expected in 1..=2 {
            let open = s.open_pin("anna", NOW).unwrap().unwrap();
            assert_eq!(s.pin_wrong("anna", &open, NOW).unwrap(), Some(expected));
        }
        let open = s.open_pin("anna", NOW).unwrap().unwrap();
        assert_eq!(open.tries, 2);
        assert_eq!(s.pin_wrong("anna", &open, LATER).unwrap(), Some(3));
        assert_eq!(s.open_pin("anna", LATER).unwrap(), None);
        assert!(!s.invite_needs_pin("h", LATER).unwrap(), "the invite has ended");
        assert_eq!(s.reserve_invite("h", "anna", &card("Anna"), RESERVED, LATER).unwrap(), Reserve::NoPin);
        assert!(!s.accept_by_invite("h", "anna", &card("Anna"), LATER).unwrap(), "nor can it be used without PIN");
        assert!(!s.pin_done("anna", &open, LATER).unwrap(), "a late right answer does not count");
        assert!(s.contact("anna").unwrap().is_none());
        let notices = s.invite_notices_since(NOW).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!((notices[0].at.as_str(), notices[0].outdated_name.as_deref()), (LATER, None));
    }

    #[test]
    fn a_right_pin_for_an_invite_links_and_verifies() {
        let (_d, s) = store();
        s.add_invite_with_pin("h", "482913", NOW, INVITE_END).unwrap();
        s.reserve_invite("h", "anna", &card("Anna"), RESERVED, NOW).unwrap();
        let open = s.open_pin("anna", NOW).unwrap().unwrap();
        s.pin_wrong("anna", &open, NOW).unwrap();
        let open = s.open_pin("anna", NOW).unwrap().unwrap();
        assert!(s.pin_done("anna", &open, LATER).unwrap());
        let c = s.contact("anna").unwrap().unwrap();
        assert_eq!(c.state, ContactState::Accepted);
        assert_eq!((c.name.as_deref(), c.linked_via), (Some("Anna"), Some(LinkedVia::Invite)));
        assert_eq!(c.verified_at.as_deref(), Some(LATER));
        assert!(c.verified);
        assert!(!s.pin_done("anna", &open, LATER).unwrap(), "only once");
        assert_eq!(s.open_pin("anna", LATER).unwrap(), None);
    }

    #[test]
    fn a_plain_invite_is_still_used_without_pin_but_a_pin_invite_is_not() {
        let (_d, s) = store();
        s.add_invite_with_pin("h", "482913", NOW, INVITE_END).unwrap();
        // The knock path checks invite_needs_pin first; the store refuses on its own too.
        assert!(!s.accept_by_invite("h", "anna", &card("Anna"), NOW).unwrap());
        assert!(s.contact("anna").unwrap().is_none());
        assert!(s.invite_needs_pin("h", NOW).unwrap(), "and the invite stays open");
        s.add_invite("plain", NOW, INVITE_END).unwrap();
        assert!(s.accept_by_invite("plain", "anna", &card("Anna"), NOW).unwrap());
    }

    #[test]
    fn a_contact_pin_replaces_the_old_one_and_ends_after_three_tries() {
        let (_d, s) = store();
        s.accept("ben", Some(&card("Ben"))).unwrap();
        s.set_contact_pin("ben", "111111", LATER).unwrap();
        s.set_contact_pin("ben", "222222", RESERVED).unwrap();
        let open = s.open_pin("ben", NOW).unwrap().unwrap();
        assert_eq!((open.pin.as_str(), open.invite.as_deref()), ("222222", None));
        assert_eq!(s.contact_pin_expiry("ben", NOW).unwrap().as_deref(), Some(RESERVED));
        assert_eq!(s.open_pin("ben", AFTER_RESERVATION).unwrap(), None, "10 minutes");

        for t in 1..=3 {
            assert_eq!(s.pin_wrong("ben", &open, NOW).unwrap(), Some(t));
        }
        assert_eq!(s.open_pin("ben", NOW).unwrap(), None);
        assert_eq!(s.pin_wrong("ben", &open, NOW).unwrap(), None);
        assert!(!s.contact("ben").unwrap().unwrap().verified);
        assert!(s.invite_notices_since(NOW).unwrap().is_empty(), "a contact PIN is no invite");

        s.set_contact_pin("ben", "333333", RESERVED).unwrap();
        let open = s.open_pin("ben", NOW).unwrap().unwrap();
        assert_eq!(open.tries, 0, "a new PIN starts over");
        assert!(s.pin_done("ben", &open, NOW).unwrap());
        assert!(s.contact("ben").unwrap().unwrap().verified);
        assert_eq!(s.open_pin("ben", NOW).unwrap(), None);
    }

    #[test]
    fn a_contact_pin_needs_an_accepted_contact() {
        let (_d, s) = store();
        s.set_contact_pin("stranger", "111111", RESERVED).unwrap();
        let open = s.open_pin("stranger", NOW).unwrap().unwrap();
        assert!(!s.pin_done("stranger", &open, NOW).unwrap());
        assert!(s.contact("stranger").unwrap().is_none());
    }

    #[test]
    fn an_outdated_knock_is_noted() {
        let (_d, s) = store();
        s.add_invite_with_pin("h", "482913", NOW, INVITE_END).unwrap();
        s.invite_outdated("h", "Anna", LATER).unwrap();
        let n = s.invite_notices_since(NOW).unwrap();
        assert_eq!(n[0].outdated_name.as_deref(), Some("Anna"));
        assert!(s.invite_needs_pin("h", LATER).unwrap(), "the invite stays open");
    }

    #[test]
    fn deleting_a_contact_deletes_its_pin() {
        let (_d, s) = store();
        s.accept("ben", Some(&card("Ben"))).unwrap();
        s.set_contact_pin("ben", "111111", RESERVED).unwrap();
        s.delete_contact("ben").unwrap();
        assert_eq!(s.open_pin("ben", NOW).unwrap(), None);
        s.set_contact_pin("x", "111111", LATER).unwrap();
        assert_eq!(s.expire_pins(RESERVED).unwrap(), 1);
    }
}
