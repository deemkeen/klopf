//! The PIN check (SPEC-STAGE2, "Verifying a contact with a PIN"): SPAKE2 with `Ed25519Group`,
//! then a confirmation that names both devices.
//!
//! A is the side whose person types the PIN, B the side that created it. The password is the
//! six digits as ASCII, the identities are the two device IDs as 32 bytes each, A's first. Each
//! side takes both device IDs from its own key and from the connection, never from a frame.
//!
//! Nothing here logs, prints or formats a PIN or a key.

use data_encoding::HEXLOWER;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// How many digits a PIN has.
pub const DIGITS: usize = 6;

const LABEL_B: &[u8] = b"klopf-pin-b-1\n";
const LABEL_A: &[u8] = b"klopf-pin-a-1\n";

/// Six random decimal digits from the system's random source, the operating system's, read
/// for each PIN. A failure of that source is a panic, not a weaker PIN.
pub fn new_pin() -> String {
    use rand::RngExt as _;
    let mut system = rand::rand_core::UnwrapErr(rand::rngs::SysRng);
    format!("{:06}", system.random_range(0..1_000_000u32))
}

/// Exactly six ASCII digits.
pub fn is_pin(s: &str) -> bool {
    s.len() == DIGITS && s.bytes().all(|b| b.is_ascii_digit())
}

/// Takes what a person typed: digits with spaces between them, as the PIN is shown.
pub fn normalize(typed: &str) -> Option<String> {
    let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    is_pin(&digits).then_some(digits)
}

/// "482 913", as the UI shows a PIN.
pub fn spaced(pin: &str) -> String {
    if pin.len() == DIGITS { format!("{} {}", &pin[..3], &pin[3..]) } else { pin.to_owned() }
}

/// The two device IDs of one check, A's first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Devices {
    pub a: [u8; 32],
    pub b: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PinError {
    /// A message or confirmation that is not hex of the right form.
    #[error("the message of the PIN check is malformed")]
    Malformed,
    /// The PIN or a device ID differs between the two sides.
    #[error("the PIN is not right")]
    Wrong,
}

/// The key K that both sides agree on, with the devices it belongs to. Its bytes never leave
/// this module.
pub struct Key {
    k: Vec<u8>,
    devices: Devices,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    fn mac(&self, label: &[u8]) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.k).expect("HMAC takes a key of any size");
        mac.update(label);
        mac.update(&self.devices.a);
        mac.update(&self.devices.b);
        mac
    }

    fn confirm(&self, label: &[u8]) -> String {
        HEXLOWER.encode(&self.mac(label).finalize().into_bytes())
    }

    /// Compares a confirmation in constant time.
    fn check(&self, label: &[u8], confirm: &str) -> bool {
        let Ok(bytes) = HEXLOWER.decode(confirm.as_bytes()) else { return false };
        self.mac(label).verify_slice(&bytes).is_ok()
    }

    /// B's confirmation, sent in `pin.reply`.
    pub fn confirm_b(&self) -> String {
        self.confirm(LABEL_B)
    }

    /// A's confirmation, sent in `pin.confirm`.
    pub fn confirm_a(&self) -> String {
        self.confirm(LABEL_A)
    }

    /// B checks A's confirmation.
    pub fn check_a(&self, confirm: &str) -> bool {
        self.check(LABEL_A, confirm)
    }

    /// A checks B's confirmation.
    pub fn check_b(&self, confirm: &str) -> bool {
        self.check(LABEL_B, confirm)
    }
}

fn decode(hex: &str) -> Result<Vec<u8>, PinError> {
    // A SPAKE2 message of Ed25519Group is 33 bytes. Anything far larger is not one.
    if hex.len() > 256 {
        return Err(PinError::Malformed);
    }
    HEXLOWER.decode(hex.as_bytes()).map_err(|_| PinError::Malformed)
}

fn start(pin: &str, devices: Devices, a: bool) -> (Spake2<Ed25519Group>, Vec<u8>) {
    let password = Password::new(pin.as_bytes());
    let (id_a, id_b) = (Identity::new(&devices.a), Identity::new(&devices.b));
    if a {
        Spake2::<Ed25519Group>::start_a(&password, &id_a, &id_b)
    } else {
        Spake2::<Ed25519Group>::start_b(&password, &id_a, &id_b)
    }
}

/// A's side, between `pin.start` and `pin.reply`.
pub struct Started {
    state: Spake2<Ed25519Group>,
    devices: Devices,
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Started(..)")
    }
}

/// Step 1, at A: returns the state and the hex message for `pin.start`.
pub fn start_a(pin: &str, devices: Devices) -> (Started, String) {
    let (state, msg) = start(pin, devices, true);
    (Started { state, devices }, HEXLOWER.encode(&msg))
}

impl Started {
    /// Step 3, at A: finishes with B's message and checks B's confirmation. On success returns
    /// A's confirmation for `pin.confirm`. On [`PinError::Wrong`] A sends nothing more.
    pub fn finish(self, msg_b: &str, confirm_b: &str) -> Result<String, PinError> {
        let msg = decode(msg_b)?;
        let k = self.state.finish(&msg).map_err(|_| PinError::Malformed)?;
        let key = Key { k, devices: self.devices };
        if !key.check_b(confirm_b) {
            return Err(PinError::Wrong);
        }
        Ok(key.confirm_a())
    }
}

