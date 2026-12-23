//! Compose one RUN re-press with an existing motion plan; no firing guarantee.
use super::RUN;
use crate::junior::types::{Assessment, Candidate, World};
use std::collections::HashSet;

const MAX_EXTRA: usize = 16;
const PREFIX: &str = "run_pulse:";

/// Explicit proposal identity, including a controller-refreshed continuation.
/// Goal names and arbitrary substrings are never interpreted as pulse metadata.
pub(crate) fn is_pulse_variant(candidate: &Candidate) -> bool {
    candidate
        .id
        .trim_start_matches("continue:")
        .starts_with(PREFIX)
}

fn released_column(world: &World<'_>, source: &Candidate) -> Option<Vec<i64>> {
    let twice = world.step.checked_mul(2)?;
    if world.step == 0
        || source.inputs.len() < twice
        || source.inputs[..world.step]
            .iter()
            .any(|held| *held != source.inputs[0] || held & RUN == 0)
        || source.inputs[world.step..twice]
            .iter()
            .any(|held| held & RUN == 0)
    {
        return None;
    }
    let mut inputs = source.inputs.clone();
    for held in &mut inputs[..world.step] {
        *held &= !RUN;
    }
    Some(inputs)
}

/// Called after original plans AND the active suffix have their common primary
/// assessments. Original plans remain owned by the caller and are not replaced.
/// Per-goal coverage precedes additional sources in the same primary ordering.
pub(crate) fn pulse_variants(
    world: &World<'_>,
    plans: &[Candidate],
    assessments: &[Assessment],
) -> Vec<Candidate> {
    // `previous` is the previous submitted key. Once RUN has been released,
    // original/remaining RUN columns re-press it; proposing another release
    // every six frames would indefinitely postpone the intended edge.
    if world.raw["currentPowerupRaw"].as_i64() != Some(2)
        || world.previous & RUN == 0
        || plans.len() != assessments.len()
    {
        return Vec::new();
    }
    let mut order: Vec<_> = (0..plans.len())
        .filter(|&i| assessments[i].score.is_finite())
        .collect();
    order.sort_by(|&a, &b| {
        assessments[a]
            .immediate_danger
            .cmp(&assessments[b].immediate_danger)
            .then(assessments[b].score.total_cmp(&assessments[a].score))
            .then(plans[a].id.cmp(&plans[b].id))
    });
    // A different goal gives the same command a different purpose/value. Keep
    // those alternatives; deduplicate only within a shared goal identity.
    let mut seen: HashSet<_> = plans
        .iter()
        .map(|p| (p.goal.id.clone(), p.inputs.clone()))
        .collect();
    let mut ids: HashSet<_> = plans.iter().map(|p| p.id.clone()).collect();
    let mut eligible = Vec::new();
    for i in order {
        let source = &plans[i];
        let Some(inputs) = released_column(world, source) else {
            continue;
        };
        let id = format!("{PREFIX}{}", source.id);
        if !seen.insert((source.goal.id.clone(), inputs.clone())) || !ids.insert(id.clone()) {
            continue;
        }
        eligible.push(Candidate {
            id,
            goal: source.goal.clone(),
            inputs,
            reason: format!("release only RUN for one submitted step, then preserve source re-press and motion; source={}; firing is only an evaluated opportunity", source.id),
        });
    }
    let mut selected = vec![false; eligible.len()];
    let mut goals = HashSet::new();
    let mut result = Vec::with_capacity(MAX_EXTRA.min(eligible.len()));
    for (i, candidate) in eligible.iter().enumerate() {
        if result.len() == MAX_EXTRA {
            break;
        }
        if goals.insert(candidate.goal.id.clone()) {
            result.push(candidate.clone());
            selected[i] = true;
        }
    }
    for (i, candidate) in eligible.into_iter().enumerate() {
        if result.len() == MAX_EXTRA {
            break;
        }
        if !selected[i] {
            result.push(candidate);
        }
    }
    result
}
