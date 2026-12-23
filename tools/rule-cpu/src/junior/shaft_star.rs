//! A deliberate walk off the lip toward a visible star between two stair walls.
use crate::junior::observation::{buttons, flag, solid, terrain_cell, wrap};
use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, GoalKind, World},
};
use serde_json::Value;

pub(crate) mod round_trip;

pub(crate) fn walled_shaft(me: &Value, dx: f64, dy: f64) -> bool {
    // Confirm that the star's path is open and that there are two walls to
    // kick from. A previously broken or partially observed stair is different.
    [-56., -24., 8., 24.].into_iter().all(|y| {
        [-24., -8., 8., 24.].into_iter().all(|x: f64| {
            terrain_cell(me, dx + x, dy + y).map(|mask| solid(Some(mask))) == Some(x.abs() > 16.)
        })
    })
}

fn can_steer_in_shaft(world: &World<'_>) -> bool {
    matches!(world.form, 0..=2)
}

pub(crate) fn clear_entry_window(
    w: &World<'_>,
    plans: &[Candidate],
    active: Option<&(i64, Candidate)>,
) -> bool {
    let ordinary_rival = matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2));
    let distant_shell = matches!(w.form, 0..=2)
        && w.other_raw["currentPowerupRaw"] == 5
        && w.other_raw["requestedPowerupRaw"] == 5
        && w.other_raw["transitioningRaw"] == 0
        && w.other["visual"]["starInvincible"] == 0
        && w.other["visual"]["mega"] == 0
        && matches!(w.other["visual"]["shellState"].as_i64(), Some(0..=2));
    if !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || crate::junior::candidates::nearby_opposing_shot(w)
    {
        return false;
    }
    let Some(goal) = plans
        .iter()
        .map(|p| &p.goal)
        .find(|g| g.kind == GoalKind::NaturalStar)
    else {
        return false;
    };
    if wrap(goal.x, w.motion.x).abs() > 48. {
        return false;
    }
    let Some(rival_x) = w.other["pos"]["x"].as_f64().map(|x| x / 4096.) else {
        return false;
    };
    let remaining = wrap(rival_x, goal.x)
        .abs()
        .min(wrap(rival_x, w.motion.x).abs());
    // Nine stars in a live standard round identifies the ten-star setting.
    // The last pickup can finish the round before a wall-kick escape is needed.
    // Still require room to collect it, a lower rival moving away or stationary,
    // and the same actual stair geometry and immediate danger checks as descent.
    let winning_window = false;
    let committed = active.is_some_and(|(at, p)| {
        *at + w.step as i64 == w.frame && p.goal.id == goal.id && p.id.ends_with(":shaft_descent")
    });
    // A shell across the stage is not covering the mouth of the shaft. Require
    // more separation than for ordinary forms, then recheck its approach on
    // every decision, including after the player has left the lip.
    let shell_window = distant_shell && remaining >= if committed { 240. } else { 320. };
    let sheltered_shell = matches!(w.form, 0..=2)
        && w.other_raw["currentPowerupRaw"] == 5
        && w.other_raw["requestedPowerupRaw"] == 5
        && w.other_raw["transitioningRaw"] == 0
        && w.other["visual"]["shellState"] == 0
        && w.other["visual"]["mega"] == 0
        && protected_by_far_wall(w, goal.x, goal.depth, rival_x, committed);
    if !ordinary_rival && !winning_window && !shell_window && !sheltered_shell {
        return false;
    }
    // Most observed human wall kicks began 28–35f after leaving the bank.
    // Allow an extra approach margin before entering; reassess nearby shots on every decision.
    let entry_clear = remaining >= 240. || winning_window || sheltered_shell;

    (committed && (remaining >= 144. || winning_window || sheltered_shell))
        || (w.motion.grounded
            && entry_clear
            && !plans.iter().any(|p| {
                p.goal.kind == GoalKind::DroppedStar
                    && wrap(p.goal.x, w.motion.x).abs() <= 48.
                    && (p.goal.depth - w.motion.depth).abs() <= 48.
            }))
}

fn protected_by_far_wall(
    w: &World<'_>,
    x: f64,
    depth: f64,
    rival_x: f64,
    descending: bool,
) -> bool {
    let to_star = wrap(x, w.motion.x);
    let beyond = wrap(rival_x, x);
    let rim = if descending {
        depth - 64.
    } else {
        w.motion.depth
    };
    if !matches!(w.other["visual"]["starInvincible"].as_i64(), Some(0))
        || (beyond * to_star <= 0. && !(descending && to_star.abs() <= 16.))
        || beyond.abs() < 80.
        || !(56.0..=72.).contains(&(depth - rim))
    {
        return false;
    }
    let (Some(y), Some(vx), Some(vy)) = (
        w.other["pos"]["y"].as_f64(),
        w.other["vel"]["x"].as_f64(),
        w.other["vel"]["y"].as_f64(),
    ) else {
        return false;
    };
    let lower = -y / 4096. - rim;
    // A small hop behind the opposite wall need not interrupt a descent that
    // has already started. In the native shell tapes a living shell covered at
    // most 54px in 18f. Recheck every 6f, reserving 24px for the shaft edge.
    let behind_wall = descending
        && (-16.0..=80.).contains(&lower)
        && beyond.abs() >= 24. + 3. * (3 * w.step) as f64;
    if (!behind_wall && (!(32.0..=80.).contains(&lower) || vy > 0.))
        || -vx / 4096. * beyond.signum() > 1.5
    {
        return false;
    }
    let wall_x = to_star + 24. * beyond.signum();
    let last_probe = if behind_wall { 28. } else { lower - 4. };
    [4., 20., last_probe].into_iter().all(|y| {
        terrain_cell(w.me, wall_x, y + rim - w.motion.depth).is_some_and(|tile| solid(Some(tile)))
    })
}

