//! SixM wire protocol, shared by the server and every client.
//!
//! Transport: one WebSocket per player.
//!   - Text frames carry JSON control messages: `{ "t": <type>, ... }`.
//!   - Binary frames carry entity state, which is sent many times per second
//!     and is therefore packed tightly (little-endian).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod command;

/// 2: `EntityState::model` widened to 64 bits (GTA VI model keys are 64-bit).
pub const PROTOCOL_VERSION: u32 = 2;
pub const DEFAULT_PORT: u16 = 30120;

pub const MAX_NAME_LENGTH: usize = 32;
pub const MAX_EVENT_NAME_LENGTH: usize = 128;
pub const MAX_JSON_FRAME: usize = 256 * 1024;

/// Event a client sends to run a command line it has no local handler for.
pub const COMMAND_EVENT: &str = "__sixm:command";

/// Binary frame types (first byte).
pub mod bin {
    /// client -> server: this player's own state.
    pub const STATE: u8 = 1;
    /// server -> client: states of the entities relevant to that client.
    pub const SNAPSHOT: u8 = 2;
    /// client -> server: one frame of this player's encoded voice.
    pub const VOICE: u8 = 3;
    /// server -> client: one frame of another player's voice, for those in voice range.
    pub const VOICE_FROM: u8 = 4;
}

/// Bit flags in [`EntityState::flags`].
pub mod flags {
    /// Each flag is written once, here: its constant and its entry in [`NAMED`] both come from this list.
    macro_rules! state_flags {
        ($($name:ident = bit $bit:literal;)*) => {
            $(pub const $name: u16 = 1 << $bit;)*

            /// Every flag with its name, for scripts (`PlayerFlags.IN_VEHICLE`).
            pub const NAMED: [(&str, u16); [$(stringify!($name)),*].len()] =
                [$((stringify!($name), $name)),*];
        };
    }

    state_flags! {
        IN_VEHICLE = bit 0;
        AIMING = bit 1;
        SHOOTING = bit 2;
        DEAD = bit 3;
        SPRINTING = bit 4;
    }
}

/// x y z | heading | vx vy vz | model | flags
pub const STATE_SIZE: usize = 12 + 4 + 12 + 8 + 2;
const STATE_HEADER: usize = 1 + 4; // type + seq
const SNAPSHOT_HEADER: usize = 1 + 4 + 2; // type + tick + count
const SNAPSHOT_ENTRY: usize = 2 + STATE_SIZE; // id + state

/// What is synchronised for one player.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EntityState {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Degrees.
    pub heading: f32,
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    /// Model key. GTA VI identifies models by 64-bit keys, not 32-bit hashes.
    pub model: u64,
    /// [`flags`] bitmask.
    pub flags: u16,
}

impl EntityState {
    /// A state is usable only if every float is finite.
    pub fn is_sane(&self) -> bool {
        [
            self.x,
            self.y,
            self.z,
            self.heading,
            self.vx,
            self.vy,
            self.vz,
        ]
        .iter()
        .all(|f| f.is_finite())
    }

