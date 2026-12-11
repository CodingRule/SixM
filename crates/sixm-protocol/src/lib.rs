//! SixM wire protocol, shared by the server and every client.
//!
//! Transport: one WebSocket per player, and UDP datagrams beside it.
//!   - Text frames carry JSON control messages: `{ "t": <type>, ... }`.
//!   - Binary frames carry entity state, which is sent many times per second
//!     and is therefore packed tightly (little-endian).
//!   - The same binary frames may go in UDP datagrams instead ([`udp`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod command;
pub mod udp;

/// 3: snapshot entries carry only the fields that changed since the previous
/// snapshot sent to the same client ([`encode_snapshot`]).
/// 4: snapshots carry shared entities (vehicles) after the players.
/// 5: player entries carry the vehicle and seat the server gave them.
/// 6: snapshots name the snapshot they are written against (`base`), so
/// they can be decoded after a lost one, and may travel over UDP.
pub const PROTOCOL_VERSION: u32 = 6;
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
    /// client -> server: the state of a shared entity this client owns.
    pub const ENTITY_STATE: u8 = 3;
    /// client -> server: one frame of this player's encoded voice.
    pub const VOICE: u8 = 4;
    /// server -> client: one frame of another player's voice, for those in voice range.
    pub const VOICE_FROM: u8 = 5;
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
const SNAPSHOT_HEADER: usize = 1 + 4 + 4 + 2; // type + tick + base + count

/// Which fields a snapshot entry carries: one bit each, in this order in the
/// entry after its id and this mask.
pub mod fields {
    /// `x`, `y`, `z`: 12 bytes.
    pub const POSITION: u8 = 1 << 0;
    /// `heading`: 4 bytes.
    pub const HEADING: u8 = 1 << 1;
    /// `vx`, `vy`, `vz`: 12 bytes.
    pub const VELOCITY: u8 = 1 << 2;
    /// `model`: 8 bytes.
    pub const MODEL: u8 = 1 << 3;
    /// `flags`: 2 bytes.
    pub const FLAGS: u8 = 1 << 4;
    /// `vehicle` and `seat`: 3 bytes.
    pub const SEAT: u8 = 1 << 5;
    /// Every field: an entity the client has no state for yet.
    pub const ALL: u8 = POSITION | HEADING | VELOCITY | MODEL | FLAGS | SEAT;
}

/// Which fields a shared entity's snapshot entry carries, as [`fields`] does
/// for players.
pub mod entity_fields {
    /// `x`, `y`, `z`: 12 bytes.
    pub const POSITION: u8 = 1 << 0;
    /// `yaw`, `pitch`, `roll`: 12 bytes.
    pub const ROTATION: u8 = 1 << 1;
    /// `vx`, `vy`, `vz`: 12 bytes.
    pub const VELOCITY: u8 = 1 << 2;
    /// `wx`, `wy`, `wz`: 12 bytes.
    pub const ANGULAR: u8 = 1 << 3;
    /// `model`: 8 bytes.
    pub const MODEL: u8 = 1 << 4;
    /// `owner`: 2 bytes.
    pub const OWNER: u8 = 1 << 5;
    /// `flags`: 2 bytes.
    pub const FLAGS: u8 = 1 << 6;
    /// Every field.
    pub const ALL: u8 = POSITION | ROTATION | VELOCITY | ANGULAR | MODEL | OWNER | FLAGS;
}

/// The state of a shared entity, such as a vehicle (see docs/vehicles.md).
/// Entity ids are their own space, apart from player ids.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SharedEntity {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Degrees.
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    /// Velocity, metres per second.
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    /// Angular velocity, degrees per second.
    pub wx: f32,
    pub wy: f32,
    pub wz: f32,
    /// Model key; `0` when unknown.
    pub model: u64,
    /// The player who simulates it; `0` is the server.
    pub owner: u16,
    pub flags: u16,
}

impl SharedEntity {
    /// Usable only if every float is finite.
    pub fn is_sane(&self) -> bool {
        self.floats().iter().all(|f| f.is_finite())
    }

    fn floats(&self) -> [f32; 12] {
        [
            self.x, self.y, self.z, self.yaw, self.pitch, self.roll, self.vx, self.vy, self.vz,
            self.wx, self.wy, self.wz,
        ]
    }
}

