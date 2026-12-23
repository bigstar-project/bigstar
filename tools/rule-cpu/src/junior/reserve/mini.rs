use super::{bit, State, X};
use crate::junior::observation::{solid, terrain_cell, wrap};
use crate::junior::types::World;

/// The display follows the owner before fixing the drop column. The prompt
/// variant tests release on the first freely controlled update, including a
/// jump. It never forces the movement or repeats a pulse on the same stock.
pub(crate) fn eligible(state: &State, w: &World<'_>) -> bool {
    eligible_with::<false>(state, w)
}

pub(super) fn eligible_with<const PROMPT: bool>(state: &State, w: &World<'_>) -> bool {
    w.form == 4
        && w.raw["inventoryPowerupRaw"].as_i64() == Some(2)
        && matches!(
            w.raw["physicsFlagRaw"].as_i64(),
            Some(0x400000 | 0x400002 | 0x400080 | 0x400082)
        )
        && if PROMPT {
            controllable(state, w)
        } else {
            open_ground(state, w)
        }
}

fn controllable(state: &State, w: &World<'_>) -> bool {
    state.pending_frame.is_none()
        && w.raw["currentPowerupRaw"].as_i64() == Some(w.form)
        && w.raw["requestedPowerupRaw"].as_i64() == Some(w.form)
        && bit(&w.raw["found"]) == Some(true)
        && [
            "damageStateRaw",
            "updateLockedRaw",
            "transitioningRaw",
            "defeatedRaw",
            "powerupPhaseRaw",
            "controlStateRaw",
        ]
        .iter()
        .all(|k| w.raw[*k].as_i64() == Some(0))
        && w.step == 6
        && w.previous & X == 0
        && !w.pending_inputs.iter().any(|held| held & X != 0)
        && bit(&w.other["found"]) == Some(true)
}

fn open_ground(state: &State, w: &World<'_>) -> bool {
    controllable(state, w)
        && w.motion.grounded
        && (bit(&w.other["dead"]) == Some(true)
            || w.other["pos"]["x"]
                .as_f64()
                .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() >= 144.))
        && terrain_cell(w.me, 0., 4.).is_some_and(|m| solid(Some(m)))
        && [8., 24., 40., 56., 72., 88.]
            .iter()
            .all(|&height| terrain_cell(w.me, 0., -height).is_some_and(|m| !solid(Some(m))))
}
