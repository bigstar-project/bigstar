//! Choose where to reverse and jump from the live speed, box and ground tiles.
use super::{live_item, occupied, stock_runup::Route, Climb};
use crate::junior::{
    evaluation, self_forecast,
    types::{Assessment, World},
};
use crate::junior::{
    observation::{buttons, wrap},
    physics::Point,
};

const HORIZON: usize = 120;

struct Arrival {
    keys: Vec<i64>,
    path: Vec<Point>,
    at: usize,
}

fn at_flower(path: &[Point], climb: &Climb, ready: usize) -> Option<usize> {
    path.iter()
        .enumerate()
        .skip(ready.saturating_sub(1))
        .find_map(|(k, p)| {
            (wrap(p.state.x, climb.goal.x).abs() <= 10.
                && (climb.goal.depth - 20. ..=climb.goal.depth + 1.).contains(&p.state.depth))
            .then_some(k + 1)
        })
}

fn can_land(w: &World<'_>, climb: &Climb, path: &[Point], at: usize) -> bool {
    let isolated = [-16., 16.].iter().all(|side| {
        occupied(w.navigator, climb.goal.x + side, climb.goal.depth + 1.) == Some(false)
    });
    let supported = |p: &Point| {
        p.state.grounded
            && ((p.state.depth - climb.goal.depth).abs() <= 1.
                || (isolated && (p.state.depth - climb.floor).abs() <= 1.))
            && [-6., 6.]
                .iter()
                .all(|dx| occupied(w.navigator, p.state.x + dx, p.state.depth + 1.) == Some(true))
    };
    let Some(until) = path[at - 1..]
        .windows(w.step)
        .position(|s| s.iter().all(supported))
    else {
        return false;
    };
    path[..at - 1 + until + w.step].iter().all(|p| {
        p.state.depth <= climb.floor + 2.
            && p.contact != Some("ceiling")
            && occupied(w.navigator, p.state.x, climb.floor + 1.) == Some(true)
    })
}

pub(super) fn search(w: &World<'_>, climb: &Climb, old: &Assessment) -> Option<Route> {
    search_at(w, climb, old, w.step)
}

pub(super) fn search_at(
    w: &World<'_>,
    climb: &Climb,
    old: &Assessment,
    grid: usize,
) -> Option<Route> {
    if !w.motion.grounded || w.step != 6 || w.input_delay >= w.step {
        return None;
    }
    match self_forecast::model(w) {
        "ordinary_rising_side_v1" => {}

        "ordinary_with_wall_contact_timers" => {}
        _ => return None,
    }
    let flower = live_item(w, climb.guid)?;
    let depth = -flower["pos"]["y"].as_i64()? as f64 / 4096.;
    // An emerging flower is stationary on this tile after moving up 0.3125px per frame.
    let ready = ((depth - climb.goal.depth).max(0.) / 0.3125).ceil() as usize;
    let mut deadline = at_flower(&old.points, climb, ready).unwrap_or(HORIZON);
    let mut best = None;

    let predict = self_forecast::waypoint_forecaster(w, (climb.goal.x, climb.goal.depth))?;
    let apply = |keys: &[i64]| {
        let mut applied = w.pending_inputs.clone();
        applied.extend_from_slice(&keys[..HORIZON - w.input_delay]);

        let result = predict(&applied);

        result.0
    };
    for inward in [-1, 1] {
        let back = buttons(-inward) | 2048;
        let forward = buttons(inward) | 2048;
        for turn in (0..=60).step_by(grid) {
            let mut run = vec![forward; HORIZON];
            run[..turn].fill(back);
            let ground = apply(&run);
            for jump in (turn.saturating_sub(w.step)..=(turn + 36).min(HORIZON - 36)).step_by(grid)
            {
                if jump + w.input_delay >= deadline || (jump == 0 && w.previous & 3 != 0) {
                    continue;
                }
                let plant = match (jump + w.input_delay).checked_sub(1) {
                    Some(k) => match ground.get(k) {
                        Some(p) => p.state,
                        None => continue,
                    },
                    None => w.motion,
                };
                let distance = wrap(climb.goal.x, plant.x) * inward as f64;
                // Reversing the stick at takeoff does not reverse velocity immediately.
                // If still moving out, let the head and side probes decide clearance.
                let moving_out = plant.vx * (inward as f64) < 0.;
                if !plant.grounded || distance.abs() > 100. || (distance < 12. && !moving_out) {
                    continue;
                }
                for length in [18, 36] {
                    let mut keys = run.clone();
                    for key in &mut keys[jump..jump + length] {
                        *key |= 2;
                    }
                    // One prearranged change per decision is representable;
                    // two changes strictly inside the same step are not.
                    if grid < w.step
                        && keys[..(jump + length + w.step).min(HORIZON)]
                            .chunks(w.step)
                            .any(|part| part.windows(2).filter(|x| x[0] != x[1]).nth(1).is_some())
                    {
                        continue;
                    }
                    let path = apply(&keys);
                    if !path.get(jump + w.input_delay).is_some_and(|p| p.launch) {
                        continue;
                    }
                    let Some(at) = at_flower(&path, climb, ready) else {
                        continue;
                    };
                    if at >= deadline || !can_land(w, climb, &path, at) {
                        continue;
                    }
                    let through = at.min(3 * w.step + w.input_delay);
                    if evaluation::risk_until_handoff(w, &path, through)
                        > evaluation::risk_until_handoff(w, &old.points, through)
                    {
                        continue;
                    }
                    deadline = at;
                    best = Some(Arrival { keys, path, at });
                }
            }
        }
    }
    let arrival = best?;
    let mut position = vec![(w.motion.x, w.motion.depth)];
    position.extend(
        arrival
            .path
            .iter()
            .take(arrival.at)
            .map(|p| (p.state.x, p.state.depth)),
    );
    Some(Route::from_approach(
        w.frame,
        arrival.keys[..arrival.at].to_vec(),
        position,
    ))
}
