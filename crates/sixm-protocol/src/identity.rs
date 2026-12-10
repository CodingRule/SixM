//! Player keys: a stable identifier the player holds, not one the network gives.
//!
//! A client keeps an Ed25519 key pair. When it connects, the server sends a
//! random challenge in the `Sixm-Challenge` header of its upgrade response. The
//! client signs that challenge together with the host it dialled and puts the
//! signature in its `hello`. A server that checks the signature adds
//! `key:<public key in hex>` to the player's identifiers. See docs/identity.md.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Response header of the WebSocket upgrade that carries the challenge.
pub const CHALLENGE_HEADER: &str = "sixm-challenge";

/// Prefix of the identifier a checked key gives.
pub const KEY_PREFIX: &str = "key:";

/// Longest host a proof may name, in bytes.
pub const MAX_HOST_LENGTH: usize = 255;

/// Signed in front of every proof, so a signature made for SixM cannot be
/// passed off as a signature over anything else, and the reverse.
const DOMAIN: &[u8] = b"SixM player key proof 1\0";

/// What a client sends in `hello` to show it holds a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proof {
    /// The public key, 64 hex digits.
    pub key: String,
    /// The host the client dialled, as it sent it in the `Host` header.
    pub host: String,
    /// The signature, 128 hex digits.
    pub sig: String,
}

/// Why a proof was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofError {
    /// A key or signature that is not hex of the right length, or not a valid key.
    Malformed,
    /// The signature does not match the key, the challenge and the host.
    BadSignature,
}

/// A player's key pair.
#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    /// A new key pair from the operating system's random source.
    pub fn generate() -> Result<Identity, getrandom::Error> {
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)?;
        Ok(Identity::from_secret(&secret))
    }

    pub fn from_secret(secret: &[u8; 32]) -> Identity {
        Identity {
            key: SigningKey::from_bytes(secret),
        }
    }

    /// The secret half, to store. Whoever has it is this player.
    pub fn secret(&self) -> [u8; 32] {
        self.key.to_bytes()
    }

    /// The public key in hex: what follows `key:` in the identifier.
    pub fn public_hex(&self) -> String {
        to_hex(self.key.verifying_key().as_bytes())
    }

    /// The identifier a server gives a player holding this key.
    pub fn identifier(&self) -> String {
        format!("{KEY_PREFIX}{}", self.public_hex())
    }

    /// Signs `challenge` for a connection to `host`.
    pub fn prove(&self, challenge: &str, host: &str) -> Proof {
        let sig = self.key.sign(&message(challenge, host));
        Proof {
            key: self.public_hex(),
            host: host.to_string(),
            sig: to_hex(&sig.to_bytes()),
        }
    }
}

impl std::fmt::Debug for Identity {
    // Never prints the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("key", &self.public_hex())
            .finish()
    }
}

impl Proof {
    /// Checks the signature against `challenge`. The caller still has to check
    /// that `host` names this server. Gives the identifier on success.
    pub fn verify(&self, challenge: &str) -> Result<String, ProofError> {
        let key: [u8; 32] = from_hex(&self.key).ok_or(ProofError::Malformed)?;
        let sig: [u8; 64] = from_hex(&self.sig).ok_or(ProofError::Malformed)?;
        if self.host.len() > MAX_HOST_LENGTH {
            return Err(ProofError::Malformed);
        }
        let key = VerifyingKey::from_bytes(&key).map_err(|_| ProofError::Malformed)?;
        // `verify_strict` also refuses small-order keys, whose signatures can
        // be made without the secret, and signatures altered after signing.
        key.verify_strict(
            &message(challenge, &self.host),
            &Signature::from_bytes(&sig),
        )
        .map_err(|_| ProofError::BadSignature)?;
        Ok(format!("{KEY_PREFIX}{}", to_hex(key.as_bytes())))
    }
}

/// A new challenge: 128 random bits as 32 hex digits.
pub fn challenge() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(to_hex(&bytes))
}

/// Whether `host` (as a proof names it) is `expected`, ignoring ASCII case. An
/// `expected` without a port matches any port.
pub fn host_matches(host: &str, expected: &str) -> bool {
    let host = host.trim();
    let expected = expected.trim();
    if host.eq_ignore_ascii_case(expected) {
        return true;
    }
    if has_port(expected) {
        return false;
    }
    match host.rsplit_once(':') {
        Some((name, port))
            if has_port(host) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            name.eq_ignore_ascii_case(expected)
        }
        _ => false,
    }
}

