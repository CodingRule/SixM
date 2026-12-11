//! UDP datagrams, beside the WebSocket ([docs/transport.md](../../../docs/transport.md)).
//!
//! The WebSocket keeps everything that must arrive. Datagrams carry what goes
//! stale: the client's `STATE` and `ENTITY_STATE` frames, and the server's
//! snapshots. Every datagram starts with the connection's 64-bit key, which
//! only the client that opened that WebSocket learnt (in `welcome`), then a
//! type byte:
//!
//! | Type | Direction | After the type byte |
//! |---|---|---|
//! | [`BIND`] | client → server | zeros, up to [`BIND_SIZE`] bytes in all |
//! | [`BIND_ACK`] | server → client | nothing |
//! | [`DATA`] | client → server | `seq` u32, `ack` u32, then one binary frame or nothing |
//! | [`PIECE`] | server → client | `tick` u32, piece u8, count u8, then part of a snapshot frame |
//! | a binary frame type | server → client | the rest of that frame (a whole `SNAPSHOT`) |

use crate::{bin, snapshot_ticks};

/// The per-connection key in front of every datagram.
pub const KEY_SIZE: usize = 8;
/// client -> server: bind this connection to the datagram's source address.
pub const BIND: u8 = 0x10;
/// server -> client: the answer to a bind.
pub const BIND_ACK: u8 = 0x11;
/// server -> client: one piece of a snapshot too large for one datagram.
pub const PIECE: u8 = 0x12;
/// client -> server: a state, or only an acknowledgement.
pub const DATA: u8 = 0x13;

/// A bind is padded to this size, larger than its answer, so a forged one
/// cannot make the server send more than it received.
pub const BIND_SIZE: usize = 64;
/// key, type, seq, ack.
pub const DATA_HEADER: usize = KEY_SIZE + 1 + 4 + 4;
/// The largest datagram the server sends: below common path MTUs (1280 for
/// IPv6, less the IP and UDP headers).
pub const MAX_DATAGRAM: usize = 1200;
/// key, type, tick, piece, count.
pub const PIECE_HEADER: usize = KEY_SIZE + 1 + 4 + 1 + 1;
/// Snapshot bytes in one piece.
pub const PIECE_PAYLOAD: usize = MAX_DATAGRAM - PIECE_HEADER;
/// A snapshot that needs more pieces than this goes over the WebSocket.
pub const MAX_PIECES: usize = 32;

/// The key at the front of a datagram.
pub fn key(buf: &[u8]) -> Option<u64> {
    let b: [u8; KEY_SIZE] = buf.get(..KEY_SIZE)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

/// The bind a client sends.
pub fn bind(key: u64) -> Vec<u8> {
    let mut out = vec![0; BIND_SIZE];
    out[..KEY_SIZE].copy_from_slice(&key.to_le_bytes());
    out[KEY_SIZE] = BIND;
    out
}

/// The server's answer to a bind.
pub fn bind_ack(key: u64) -> Vec<u8> {
    let mut out = key.to_le_bytes().to_vec();
    out.push(BIND_ACK);
    out
}

/// A client datagram: `seq` counts the client's datagrams, `ack` is the tick
/// of the newest snapshot it applied (0 for none), `frame` is a `STATE` or
/// `ENTITY_STATE` frame, or empty for an acknowledgement alone.
pub fn data(key: u64, seq: u32, ack: u32, frame: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DATA_HEADER + frame.len());
    out.extend_from_slice(&key.to_le_bytes());
    out.push(DATA);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&ack.to_le_bytes());
    out.extend_from_slice(frame);
    out
}

/// What a client sent, once the key is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromClient<'a> {
    Bind,
    Data { seq: u32, ack: u32, frame: &'a [u8] },
}

/// Reads a client datagram. `None` for anything malformed: the server drops
/// it without an answer.
pub fn read_from_client(buf: &[u8]) -> Option<(u64, FromClient<'_>)> {
    let key = key(buf)?;
    match *buf.get(KEY_SIZE)? {
        BIND if buf.len() == BIND_SIZE => Some((key, FromClient::Bind)),
        DATA if buf.len() >= DATA_HEADER => {
            let word = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
            Some((
                key,
                FromClient::Data {
                    seq: word(KEY_SIZE + 1),
                    ack: word(KEY_SIZE + 5),
                    frame: &buf[DATA_HEADER..],
                },
            ))
        }
        _ => None,
    }
}

