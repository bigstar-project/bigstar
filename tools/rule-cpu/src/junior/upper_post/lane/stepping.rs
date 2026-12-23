//! From the far side of the staircase, take the opposite step before
//! attempting the full-height jump. All controls here stay on the 6f grid.
use super::*;
use crate::junior::evaluation::upper_walk::Watch;

const ID: &str = "cross_stair_to_upper_lane";
const FINISH: usize = 60;

fn crossing(run: usize, turn: usize, jump: usize, held: usize) -> Vec<i64> {
    let mut first: Vec<_> = (0..jump + held + 30)
        .map(|t| {
            let dir = if t < run {
                -1
            } else if t < run + turn {
                1
            } else {
                0
            };
            RUN | buttons(dir)
                | if (jump..jump + held).contains(&t) {
                    2
                } else {
                    0
                }
        })
        .collect();
    first.resize(first.len() + FINISH, RUN);
    first
}

// The suffix length encodes time until (or since) the second press. No
// persistent timer survives a decision in which another action wins.
fn finish(path: &[i64], steer: usize) -> Vec<i64> {
    let mut tape = path.to_vec();
    let len = tape.len();
    for (index, bits) in tape.iter_mut().enumerate() {
        if let Some(t) = FINISH.checked_sub(len - index) {
            let dir = if t < steer {
                -1
            } else if t < steer + 12 {
                1
            } else {
                0
            };
            *bits = RUN | buttons(dir) | if t < 36 { 2 } else { 0 };
        }
    }
    tape
}

fn project(
    w: &World<'_>,
    s: Shelf,
    inputs: &[i64],
) -> Option<(f64, f64, Vec<crate::junior::physics::Point>)> {
    let tape = [w.pending_inputs.as_slice(), inputs].concat();
    let (mut p, _) = self_forecast::forecast(w, &tape);
    if let Some(second) = inputs.len().checked_sub(FINISH) {
        let at = p.get(second + w.input_delay - 1)?.state;
        if !at.grounded || at.depth != 208. || !(832. ..=864.).contains(&at.x.rem_euclid(1024.)) {
            return None;
        }
    }
    let t = p.windows(w.step).position(|span| {
        span.iter()
            .all(|pt| pt.state.grounded && pt.state.depth == LEVEL && s.inside(pt.state.x))
    })?;
    let rest = p.get(..t + w.step * 2)?;
    if rest.iter().any(|pt| pt.contact == Some("ceiling")) {
        return None;
    }
    let end = rest.last()?.state;
    if !end.grounded || end.depth != LEVEL || !s.inside(end.x) {
        return None;
    }
    p.truncate(t + w.step * 2);
    Some((t as f64 + end.vx.abs() * 1.5, end.x, p))
}

fn check(w: &World<'_>, s: Shelf, watch: &Watch, inputs: &[i64]) -> Option<(f64, f64)> {
    let (cost, x, path) = project(w, s, inputs)?;
    (!watch.obstructed(&path)).then_some((cost, x))
}

fn approved(
    w: &World<'_>,
    base: &Candidate,
    x: f64,
    inputs: Vec<i64>,
) -> Option<(Candidate, Assessment)> {
    let mut p = propose(w, base, CLIMB, x, vec![]);
    p.inputs = inputs;
    // The normal evaluator still rejects hazards in the short term.
    let (mut p, a) = admissible(w, p)?;
    p.id = ID.into();
    p.goal.id = ID.into();
    p.reason = "Use a short stair hop before accelerating onto the high row".into();
    Some((p, a))
}