/// `example.com:443` and `[::1]:443` have a port; `example.com`, `[::1]` and
/// `::1` do not.
fn has_port(host: &str) -> bool {
    match host.strip_prefix('[') {
        Some(rest) => rest.contains("]:"),
        None => host.matches(':').count() == 1,
    }
}

fn message(challenge: &str, host: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(DOMAIN.len() + challenge.len() + 1 + host.len());
    m.extend_from_slice(DOMAIN);
    m.extend_from_slice(challenge.as_bytes());
    m.push(0);
    m.extend_from_slice(host.to_ascii_lowercase().as_bytes());
    m
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.as_bytes();
    if text.len() != N * 2 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; N];
    for (i, pair) in text.chunks(2).enumerate() {
        out[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alice() -> Identity {
        Identity::from_secret(&[7; 32])
    }

    #[test]
    fn a_proof_checks_against_its_challenge_and_gives_the_key_identifier() {
        let proof = alice().prove("00112233445566778899aabbccddeeff", "play.example.com:30120");
        assert_eq!(
            proof.verify("00112233445566778899aabbccddeeff"),
            Ok(alice().identifier())
        );
        assert!(alice().identifier().starts_with("key:"));
        assert_eq!(alice().identifier().len(), 4 + 64);
    }

    #[test]
    fn a_proof_fails_for_another_challenge_another_host_or_another_key() {
        let proof = alice().prove("aa", "play.example.com:30120");
        assert_eq!(proof.verify("ab"), Err(ProofError::BadSignature));

        let mut moved = proof.clone();
        moved.host = "other.example.com:30120".to_string();
        assert_eq!(moved.verify("aa"), Err(ProofError::BadSignature));

        let mut stolen = proof.clone();
        stolen.key = Identity::from_secret(&[8; 32]).public_hex();
        assert_eq!(stolen.verify("aa"), Err(ProofError::BadSignature));
    }

    #[test]
    fn the_host_is_signed_without_regard_to_case() {
        let proof = alice().prove("aa", "Play.Example.com:30120");
        let mut lower = proof.clone();
        lower.host = "play.example.com:30120".to_string();
        assert!(lower.verify("aa").is_ok());
    }

    #[test]
    fn malformed_keys_and_signatures_are_refused_before_any_check() {
        let good = alice().prove("aa", "h");
        for (key, sig) in [
            ("zz", good.sig.as_str()),
            (good.key.as_str(), "00"),
            (&good.key[..62], good.sig.as_str()),
            (good.key.as_str(), &"g".repeat(128)),
        ] {
            let proof = Proof {
                key: key.to_string(),
                host: "h".to_string(),
                sig: sig.to_string(),
            };
            assert_eq!(
                proof.verify("aa"),
                Err(ProofError::Malformed),
                "{key} {sig}"
            );
        }
        let long = Proof {
            host: "h".repeat(MAX_HOST_LENGTH + 1),
            ..good
        };
        assert_eq!(long.verify("aa"), Err(ProofError::Malformed));
    }

    #[test]
    fn a_key_keeps_its_identifier_through_its_stored_secret() {
        let first = Identity::generate().unwrap();
        let again = Identity::from_secret(&first.secret());
        assert_eq!(first.identifier(), again.identifier());
        assert_ne!(
            first.identifier(),
            Identity::generate().unwrap().identifier()
        );
        assert!(!format!("{first:?}").contains(&to_hex(&first.secret())));
    }

    #[test]
    fn challenges_are_new_each_time() {
        let a = challenge().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, challenge().unwrap());
    }

    #[test]
    fn hosts_match_by_name_and_by_port_when_one_is_given() {
        assert!(host_matches(
            "Play.example.com:30120",
            "play.example.com:30120"
        ));
        assert!(host_matches("play.example.com:443", "play.example.com"));
        assert!(host_matches("play.example.com", "play.example.com"));
        assert!(!host_matches(
            "play.example.com:443",
            "play.example.com:30120"
        ));
        assert!(!host_matches("evil.example.com:30120", "play.example.com"));
        assert!(host_matches("[::1]:30120", "[::1]"));
        assert!(!host_matches("[::1]:30120", "[::2]"));
        assert!(!host_matches("play.example.com:", "play.example.com"));
    }

    #[test]
    fn hex_round_trips_and_refuses_bad_digits_and_lengths() {
        let bytes: [u8; 4] = [0, 15, 160, 255];
        assert_eq!(to_hex(&bytes), "000fa0ff");
        assert_eq!(from_hex::<4>("000FA0ff"), Some(bytes));
        assert_eq!(from_hex::<4>("000fa0f"), None);
        assert_eq!(from_hex::<4>("000fa0fg"), None);
    }
}
