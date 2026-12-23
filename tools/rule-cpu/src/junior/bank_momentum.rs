//! Use a raised bank as a running takeoff while approaching the next natural star.
use crate::junior::observation::{buttons, flag, wrap};
use crate::junior::{
    candidates, evaluation, self_forecast, shot_over_gap,
    types::{Assessment, Candidate, GoalKind, World},
};

fn near_bank(w: &World<'_>, dir: f64) -> Option<f64> {
    if !(152. ..=224.).contains(&w.motion.depth) {
        return None;
    }
    let (left, right) = (0..=4)
        .find_map(|n| shot_over_gap::banks(w.navigator, w.motion.x + dir * f64::from(n) * 16.))?;
    let (near, far) = if dir > 0. {
        (left, right)
    } else {
        (right, left)
    };
    (4. ..=56.)
        .contains(&(wrap(near, w.motion.x) * dir))
        .then_some(far)
}

fn next_support(w: &World<'_>, base: &Candidate, dir: f64) -> Option<f64> {
    if !w.motion.grounded {
        return None;
    }
    let (x, depth) = base.goal.waypoint?;
    if (depth - w.motion.depth).abs() > 4. || !(16. ..=144.).contains(&(wrap(x, w.motion.x) * dir))
    {
        return None;
    }
    let route = w.navigator.route(
        w.motion.x,
        w.motion.depth,
        base.goal.x,
        base.goal.depth,
        false,
    )?;
    let pair = route
        .path
        .windows(2)
        .find(|p| (p[0].0 as f64, p[0].1 as f64) == (x, depth))?;
    let (next_x, next_depth) = (pair[1].0 as f64, pair[1].1 as f64);
    if !(48. ..=176.).contains(&(wrap(next_x, x) * dir))
        || !(16. ..=128.).contains(&(next_depth - depth))
    {
        return None;
    }
    // The common landing proof requires another eight pixels beyond this
    // boundary. Here the boundary represents the middle of a supported tile.
    Some(next_x - dir * 8.)
}

