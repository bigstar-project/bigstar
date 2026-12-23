use super::known_tile;
use crate::junior::physics::Motion;
use crate::junior::types::World;
use std::ops::RangeInclusive;

use {super::geometry::Body, crate::junior::physics::Point};

pub(super) fn descent(
    w: &World<'_>,
    body: Body,
    frames: usize,
    clearance: RangeInclusive<f64>,
) -> Option<Vec<Point>> {
    approach(w, body, frames, clearance, false)
}

pub(super) fn approach(
    w: &World<'_>,
    body: Body,
    frames: usize,
    clearance: RangeInclusive<f64>,
    allow_side: bool,
) -> Option<Vec<Point>> {
    let mut inputs = w.pending_inputs.clone();
    inputs.resize(6, 0);
    extend_descent(w, body, frames, clearance, allow_side, &inputs)
}

pub(super) fn after_steering(
    w: &World<'_>,
    body: Body,
    held: i64,
    lead: usize,
) -> Option<Vec<Point>> {
    let mut inputs = w.pending_inputs.clone();
    inputs.resize(lead + w.input_delay, held);
    inputs.resize(lead + 6, 0);
    extend_descent(w, body, lead + 48, 8. ..=96., false, &inputs)
}

fn extend_descent(
    w: &World<'_>,
    body: Body,
    frames: usize,
    clearance: RangeInclusive<f64>,
    allow_side: bool,
    inputs: &[i64],
) -> Option<Vec<Point>> {
    let (mut path, _) = crate::junior::self_forecast::forecast(w, inputs);
    let lead = inputs.len().checked_sub(6)?;
    if path.len() != inputs.len()
        || (lead > 0 && path[lead - 1].state.grounded)
        || path[..lead].iter().any(|p| p.contact.is_some())
        || path[lead..].iter().any(|p| {
            p.state.grounded
                || p.contact
                    .is_some_and(|c| !allow_side || c != "falling_wall")
        })
    {
        return None;
    }
    let mut pt = path.last()?.clone();
    if allow_side && path.iter().any(|p| p.contact.is_some()) {
        // A downward slide at fixed x is different from a wall kick. Only a
        // resolved side block with a stable column qualifies for the rise.
        if pt.state.vx != 0. || path[4].state.x != pt.state.x || pt.state.vy >= 0. {
            return None;
        }
        pt.contact = None;
    }
    let floor = clear_floor(
        w,
        pt.state,
        [-body.hw, body.hw],
        body.cy + body.hh + 11.,
        clearance,
    )?;
    pt.state.vx = 0.;
    pt.launch = false;
    for frame in 7..=frames.checked_sub(lead)? {
        // Observed in the game from either seat: eleven rising updates, five
        // stationary updates, then the active descent at six pixels per update.
        pt.state.vy = match frame {
            7..=17 => 1.,
            18..=22 => 0.,
            _ => -6.,
        };
        pt.state.depth = (pt.state.depth - pt.state.vy).min(floor);
        pt.was_grounded = pt.state.grounded;
        pt.state.grounded = pt.state.depth == floor;
        path.push(pt.clone());
    }
    pt.state.grounded.then_some(path)
}

/// Confirm a flat, visible landing under the stopped body and sufficient
/// unobstructed headroom for the small rise during ground-pound startup.
pub(super) fn clear_floor(
    w: &World<'_>,
    stop: Motion,
    feet: [f64; 2],
    headroom: f64,
    clearance: RangeInclusive<f64>,
) -> Option<f64> {
    let floor = (1..=6)
        .map(|n| (stop.depth / 16.).floor() * 16. + n as f64 * 16.)
        .find(|y| known_tile(w, stop.x, y + 0.1) == Some(true))?;
    if !clearance.contains(&(floor - stop.depth)) {
        return None;
    }
    for x in [stop.x + feet[0], stop.x, stop.x + feet[1]] {
        let col = ((x / 16.).floor() as i64).rem_euclid(64);
        let mask = w.navigator.mask((col, (floor / 16.).floor() as i64))?;
        if known_tile(w, x, floor + 1.) != Some(true)
            || mask & (4 | 8 | 16 | 32 | 512 | 4096 | 8192 | 16384) != 0
        {
            return None;
        }
        let mut y = floor - 1.;
        while y >= stop.depth - headroom {
            if known_tile(w, x, y) != Some(false) {
                return None;
            }
            y -= 4.;
        }
    }
    Some(floor)
}