pub(crate) fn approach_wall(
    world: &World<'_>,
    last: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let (frame, plan) = last?;
    if world.frame - frame != world.step as i64
        || !(plan.id.ends_with(":shaft_descent") || plan.id.ends_with(":shaft_wall_approach"))
        || plan.goal.kind != GoalKind::NaturalStar
        || world.motion.grounded
        || world.motion.vy >= 0.
        || !can_steer_in_shaft(world)
        || world.raw["damageStateRaw"] != 0
        || world.raw["updateLockedRaw"] != 0
        || !matches!(world.raw["physicsFlagRaw"].as_i64(), Some(0 | 2))
    {
        return None;
    }
    let dx = wrap(plan.goal.x, world.motion.x);
    let dy = plan.goal.depth - world.motion.depth;
    if dx.abs() > 16. || !(-48.0..=64.).contains(&dy) || !walled_shaft(world.me, dx, dy) {
        return None;
    }
    // The drop race can end while the runner is already falling between the
    // walls. Keep the entry direction until the observed slide can take over.
    let &held = plan.inputs.first()?;
    let walk = false;

    if !matches!((walk, held), (false, 2064 | 2080) | (true, 16 | 32)) {
        return None;
    }
    let target = &world.decision["observation"]["targets"]["bigStarActor"];
    let vacated = match target["found"].as_i64()? {
        0 => true,
        1 => {
            wrap(target["pos"]["x"].as_f64()? / 4096., plan.goal.x).abs() > 1.
                || (target["pos"]["y"].as_f64()? / -4096. - plan.goal.depth).abs() > 1.
        }
        _ => return None,
    };
    let kick = vacated
        && world.previous & 3 == 0
        && crate::junior::wall_router::observed_slide(world.decision, world.player)
        && flag(
            &world.me["contact"][if held & 16 != 0 {
                "wallRight"
            } else {
                "wallLeft"
            }],
        );
    let movement = if kick {
        "shaft_wall_kick"
    } else {
        "shaft_wall_approach"
    };
    let next = Candidate {
        id: format!("{}:{movement}", plan.goal.id),
        goal: plan.goal.clone(),
        inputs: vec![held | if kick { 2 } else { 0 }; world.step],
        reason: "move into the wall, then kick when sliding after the star leaves".into(),
    };
    let assessment = evaluation::evaluate(world, &next);
    assessment.score.is_finite().then_some((next, assessment))
}

pub(crate) fn descent(world: &World<'_>, plans: &[Candidate]) -> Option<(Candidate, Assessment)> {
    let rival_x = world.other["pos"]["x"].as_i64()? as f64 / 4096.;
    if !flag(&world.other["dead"]) && wrap(rival_x, world.motion.x).abs() < 80. {
        return None;
    }
    shaft_route(world, plans)
}

fn shaft_route(world: &World<'_>, plans: &[Candidate]) -> Option<(Candidate, Assessment)> {
    // The route assumes ordinary horizontal control, including a wall slide.
    if !can_steer_in_shaft(world)
        || world.raw["damageStateRaw"].as_i64() != Some(0)
        || world.raw["updateLockedRaw"].as_i64() != Some(0)
        || !matches!(
            world.raw["physicsFlagRaw"].as_i64(),
            Some(0 | 2 | 128 | 130)
        )
        || !flag(&world.other["found"])
    {
        return None;
    }
    let goal = &plans
        .iter()
        .find(|p| p.goal.kind == GoalKind::NaturalStar)?
        .goal;
    let dx = wrap(goal.x, world.motion.x);
    let dy = goal.depth - world.motion.depth;
    if dx.abs() > 48. || !(4.0..=72.).contains(&dy) || !walled_shaft(world.me, dx, dy) {
        return None;
    }
    let direction = if dx.abs() > 16. {
        // At the stair top, check the actual surface between us and the lip.
        if !world.motion.grounded || !(56.0..=72.).contains(&dy) {
            return None;
        }
        let support = |offset| terrain_cell(world.me, offset, 4.).map(|m| solid(Some(m)));
        let lip = dx - 20. * dx.signum();
        if [0., lip / 2., lip]
            .into_iter()
            .any(|at| support(at) != Some(true))
        {
            return None;
        }
        dx.signum()
    } else if world.motion.vy > 0.75 {
        return None;
    } else if world.motion.vx.abs() > 0.35 {
        // Keep the inward travel through the centre. Steering back to the
        // centre each decision interrupts the descent before the pickup.
        world.motion.vx.signum()
    } else if dx.abs() > 1. {
        -dx.signum()
    } else {
        return None;
    };
    // A running Blue Shell can lock into a 2.75px/frame roll and lose the
    // steering that this route needs at the wall. Enter at walking speed.
    let walk = world.form == 5;
    // With a Koopa in hand, holding RUN against the shaft wall can prevent
    // the slide from starting. Begin the throw on the lip, before falling.

    let run = if walk { 0 } else { 2048 };
    let held = buttons(direction as i64) | run;
    let plan = Candidate {
        id: format!("{}:shaft_descent", goal.id),
        goal: goal.clone(),
        inputs: vec![held; world.step],
        reason: "walk off the observed stair lip and slide until the natural star is collected"
            .into(),
    };
    let score = evaluation::evaluate(world, &plan);
    (!score.immediate_danger && score.score.is_finite()).then_some((plan, score))
}