pub(crate) fn choose(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if base.goal.kind != GoalKind::NaturalStar
        || w.step != 6
        || !(96. ..=224.).contains(&w.motion.depth)
        || !matches!(w.form, 0..=2)
        || !matches!(
            w.raw["actionFlagRaw"].as_i64(),
            Some(0 | 2 | 0x100000 | 0x100002)
        )
        || !matches!(w.raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageStateRaw"] != 0
        || w.raw["updateLockedRaw"] != 0
        || w.raw["transitioningRaw"] != 0
        || flag(&w.me["dead"])
        || flag(&w.me["visual"]["starInvincible"])
        || candidates::nearby_opposing_shot(w)
    {
        return None;
    }
    let dx = wrap(base.goal.x, w.motion.x);
    let dir = dx.signum();
    if dx.abs() < 96. || w.motion.vx * dir < 0.75 || (!w.motion.grounded && w.motion.vy > -0.25) {
        return None;
    }
    let rival_x = w.other["pos"]["x"].as_f64()? / 4096.;
    let ahead = wrap(rival_x, w.motion.x) * dir;
    let (far, through_waypoint) = near_bank(w, dir)
        .map(|far| (far, false))
        .or_else(|| next_support(w, base, dir).map(|far| (far, true)))?;
    let rival_below_support = through_waypoint
        && -w.other["pos"]["y"].as_f64()? / 4096. - w.motion.depth >= 64.
        && w.other["vel"]["y"].as_i64()? <= 4096
        && w.navigator.occupied(w.motion.x, w.motion.depth + 2.);
    if !flag(&w.other["dead"]) && (-56. ..=120.).contains(&ahead) && !rival_below_support {
        return None;
    }
    if wrap(base.goal.x, far) * dir < 32. {
        return None;
    }
    // A base route already clearing this bank can keep its current controls.
    if old
        .points
        .iter()
        .any(|p| p.state.grounded && wrap(p.state.x, far) * dir >= 8. && p.state.depth <= 272.)
    {
        return None;
    }
    let run = buttons(dir as i64) | 2048;
    let delay = w.pending_inputs.len();
    let mut best = None;
    for runway in [0, 6, 12, 18, 24] {
        if runway == 0 && w.pending_inputs.last().copied().unwrap_or(w.previous) & 3 != 0 {
            continue;
        }
        let holds: &[usize] = if through_waypoint {
            &[18, 36, 48]
        } else {
            &[18, 36]
        };
        for &hold in holds {
            let mut inputs = vec![run; if through_waypoint { 114 } else { 96 }];
            inputs[runway..runway + hold].fill(run | 2);
            let mut applied = w.pending_inputs.clone();
            applied.extend(&inputs);
            let (path, _) = self_forecast::forecast(w, &applied);
            let Some(flight) = path.get(delay + runway..) else {
                continue;
            };
            if !flight.first().is_some_and(|p| p.launch) {
                continue;
            }
            let Some(land) = flight.iter().position(|p| p.state.grounded) else {
                continue;
            };
            let Some(supported) = flight.get(land..land + w.step) else {
                continue;
            };
            if flight[..land]
                .iter()
                .any(|p| p.contact == Some("ceiling") || p.state.depth > 273.)
                || !supported.iter().all(|p| {
                    p.state.grounded
                        && p.state.depth <= 272.
                        && wrap(p.state.x, far) * dir >= 8.
                        && [-7., 0., 7.]
                            .iter()
                            .all(|off| w.navigator.occupied(p.state.x + off, p.state.depth + 1.))
                })
            {
                continue;
            }
            let arrival = runway + land;
            if best
                .as_ref()
                .is_some_and(|(best_time, _, _)| *best_time <= arrival)
            {
                continue;
            }
            let kind = if through_waypoint {
                "through_waypoint"
            } else {
                "bank_momentum"
            };
            let plan = Candidate {
                id: format!("{kind}:{}",base.goal.id),
                goal: base.goal.clone(),
                inputs,
                reason: format!("Preserve approach speed, take off at +{runway} for {hold} frames and land on the next support at +{arrival}"),
            };
            let score = evaluation::evaluate(w, &plan);
            if !score.immediate_danger {
                best = Some((arrival, plan, score));
            }
        }
    }
    best.map(|(_, p, s)| (p, s))
}

#[derive(Default)]
pub(crate) struct Transit(Option<Commit>);

struct Commit {
    start: i64,
    last: i64,
    plan: Candidate,
    positions: Vec<(f64, f64)>,
    score: i64,
    form: i64,
}

impl Transit {
    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(Candidate, Assessment)> {
        if let Some(mut commit) = self.0.take() {
            let elapsed = usize::try_from(w.frame - commit.start).ok()?;
            if commit.last + w.step as i64 == w.frame
                && elapsed > 0
                && elapsed < w.horizon
                && commit.may_continue(w, elapsed)
            {
                let mut plan = commit.plan.clone();
                plan.id = format!("transit_follow:{}", plan.goal.id);
                plan.inputs = plan.inputs.get(elapsed..)?.to_vec();
                plan.reason=format!("Continue the verified transit while the live position agrees at +{elapsed} frames");
                let score = evaluation::evaluate(w, &plan);
                let contact =
                    score.components["risk"]["opponent"]["nominal_contact_frame"].as_u64();
                if !score.immediate_danger && !contact.is_some_and(|f| f <= 18) {
                    commit.last = w.frame;
                    self.0 = Some(commit);
                    return Some((plan, score));
                }
            }
        }
        let (plan, score) = choose(w, base, old)?;
        if plan.id.starts_with("through_waypoint:") {
            let positions = score
                .points
                .iter()
                .map(|p| (p.state.x, p.state.depth))
                .collect();
            self.0 = Some(Commit {
                start: w.frame,
                last: w.frame,
                plan: plan.clone(),
                positions,
                score: w.stars,
                form: w.form,
            });
        }
        Some((plan, score))
    }
}

impl Commit {
    fn may_continue(&self, w: &World<'_>, elapsed: usize) -> bool {
        let Some(&(x, depth)) = self.positions.get(elapsed - 1) else {
            return false;
        };
        let obs = &w.decision["observation"];
        let star = &obs["targets"]["bigStarActor"];
        w.stars == self.score
            && w.form == self.form
            && self.plan.inputs.get(elapsed - 1) == Some(&w.previous)
            && wrap(x, w.motion.x).abs() <= 3.
            && (depth - w.motion.depth).abs() <= 3.
            && w.raw["damageStateRaw"] == 0
            && w.raw["updateLockedRaw"] == 0
            && w.raw["transitioningRaw"] == 0
            && !flag(&w.me["dead"])
            && flag(&star["found"])
            && star["pos"]["x"]
                .as_f64()
                .is_some_and(|raw| wrap(raw / 4096., self.plan.goal.x).abs() < 1.)
            && star["pos"]["y"]
                .as_f64()
                .is_some_and(|raw| (-raw / 4096. - self.plan.goal.depth).abs() < 1.)
            && !candidates::nearby_opposing_shot(w)
            && !crate::junior::observation::array(&obs["entities"])
                .iter()
                .any(|e| {
                    e["category"] == "dropped_star_item"
                        && e["state"] == 1
                        && e["pos"]["x"]
                            .as_f64()
                            .is_some_and(|raw| wrap(raw / 4096., w.motion.x).abs() <= 48.)
                        && e["pos"]["y"]
                            .as_f64()
                            .is_some_and(|raw| (-raw / 4096. - w.motion.depth).abs() <= 48.)
                })
    }
}
