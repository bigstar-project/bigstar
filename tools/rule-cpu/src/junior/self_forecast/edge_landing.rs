//! Horizontal movement during the native clip 10 landing. During phase 3
//! the handler clears horizontal velocity before the usual input acceleration.
use crate::junior::physics::Motion;
use crate::junior::types::World;

#[derive(Default)]
pub(super) enum EdgeLanding {
    #[default]
    Other,
    EligibleDescent,
    Clip(i64),
}

impl EdgeLanding {
    pub fn from_jump(free_hands: bool) -> Self {
        // The fresh-jump entry at 02114170 sets +B50. The passive fall entry
        // clears it, so merely leaving a platform must not arm this clock.
        if free_hands {
            Self::EligibleDescent
        } else {
            Self::Other
        }
    }

    pub fn observed(w: &World<'_>) -> Self {
        let raw = w.raw;
        let clock = &raw["landingClock"];
        if raw["behaviorFuncRaw"] != 0x021135b8
            || clock["attachmentPresent"].as_bool() != Some(false)
            || clock["behaviorWork0"] != 1
        {
            return Self::Other;
        }
        match (
            raw["behaviorStepRaw"].as_i64(),
            raw["animationIDRaw"].as_i64(),
        ) {
            (Some(1 | 2), Some(5 | 6)) if clock["behaviorWork1"] == 0 => {
                if !w.motion.grounded {
                    Self::EligibleDescent
                } else if raw["collisionFlagRaw"]
                    .as_i64()
                    .is_some_and(|v| v & 0x1000 != 0)
                {
                    Self::Clip(0)
                } else {
                    Self::Other
                }
            }
            (Some(3), Some(10))
                if clock["behaviorWork1"] == 1
                    && clock["settings"] == 0x40022000_i64
                    && clock["speed"] == 8192 =>
            {
                clock["position"]
                    .as_i64()
                    .filter(|p| (0..34 * 4096).contains(p))
                    .map_or(Self::Other, Self::Clip)
            }
            _ => Self::Other,
        }
    }

    pub fn touchdown(&mut self, lip: bool) {
        if matches!(self, Self::Clip(_)) {
            // A foot can leave and re-enter the tile during the same clip.
            // The action clock continues, even across the airborne frame.
            return;
        }
        *self = if lip && matches!(self, Self::EligibleDescent) {
            Self::Clip(0)
        } else {
            Self::Other
        };
    }

    pub fn playing(&self) -> bool {
        matches!(self, Self::Clip(_))
    }

    pub fn advance_horizontal(&mut self, s: &mut Motion, direction: i64) -> bool {
        let Self::Clip(position) = *self else {
            return false;
        };
        const LAST: i64 = 34 * 4096 - 1;
        s.vx = direction as f64 * 0.0703125;
        if direction != 0 {
            s.facing = direction;
        }
        s.turn_remaining = 0;
        // On the update that exits the clip, the zeroing still takes place.
        // With no direction pressed the game waits for the whole animation.
        *self = if (direction != 0 && position >= 10 * 4096) || position >= LAST {
            Self::Other
        } else {
            Self::Clip((position + 8192).min(LAST))
        };
        true
    }
}