fn screen(
    w: &World<'_>,
    base: &Candidate,
    s: Shelf,
    watch: &Watch,
    run: &[i64],
) -> Option<(Candidate, Assessment)> {
    if w.motion.grounded
        || w.motion.vx >= 0.
        || w.motion.facing != -1
        || !(12..=FINISH).contains(&run.len())
    {
        return None;
    }
    let straight = finish(run, 36);
    let (_, _, path) = project(w, s, &straight)?;
    let (_, when) = watch.obstacle(&path)?;
    if !(2..=36).contains(&when) {
        return None;
    }
    for prepare in [false, true] {
        let mut inputs = straight.clone();
        if prepare {
            if w.previous & RUN == 0
                || !w.raw["fireThrowClock"].is_null()
                || evaluation::own_projectiles(w).ok()? >= 2
            {
                continue;
            }
            for k in &mut inputs[..w.step] {
                *k &= !RUN;
            }
        }
        // Losing run acceleration can change both the contact and the
        // landing. Check the final inputs, including any late intervention.
        let Some((_, x, _)) = project(w, s, &inputs) else {
            continue;
        };
        let Some((mut p, mut score)) = approved(w, base, x, inputs) else {
            continue;
        };
        let (_, _, actual) = project(w, s, &p.inputs)?;
        let Some((guid, deadline)) = watch.obstacle(&actual) else {
            continue;
        };
        let Some(hit) = clearance::covers_step(w, &p, &score, guid, deadline) else {
            continue;
        };
        score.components["step_interception"] =
            serde_json::json!({"actor":guid,"contact":deadline,"clear":hit});
        p.reason = "Clear a walking enemy before landing on the upper row".into();
        return Some((p, score));
    }
    None
}

fn select(
    w: &World<'_>,
    base: &Candidate,
    shelf: Shelf,
    watch: &Watch,
    run: &[i64],
) -> Option<(Candidate, Assessment)> {
    let mut choices = Vec::new();
    for turn in [36, 30, 24, 18, 42] {
        let taps = finish(run, turn);
        if let Some((cost, aim)) = check(w, shelf, watch, &taps) {
            choices.push((cost, aim, taps));
            if turn == 36 {
                break;
            }
        }
    }
    choices.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, x, inputs) in choices {
        if let Some(x) = approved(w, base, x, inputs) {
            return Some(x);
        }
    }
    None
}

pub(super) fn route(
    w: &World<'_>,
    base: &Candidate,
    active: Option<&(i64, Candidate)>,
) -> Option<(Candidate, Assessment)> {
    let prev = active.filter(|(t, p)| *t + 6 == w.frame && p.id == ID);
    if prev.is_none()
        && (!w.motion.grounded
            || w.motion.depth != 208.
            || !(896. ..=928.).contains(&w.motion.x.rem_euclid(1024.))
            || w.motion.vx > -1.
            || wrap(w.other["pos"]["x"].as_f64()? / 4096., w.motion.x).abs() < 180.)
    {
        return None;
    }
    let obs = &w.decision["observation"];
    if !evaluation::ordinary_state(w)
        || !flag(&w.other["found"])
        || flag(&w.other["dead"])
        || flag(&w.me["visual"]["starInvincible"])
        || flag(&w.other["visual"]["starInvincible"])
        || flag(&obs["targets"]["bigStarActor"]["found"])
        || array(&obs["entities"])
            .iter()
            .any(|e| e["category"] == "dropped_star_item" && e["state"] == 1)
    {
        return None;
    }
    let s = Shelf::scan(w, 160.)?;
    let watch = Watch::on_row(w, LEVEL, 104)?;
    if let Some((_, p)) = prev {
        if (w.motion.grounded && w.motion.depth == LEVEL) || p.inputs.len() <= w.step {
            return None;
        }
        let tail = &p.inputs[w.step..];

        if let Some(hit) = screen(w, base, s, &watch, tail) {
            return Some(hit);
        }
        // A short turn against momentum is part of the plan. Don't cancel it
        // just because it has made a different route possible for one tick.

        if let Some((_, x)) = check(w, s, &watch, tail) {
            if let Some(ok) = approved(w, base, x, tail.to_vec()) {
                return Some(ok);
            }
        }
        return select(w, base, s, &watch, tail);
    }
    for (left, right, init, len) in [
        (60, 0, 0, 6),
        (18, 12, 0, 6),
        (60, 0, 6, 6),
        (60, 0, 0, 12),
        (12, 0, 6, 6),
        (0, 0, 6, 6),
    ] {
        if init == 0 && w.previous & 3 != 0 {
            continue;
        }
        let tape = crossing(left, right, init, len);
        if let Some(action) = select(w, base, s, &watch, &tape) {
            return Some(action);
        }
    }
    None
}
