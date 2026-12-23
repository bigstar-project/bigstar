//! A stock-release opportunity, not a prediction of item creation or recovery.
//! Pure proposals leave transaction state unchanged; only selection commits it.
use crate::junior::physics::Point;
use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, World},
};
use serde_json::{json, Value};

pub(crate) const X: i64 = 1024;
const SUFFIX: &str = ":reserve_release";
mod mega_exit;
pub(crate) mod mini;

/// After the finite X prefix has elapsed, even the lexical tie key must be
/// identical to the original movement continuation.
pub(crate) fn continuation_id(id: &str) -> &str {
    id.trim_end_matches(SUFFIX)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    pending_frame: Option<i64>,

    last_mega: Option<i64>,

    last_release: Option<i64>,
}

impl State {
    /// Missing observations, death and elapsed time do not prove consumption.
    /// A known different stock is the only observation that opens a new period.
    pub(crate) fn observe(&mut self, me: &Value, raw: &Value) {
        if bit(&me["found"]) != Some(true) || bit(&raw["found"]) != Some(true) {
            return;
        }
        let Some(stock @ 0..=5) = raw["inventoryPowerupRaw"].as_i64() else {
            return;
        };

        let changed = stock != 2;
        if changed {
            self.pending_frame = None;
        }
    }

    pub(crate) fn reason(&self, world: &World<'_>) -> &'static str {
        if self.pending_frame.is_some() {
            return "awaiting_observed_stock_change_no_timeout_retry";
        }
        if bit(&world.me["found"]) != Some(true)
            || bit(&world.me["dead"]) != Some(false)
            || bit(&world.raw["found"]) != Some(true)
        {
            return "missing_or_inactive_player";
        }
        if world.form != 0
            || world.raw["currentPowerupRaw"].as_i64() != Some(0)
            || world.raw["inventoryPowerupRaw"].as_i64() != Some(2)
        {
            return "requires_small_and_fire_stock";
        }
        // These observed guards describe our tested ordinary control domain;
        // they are not claimed to be the ROM's entire stock-UI acceptance gate.
        for name in [
            "damageStateRaw",
            "updateLockedRaw",
            "transitioningRaw",
            "defeatedRaw",
            "requestedPowerupRaw",
            "powerupPhaseRaw",
            "controlStateRaw",
        ] {
            if world.raw[name].as_i64() != Some(0) {
                return "missing_or_nonordinary_control";
            }
        }
        if !matches!(
            world.raw["physicsFlagRaw"].as_i64(),
            Some(0 | 2 | 128 | 130)
        ) || !matches!(world.raw["actionFlagRaw"].as_i64(), Some(0 | 0x100000))
            || !matches!(
                world.raw["behaviorFuncRaw"].as_i64(),
                Some(0x02115aac | 0x0210dd94 | 0x021135b8)
            )
        {
            return "missing_or_nonordinary_control";
        }
        if world.step != 6
            || world.input_delay > 3
            || world.pending_inputs.len() != world.input_delay
            || world.previous & X != 0
            || world.pending_inputs.iter().any(|held| held & X != 0)
        {
            return "unsupported_timing_or_existing_x";
        }
        "eligible_stock_release_opportunity"
    }

    pub(crate) fn commit_if_sent(&mut self, frame: i64, proposed: bool, held: i64) -> bool {
        if !proposed || held & X == 0 {
            return false;
        }
        assert!(self.pending_frame.is_none());
        self.pending_frame = Some(frame);

        {
            self.last_release = Some(frame);
        }
        true
    }

    pub(crate) fn return_flower_elapsed(&self, frame: i64) -> Option<usize> {
        let sent = self.last_release?;
        if self.last_mega?.checked_add(6)? != sent {
            return None;
        }
        usize::try_from(frame.checked_sub(sent)?).ok()
    }
}

fn bit(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| match v.as_i64() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    })
}

/// An independently established opportunity may only add X to the first
/// command. Both policies keep the existing motion, risk and continuation.
pub(super) fn append_at(
    world: &World<'_>,
    plans: &mut Vec<Candidate>,
    assessments: &mut Vec<Assessment>,
    source: usize,
) -> Result<usize, &'static str> {
    if assessments[source].immediate_danger {
        return Err("selected_movement_has_immediate_danger");
    }
    let original = &plans[source];
    if original.inputs.len() <= world.step || original.inputs.iter().any(|held| held & X != 0) {
        return Err("requires_x_free_movement_and_explicit_release_suffix");
    }
    let mut variant = original.clone();
    // Keep run_pulse:/continue: at the front, preserving shooting identity.
    variant.id = format!("{}{SUFFIX}", continuation_id(&original.id));
    variant.reason =
        "same selected movement; one stock-release opportunity, recovery unpredicted".into();
    for held in &mut variant.inputs[..world.step] {
        *held |= X;
    }
    let mut score = evaluation::evaluate(world, &variant);
    if !same_assessment(&assessments[source], &score) {
        return Err("x_changed_existing_assessment_or_points");
    }
    score.components["reserve_release"] = json!({
        "opportunity":1,"source_plan":original.id,
        "old_assessment_and_points_equal":true,
        "interpretation":"unused_upgrade_stock_release_opportunity_heuristic",
        "release_and_recovery_predicted":false,
    });
    let index = plans.len();
    plans.push(variant);
    assessments.push(score);
    Ok(index)
}

pub(crate) fn opportunity(assessment: &Assessment) -> u8 {
    u8::from(assessment.components["reserve_release"]["opportunity"].as_u64() == Some(1))
}

fn same_points(a: &[Point], b: &[Point]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let x = a.state;
            let y = b.state;
            x.x.to_bits() == y.x.to_bits()
                && x.depth.to_bits() == y.depth.to_bits()
                && x.vx.to_bits() == y.vx.to_bits()
                && x.vy.to_bits() == y.vy.to_bits()
                && x.grounded == y.grounded
                && x.facing == y.facing
                && x.turn_remaining == y.turn_remaining
                && x.edge_remaining == y.edge_remaining
                && a.contact == b.contact
                && a.launch == b.launch
                && a.was_grounded == b.was_grounded
        })
}

fn same_assessment(a: &Assessment, b: &Assessment) -> bool {
    a.score.to_bits() == b.score.to_bits()
        && a.tactical_score == b.tactical_score
        && a.immediate_danger == b.immediate_danger
        && a.forecast_reason == b.forecast_reason
        && a.predicted_frames == b.predicted_frames
        && a.components == b.components
        && same_points(&a.points, &b.points)
}
