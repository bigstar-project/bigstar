//! Use the existing reserve button during the shrink animation. On Grass the
//! flower can start following the owner before protection ends. The stock is
//! still a physical item, so this does not guarantee a pickup.
use super::{bit, State, X};
use crate::junior::types::World;
use serde_json::Value;

impl State {
    pub(crate) fn observe_mega(&mut self, frame: i64, me: &Value, raw: &Value) {
        if bit(&me["found"]) == Some(true)
            && bit(&me["dead"]) == Some(false)
            && bit(&raw["found"]) == Some(true)
            && raw["currentPowerupRaw"] == 3
            && raw["inventoryPowerupRaw"] == 2
        {
            self.last_mega = Some(frame);
        }
    }

    fn returning_with_flower(&self, frame: i64, raw: &Value) -> bool {
        self.pending_frame.is_none()
            && self.last_mega.is_some_and(|t| t + 6 == frame)
            && bit(&raw["found"]) == Some(true)
            && raw["currentPowerupRaw"] == 1
            && raw["requestedPowerupRaw"] == 1
            && raw["powerupPhaseRaw"] == 2
            && raw["inventoryPowerupRaw"] == 2
            && raw["damageCooldownRaw"].as_u64().is_some_and(|n| n > 0)
            && [
                "controlStateRaw",
                "damageStateRaw",
                "transitioningRaw",
                "updateLockedRaw",
            ]
            .iter()
            .all(|name| raw[*name] == 0)
    }

    pub(crate) fn mega_exit_ready(&self, w: &World<'_>) -> bool {
        w.form == 1
            && w.step == 6
            && w.input_delay == 2
            && w.previous & X == 0
            && w.pending_inputs.len() == w.input_delay
            && w.pending_inputs.iter().all(|mask| mask & X == 0)
            && self.returning_with_flower(w.frame, w.raw)
    }
}
