//! Smoothing for remote players. Snapshots arrive about 20 times a second and
//! with some jitter; drawing each one as it lands makes other players jump.
//! Instead every remote player is shown a little in the past, between the two
//! snapshots around that moment. When the next snapshot is late, the player
//! keeps moving along their last velocity for a short while, then stops.
//!
//! Time comes from the server's tick in each snapshot, not from when the
//! snapshot arrived, so network jitter does not wobble the result.

use std::collections::VecDeque;

use sixm_protocol::EntityState;

/// How far in the past remote players are shown, in ticks. Two ticks leave
/// room for one late or lost snapshot before there is nothing to blend towards.
const DELAY_TICKS: f64 = 2.0;
/// The longest a player keeps moving past their newest snapshot.
const MAX_EXTRAPOLATION_MS: f64 = 250.0;
/// Snapshots kept per player: 1.6 s at 20 Hz, far more than the delay needs.
const TRACK_LEN: usize = 32;
/// Snapshots over which the link's fastest delivery is tracked (about 3 s at
/// 20 Hz). Short enough to follow a server that stalled and resynchronised.
const OFFSET_WINDOW: usize = 64;

/// Maps server ticks to this client's clock.
#[derive(Debug, Default)]
pub(crate) struct Timeline {
    last_tick: Option<u32>,
    /// The tick count unwrapped past `u32`, so time keeps going up.
    ticks: i64,
    /// `arrival - server time` of recent snapshots. The smallest is the
    /// snapshot that was delayed least, which pins the server's clock.
    offsets: VecDeque<f64>,
}

impl Timeline {
    /// Record a snapshot of `tick` that arrived at `arrival_ms` and return its
    /// time on the server's clock, in milliseconds.
    pub(crate) fn on_snapshot(&mut self, tick: u32, arrival_ms: f64, interval_ms: f64) -> f64 {
        self.ticks = match self.last_tick {
            // The low 32 bits of the server's counter: wrap-around is a step forward.
            Some(last) => self.ticks + i64::from(tick.wrapping_sub(last) as i32),
            None => i64::from(tick),
        };
        self.last_tick = Some(tick);
        let server_ms = self.ticks as f64 * interval_ms;
        if self.offsets.len() == OFFSET_WINDOW {
            self.offsets.pop_front();
        }
        self.offsets.push_back(arrival_ms - server_ms);
        server_ms
    }

    /// The moment on the server's clock that remote players are shown at.
    pub(crate) fn render_time(&self, now_ms: f64, interval_ms: f64) -> Option<f64> {
        let offset = self.offsets.iter().copied().reduce(f64::min)?;
        Some(now_ms - offset - DELAY_TICKS * interval_ms)
    }
}

/// The recent snapshots of one remote player, by server time.
#[derive(Debug, Default)]
pub(crate) struct Track {
    snapshots: VecDeque<(f64, EntityState)>,
}

