//! Shared, bounded opportunities in the currently observed board.
//!
//! A candidate's goal names the proposal's motivation, not its benefit. This
//! module accepts only its inputs and the already computed self trajectory so
//! relabelling an identical sequence cannot change its opportunity assessment.
use super::{geometry::Body, goals, goals::GoalAssessment};
use crate::junior::physics::Point;
use crate::junior::types::{Candidate, Goal, GoalKind, World};
use serde_json::json;

const MAX_GOALS: usize = 7;
mod tactical;

/// Prepare once per decision and reuse for fresh, continued and pulse plans.
/// This preserves the navigator's observed box history; it never rebuilds it.
#[derive(Debug)]
pub(crate) struct BoardGoals {
    goals: Vec<Goal>,
    tactical: bool,
}

pub(crate) const fn shared_tactical_enabled() -> bool {
    false
}

pub(crate) fn prepare(world: &World<'_>) -> BoardGoals {
    let mut goals: Vec<_> = crate::junior::candidates::goals(world)
        .into_iter()
        .filter(|goal| {
            matches!(
                goal.kind,
                GoalKind::NaturalStar | GoalKind::DroppedStar | GoalKind::Equipment | GoalKind::Box
            ) && goal.value.is_finite()
                && goal.value > 0.0
        })
        .take(MAX_GOALS)
        .collect();
    let tactical = shared_tactical_enabled();

    if tactical {
        goals.extend(tactical::goals(world));
    }
    BoardGoals { goals, tactical }
}

pub(super) fn assess(
    world: &World<'_>,
    board: &BoardGoals,
    inputs: &[i64],
    points: &[Point],
    body: Body,
    height: f64,
) -> GoalAssessment {
    let mut best: Option<(&Goal, GoalAssessment)> = None;
    let mut opportunities = Vec::with_capacity(board.goals.len());
    for goal in &board.goals {
        // In particular, remaining::assess needs the entire future input list,
        // including submitted frames beyond the ordinary forecast horizon.
        // Do not substitute the applied/pending prefix or only the first step.
        let proposal = Candidate {
            id: goal.id.clone(),
            goal: goal.clone(),
            inputs: inputs.to_vec(),
            reason: String::new(),
        };
        let assessment = goals::assess(world, &proposal, points, body, height);
        let finite = assessment.utility.is_finite();
        opportunities.push(json!({
            "goal":goal.id,"kind":goal.kind,"utility":assessment.utility,
            "finite":finite,
        }));
        if finite
            && assessment.utility > 0.0
            && best.as_ref().is_none_or(|(old_goal, old)| {
                assessment.utility.total_cmp(&old.utility).is_gt()
                    || (assessment.utility.total_cmp(&old.utility).is_eq() && goal.id < old_goal.id)
            })
        {
            best = Some((goal, assessment));
        }
    }
    let (best_goal, mut assessment) = best.map_or_else(
        || {
            (
                None,
                GoalAssessment {
                    utility: 0.0,
                    detail: json!({
                        "value":0.0,"residual_utility":0.0,
                        "potential_overlap_frame":null,"potential_overlap_confidence":null,
                        "potential_reward":0.0,"box_head_contact_frame":null,"box_reward":0.0,
                        "pickup_supported_handoff":false,"landing_supported_handoff":false,
                        "landing_reward":0.0,"actual_gain_predicted":false,
                        "target_model":"no_positive_board_opportunity",
                    }),
                },
            )
        },
        |(goal, assessment)| (Some(goal), assessment),
    );
    assessment.detail["board_model"] = json!("shared_observed_opportunities_max_v1");
    assessment.detail["board_goal_count"] = json!(board.goals.len());
    assessment.detail["board_goal_limit"] = json!(MAX_GOALS);
    assessment.detail["board_best_goal"] = json!(best_goal);
    assessment.detail["board_opportunities"] = json!(opportunities);
    assessment.detail["candidate_goal_label_used"] = json!(false);
    assessment.detail["opportunity_values_are_not_gain_probabilities"] = json!(true);
    if board.tactical {
        tactical::annotate(&mut assessment.detail, &board.goals);
    }
    assessment
}
