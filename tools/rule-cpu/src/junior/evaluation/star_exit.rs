//! Safe exits after intercepting a moving star at a predicted frame.
use super::{airborne_route::ApproachShots, known_tile, risk_until_handoff, Body};
use crate::junior::observation::buttons;
use crate::junior::types::{Assessment, Candidate, World};

pub(super) struct Exit {
    pub(super) inputs: Vec<i64>,
    pub(super) through: usize,
    pub(super) risk: f64,
}

// After a pickup the real policy can change its command at the next decision.
// Check a few such exits, with the input delay still present, before accepting
// the approach. This also allows a runner to brake on a narrow platform.
pub(super) fn exit_after_contact(
    w: &World<'_>,
    body: Body,
    shots: &ApproachShots,
    plan: &Candidate,
    hit: usize,
    dir: i64,
    old: &Assessment,
) -> Option<Exit> {
    let decision = hit.div_ceil(w.step) * w.step;
    let limit = hit + 12 * w.step;
    let mut best: Option<Exit> = None;
    for (steer, duration, jump) in [
        (dir, limit, false),
        (0, limit, false),
        (-dir, w.step, false),
        (-dir, 2 * w.step, false),
        (-dir, limit, false),
        (dir, 2 * w.step, true),
        (-dir, 2 * w.step, true),
    ] {
        let mut submitted = plan.inputs.clone();
        submitted.resize(limit, *plan.inputs.last()?);
        for (i, held) in submitted.iter_mut().enumerate().skip(decision) {
            let active = i < decision + duration;
            let direction = if active {
                steer
            } else if jump {
                dir
            } else {
                0
            };
            *held = (*held & 2048) | buttons(direction);
            if active && jump {
                *held |= 2;
            }
        }
        let mut applied = w.pending_inputs.clone();
        applied.extend(&submitted[..limit - w.input_delay]);
        let (points, _) = crate::junior::self_forecast::forecast(w, &applied);
        let Some((through, risk)) = supported_exit(w, body, shots, &points, hit, old) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|other| (risk, through) < (other.risk, other.through))
        {
            best = Some(Exit {
                inputs: submitted,
                through,
                risk,
            });
        }
    }
    best
}

pub(super) fn supported_exit(
    w: &World<'_>,
    body: Body,
    shots: &ApproachShots,
    points: &[crate::junior::physics::Point],
    hit: usize,
    old: &Assessment,
) -> Option<(usize, f64)> {
    let rest = points.get(hit - 1..)?.windows(w.step).position(|window| {
        window.iter().all(|p| {
            p.state.grounded
                && [-body.hw, body.hw]
                    .iter()
                    .all(|dx| known_tile(w, p.state.x + dx, p.state.depth + 1.) == Some(true))
        })
    })?;
    let through = (hit - 1 + rest + w.step).max(hit + w.step);
    if !shots.clear_until(w, body, points.get(..through)?) {
        return None;
    }
    let common = through.min(old.points.len());
    let acceptable =
        risk_until_handoff(w, points, common) <= risk_until_handoff(w, &old.points, common);

    let acceptable =
        acceptable || super::drop_course::only_rising_contact(w, body, &points[..through]);
    acceptable.then(|| (through, risk_until_handoff(w, points, through)))
}