impl Track {
    pub(crate) fn push(&mut self, time_ms: f64, state: EntityState) {
        if self.snapshots.back().is_some_and(|(t, _)| *t >= time_ms) {
            return;
        }
        if self.snapshots.len() == TRACK_LEN {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back((time_ms, state));
    }

    /// The player's state at `time_ms` on the server's clock. Position, heading and velocity are drawn at
    /// that time; model and flags are always the newest received, so "aiming" or "dead" is never shown late.
    pub(crate) fn sample(&self, time_ms: f64) -> Option<EntityState> {
        let (_, newest) = *self.snapshots.back()?;
        self.motion_at(time_ms).map(|s| EntityState {
            model: newest.model,
            flags: newest.flags,
            ..s
        })
    }

    fn motion_at(&self, time_ms: f64) -> Option<EntityState> {
        let (first_t, first) = *self.snapshots.front()?;
        if time_ms <= first_t {
            return Some(first);
        }
        let (last_t, last) = *self.snapshots.back()?;
        if time_ms >= last_t {
            let dt = (time_ms - last_t).min(MAX_EXTRAPOLATION_MS) / 1000.0;
            return Some(EntityState {
                x: last.x + last.vx * dt as f32,
                y: last.y + last.vy * dt as f32,
                z: last.z + last.vz * dt as f32,
                ..last
            });
        }
        // `time_ms` is strictly between the first and last snapshots.
        let after = self.snapshots.iter().position(|(t, _)| *t > time_ms)?;
        let (a_t, a) = self.snapshots[after - 1];
        let (b_t, b) = self.snapshots[after];
        let f = ((time_ms - a_t) / (b_t - a_t)) as f32;
        let lerp = |from: f32, to: f32| from + (to - from) * f;
        Some(EntityState {
            x: lerp(a.x, b.x),
            y: lerp(a.y, b.y),
            z: lerp(a.z, b.z),
            heading: lerp_heading(a.heading, b.heading, f),
            vx: lerp(a.vx, b.vx),
            vy: lerp(a.vy, b.vy),
            vz: lerp(a.vz, b.vz),
            ..a
        })
    }
}

/// Turn from `a` to `b` the short way round, in degrees from 0 to 360.
fn lerp_heading(a: f32, b: f32, f: f32) -> f32 {
    let turn = (b - a + 540.0).rem_euclid(360.0) - 180.0;
    (a + turn * f).rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: f64 = 50.0; // 20 Hz

    fn at(x: f32, vx: f32) -> EntityState {
        EntityState {
            x,
            vx,
            ..EntityState::default()
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_player_is_shown_between_the_two_snapshots_around_the_render_time() {
        let mut track = Track::default();
        track.push(0.0, at(0.0, 0.0));
        track.push(50.0, at(10.0, 0.0));
        assert!(close(track.sample(25.0).unwrap().x, 5.0));
        assert!(close(track.sample(40.0).unwrap().x, 8.0));
    }

    #[test]
    fn a_lost_snapshot_is_bridged_by_the_ones_either_side() {
        let mut track = Track::default();
        track.push(0.0, at(0.0, 0.0));
        // The snapshot at 50 ms never came.
        track.push(100.0, at(20.0, 0.0));
        assert!(close(track.sample(50.0).unwrap().x, 10.0));
    }

    #[test]
    fn a_late_snapshot_is_extrapolated_from_velocity_for_a_bounded_time_then_held() {
        let mut track = Track::default();
        track.push(0.0, at(0.0, 10.0));
        assert!(close(track.sample(100.0).unwrap().x, 1.0));
        assert!(close(track.sample(250.0).unwrap().x, 2.5));
        // Past the limit the player stops where the extrapolation ended.
        assert!(close(track.sample(10_000.0).unwrap().x, 2.5));
    }

    #[test]
    fn before_the_first_snapshot_the_first_one_is_shown() {
        let mut track = Track::default();
        assert!(track.sample(0.0).is_none());
        track.push(100.0, at(7.0, 3.0));
        assert!(close(track.sample(0.0).unwrap().x, 7.0));
    }

    #[test]
    fn heading_turns_the_short_way_across_zero() {
        assert!(close(lerp_heading(350.0, 10.0, 0.5), 0.0));
        assert!(close(lerp_heading(10.0, 350.0, 0.25), 5.0));
        assert!(close(lerp_heading(-90.0, 90.0, 0.0), 270.0));
        assert!(close(lerp_heading(180.0, 180.0, 0.5), 180.0));
    }

    #[test]
    fn model_and_flags_are_the_newest_received_while_the_position_is_drawn_behind() {
        let mut track = Track::default();
        track.push(0.0, EntityState::default());
        track.push(
            50.0,
            EntityState {
                model: 7,
                flags: 1,
                ..EntityState::default()
            },
        );
        let shown = track.sample(0.0).unwrap();
        assert_eq!((shown.model, shown.flags), (7, 1));
    }

    #[test]
    fn network_jitter_does_not_wobble_a_player_moving_at_constant_speed() {
        // A player walks at 5 m/s. Snapshots leave the server every 50 ms but
        // arrive 20 to 80 ms late, in a repeating uneven pattern, and one in
        // ten is lost.
        let jitter = [20.0, 75.0, 30.0, 80.0, 45.0, 20.0, 60.0];
        let mut timeline = Timeline::default();
        let mut track = Track::default();
        let mut arrivals = Vec::new();
        for tick in 0u32..200 {
            if tick % 10 == 7 {
                continue;
            }
            let server_ms = f64::from(tick) * INTERVAL;
            let arrival = server_ms + jitter[tick as usize % jitter.len()];
            arrivals.push((arrival, tick));
        }
        let mut next = 0;
        let mut shown = Vec::new();
        // Render every 16 ms, as a game would.
        let mut now = 0.0;
        while now < 9_000.0 {
            while next < arrivals.len() && arrivals[next].0 <= now {
                let (arrival, tick) = arrivals[next];
                let t = timeline.on_snapshot(tick, arrival, INTERVAL);
                track.push(t, at(tick as f32 * 0.25, 5.0));
                next += 1;
            }
            if let Some(t) = timeline.render_time(now, INTERVAL) {
                if now > 3_000.0 {
                    let x = track.sample(t).unwrap().x;
                    shown.push((t, x));
                }
            }
            now += 16.0;
        }
        // Shown positions follow the true path within a centimetre, and never go backwards.
        for window in shown.windows(2) {
            assert!(window[1].1 >= window[0].1, "moved backwards: {window:?}");
        }
        for (t, x) in shown {
            let truth = (t / 1000.0 * 5.0) as f32;
            assert!(
                (x - truth).abs() < 0.01,
                "at {t} ms shown {x}, true {truth}"
            );
        }
    }

    #[test]
    fn the_tick_counter_wrapping_around_is_a_step_forward() {
        let mut timeline = Timeline::default();
        let a = timeline.on_snapshot(u32::MAX, 0.0, INTERVAL);
        let b = timeline.on_snapshot(0, 50.0, INTERVAL);
        assert!(close((b - a) as f32, 50.0));
    }
}
