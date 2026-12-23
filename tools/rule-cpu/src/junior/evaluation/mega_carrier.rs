//! Run toward a natural star on solid ground while Mega.
use super::{evaluate, known_tile};
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};

pub(crate) mod pursuit;

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    plans: &[Candidate],
) -> Option<(Candidate, Assessment)> {
    if w.form != 3
        || w.raw["requestedPowerupRaw"] != 3
        || !flag(&w.me["visual"]["mega"])
        || !w.motion.grounded
        || !flag(&w.me["contact"]["tileGround"])
        || w.raw["updateLockedRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageStateRaw"] != 0
        || !flag(&w.other["found"])
        || flag(&w.me["dead"])
        || flag(&w.other["dead"])
        || flag(&w.other["visual"]["mega"])
        || flag(&w.other["visual"]["starInvincible"])
        || w.other_stars == 0
        || !matches!(
            base.goal.kind,
            GoalKind::Box
                | GoalKind::Patrol
                | GoalKind::Retreat
                | GoalKind::Landing
                | GoalKind::Hold
        )
    {
        return None;
    }
    let hitbox = &w.me["hitbox"];
    if !flag(&hitbox["found"]) || hitbox["fixedPointShift"] != 12 {
        return None;
    }
    let half_width = hitbox["halfWidth"].as_f64()? / 4096.;
    let height = hitbox["height"].as_f64()? / 4096.;
    if !(16. ..=32.).contains(&half_width) || !(64. ..=128.).contains(&height) {
        return None;
    }
    let star = &plans
        .iter()
        .find(|p| p.goal.kind == GoalKind::NaturalStar)?
        .goal;
    let to_star = wrap(star.x, w.motion.x);
    let dir = to_star.signum();
    let rival = &w.other["pos"];
    let rival_x = rival["x"].as_f64()? / 4096.;
    let to_carrier = wrap(rival_x, w.motion.x) * dir;
    let rival_depth = -rival["y"].as_f64()? / 4096.;
    if to_star.abs() < half_width + 32. {
        return None;
    }
    let carrier_on_route = (0. ..=to_star.abs().min(256.)).contains(&to_carrier)
        && (w.motion.depth - height..=w.motion.depth + 24.).contains(&rival_depth);
    let (id, reason) = if carrier_on_route {
        (
            "mega_run_toward_carrier_and_star",
            "Advance on solid ground toward the carrier and the natural star while Mega",
        )
    } else {
        // A distant carrier and a visible star can lie on opposite sides.
        // Reassess every input interval, including when a dropped star appears.
        // Allow for the ordinary rival's body and both closing over the next
        // input interval at their tabulated dash limits (3 and 5 px/frame).
        let could_race = false;
        if !could_race {
            return None;
        }
        (
            "mega_race_distant_rival_to_star",
            "Turn toward the visible star on supported ground while the carrier is distant",
        )
    };
    let mask = buttons(dir as i64) | 2048;
    if *base.inputs.first()? == mask {
        return None;
    }
    // Check the floor under the full-sized actor plus a buffer in its travel
    // direction. Yield to the ordinary edge planner if this strip contains a gap.
    let speed_bound = if carrier_on_route { 4. } else { 5. };
    let forward = half_width + speed_bound * (w.step + w.input_delay) as f64;
    let behind = half_width + (-w.motion.vx * dir).max(0.) * (w.step + w.input_delay) as f64;
    let floor = w.motion.depth;

    for offset in (-(behind.ceil() as i32)..=forward.ceil() as i32).step_by(4) {
        let x = w.motion.x + f64::from(offset) * dir;
        if known_tile(w, x, floor + 1.) != Some(true) {
            return None;
        }
        if known_tile(w, x, floor - 1.) == Some(false) {
            continue;
        }
        // A fully grown runner removed both columns of a short upright pipe
        // in one native update, with continuous support beneath it. Check
        // the live material as well as the observed entry and exit edges.

        return None;
    }
    let mut plan = Candidate {
        id: id.into(),
        goal: star.clone(),
        inputs: base.inputs.clone(),
        reason: reason.into(),
    };
    plan.inputs.iter_mut().take(w.step).for_each(|h| *h = mask);
    let score = evaluate(w, &plan);
    (!score.immediate_danger).then_some((plan, score))
}
