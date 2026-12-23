//! A powered somersault changes tile probes, not the rival's hurt box.
//! Replay uses the two measured probe sets. Transitional heights do not
//! qualify as a fresh observation of either set.
use super::{sensors_with_height, starman_motion, World};

pub(super) fn rolling_sensors(w: &World<'_>) -> bool {
    let bump = if w.raw["behaviorFuncRaw"] == 0x021135b8 {
        0x800
    } else {
        0
    };
    w.raw["animationIDRaw"] == 111 && sensors_with_height(w, 32 | bump, 2, 18, 16)
}

#[derive(Clone, Copy, Default)]
pub(super) enum Sensors {
    #[default]
    Disabled,
    Standing,
    Rolling,
}

impl Sensors {
    pub(super) fn observed(w: &World<'_>) -> Self {
        if !starman_motion(w) {
            return Self::Disabled;
        }
        if rolling_sensors(w) {
            Self::Rolling
        } else {
            Self::Standing
        }
    }

    pub(super) fn advance(&mut self, launch: bool, was_grounded: bool, throwing: bool) {
        if matches!(self, Self::Disabled) {
            return;
        }
        // The probes shrink on takeoff, including the first vertical step.
        // A fire throw replaces the somersault even while still airborne.
        if throwing {
            *self = Self::Standing;
        } else if launch {
            *self = Self::Rolling;
        } else if was_grounded {
            *self = Self::Standing;
        }
    }

    pub(super) fn head(self, ordinary: f64) -> f64 {
        if matches!(self, Self::Rolling) {
            18.
        } else {
            ordinary
        }
    }

    pub(super) fn side(self, ordinary: [f64; 2]) -> [f64; 2] {
        if matches!(self, Self::Rolling) {
            [4., 16.]
        } else {
            ordinary
        }
    }
}