/// Step 2, at B: answers A's message. Returns the key to hold, and the hex message and the
/// confirmation for `pin.reply`.
pub fn answer_b(pin: &str, devices: Devices, msg_a: &str) -> Result<(Key, String, String), PinError> {
    let msg = decode(msg_a)?;
    let (state, own) = start(pin, devices, false);
    let k = state.finish(&msg).map_err(|_| PinError::Malformed)?;
    let key = Key { k, devices };
    let confirm = key.confirm_b();
    Ok((key, HEXLOWER.encode(&own), confirm))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> Devices {
        Devices { a: [1; 32], b: [2; 32] }
    }

    /// Runs the whole check. `a_view` and `b_view` are the device IDs each side takes from its
    /// own key and its connection.
    fn run(pin_a: &str, a_view: Devices, pin_b: &str, b_view: Devices) -> Result<bool, PinError> {
        let (started, msg_a) = start_a(pin_a, a_view);
        let (key_b, msg_b, confirm_b) = answer_b(pin_b, b_view, &msg_a)?;
        let confirm_a = started.finish(&msg_b, &confirm_b)?;
        Ok(key_b.check_a(&confirm_a))
    }

    #[test]
    fn the_right_pin_confirms_on_both_sides() {
        assert_eq!(run("482913", devices(), "482913", devices()), Ok(true));
    }

    #[test]
    fn a_wrong_pin_fails_at_a_before_a_sends_its_confirmation() {
        assert_eq!(run("482914", devices(), "482913", devices()), Err(PinError::Wrong));
    }

    #[test]
    fn a_wrong_confirmation_from_a_fails_at_b() {
        let (_, msg_a) = start_a("482913", devices());
        let (key_b, _, _) = answer_b("482913", devices(), &msg_a).unwrap();
        // A guess at A's confirmation, or B's own confirmation sent back.
        assert!(!key_b.check_a(&"00".repeat(32)));
        assert!(!key_b.check_a(&key_b.confirm_b()));
        assert!(!key_b.check_a("not hex"));
        assert!(!key_b.check_a(""));
    }

    #[test]
    fn swapped_device_ids_fail() {
        let swapped = Devices { a: devices().b, b: devices().a };
        assert_eq!(run("482913", devices(), "482913", swapped), Err(PinError::Wrong));
        assert_eq!(run("482913", swapped, "482913", devices()), Err(PinError::Wrong));
    }

    #[test]
    fn a_device_in_the_middle_fails_on_both_sides() {
        // M relays the frames. A sees M's device ID as B, and B sees M's as A.
        let m = [9; 32];
        let a_view = Devices { a: [1; 32], b: m };
        let b_view = Devices { a: m, b: [2; 32] };
        assert_eq!(run("482913", a_view, "482913", b_view), Err(PinError::Wrong));
        // B's side alone: even if A's confirmation were passed on, it does not fit.
        let (started, msg_a) = start_a("482913", a_view);
        let (key_b, msg_b, _) = answer_b("482913", b_view, &msg_a).unwrap();
        let (key_a_fake, _, _) = answer_b("482913", a_view, &msg_a).unwrap();
        let _ = started.finish(&msg_b, &key_a_fake.confirm_b());
        assert!(!key_b.check_a(&key_a_fake.confirm_a()));
    }

    #[test]
    fn malformed_messages_are_refused() {
        let (started, _) = start_a("482913", devices());
        assert_eq!(started.finish("zz", "00").unwrap_err(), PinError::Malformed);
        assert_eq!(answer_b("482913", devices(), "abc").unwrap_err(), PinError::Malformed);
        assert_eq!(answer_b("482913", devices(), &"00".repeat(200)).unwrap_err(), PinError::Malformed);
        assert!(answer_b("482913", devices(), &"00".repeat(10)).is_err());
    }

    #[test]
    fn confirmations_name_the_devices_in_order() {
        let (started, msg_a) = start_a("111111", devices());
        let (key_b, msg_b, confirm_b) = answer_b("111111", devices(), &msg_a).unwrap();
        assert_ne!(key_b.confirm_a(), key_b.confirm_b());
        assert_eq!(confirm_b.len(), 64);
        let confirm_a = started.finish(&msg_b, &confirm_b).unwrap();
        assert_eq!(confirm_a, key_b.confirm_a());
    }

    #[test]
    fn pins_are_six_digits() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let p = new_pin();
            assert!(is_pin(&p), "{}", p.len());
            seen.insert(p);
        }
        assert!(seen.len() > 190, "200 PINs from the system's random source repeat rarely");
        assert!(!is_pin("12345"));
        assert!(!is_pin("1234567"));
        assert!(!is_pin("12345a"));
        assert!(!is_pin("١٢٣٤٥٦"), "only ASCII digits");
        assert_eq!(normalize(" 482 913 ").as_deref(), Some("482913"));
        assert_eq!(normalize("48291"), None);
        assert_eq!(spaced("482913"), "482 913");
    }

    #[test]
    fn nothing_secret_is_in_debug_output() {
        let (started, msg_a) = start_a("482913", devices());
        let (key, _, _) = answer_b("482913", devices(), &msg_a).unwrap();
        assert_eq!(format!("{key:?}"), "Key(..)");
        assert_eq!(format!("{started:?}"), "Started(..)");
    }
}
