//! Short horizontal decisions on the grass course while fully grown.
//! The ordinary navigation model treats destructible pipes as walls and
//! searches for jump landings with the smaller, untransformed footprint.
use super::{buttons, flag, known_tile, wrap, Candidate, GoalKind, World};
use crate::junior::candidates::position;
use crate::junior::evaluation::geometry::{MEGA_HALF_HEIGHT_RAW, MEGA_HALF_WIDTH_RAW};

mod brake;

pub(crate) struct Run {
    pub held: i64,
    pub id: &'static str,
    pub target: GoalKind,
    pub x: f64,
    pub stop_x: f64,
}

fn on_main_floor(w: &World<'_>) -> bool {
    let h = &w.me["hitbox"];
    if w.form != 3
        || w.raw["requestedPowerupRaw"] != 3
        || w.raw["powerupPhaseRaw"] != 0
        || w.raw["animationIDRaw"] == 101
        || !flag(&w.me["visual"]["mega"])
        || w.raw["updateLockedRaw"] != 0
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageStateRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || flag(&w.me["dead"])
        || !flag(&h["found"])
        || h["fixedPointShift"] != 12
        || h["halfWidth"] != MEGA_HALF_WIDTH_RAW
        || h["halfHeight"] != MEGA_HALF_HEIGHT_RAW
        || w.decision["observation"]["stage"]["id"] != 0
        || !flag(&w.me["contact"]["tileGround"])
        || w.motion.depth != 272.
        || w.motion.vx.abs() > 3.
        || w.step != 6
        || w.input_delay != 2
    {
        return false;
    }
    // At 3px/frame plus the queued input the center moves at most 24px.
    // Each center in this interval must have at least one known supporting
    // column inside the footprint. Both directions include a 32px shaft.
    (-24..=24).all(|i| {
        let x = w.motion.x + f64::from(i);
        [-20., 0., 20.]
            .into_iter()
            .any(|d| known_tile(w, x + d, w.motion.depth + 1.) == Some(true))
    })
}

fn vulnerable_carrier(w: &World<'_>) -> Option<(f64, f64)> {
    if w.other_stars <= 0
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || flag(&w.other["visual"]["mega"])
        || w.other_raw["currentPowerupRaw"] == 3
        || w.other_raw["physicsFlagRaw"].as_u64()? & 32 != 0
        || w.other_raw["damageCooldownRaw"].as_i64()? > 0
    {
        return None;
    }
    let (x, _) = position(w.other)?;
    let vx = w.other["vel"]["x"].as_f64()? / 4096.;
    Some((x, vx))
}

pub(crate) fn command(w: &World<'_>, plans: &[Candidate]) -> Option<Run> {
    if !on_main_floor(w) {
        return None;
    }
    let (stop_x, ticks) = brake::stop(w)?;
    let carrier = vulnerable_carrier(w);
    let reach = carrier.map_or(f64::INFINITY, |(x, _)| wrap(x, w.motion.x).abs());
    let star = plans
        .iter()
        .map(|p| &p.goal)
        .filter(|g| matches!(g.kind, GoalKind::DroppedStar | GoalKind::NaturalStar))
        .filter(|g| {
            let dx = wrap(g.x, w.motion.x).abs();
            dx <= reach || g.kind == GoalKind::DroppedStar && dx <= 96.
        })
        .min_by(|a, b| {
            wrap(a.x, w.motion.x)
                .abs()
                .total_cmp(&wrap(b.x, w.motion.x).abs())
        });
    let (id, target, x, speed) = if let Some(g) = star {
        // Inside the body width, leave jumping/collection to the normal route.
        if wrap(g.x, w.motion.x).abs() <= 32. {
            return None;
        }
        ("mega_run_for_star", g.kind.clone(), g.x, g.vx)
    } else {
        let (x, speed) = carrier?;
        ("mega_run_for_carrier", GoalKind::Attack, x, speed)
    };
    let ahead = x + speed.clamp(-3., 3.) * ticks.min(18.);
    let error = wrap(ahead, stop_x);
    let horizontal = if error.abs() < 4. {
        0
    } else {
        buttons(error.signum() as i64)
    };
    Some(Run {
        held: 2048 | horizontal,
        id,
        target,
        x,
        stop_x,
    })
}