/// What a client last received: the baseline the next snapshot to it is
/// written against. Ids absent from it are new to it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Baseline {
    pub players: std::collections::HashMap<u16, EntityState>,
    pub entities: std::collections::HashMap<u16, SharedEntity>,
}

impl Baseline {
    pub fn is_empty(&self) -> bool {
        self.players.is_empty() && self.entities.is_empty()
    }
}

/// How many snapshots a [`History`] keeps: 1.6 s at 20 Hz.
pub const HISTORY_LENGTH: usize = 32;

/// The last [`HISTORY_LENGTH`] snapshots sent to a client (on the server) or
/// applied by it (on the client), oldest first, each as the baseline a later
/// snapshot may be written against.
#[derive(Debug, Clone, Default)]
pub struct History {
    entries: std::collections::VecDeque<(u32, Baseline, bool)>,
}

impl History {
    /// Add the snapshot of `tick`; `sure` records that it cannot be lost
    /// (it went over the WebSocket). The oldest goes when the history is full.
    pub fn push(&mut self, tick: u32, baseline: Baseline, sure: bool) {
        if self.entries.len() == HISTORY_LENGTH {
            self.entries.pop_front();
        }
        self.entries.push_back((tick, baseline, sure));
    }

    /// The snapshot of `tick`, if it is still kept.
    pub fn get(&self, tick: u32) -> Option<&Baseline> {
        self.entries
            .iter()
            .rev()
            .find(|(t, _, _)| *t == tick)
            .map(|(_, b, _)| b)
    }

    /// The newest snapshot: its tick, itself, and whether it was sure to arrive.
    pub fn latest(&self) -> Option<(u32, &Baseline, bool)> {
        self.entries.back().map(|(t, b, sure)| (*t, b, *sure))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Serial-number order for ticks and sequence numbers: `a` is newer than `b`
/// when it is less than half the `u32` range ahead, which keeps working
/// across the wrap from `0xFFFF_FFFF` to `0`.
pub fn newer(a: u32, b: u32) -> bool {
    let ahead = a.wrapping_sub(b);
    ahead != 0 && ahead < 0x8000_0000
}

/// A decoded snapshot: the full state of everything in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub tick: u32,
    /// The snapshot this one was written against; 0 for none.
    pub base: u32,
    pub players: Vec<(u16, EntityState)>,
    pub entities: Vec<(u16, SharedEntity)>,
}

impl Snapshot {
    /// The baseline the next snapshot is written against: this one.
    pub fn baseline(&self) -> Baseline {
        Baseline {
            players: self.players.iter().copied().collect(),
            entities: self.entities.iter().copied().collect(),
        }
    }
}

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
    /// The shared entity (vehicle) the player sits in, `0` for none. Set by
    /// the server from the seats it gave, never read from a `STATE` frame.
    pub vehicle: u16,
    /// The seat in that vehicle: `0` is the driver's.
    pub seat: u8,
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
            vehicle: 0,
            seat: 0,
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

/// The fields of `now` that differ from `before`, bit for bit (a float that
/// went from 0.0 to -0.0 counts as changed).
fn changed(before: &EntityState, now: &EntityState) -> u8 {
    let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
    let mut mask = 0;
    if !same(&[before.x, before.y, before.z], &[now.x, now.y, now.z]) {
        mask |= fields::POSITION;
    }
    if before.heading.to_bits() != now.heading.to_bits() {
        mask |= fields::HEADING;
    }
    if !same(
        &[before.vx, before.vy, before.vz],
        &[now.vx, now.vy, now.vz],
    ) {
        mask |= fields::VELOCITY;
    }
    if before.model != now.model {
        mask |= fields::MODEL;
    }
    if before.flags != now.flags {
        mask |= fields::FLAGS;
    }
    if (before.vehicle, before.seat) != (now.vehicle, now.seat) {
        mask |= fields::SEAT;
    }
    mask
}

fn bits_differ(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).any(|(x, y)| x.to_bits() != y.to_bits())
}

/// The fields of `now` that differ from `before`, bit for bit.
fn entity_changed(before: &SharedEntity, now: &SharedEntity) -> u8 {
    use entity_fields::*;
    let (b, n) = (before.floats(), now.floats());
    let mut mask = 0;
    for (bit, range) in [
        (POSITION, 0..3),
        (ROTATION, 3..6),
        (VELOCITY, 6..9),
        (ANGULAR, 9..12),
    ] {
        if bits_differ(&b[range.clone()], &n[range]) {
            mask |= bit;
        }
    }
    if before.model != now.model {
        mask |= MODEL;
    }
    if before.owner != now.owner {
        mask |= OWNER;
    }
    if before.flags != now.flags {
        mask |= FLAGS;
    }
    mask
}

