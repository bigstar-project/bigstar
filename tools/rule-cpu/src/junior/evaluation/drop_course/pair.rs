//! Prefer a route that crosses two loose stars before landing. Keep a
//! forecast pickup on the original path, including its deadline.
use super::*;
use crate::junior::types::Goal;
use serde_json::Value;
use std::collections::BTreeSet;

struct Track<'a> {
    entity: &'a Value,
    id: u64,
    ready: usize,
    flight: Vec<(f64, f64)>,
}

impl<'a> Track<'a> {
    fn new(w: &World<'_>, e: &'a Value) -> Option<Self> {
        let ready = e["dropState"]["pickupTimer"].as_u64()? as usize;
        if ready > 40 || wrap(e["pos"]["x"].as_f64()? / 4096., w.motion.x).abs() > 192. {
            return None;
        }
        let flight = drop_flight::from_launch(w, e, w.horizon.min(60))?;
        (flight.len() >= ready.max(1)).then_some(Self {
            entity: e,
            id: e["actorGuid"].as_u64()?,
            ready: ready.max(1),
            flight,
        })
    }

    fn goal(&self) -> Option<Goal> {
        let e = self.entity;
        Some(Goal {
            id: format!("entity:{}", self.id),
            kind: GoalKind::DroppedStar,
            x: e["pos"]["x"].as_f64()? / 4096.,
            depth: -e["pos"]["y"].as_f64()? / 4096.,
            vx: e["vel"]["x"].as_f64()? / 4096.,
            vy: -e["vel"]["y"].as_f64()? / 4096.,
            value: 110.,
            waypoint: None,
            waypoint_jump: false,
        })
    }
}

type Hit = (usize, u64);

fn better_pair(hits: &[Hit], old: &[Hit]) -> bool {
    if hits.len() < 2 || old.len() > 1 || hits[0].1 == hits[1].1 {
        return false;
    }
    // Do not exchange an earlier catch for two distant or contested ones.
    old.first()
        .is_none_or(|&(t, uid)| hits[..2].iter().any(|&(f, a)| f <= t && a == uid))
}

pub(crate) fn choose(
    w: &World<'_>,
    plans: &[Candidate],
    scores: &[Assessment],
    selected: usize,
) -> Option<(Candidate, Assessment)> {
    let old = &scores[selected];
    let base = &plans[selected];
    if w.step != 6
        || !matches!(w.form, 1 | 2)
        || !matches!(
            base.goal.kind,
            GoalKind::DroppedStar
                | GoalKind::NaturalStar
                | GoalKind::Landing
                | GoalKind::Attack
                | GoalKind::Retreat
        )
        || (base.goal.kind == GoalKind::NaturalStar
            && old.components["target"]["potential_overlap_frame"].is_number())
    {
        return None;
    }
    let drops = array(&w.decision["observation"]["entities"])
        .iter()
        .filter(|e| drop_flight::active_drop(e));
    if drops.clone().nth(1).is_none()
        || !ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    let tracks: Vec<_> = drops.filter_map(|e| Track::new(w, e)).collect();
    if tracks.len() < 2 || !body.known {
        return None;
    }
    let contacts = |score: &Assessment| {
        let mut hits: Vec<Hit> = tracks
            .iter()
            .filter_map(|tr| {
                drop_flight::first_contact(&tr.flight, body, &score.points, tr.ready)
                    .map(|t| (t, tr.id))
            })
            .collect();
        hits.sort_unstable();
        hits
    };
    let original = contacts(old);
    if original.len() > 1 {
        return None;
    }
    let mut routes = Vec::new();
    let mut seen = BTreeSet::new();
    for (p, s) in plans.iter().zip(scores) {
        if s.immediate_danger || !s.score.is_finite() {
            continue;
        }
        let hits = contacts(s);
        if !better_pair(&hits, &original) {
            continue;
        }
        let until = hits[1].0;
        if until <= w.input_delay || until > w.input_delay + p.inputs.len() {
            continue;
        }
        let used = &p.inputs[..until - w.input_delay];
        if used.iter().any(|b| b & !(2048 | 48 | 3) != 0)
            || used
                .chunks(w.step)
                .any(|step| step.iter().any(|v| *v != step[0]))
            || !seen.insert(used)
        {
            continue;
        }
        routes.push((hits[0], hits[1], p, s.points[until - 1].state.vx));
    }
    if routes.is_empty() {
        return None;
    }
    routes.sort_by_key(|(first, second, p, _)| (second.0, first.0, p.inputs[0] & 3 != 0, &p.id));
    let shots = ApproachShots::observe(w, w.horizon + 12 * w.step)?;
    for (first, second, p, vx) in routes.into_iter().take(3) {
        let dir = if vx == 0. { 0 } else { vx.signum() as i64 };
        let Some(exit) = exit_after_contact(w, body, &shots, p, second.0, dir, old) else {
            continue;
        };
        // The normal follow-up rule can pursue the second star after the
        // first disappears. Its trajectory and safety are rechecked each tick.
        let plan = Candidate {
            id: format!("drop_course:{}", second.1),
            goal: tracks.iter().find(|tr| tr.id == second.1)?.goal()?,
            inputs: exit.inputs,
            reason: "Intercept two distinct stars along one supported path".into(),
        };
        let mut score = evaluate(w, &plan);
        if score.immediate_danger || !contacts(&score).starts_with(&[first, second]) {
            continue;
        }
        score.components["drop_course"] = json!({"actor":second.1,"source":p.id,"contact":second.0,
            "first":first,"prior":original,"supported":exit.through,"risk":exit.risk});
        return Some((plan, score));
    }
    None
}

// Both snapshots use a landing target generated by drop_rendezvous.