/// The datagrams that carry snapshot `frame` to the client with `key`: one
/// when it fits, otherwise pieces. `None` when it would take more than
/// [`MAX_PIECES`], or `frame` is not a snapshot: send it over the WebSocket.
pub fn snapshot_datagrams(key: u64, frame: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (tick, _) = snapshot_ticks(frame)?;
    if KEY_SIZE + frame.len() <= MAX_DATAGRAM {
        let mut out = Vec::with_capacity(KEY_SIZE + frame.len());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(frame);
        return Some(vec![out]);
    }
    let count = frame.len().div_ceil(PIECE_PAYLOAD);
    if count > MAX_PIECES {
        return None;
    }
    Some(
        frame
            .chunks(PIECE_PAYLOAD)
            .enumerate()
            .map(|(index, chunk)| {
                let mut out = Vec::with_capacity(PIECE_HEADER + chunk.len());
                out.extend_from_slice(&key.to_le_bytes());
                out.push(PIECE);
                out.extend_from_slice(&tick.to_le_bytes());
                out.push(index as u8);
                out.push(count as u8);
                out.extend_from_slice(chunk);
                out
            })
            .collect(),
    )
}

/// What the server sent, once the key is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromServer<'a> {
    BindAck,
    /// A whole snapshot frame.
    Snapshot(&'a [u8]),
    /// One piece: give it to a [`Reassembler`].
    Piece(&'a [u8]),
}

/// Reads a server datagram meant for `key`. `None` for another key or
/// anything malformed.
pub fn read_from_server(buf: &[u8], expected: u64) -> Option<FromServer<'_>> {
    if key(buf)? != expected {
        return None;
    }
    let rest = &buf[KEY_SIZE..];
    match *rest.first()? {
        BIND_ACK if rest.len() == 1 => Some(FromServer::BindAck),
        PIECE if rest.len() > PIECE_HEADER - KEY_SIZE => Some(FromServer::Piece(rest)),
        bin::SNAPSHOT => Some(FromServer::Snapshot(rest)),
        _ => None,
    }
}

/// Puts the pieces of one snapshot back together. Holds one snapshot at a
/// time: a piece of a newer one drops the pieces collected so far, and a
/// piece of an older one is dropped.
#[derive(Debug, Default)]
pub struct Reassembler {
    tick: u32,
    pieces: Vec<Option<Vec<u8>>>,
}

impl Reassembler {
    /// Takes a [`FromServer::Piece`]; gives the whole frame once every piece
    /// of its snapshot is in.
    pub fn add(&mut self, piece: &[u8]) -> Option<Vec<u8>> {
        // piece: type, tick u32, index u8, count u8, payload
        let tick = u32::from_le_bytes(piece.get(1..5)?.try_into().ok()?);
        let (index, count) = (usize::from(piece[5]), usize::from(piece[6]));
        let payload = &piece[7..];
        if !(2..=MAX_PIECES).contains(&count)
            || index >= count
            || payload.is_empty()
            || payload.len() > PIECE_PAYLOAD
        {
            return None;
        }
        if self.pieces.is_empty() || crate::newer(tick, self.tick) {
            self.tick = tick;
            self.pieces = vec![None; count];
        } else if tick != self.tick || self.pieces.len() != count {
            return None;
        }
        // Every piece but the last is full.
        if index + 1 < count && payload.len() != PIECE_PAYLOAD {
            return None;
        }
        self.pieces[index] = Some(payload.to_vec());
        if self.pieces.iter().any(Option::is_none) {
            return None;
        }
        let frame = self.pieces.drain(..).flatten().flatten().collect();
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encode_snapshot, Baseline, EntityState, SharedEntity};

    const KEY: u64 = 0x0123_4567_89AB_CDEF;

    fn snapshot(tick: u32, entities: u16) -> Vec<u8> {
        let player = EntityState::default();
        let cars: Vec<(u16, SharedEntity)> = (1..=entities)
            .map(|id| {
                (
                    id,
                    SharedEntity {
                        x: f32::from(id),
                        model: 7,
                        ..SharedEntity::default()
                    },
                )
            })
            .collect();
        encode_snapshot(
            tick,
            0,
            [(1, &player)],
            cars.iter().map(|(id, e)| (*id, e)),
            &Baseline::default(),
        )
    }

