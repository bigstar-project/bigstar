//! Observable airborne star flight up to the first uncertain collision.

use super::{known_tile, Body, Point, World};
use crate::junior::observation::wrap;
use serde_json::Value;

pub(super) fn active_drop(e: &Value) -> bool {
    e["category"] == "dropped_star_item" && e["objectId"] == 34 && e["state"] == 1
}

struct Motion {
    x: f64,
    feet: f64,
    vx: f64,
    down: f64,
}

impl Motion {
    fn observed(e: &Value, include_fast: bool) -> Option<Self> {
        let s = Self {
            x: e["pos"]["x"].as_i64()? as f64 / 4096.,
            feet: -e["pos"]["y"].as_i64()? as f64 / 4096.,
            vx: e["vel"]["x"].as_i64()? as f64 / 4096.,
            down: -e["vel"]["y"].as_i64()? as f64 / 4096.,
        };
        // After a multi-star hit the outer drops travel 0x1c00 horizontal
        // units per update. Other speeds have not been validated.
        let speed = s.vx.abs();
        ((speed == 1. || include_fast && speed == 1.75) && (-9. ..=4.).contains(&s.down))
            .then_some(s)
    }

    fn advance(&mut self) {
        self.x += self.vx;
        self.down = (self.down + 0.1875).min(4.);
        self.feet += self.down;
    }
}

pub(super) fn from_launch(w: &World<'_>, e: &Value, frames: usize) -> Option<Vec<(f64, f64)>> {
    let raw = &e["dropState"];
    let phase = raw["terrainPhase"].as_i64()?;
    if !active_drop(e)
        || !matches!(phase, 0 | 1)
        || raw["step"] != 1
        || raw["riseGate"] != 0
        || crate::junior::observation::array(&w.decision["observation"]["entities"])
            .iter()
            .any(|v| crate::junior::observation::flag(&v["spawnPipeCollider"]["registered"]))
    {
        return None;
    }
    trace_on_tiles::<false>(w, e, frames, phase == 0, true, |m| {
        matches!(m, 1 | 0xd009 | 0x8011 | 0x9005)
    })
}

fn trace_on_tiles<const REBOUND: bool>(
    w: &World<'_>,
    e: &Value,
    frames: usize,
    mut initial_rise: bool,
    track_launch: bool,
    mut accept_floor: impl FnMut(i64) -> bool,
) -> Option<Vec<(f64, f64)>> {
    let mut s = Motion::observed(e, track_launch)?;
    let mut path = Vec::with_capacity(frames);
    for _ in 0..frames {
        let previous_feet = s.feet;
        let previous_x = s.x;
        s.advance();
        if initial_rise && s.down <= 0. {
            path.push((s.x, s.feet));
            continue;
        }

        initial_rise = false;
        // The dropped-star actor uses a floor probe at its origin, a ceiling
        // probe 32px above it and a side probe 16px above. Stop one update
        // before an unresolved wall: the native collision resolver can reverse vx there.
        let beyond = 16. * s.vx.signum() + s.vx;
        if [(0., -32.), (-16., -16.), (16., -16.), (beyond, -16.)]
            .iter()
            .any(|(dx, dy)| known_tile(w, s.x + dx, s.feet + dy) != Some(false))
        {
            break;
        }
        if known_tile(w, s.x, s.feet) != Some(false) {
            let tile_y = (s.feet / 16.).floor() as i64;
            let top = tile_y as f64 * 16.;
            let tile_x = ((s.x / 16.).floor() as i64).rem_euclid(64);
            // The native floor sensor can first enter a question block from
            // its side just below the top, after the star rose through it.
            let mask = w.navigator.mask((tile_x, tile_y));
            let entering_box = track_launch
                && mask == Some(0x9005)
                && (s.x / 16.).floor() != (previous_x / 16.).floor()
                && (0. ..2.).contains(&(previous_feet - top))
                && known_tile(w, previous_x, previous_feet) == Some(false);
            if s.down <= 0.
                || !(entering_box || previous_feet < top && top <= s.feet)
                || known_tile(w, s.x, top - 1.) != Some(false)
                || !mask.is_some_and(&mut accept_floor)
            {
                break;
            }
            s.feet = top;
            s.down = -4.;
        }
        path.push((s.x, s.feet));
    }
    Some(path)
}

// A trace can enter here one update before touching the wall. Only handle
// simple side contacts. A shaft one diameter wide, a simultaneous floor
// hit or a disappearing block requires a different collision response.

pub(super) fn first_contact(
    path: &[(f64, f64)],
    body: Body,
    points: &[Point],
    first_frame: usize,
) -> Option<usize> {
    contact_along_motion(path, body, points.iter().map(|p| p.state), first_frame)
}

pub(super) fn contact_along_motion(
    path: &[(f64, f64)],
    body: Body,
    motion: impl Iterator<Item = crate::junior::physics::Motion>,
    first_frame: usize,
) -> Option<usize> {
    path.iter()
        .zip(motion)
        .enumerate()
        .find_map(|(i, (&(x, feet), state))| {
            let t = i + 1;
            let (cx, depth) = body.center(state);
            (t >= first_frame
                && wrap(x, cx).abs() <= body.hw + 12.
                && (feet - 13. - depth).abs() <= body.hh + 15.)
                .then_some(t)
        })
}