    fn write(&self, out: &mut Vec<u8>) {
        for f in [
            self.x,
            self.y,
            self.z,
            self.heading,
            self.vx,
            self.vy,
            self.vz,
        ] {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&self.model.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
    }

    fn read(b: &[u8]) -> Self {
        let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        EntityState {
            x: f(0),
            y: f(4),
            z: f(8),
            heading: f(12),
            vx: f(16),
            vy: f(20),
            vz: f(24),
            model: u64::from_le_bytes([b[28], b[29], b[30], b[31], b[32], b[33], b[34], b[35]]),
            flags: u16::from_le_bytes([b[36], b[37]]),
        }
    }
}

/// client -> server.
pub fn encode_state(seq: u32, state: &EntityState) -> Vec<u8> {
    let mut out = Vec::with_capacity(STATE_HEADER + STATE_SIZE);
    out.push(bin::STATE);
    out.extend_from_slice(&seq.to_le_bytes());
    state.write(&mut out);
    out
}

/// `None` when the frame is malformed or holds a non-finite number.
pub fn decode_state(buf: &[u8]) -> Option<(u32, EntityState)> {
    if buf.len() != STATE_HEADER + STATE_SIZE || buf[0] != bin::STATE {
        return None;
    }
    let seq = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
    let state = EntityState::read(&buf[STATE_HEADER..]);
    state.is_sane().then_some((seq, state))
}

/// server -> client.
pub fn encode_snapshot<'a, I>(tick: u32, entities: I) -> Vec<u8>
where
    I: IntoIterator<Item = (u16, &'a EntityState)>,
{
    let mut out = Vec::with_capacity(SNAPSHOT_HEADER + 8 * SNAPSHOT_ENTRY);
    out.push(bin::SNAPSHOT);
    out.extend_from_slice(&tick.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    let mut count: u16 = 0;
    for (id, state) in entities {
        out.extend_from_slice(&id.to_le_bytes());
        state.write(&mut out);
        count += 1;
    }
    out[5..7].copy_from_slice(&count.to_le_bytes());
    out
}

/// `None` when the frame is malformed.
pub fn decode_snapshot(buf: &[u8]) -> Option<(u32, Vec<(u16, EntityState)>)> {
    if buf.len() < SNAPSHOT_HEADER || buf[0] != bin::SNAPSHOT {
        return None;
    }
    let tick = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
    let count = u16::from_le_bytes([buf[5], buf[6]]) as usize;
    if buf.len() != SNAPSHOT_HEADER + count * SNAPSHOT_ENTRY {
        return None;
    }
    let entities = buf[SNAPSHOT_HEADER..]
        .chunks_exact(SNAPSHOT_ENTRY)
        .map(|e| (u16::from_le_bytes([e[0], e[1]]), EntityState::read(&e[2..])))
        .collect();
    Some((tick, entities))
}

/// The most bytes of encoded audio one voice frame may carry.
pub const MAX_VOICE_PAYLOAD: usize = 1024;
const VOICE_HEADER: usize = 1 + 2; // type + seq
const VOICE_FROM_HEADER: usize = 1 + 2 + 2; // type + speaker + seq

/// client -> server. The payload is encoded audio the server does not look
/// into. `None` when it is empty or longer than [`MAX_VOICE_PAYLOAD`].
pub fn encode_voice(seq: u16, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.is_empty() || payload.len() > MAX_VOICE_PAYLOAD {
        return None;
    }
    let mut out = Vec::with_capacity(VOICE_HEADER + payload.len());
    out.push(bin::VOICE);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(payload);
    Some(out)
}

/// `None` when the frame is malformed, empty or too long.
pub fn decode_voice(buf: &[u8]) -> Option<(u16, &[u8])> {
    if buf.len() <= VOICE_HEADER
        || buf.len() > VOICE_HEADER + MAX_VOICE_PAYLOAD
        || buf[0] != bin::VOICE
    {
        return None;
    }
    Some((u16::from_le_bytes([buf[1], buf[2]]), &buf[VOICE_HEADER..]))
}

/// server -> client: `payload` as `speaker` sent it. `None` under the same
/// conditions as [`encode_voice`].
pub fn encode_voice_from(speaker: u16, seq: u16, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.is_empty() || payload.len() > MAX_VOICE_PAYLOAD {
        return None;
    }
    let mut out = Vec::with_capacity(VOICE_FROM_HEADER + payload.len());
    out.push(bin::VOICE_FROM);
    out.extend_from_slice(&speaker.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(payload);
    Some(out)
}

/// `(speaker, seq, payload)`; `None` when the frame is malformed, empty or too long.
pub fn decode_voice_from(buf: &[u8]) -> Option<(u16, u16, &[u8])> {
    if buf.len() <= VOICE_FROM_HEADER
        || buf.len() > VOICE_FROM_HEADER + MAX_VOICE_PAYLOAD
        || buf[0] != bin::VOICE_FROM
    {
        return None;
    }
    Some((
        u16::from_le_bytes([buf[1], buf[2]]),
        u16::from_le_bytes([buf[3], buf[4]]),
        &buf[VOICE_FROM_HEADER..],
    ))
}

/// One entry of the player list in a `welcome`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub id: u16,
    pub name: String,
}

/// A client-side script handed out in a `welcome`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientScript {
    pub file: String,
    pub code: String,
}

/// The client side of one resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientResource {
    pub name: String,
    pub scripts: Vec<ClientScript>,
}

/// JSON control messages. The `t` field selects the variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Msg {
    /// client -> server, must be the first frame.
    Hello {
        proto: u32,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// Both directions. `src` is set by the server (0 = the server itself).
    Event {
        name: String,
        #[serde(default)]
        args: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        src: Option<u16>,
    },
    /// client -> server.
    Ping {
        ts: f64,
    },
    /// server -> client, after an accepted `hello`.
    #[serde(rename_all = "camelCase")]
    Welcome {
        id: u16,
        /// The name the server accepted, after sanitising.
        name: String,
        server_name: String,
        tick_rate: u32,
        max_players: u32,
        /// Everyone already connected, not including the receiver.
        players: Vec<PlayerInfo>,
        resources: Vec<ClientResource>,
        /// How far a player's voice carries, in metres. Absent when the server
        /// relays no voice: a client must then send no `VOICE` frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice_range: Option<f32>,
    },
    /// server -> client, instead of `welcome`; the connection is closed after it.
    Reject {
        reason: String,
    },
    Join {
        id: u16,
        name: String,
    },
    Leave {
        id: u16,
        #[serde(default)]
        reason: String,
    },
    Pong {
        ts: f64,
    },
    /// server -> client, right before the server closes the connection.
    Kick {
        reason: String,
    },
}

impl Msg {
    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("control messages always serialise")
    }

