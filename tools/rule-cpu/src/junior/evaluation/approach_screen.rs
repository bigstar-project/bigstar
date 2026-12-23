//! Shoot into a closing approach without giving up the current run.
//! The other player's currently observed input is a hypothesis only. The
//! predicted intercept is not a reward and is never counted as a hit.
use super::{geometry::Body, opponent, own_projectiles, projectile_motion, risk_until_handoff};
use crate::junior::observation::{flag, wrap};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use serde_json::json;

const RUN: i64 = 2048;
const LOOK: usize = 60;

fn intercept(
    w: &World<'_>,
    alt: &Assessment,
    dir: i64,
    release: usize,
    op: &opponent::Nominal,
) -> Option<(usize, f64)> {
    let press = w.input_delay + release;
    let birth = press + 5;
    let before = alt.points.get(press - 1)?.state;
    let pose = alt.points.get(birth - 2)?.state;
    if before.facing != dir || pose.facing != dir {
        return None;
    }
    flight(w, alt, dir, birth, 37361., op)
}

fn flight(
    w: &World<'_>,
    alt: &Assessment,
    dir: i64,
    birth: usize,
    height: f64,
    op: &opponent::Nominal,
) -> Option<(usize, f64)> {
    let pose = alt.points.get(birth - 2)?.state;
    // Measured on normal throws: one update before the visible birth.
    let x = pose.x + if dir == 1 { 58028. } else { -52449. } / 4096.;
    let y = pose.depth - height / 4096.;
    let path = projectile_motion::project_bounded::<true>(
        (x, y),
        (dir as f64 * 3.625, -3.),
        LOOK - birth,
        &|tile| w.navigator.mask(tile),
    );
    let body = Body::player(w.other, 2);
    if !body.known {
        return None;
    }
    // Rank only paths that can actually reach this lane before hitting
    // solid geometry. Distance is from the expanded collision rectangle.
    let mut closest = None;
    for (n, (&(bx, by), pose)) in path.points.iter().zip(op.points.get(birth..)?).enumerate() {
        let (cx, cy) = body.center(*pose);
        let margin = (body.hw + 3. - wrap(bx, cx).abs()).min(body.hh + 3. - (by - cy).abs());
        if closest.is_none_or(|(_, c)| margin > c) {
            closest = Some((birth + n + 1, margin));
        }
    }
    closest
}

fn ready(w: &World<'_>, base: &Candidate, old: &Assessment) -> Option<i64> {
    if w.step != 6
        || w.input_delay != 2
        || w.form != 2
        || w.stars <= 0
        || w.other_stars <= 0
        || w.other_raw["currentPowerupRaw"] != 2
        || w.other_raw["requestedPowerupRaw"] != 2
        || w.raw["requestedPowerupRaw"] != 2
        || w.raw["controlStateRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || !w.raw["fireThrowClock"].is_null()
        || !matches!(
            w.raw["behaviorFuncRaw"].as_i64(),
            Some(0x02115aac | 0x0210dd94 | 0x021135b8)
        )
        || w.other_raw["damageStateRaw"] != 0
        || w.other_raw["damageGuardTimerRaw"] != 0
        || w.other_raw["damageCooldownRaw"] != 0
        || w.other_raw["damageGuardFlagRaw"] != 0
        || flag(&w.other["visual"]["invincible"])
        || flag(&w.other["visual"]["starInvincible"])
        || flag(&w.me["visual"]["starInvincible"])
        || flag(&w.other["dead"])
        || !flag(&w.other["found"])
        || old.immediate_danger
        || !super::ordinary_state(w)
        || w.previous & RUN == 0
        || w.pending_inputs.iter().any(|k| k & RUN == 0)
        || matches!(base.goal.kind, GoalKind::DroppedStar | GoalKind::Equipment)
        || !w.raw["facingKnown"].as_bool().unwrap_or(false)
    {
        return None;
    }
    let dx = wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x);
    let side = dx.signum();
    let height = w.motion.depth + w.other["pos"]["y"].as_f64()? / 4096.;
    let speed = side * (w.motion.vx - w.other["vel"]["x"].as_f64()? / 4096.);
    if !(84.0..=216.).contains(&dx.abs())
        || !(-96.0..=72.).contains(&height)
        || (height > 24. && w.other["vel"]["y"].as_i64()? >= 0)
        || speed < 1.5
        || w.motion.facing != side as i64
        || own_projectiles(w).ok()? != 0
    {
        return None;
    }
    let held = (if dx > 0. { 2064 } else { 2080 }) | (base.inputs.first()? & w.previous & 2);
    base.inputs
        .get(..w.step)?
        .iter()
        .all(|&b| b == held)
        .then_some(side as i64)
}

pub(crate) fn choose(
    w: &World<'_>,
    plans: &[Candidate],
    old: &Assessment,
    index: usize,
) -> Option<(Candidate, Assessment)> {
    choose_intercept(w, plans, old, index)
}

fn choose_intercept(
    w: &World<'_>,
    plans: &[Candidate],
    old: &Assessment,
    index: usize,
) -> Option<(Candidate, Assessment)> {
    let base = &plans[index];
    let dir = ready(w, base, old)?;
    if plans.iter().any(|p| p.goal.kind == GoalKind::DroppedStar) {
        return None;
    }
    let op = opponent::approach_lane(w, LOOK);
    if op.points.len() < 18 {
        return None;
    }
    let length = w.input_delay + 2 * w.step;
    let reference = old.points.get(..length)?;
    let prior = risk_until_handoff(w, &old.points, 24);
    let mut best = None;
    let mut inner = -4.;
    let until = { 1 };
    for release in 1..=until {
        let mut p = base.clone();
        for key in &mut p.inputs[..release] {
            *key &= !RUN;
        }
        let mut a = super::evaluate(w, &p);
        if a.immediate_danger
            || !a.score.is_finite()
            || a.points.len() < length
            || a.components["risk_penalty"].as_f64()? > old.components["risk_penalty"].as_f64()?
            || a.components["unsupported_descent_penalty"].as_f64()?
                > old.components["unsupported_descent_penalty"].as_f64()?
            || reference.iter().zip(&a.points).any(|(b, v)| {
                b.state.grounded != v.state.grounded
                    || wrap(b.state.x, v.state.x).abs() > 2.
                    || (b.state.depth - v.state.depth).abs() > 1.
            })
            || risk_until_handoff(w, &a.points, 24) > prior
        {
            continue;
        }
        let Some((at, margin)) = intercept(w, &a, dir, release, &op) else {
            continue;
        };
        if margin <= inner {
            continue;
        }
        p.id = format!("approach_screen:{release}:{}", base.id);
        p.reason = "Cover the approaching rival's lane while following the current route".into();
        a.components["approach_screen"] =
            json!({"release":release,"closest":at,"margin":margin,"rival":op.reason});
        inner = margin;
        best = Some((p, a));
    }
    best
}
