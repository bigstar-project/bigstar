//! Delayed takeoff before a known unsupported floor interval.
//! This proposes commands only; the common evaluator retains every risk and
//! support check. Upward wall climbing is a different primitive.
use super::{guided_column, sign, Guidance, JUMP, RUN};
use crate::junior::types::{Candidate, Goal, World};
use crate::junior::{
    observation::{buttons, solid, wrap},
    physics::Motion,
};

const MAX_EXTRA: usize = 16;
const MAX_GOALS: usize = 4;

fn foot_radius(world: &World<'_>) -> Option<f64> {
    let hitbox = &world.me["hitbox"];
    if hitbox["found"].as_i64() != Some(1)
        || hitbox["fixedPointShift"].as_i64() != Some(12)
        || hitbox["centerOffsetX"].as_i64() != Some(0)
    {
        return None;
    }
    let half = hitbox["halfWidth"].as_f64()? / 4096.0;
    (half.is_finite() && (1.0..=16.0).contains(&half)).then_some(half + 1.0)
}

fn footprint(world: &World<'_>, state: Motion, radius: f64) -> Option<bool> {
    let begin = state.x.min(state.x + state.vx * world.step as f64) - radius;
    let end = state.x.max(state.x + state.vx * world.step as f64) + radius;
    let row = ((state.depth + 0.5) / 16.0).floor() as i64;
    let mut all_solid = true;
    for column in (begin / 16.0).floor() as i64..=(end / 16.0).floor() as i64 {
        let mask = world.navigator.mask((column.rem_euclid(64), row))?;
        all_solid &= solid(Some(mask));
    }
    Some(state.grounded && all_solid)
}

/// The launch time excludes pending input, but every measured state includes
/// the actual pending prefix. An unknown floor is not treated as a known gap.
fn takeoff(world: &World<'_>, target: (f64, f64), radius: f64) -> Option<usize> {
    if !world.motion.grounded || target.1 < world.motion.depth {
        return None;
    }
    let direction = sign(wrap(target.0, world.motion.x));
    if direction == 0 || footprint(world, world.motion, radius) != Some(true) {
        return None;
    }
    let mut landing = world.motion;
    landing.x = target.0;
    landing.depth = target.1;
    landing.vx = 0.0;
    if footprint(world, landing, radius) != Some(true) {
        return None;
    }
    let mut applied = world.pending_inputs.clone();
    applied.extend(std::iter::repeat_n(buttons(direction) | RUN, world.horizon));
    let (points, _) = crate::junior::self_forecast::forecast(world, &applied);
    let mut last_supported = None;
    for elapsed in (0..world.horizon).step_by(world.step) {
        let applied_frames = world.pending_inputs.len() + elapsed;
        let state = if applied_frames == 0 {
            world.motion
        } else {
            points.get(applied_frames - 1)?.state
        };
        // A gap beyond the intended landing is not a reason to jump there.
        if wrap(target.0, state.x) * direction as f64 <= 0.0 {
            return None;
        }
        // Check the actual directional forecast over the next submission
        // interval, not a constant-velocity extrapolation during acceleration.
        let mut supported = true;
        for point in points.get(applied_frames..applied_frames + world.step)? {
            let mut stationary_footprint = point.state;
            stationary_footprint.vx = 0.0;
            supported &= footprint(world, stationary_footprint, radius)?;
        }
        match footprint(world, state, radius).map(|now| now && supported) {
            Some(true) => last_supported = Some(elapsed),
            Some(false) => {
                let launch = last_supported?;
                return (launch >= world.step && launch + 18 <= world.horizon).then_some(launch);
            }
            None => return None,
        }
    }
    None
}

pub(super) fn append(result: &mut Vec<Candidate>, world: &World<'_>) {
    if world.step == 0 || world.horizon == 0 {
        return;
    }
    let Some(radius) = foot_radius(world) else {
        return;
    };
    let original_count = result.len();
    let mut goals: Vec<Goal> = Vec::new();
    for candidate in result.iter() {
        if candidate.goal.waypoint_jump
            && candidate.goal.waypoint.is_some()
            && !goals.iter().any(|g| g.id == candidate.goal.id)
        {
            goals.push(candidate.goal.clone());
        }
    }
    let mut eligible = 0;
    for goal in goals {
        let target = goal.waypoint.expect("filtered known waypoint");
        let Some(launch) = takeoff(world, target, radius) else {
            continue;
        };
        eligible += 1;
        if eligible > MAX_GOALS {
            break;
        }
        let direction = sign(wrap(target.0, world.motion.x));
        for (early, hold) in [(0, 18), (0, 36), (world.step, 18), (world.step, 36)] {
            let jump_at = launch.saturating_sub(early);
            let last_pending = world
                .pending_inputs
                .last()
                .copied()
                .unwrap_or(world.previous);
            // The zero-runup alternative must not silently move its takeoff
            // later to release a held jump. The nonzero runway already releases it.
            if jump_at == 0 && last_pending & 3 != 0 {
                continue;
            }
            let inputs = guided_column(
                world,
                Guidance {
                    target,
                    pickup_landing: None,
                    jump_at: Some(jump_at),
                    jump_hold: hold,
                    vertical_for: 0,
                    prefix: vec![buttons(direction) | RUN; jump_at],
                },
            );
            if result
                .iter()
                .any(|p| p.goal.id == goal.id && p.inputs == inputs)
            {
                continue;
            }
            debug_assert!(inputs.iter().take(world.step).all(|v| *v == inputs[0]));
            debug_assert!(inputs[jump_at] & JUMP != 0);
            result.push(Candidate {
                id: format!("{}:support_runup_{early}_{hold}", goal.id),
                goal: goal.clone(),
                inputs,
                reason: format!(
                    "known floor gap: last supported command boundary={launch}, takeoff={jump_at}, jump hold={hold}; pending={} measured once",
                    world.pending_inputs.len()
                ),
            });
            if result.len() - original_count >= MAX_EXTRA {
                return;
            }
        }
    }
}
