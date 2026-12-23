//! Adjust air speed when a rival jumps up underneath the player.
use crate::junior::observation::{buttons, delta};
use crate::junior::{
    candidates, evaluation,
    types::{Assessment, Candidate, World},
};

fn stomp_time(s: &Assessment) -> Option<u64> {
    let hit = &s.components["risk"]["opponent"]["conditional_contact"]["first_effective_event"];
    (hit["kind"] == "self_stomp_possible")
        .then(|| hit["frame"].as_u64())
        .flatten()
}

fn outside_risk(s: &Assessment) -> f64 {
    let r = &s.components["risk"];
    r["pit_penalty"].as_f64().unwrap_or(0.)
        + r["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["penalty"].as_f64())
            .sum::<f64>()
}

pub(crate) fn choose(
    w: &World<'_>,
    current: &Candidate,
    assessment: &Assessment,
) -> Option<(Candidate, Assessment)> {
    if w.motion.grounded
        || !matches!(w.form, 0..=2)
        || w.raw["damageStateRaw"] != 0
        || w.raw["updateLockedRaw"] != 0
        || w.other_raw["damageCooldownRaw"] != 0
        || w.other["vel"]["y"].as_i64()? <= 0
        || stomp_time(assessment).is_some()
        || candidates::nearby_opposing_shot(w)
    {
        return None;
    }
    if w.other_stars < 1 {
        return None;
    }
    let (dx, dy) = delta(&w.other["pos"], &w.me["pos"]);
    if dx.abs() > 64. || !(-64. ..=-6.).contains(&dy) {
        return None;
    }
    let old = *current.inputs.first()?;
    let direction = buttons(dx.signum() as i64);
    let limit = outside_risk(assessment);
    let mut best: Option<(u64, Candidate, Assessment)> = None;
    // Keep the currently planned jump and RUN buttons. Only lateral steering
    // changes, so this cannot invent a dash pulse, a new shot or a jump edge.
    for steering in [0, direction] {
        let mut plan = current.clone();
        if old & 48 == steering {
            continue;
        }
        for mask in plan.inputs.iter_mut().take(18) {
            *mask = (*mask & !48) | steering;
        }
        plan.id = format!("stomp_air_steer_{steering}");
        plan.reason = "Match horizontal speed above an ascending rival".into();
        let score = evaluation::evaluate(w, &plan);
        let Some(time) = stomp_time(&score) else {
            continue;
        };
        if time <= w.input_delay as u64
            || time > 18
            || score.immediate_danger
            || outside_risk(&score) > limit
        {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|b| time < b.0 || (time == b.0 && score.score > b.2.score))
        {
            best = Some((time, plan, score));
        }
    }
    best.map(|(_, p, s)| (p, s))
}