    #[test]
    fn a_bind_is_larger_than_its_answer_and_both_carry_the_key() {
        let (b, a) = (bind(KEY), bind_ack(KEY));
        assert!(b.len() > a.len());
        assert_eq!(read_from_client(&b), Some((KEY, FromClient::Bind)));
        assert_eq!(read_from_server(&a, KEY), Some(FromServer::BindAck));
        assert_eq!(read_from_server(&a, KEY + 1), None);
    }

    #[test]
    fn a_client_datagram_carries_its_sequence_its_acknowledgement_and_a_frame() {
        let d = data(KEY, 7, 300, &[1, 2, 3]);
        assert_eq!(
            read_from_client(&d),
            Some((
                KEY,
                FromClient::Data {
                    seq: 7,
                    ack: 300,
                    frame: &[1, 2, 3]
                }
            ))
        );
        let alone = data(KEY, 8, 301, &[]);
        assert_eq!(alone.len(), DATA_HEADER);
        assert!(matches!(
            read_from_client(&alone),
            Some((_, FromClient::Data { frame: [], .. }))
        ));
    }

    #[test]
    fn malformed_client_datagrams_are_refused() {
        let mut short_bind = bind(KEY);
        short_bind.pop();
        for bad in [
            &[][..],
            &KEY.to_le_bytes()[..],
            &short_bind[..],
            &data(KEY, 1, 1, &[])[..DATA_HEADER - 1],
            &[0u8; 9][..], // type 0
        ] {
            assert_eq!(read_from_client(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_small_snapshot_goes_in_one_datagram() {
        let frame = snapshot(5, 3);
        let out = snapshot_datagrams(KEY, &frame).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(
            read_from_server(&out[0], KEY),
            Some(FromServer::Snapshot(&frame[..]))
        );
    }

    #[test]
    fn a_large_snapshot_is_split_and_put_back_together_in_any_order() {
        let frame = snapshot(9, 120);
        let pieces = snapshot_datagrams(KEY, &frame).unwrap();
        assert!(pieces.len() > 1);
        assert!(pieces.iter().all(|p| p.len() <= MAX_DATAGRAM));
        let mut r = Reassembler::default();
        let mut done = None;
        for p in pieces.iter().rev() {
            let Some(FromServer::Piece(piece)) = read_from_server(p, KEY) else {
                panic!("not a piece");
            };
            assert!(done.is_none());
            done = r.add(piece);
        }
        assert_eq!(done.as_deref(), Some(&frame[..]));
    }

    #[test]
    fn a_missing_piece_loses_only_that_snapshot() {
        let (first, second) = (snapshot(10, 120), snapshot(11, 120));
        let piece = |p: &Vec<u8>| match read_from_server(p, KEY) {
            Some(FromServer::Piece(piece)) => piece.to_vec(),
            _ => panic!("not a piece"),
        };
        let a: Vec<Vec<u8>> = snapshot_datagrams(KEY, &first)
            .unwrap()
            .iter()
            .map(piece)
            .collect();
        let b: Vec<Vec<u8>> = snapshot_datagrams(KEY, &second)
            .unwrap()
            .iter()
            .map(piece)
            .collect();
        let mut r = Reassembler::default();
        assert_eq!(r.add(&a[0]), None); // the rest of `first` is lost
        let mut done = None;
        for p in &b {
            done = r.add(p);
        }
        assert_eq!(done, Some(second));
        // A late piece of the older snapshot is dropped.
        assert_eq!(r.add(&a[1]), None);
    }

    #[test]
    fn a_snapshot_too_large_for_the_pieces_goes_elsewhere() {
        let frame = snapshot(3, 4000);
        assert!(frame.len() > MAX_PIECES * PIECE_PAYLOAD);
        assert_eq!(snapshot_datagrams(KEY, &frame), None);
        assert_eq!(snapshot_datagrams(KEY, &[9, 9, 9]), None, "not a snapshot");
    }

    #[test]
    fn forged_pieces_are_refused() {
        let frame = snapshot(4, 120);
        let pieces = snapshot_datagrams(KEY, &frame).unwrap();
        let mut piece = pieces[0][KEY_SIZE..].to_vec();
        let mut r = Reassembler::default();
        piece[6] = 1; // a count of one is not a split snapshot
        assert_eq!(r.add(&piece), None);
        piece[6] = 200; // more than MAX_PIECES
        assert_eq!(r.add(&piece), None);
        piece[6] = pieces.len() as u8;
        piece[5] = piece[6]; // index past the count
        assert_eq!(r.add(&piece), None);
        piece[5] = 0;
        piece.pop(); // a short piece that is not the last
        assert_eq!(r.add(&piece), None);
    }
}