    /// `None` when the text is too long or is not a valid control message.
    pub fn decode(text: &str) -> Option<Msg> {
        if text.len() > MAX_JSON_FRAME {
            return None;
        }
        serde_json::from_str(text).ok()
    }
}

/// Trim and bound a player-supplied display name; empty when nothing usable is left.
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).collect();
    cleaned
        .trim()
        .chars()
        .take(MAX_NAME_LENGTH)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_flag_is_one_bit_of_its_own_and_has_a_name() {
        let mut seen = 0u16;
        for (index, (name, bit)) in super::flags::NAMED.iter().enumerate() {
            assert_eq!(bit.count_ones(), 1, "{name} is not a single bit");
            assert_eq!(seen & bit, 0, "{name} shares its bit with another flag");
            assert!(
                super::flags::NAMED[..index]
                    .iter()
                    .all(|(other, _)| other != name),
                "{name} is named twice"
            );
            seen |= bit;
        }
        // The flags fill the low bits with no gap, as docs/protocol.md lists them.
        assert_eq!(seen, (1 << super::flags::NAMED.len()) - 1);
        assert_eq!(super::flags::IN_VEHICLE, 1);
        assert_eq!(super::flags::SPRINTING, 16);
    }

    use super::*;

    fn sample() -> EntityState {
        EntityState {
            x: 1.5,
            y: -2.25,
            z: 30.0,
            heading: 90.0,
            vx: 0.5,
            vy: 0.0,
            vz: -1.0,
            model: 0xA10B_B1F7_EDA7_D841,
            flags: flags::AIMING | flags::SPRINTING,
        }
    }

    #[test]
    fn state_round_trips_and_has_the_documented_size() {
        let buf = encode_state(7, &sample());
        assert_eq!(buf.len(), 43);
        assert_eq!(decode_state(&buf), Some((7, sample())));
    }

    #[test]
    fn state_bytes_are_pinned() {
        // Protocol v2 for seq 258 and the state below. v1 (0.1 and 0.2) had a 4-byte model here;
        // everything before the model is unchanged from the bytes the 0.1 implementation produced.
        let expected: [u8; 43] = [
            1, 2, 1, 0, 0, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 64, 64, 0, 0, 180, 66, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1, 5, 0,
        ];
        let state = EntityState {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            heading: 90.0,
            model: 0x0102_0304_0506_0708,
            flags: 5,
            ..Default::default()
        };
        assert_eq!(encode_state(258, &state), expected);
    }

    #[test]
    fn malformed_and_non_finite_states_are_refused() {
        let mut buf = encode_state(1, &sample());
        assert!(decode_state(&buf[..42]).is_none());
        buf[0] = bin::SNAPSHOT;
        assert!(decode_state(&buf).is_none());
        let nan = EntityState {
            x: f32::NAN,
            ..sample()
        };
        assert!(decode_state(&encode_state(1, &nan)).is_none());
        let inf = EntityState {
            vz: f32::INFINITY,
            ..sample()
        };
        assert!(decode_state(&encode_state(1, &inf)).is_none());
    }

    #[test]
    fn snapshot_round_trips() {
        let a = sample();
        let b = EntityState {
            x: 9.0,
            ..Default::default()
        };
        let buf = encode_snapshot(42, [(1u16, &a), (65535u16, &b)]);
        assert_eq!(buf.len(), 7 + 2 * 40);
        assert_eq!(decode_snapshot(&buf), Some((42, vec![(1, a), (65535, b)])));
        assert_eq!(decode_snapshot(&encode_snapshot(3, [])), Some((3, vec![])));
        assert!(decode_snapshot(&buf[..buf.len() - 1]).is_none());
    }

    #[test]
    fn voice_frames_round_trip_and_refuse_empty_or_oversized_audio() {
        let audio = [9u8, 8, 7];
        let up = encode_voice(513, &audio).unwrap();
        assert_eq!(up, [3, 1, 2, 9, 8, 7]);
        assert_eq!(decode_voice(&up), Some((513, &audio[..])));
        let down = encode_voice_from(7, 513, &audio).unwrap();
        assert_eq!(down, [4, 7, 0, 1, 2, 9, 8, 7]);
        assert_eq!(decode_voice_from(&down), Some((7, 513, &audio[..])));

        assert!(encode_voice(1, &[]).is_none());
        assert!(encode_voice(1, &[0; MAX_VOICE_PAYLOAD + 1]).is_none());
        assert!(encode_voice(1, &[0; MAX_VOICE_PAYLOAD]).is_some());
        assert!(encode_voice_from(1, 1, &[]).is_none());
        assert!(decode_voice(&up[..3]).is_none());
        assert!(decode_voice(&down).is_none());
        assert!(decode_voice_from(&up).is_none());
        assert!(decode_voice_from(&down[..5]).is_none());
        let mut long = vec![bin::VOICE, 0, 0];
        long.extend_from_slice(&[0; MAX_VOICE_PAYLOAD + 1]);
        assert!(decode_voice(&long).is_none());
    }

    #[test]
    fn a_welcome_names_the_voice_range_only_when_the_server_relays_voice() {
        let json = r#"{"t":"welcome","id":1,"name":"A","serverName":"S","tickRate":20,"maxPlayers":8,"players":[],"resources":[],"voiceRange":15.0}"#;
        let Some(Msg::Welcome { voice_range, .. }) = Msg::decode(json) else {
            panic!("not a welcome");
        };
        assert_eq!(voice_range, Some(15.0));
        let Some(Msg::Welcome { voice_range, .. }) =
            Msg::decode(&json.replace(r#","voiceRange":15.0"#, ""))
        else {
            panic!("not a welcome");
        };
        assert_eq!(voice_range, None);
    }

    #[test]
    fn control_messages_use_the_wire_field_names() {
        let hello = Msg::Hello {
            proto: PROTOCOL_VERSION,
            name: "Alice".into(),
            build: Some("x".into()),
            token: None,
        };
        assert_eq!(
            hello.encode(),
            r#"{"t":"hello","proto":2,"name":"Alice","build":"x"}"#
        );
        let welcome = Msg::Welcome {
            id: 2,
            name: "A".into(),
            server_name: "S".into(),
            tick_rate: 20,
            max_players: 32,
            players: vec![],
            resources: vec![],
            voice_range: None,
        };
        let json: Value = serde_json::from_str(&welcome.encode()).unwrap();
        assert!(json.get("voiceRange").is_none());
        assert_eq!(json["t"], "welcome");
        assert_eq!(json["serverName"], "S");
        assert_eq!(json["tickRate"], 20);
        assert_eq!(json["maxPlayers"], 32);
    }

    #[test]
    fn decode_accepts_what_0_1_clients_send() {
        assert_eq!(
            Msg::decode(r#"{"t":"event","name":"chat:send","args":["hi",1,null]}"#),
            Some(Msg::Event {
                name: "chat:send".into(),
                args: vec!["hi".into(), 1.into(), Value::Null],
                src: None
            })
        );
        assert_eq!(
            Msg::decode(r#"{"t":"event","name":"x"}"#),
            Some(Msg::Event {
                name: "x".into(),
                args: vec![],
                src: None
            })
        );
        assert_eq!(
            Msg::decode(r#"{"t":"ping","ts":1795597672181}"#),
            Some(Msg::Ping {
                ts: 1795597672181.0
            })
        );
        assert_eq!(
            Msg::decode(r#"{"t":"leave","id":3}"#),
            Some(Msg::Leave {
                id: 3,
                reason: String::new()
            })
        );
        assert!(Msg::decode("not json").is_none());
        assert!(Msg::decode(r#"{"t":"nope"}"#).is_none());
        assert!(Msg::decode(r#"{"name":"x"}"#).is_none());
        assert!(Msg::decode(&format!(
            r#"{{"t":"ping","ts":1,"pad":"{}"}}"#,
            "x".repeat(MAX_JSON_FRAME)
        ))
        .is_none());
    }

    #[test]
    fn names_are_cleaned_and_bounded() {
        assert_eq!(sanitize_name("  Alice\u{0}\n "), "Alice");
        assert_eq!(sanitize_name("\t\u{7f}"), "");
        assert_eq!(
            sanitize_name(&"x".repeat(100)).chars().count(),
            MAX_NAME_LENGTH
        );
    }
}
