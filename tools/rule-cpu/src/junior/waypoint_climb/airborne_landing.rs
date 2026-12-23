//! An airborne position can be nearest to the next graph node before the
//! player has actually landed on the block from which that next jump starts.
use super::arrival;
use crate::junior::observation::{delta, flag, wrap};
use crate::junior::{
    candidates, evaluation,
    types::{Assessment, Candidate, GoalKind, World},
};

pub(crate) fn follow(
    w: &World<'_>,
    base: &Candidate,
    old: &Assessment,
    previous: &(i64, Candidate),
) -> Option<(Candidate, Assessment)> {
    let (last, prior) = previous;
    let lower = prior.goal.waypoint?;
    let upper = base.goal.waypoint?;
    if w.step != 6
        || w.frame - last != w.step as i64
        || w.motion.grounded
        || !evaluation::ordinary_state(w)
        || !crate::junior::self_forecast::enabled(w)
        || base.goal.kind != GoalKind::NaturalStar
        || prior.goal.id != base.goal.id
        || !prior.goal.waypoint_jump
        || lower.1 - upper.1 < 16.
        || wrap(lower.0, w.motion.x).abs() > 32.
        || prior.inputs.get(w.step - 1) != Some(&w.previous)
        || old.components["target"]["potential_overlap_frame"].is_u64()
        || !flag(&w.other["found"])
        || (!flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 112.)
        || candidates::nearby_opposing_shot(w)
    {
        return None;
    }
    // Only intervene when the newly chosen movement would actually land
    // below the previous support. A higher landing is already progress.
    let replaced_floor = old.points.windows(w.step).find_map(|span| {
        let floor = span[0].state.depth;
        span.iter()
            .all(|p| {
                p.state.grounded
                    && p.state.depth == floor
                    && (evaluation::known_tile(w, p.state.x, floor + 1.) == Some(true))
            })
            .then_some(floor)
    })?;
    if replaced_floor - lower.1 < 16. {
        return None;
    }
    let remaining = prior.inputs.get(w.step..)?;
    let command = *remaining.first()?;
    if remaining.get(..w.step)?.iter().any(|&mask| mask != command) {
        return None;
    }
    let plan = Candidate {
        id: format!("land_on_previous_waypoint:{}", base.goal.id),
        goal: prior.goal.clone(),
        inputs: remaining.to_vec(),
        reason: "Finish landing on the current block before attempting the next climb".into(),
    };
    let mut score = evaluation::evaluate(w, &plan);
    let at = arrival(w, &score.points, lower)?;
    let through = at + w.step + 1;
    if score.immediate_danger
        || score.points[..at]
            .iter()
            .any(|p| p.state.grounded && p.state.depth > lower.1)
        || evaluation::risk_until_handoff(w, &score.points, through)
            > evaluation::risk_until_handoff(w, &old.points, through)
    {
        return None;
    }
    score.components["finish_waypoint_landing"] = serde_json::json!({"landing":lower, "next":upper, "alternative_floor":replaced_floor, "after":at+1});
    Some((plan, score))
}