/// server -> client. Each entry carries the fields that changed since
/// `baseline` (all of them for an id not in it), so a player standing still
/// costs 3 bytes instead of 40. The players come first, then the shared
/// entities, each part with its own count. `base` is the tick of the snapshot
/// `baseline` is, or 0 for an empty one: the receiver decodes against the
/// snapshot of that tick, which it must still have ([`History`]).
pub fn encode_snapshot<'a, 'b, P, E>(
    tick: u32,
    base: u32,
    players: P,
    entities: E,
    baseline: &Baseline,
) -> Vec<u8>
where
    P: IntoIterator<Item = (u16, &'a EntityState)>,
    E: IntoIterator<Item = (u16, &'b SharedEntity)>,
{
    let mut out = Vec::with_capacity(SNAPSHOT_HEADER + 2 + 8 * (3 + STATE_SIZE));
    out.push(bin::SNAPSHOT);
    out.extend_from_slice(&tick.to_le_bytes());
    out.extend_from_slice(&base.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    let floats = |out: &mut Vec<u8>, values: &[f32]| {
        for f in values {
            out.extend_from_slice(&f.to_le_bytes());
        }
    };
    let mut count: u16 = 0;
    for (id, s) in players {
        let mask = baseline
            .players
            .get(&id)
            .map_or(fields::ALL, |before| changed(before, s));
        out.extend_from_slice(&id.to_le_bytes());
        out.push(mask);
        if mask & fields::POSITION != 0 {
            floats(&mut out, &[s.x, s.y, s.z]);
        }
        if mask & fields::HEADING != 0 {
            floats(&mut out, &[s.heading]);
        }
        if mask & fields::VELOCITY != 0 {
            floats(&mut out, &[s.vx, s.vy, s.vz]);
        }
        if mask & fields::MODEL != 0 {
            out.extend_from_slice(&s.model.to_le_bytes());
        }
        if mask & fields::FLAGS != 0 {
            out.extend_from_slice(&s.flags.to_le_bytes());
        }
        if mask & fields::SEAT != 0 {
            out.extend_from_slice(&s.vehicle.to_le_bytes());
            out.push(s.seat);
        }
        count += 1;
    }
    out[9..11].copy_from_slice(&count.to_le_bytes());

    let at = out.len();
    out.extend_from_slice(&[0, 0]);
    let mut count: u16 = 0;
    for (id, e) in entities {
        use entity_fields::*;
        let mask = baseline
            .entities
            .get(&id)
            .map_or(ALL, |before| entity_changed(before, e));
        out.extend_from_slice(&id.to_le_bytes());
        out.push(mask);
        let f = e.floats();
        for (bit, range) in [
            (POSITION, 0..3),
            (ROTATION, 3..6),
            (VELOCITY, 6..9),
            (ANGULAR, 9..12),
        ] {
            if mask & bit != 0 {
                floats(&mut out, &f[range]);
            }
        }
        if mask & MODEL != 0 {
            out.extend_from_slice(&e.model.to_le_bytes());
        }
        if mask & OWNER != 0 {
            out.extend_from_slice(&e.owner.to_le_bytes());
        }
        if mask & FLAGS != 0 {
            out.extend_from_slice(&e.flags.to_le_bytes());
        }
        count += 1;
    }
    out[at..at + 2].copy_from_slice(&count.to_le_bytes());
    out
}

const ENTITY_STATE_SIZE: usize = 1 + 2 + 2 + 12 * 4 + 8 + 2;

/// client -> server: the state of shared entity `id`, as its owner simulates
/// it. `epoch` is the one the server gave in `own`; the server drops a state
/// with any other. The owner field is not sent: the server knows it.
pub fn encode_entity_state(id: u16, epoch: u16, e: &SharedEntity) -> Vec<u8> {
    let mut out = Vec::with_capacity(ENTITY_STATE_SIZE);
    out.push(bin::ENTITY_STATE);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&epoch.to_le_bytes());
    for f in e.floats() {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out.extend_from_slice(&e.model.to_le_bytes());
    out.extend_from_slice(&e.flags.to_le_bytes());
    out
}

/// `(id, epoch, state)`, or `None` when the frame is malformed or holds a
/// non-finite number. The state's `owner` is left at 0.
pub fn decode_entity_state(buf: &[u8]) -> Option<(u16, u16, SharedEntity)> {
    if buf.len() != ENTITY_STATE_SIZE || buf[0] != bin::ENTITY_STATE {
        return None;
    }
    let mut r = Reader { buf, at: 1 };
    let id = r.u16()?;
    let epoch = r.u16()?;
    let [x, y, z, yaw, pitch, roll, vx, vy, vz, wx, wy, wz]: [f32; 12] = r.floats()?;
    let e = SharedEntity {
        x,
        y,
        z,
        yaw,
        pitch,
        roll,
        vx,
        vy,
        vz,
        wx,
        wy,
        wz,
        model: r.u64()?,
        owner: 0,
        flags: r.u16()?,
    };
    e.is_sane().then_some((id, epoch, e))
}

/// Reads bytes off the front of a frame.
struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let bytes = self.buf.get(self.at..self.at + n)?;
        self.at += n;
        Some(bytes)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u64(&mut self) -> Option<u64> {
        let b = self.take(8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let b = self.take(4 * N)?;
        let mut out = [0.0; N];
        for (i, v) in out.iter_mut().enumerate() {
            *v = f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        Some(out)
    }
}

/// The tick and the base of a snapshot frame, to find the baseline to
/// decode it against. `None` when it is not a snapshot frame.
pub fn snapshot_ticks(buf: &[u8]) -> Option<(u32, u32)> {
    if buf.len() < SNAPSHOT_HEADER || buf[0] != bin::SNAPSHOT {
        return None;
    }
    let word = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
    Some((word(1), word(5)))
}

/// Reads a snapshot written against `baseline`: the snapshot its `base` names
/// ([`snapshot_ticks`]), or an empty one for base 0. Gives the full state of
/// everything in it; see [`Snapshot::baseline`]. `None` when the frame is
/// malformed: wrong type or length, unknown field bits, an entry that leaves
/// fields out for an id not in `baseline`, the same id twice in one part,
/// or a non-finite number.
pub fn decode_snapshot(buf: &[u8], baseline: &Baseline) -> Option<Snapshot> {
    let (tick, base) = snapshot_ticks(buf)?;
    let mut r = Reader { buf, at: 9 };
    let mut snapshot = Snapshot {
        tick,
        base,
        ..Snapshot::default()
    };

    let count = r.u16()? as usize;
    let mut seen = std::collections::HashSet::with_capacity(count.min(1024));
    for _ in 0..count {
        let id = r.u16()?;
        let mask = r.take(1)?[0];
        if mask & !fields::ALL != 0 || !seen.insert(id) {
            return None;
        }
        let mut s = if mask == fields::ALL {
            EntityState::default()
        } else {
            *baseline.players.get(&id)?
        };
        if mask & fields::POSITION != 0 {
            [s.x, s.y, s.z] = r.floats()?;
        }
        if mask & fields::HEADING != 0 {
            [s.heading] = r.floats()?;
        }
        if mask & fields::VELOCITY != 0 {
            [s.vx, s.vy, s.vz] = r.floats()?;
        }
        if mask & fields::MODEL != 0 {
            s.model = r.u64()?;
        }
        if mask & fields::FLAGS != 0 {
            s.flags = r.u16()?;
        }
        if mask & fields::SEAT != 0 {
            s.vehicle = r.u16()?;
            s.seat = r.take(1)?[0];
        }
        if !s.is_sane() {
            return None;
        }
        snapshot.players.push((id, s));
    }

    let count = r.u16()? as usize;
    let mut seen = std::collections::HashSet::with_capacity(count.min(1024));
    for _ in 0..count {
        use entity_fields::*;
        let id = r.u16()?;
        let mask = r.take(1)?[0];
        if mask & !ALL != 0 || !seen.insert(id) {
            return None;
        }
        let mut e = if mask == ALL {
            SharedEntity::default()
        } else {
            *baseline.entities.get(&id)?
        };
        if mask & POSITION != 0 {
            [e.x, e.y, e.z] = r.floats()?;
        }
        if mask & ROTATION != 0 {
            [e.yaw, e.pitch, e.roll] = r.floats()?;
        }
        if mask & VELOCITY != 0 {
            [e.vx, e.vy, e.vz] = r.floats()?;
        }
        if mask & ANGULAR != 0 {
            [e.wx, e.wy, e.wz] = r.floats()?;
        }
        if mask & MODEL != 0 {
            e.model = r.u64()?;
        }
        if mask & OWNER != 0 {
            e.owner = r.u16()?;
        }
        if mask & FLAGS != 0 {
            e.flags = r.u16()?;
        }
        if !e.is_sane() {
            return None;
        }
        snapshot.entities.push((id, e));
    }
    (r.at == buf.len()).then_some(snapshot)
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

/// The UDP side channel a server offers in `welcome` (docs/transport.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UdpOffer {
    /// 64 random bits as 16 hex digits, in front of every datagram of this
    /// connection. Hex because JSON numbers lose precision past 2^53.
    pub key: String,
}

impl UdpOffer {
    pub fn new(key: u64) -> UdpOffer {
        UdpOffer {
            key: format!("{key:016x}"),
        }
    }

    /// The key as a number; `None` when it is not 16 hex digits.
    pub fn key(&self) -> Option<u64> {
        (self.key.len() == 16)
            .then(|| u64::from_str_radix(&self.key, 16).ok())
            .flatten()
    }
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
        /// Present when the server takes datagrams on its UDP port.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        udp: Option<UdpOffer>,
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
    /// server -> client: simulate shared entity `id` from now on, sending its
    /// state in `ENTITY_STATE` frames that carry `epoch`.
    Own {
        id: u16,
        epoch: u16,
    },
    /// server -> client: stop simulating shared entity `id`.
    Disown {
        id: u16,
    },
    /// client -> server: sit in `seat` of shared entity `vehicle`, or, with
    /// `vehicle` 0, get out of the one this player is in.
    Seat {
        vehicle: u16,
        seat: u8,
    },
    /// server -> client: where this player sits now (`vehicle` 0: nowhere),
    /// after a `seat` request, or a script, or the vehicle going away.
    Seated {
        vehicle: u16,
        seat: u8,
    },
    /// client -> server: whether binding the UDP side channel worked. With
    /// `ok` the server sends snapshots in datagrams; without, it goes back
    /// to the WebSocket for the rest of the connection.
    Udp {
        ok: bool,
    },
    /// server -> client: a `seat` request that was refused, with why.
    #[serde(rename = "seat_refused")]
    SeatRefused {
        vehicle: u16,
        seat: u8,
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
            ..EntityState::default()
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

    fn players(baseline: &Baseline, list: &[(u16, EntityState)]) -> Vec<u8> {
        encode_snapshot(1, 0, list.iter().map(|(id, s)| (*id, s)), [], baseline)
    }

    fn snap(
        tick: u32,
        players: Vec<(u16, EntityState)>,
        entities: Vec<(u16, SharedEntity)>,
    ) -> Snapshot {
        Snapshot {
            tick,
            base: 0,
            players,
            entities,
        }
    }

    #[test]
    fn a_first_snapshot_carries_every_field_and_round_trips() {
        let a = sample();
        let b = EntityState {
            x: 9.0,
            ..Default::default()
        };
        let none = Baseline::default();
        let buf = encode_snapshot(42, 0, [(1u16, &a), (65535u16, &b)], [], &none);
        // Header, per player an id, a mask, the 38 bytes of a full state and
        // the 3 of its seat, then an empty entities part.
        assert_eq!(buf.len(), 11 + 2 * (2 + 1 + 38 + 3) + 2);
        assert_eq!(buf[13], fields::ALL);
        assert_eq!(
            decode_snapshot(&buf, &none),
            Some(snap(42, vec![(1, a), (65535, b)], vec![]))
        );
        assert_eq!(
            decode_snapshot(&encode_snapshot(3, 0, [], [], &none), &none),
            Some(snap(3, vec![], vec![]))
        );
        assert!(decode_snapshot(&buf[..buf.len() - 1], &none).is_none());
    }

    #[test]
    fn later_snapshots_carry_only_what_changed() {
        let still = sample();
        let walking = EntityState {
            x: 1.0,
            vx: 1.5,
            ..sample()
        };
        let baseline = Baseline {
            players: [(1, still), (2, walking)].into_iter().collect(),
            ..Baseline::default()
        };
        let moved = EntityState {
            x: 1.075,
            ..walking
        };
        let buf = players(&baseline, &[(1, still), (2, moved)]);
        // Player 1 stood still: id and an empty mask. Player 2 only moved.
        assert_eq!(buf.len(), 11 + 3 + (3 + 12) + 2);
        assert_eq!(buf[13], 0);
        assert_eq!(buf[16], fields::POSITION);
        assert_eq!(
            decode_snapshot(&buf, &baseline),
            Some(snap(1, vec![(1, still), (2, moved)], vec![]))
        );
        for (change, mask) in [
            (
                EntityState {
                    heading: 1.0,
                    ..still
                },
                fields::HEADING,
            ),
            (EntityState { vz: -2.0, ..still }, fields::VELOCITY),
            (EntityState { model: 7, ..still }, fields::MODEL),
            (
                EntityState {
                    flags: crate::flags::DEAD,
                    ..still
                },
                fields::FLAGS,
            ),
            (
                EntityState {
                    y: 0.5,
                    flags: 0,
                    ..still
                },
                fields::POSITION | fields::FLAGS,
            ),
            (
                EntityState {
                    vehicle: 7,
                    seat: 2,
                    ..still
                },
                fields::SEAT,
            ),
        ] {
            let buf = players(&baseline, &[(1, change)]);
            assert_eq!(buf[13], mask);
            assert_eq!(
                decode_snapshot(&buf, &baseline),
                Some(snap(1, vec![(1, change)], vec![]))
            );
        }
    }

    fn car() -> SharedEntity {
        SharedEntity {
            x: 10.0,
            y: -4.0,
            z: 1.5,
            yaw: 90.0,
            pitch: 2.0,
            roll: -1.0,
            vx: 3.0,
            wz: 15.0,
            model: 0xDEAD_BEEF_0000_0001,
            owner: 0,
            flags: 1,
            ..SharedEntity::default()
        }
    }

    #[test]
    fn shared_entities_follow_the_players_with_the_same_delta_scheme() {
        let player = sample();
        let none = Baseline::default();
        let first = encode_snapshot(5, 0, [(1, &player)], [(700, &car())], &none);
        // An entity entry in full: id, mask, 4 x 12 bytes of floats, model, owner, flags.
        assert_eq!(first.len(), 11 + (3 + 38 + 3) + 2 + (3 + 48 + 8 + 2 + 2));
        let decoded = decode_snapshot(&first, &none).unwrap();
        assert_eq!(decoded, snap(5, vec![(1, player)], vec![(700, car())]));

        let baseline = decoded.baseline();
        let turned = SharedEntity {
            yaw: 95.0,
            owner: 3,
            ..car()
        };
        let next = encode_snapshot(6, 0, [(1, &player)], [(700, &turned)], &baseline);
        assert_eq!(next.len(), 11 + 3 + 2 + (3 + 12 + 2));
        assert_eq!(next[16 + 2], entity_fields::ROTATION | entity_fields::OWNER);
        assert_eq!(
            decode_snapshot(&next, &baseline),
            Some(snap(6, vec![(1, player)], vec![(700, turned)]))
        );
        // A player id and an entity id may be the same number: two spaces.
        let both = encode_snapshot(7, 0, [(9, &player)], [(9, &car())], &none);
        assert_eq!(
            decode_snapshot(&both, &none).unwrap().entities,
            vec![(9, car())]
        );
    }

    #[test]
    fn an_entity_state_round_trips_and_refuses_what_is_wrong() {
        let mut e = car();
        let buf = encode_entity_state(700, 3, &e);
        assert_eq!(buf.len(), 63);
        e.owner = 0;
        assert_eq!(decode_entity_state(&buf), Some((700, 3, e)));
        assert!(decode_entity_state(&buf[..62]).is_none());
        let mut wrong_type = buf.clone();
        wrong_type[0] = bin::STATE;
        assert!(decode_entity_state(&wrong_type).is_none());
        let nan = SharedEntity {
            roll: f32::NAN,
            ..car()
        };
        assert!(decode_entity_state(&encode_entity_state(1, 1, &nan)).is_none());
        assert_eq!(
            Msg::decode(r#"{"t":"own","id":7,"epoch":2}"#),
            Some(Msg::Own { id: 7, epoch: 2 })
        );
        assert_eq!(Msg::Disown { id: 7 }.encode(), r#"{"t":"disown","id":7}"#);
    }

    #[test]
    fn a_snapshot_that_does_not_fit_its_baseline_is_malformed() {
        let still = sample();
        let baseline = Baseline {
            players: [(1, still)].into_iter().collect(),
            entities: [(2, car())].into_iter().collect(),
        };
        let none = Baseline::default();
        let delta = players(&baseline, &[(1, still)]);
        // A partial entry for an id the decoder has no state for.
        assert!(decode_snapshot(&delta, &none).is_none());
        let entity_delta = encode_snapshot(1, 0, [], [(2, &car())], &baseline);
        assert!(decode_snapshot(&entity_delta, &none).is_none());
        // Unknown field bits, for a player and for an entity.
        let mut bad = delta.clone();
        bad[13] = 0x40;
        assert!(decode_snapshot(&bad, &baseline).is_none());
        let mut bad = entity_delta.clone();
        bad[15] = 0x80;
        assert!(decode_snapshot(&bad, &baseline).is_none());
        // Trailing bytes, a missing entities part, and the same id twice.
        let mut long = delta.clone();
        long.push(0);
        assert!(decode_snapshot(&long, &baseline).is_none());
        assert!(decode_snapshot(&delta[..delta.len() - 2], &baseline).is_none());
        let twice = players(&baseline, &[(1, still), (1, still)]);
        assert!(decode_snapshot(&twice, &baseline).is_none());
        // Non-finite numbers.
        let nan = EntityState {
            z: f32::NAN,
            ..still
        };
        assert!(decode_snapshot(&players(&none, &[(1, nan)]), &none).is_none());
        let spinning = SharedEntity {
            wy: f32::INFINITY,
            ..car()
        };
        assert!(
            decode_snapshot(&encode_snapshot(1, 0, [], [(2, &spinning)], &none), &none).is_none()
        );
    }

    #[test]
    fn a_snapshot_names_its_base_and_decodes_against_an_older_one() {
        let still = sample();
        let walked = EntityState { x: 3.0, ..still };
        let none = Baseline::default();
        let mut history = History::default();
        // Ticks 1 and 2 were sent; the client acknowledged only 1.
        let one = decode_snapshot(&encode_snapshot(1, 0, [(1, &still)], [], &none), &none).unwrap();
        history.push(1, one.baseline(), false);
        history.push(2, Baseline::default(), false);
        let frame = encode_snapshot(3, 1, [(1, &walked)], [], history.get(1).unwrap());
        assert_eq!(snapshot_ticks(&frame), Some((3, 1)));
        let decoded = decode_snapshot(&frame, history.get(1).unwrap()).unwrap();
        assert_eq!((decoded.tick, decoded.base), (3, 1));
        assert_eq!(decoded.players, vec![(1, walked)]);
        assert_eq!(
            snapshot_ticks(&[bin::STATE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            None
        );
    }

    #[test]
    fn a_history_keeps_the_newest_snapshots_and_remembers_which_were_sure() {
        let mut history = History::default();
        assert!(history.is_empty() && history.latest().is_none());
        for tick in 1..=(HISTORY_LENGTH as u32 + 5) {
            history.push(tick, Baseline::default(), tick % 2 == 0);
        }
        assert!(history.get(5).is_none(), "pushed out");
        assert!(history.get(6).is_some());
        let (tick, _, sure) = history.latest().unwrap();
        assert_eq!((tick, sure), (HISTORY_LENGTH as u32 + 5, false));
    }

    #[test]
    fn newer_follows_serial_number_order_across_the_wrap() {
        assert!(newer(2, 1));
        assert!(!newer(1, 2));
        assert!(!newer(5, 5));
        assert!(newer(0, u32::MAX));
        assert!(newer(3, 0xFFFF_FFF0));
        assert!(!newer(0xFFFF_FFF0, 3));
    }

    #[test]
    fn voice_frames_round_trip_and_refuse_empty_or_oversized_audio() {
        let audio = [9u8, 8, 7];
        let up = encode_voice(513, &audio).unwrap();
        assert_eq!(up, [4, 1, 2, 9, 8, 7]);
        assert_eq!(decode_voice(&up), Some((513, &audio[..])));
        let down = encode_voice_from(7, 513, &audio).unwrap();
        assert_eq!(down, [5, 7, 0, 1, 2, 9, 8, 7]);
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
            r#"{"t":"hello","proto":6,"name":"Alice","build":"x"}"#
        );
        let welcome = Msg::Welcome {
            id: 2,
            name: "A".into(),
            server_name: "S".into(),
            tick_rate: 20,
            max_players: 32,
            udp: None,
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
