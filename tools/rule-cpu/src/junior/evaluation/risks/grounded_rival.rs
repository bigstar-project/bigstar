use crate::junior::observation::flag;
use crate::junior::types::World;

/// The final grounded part of the ordinary stomp victim's animation.
/// Damage protection can end briefly before ordinary movement restores it.
pub(super) struct Window {
    protected_at_start: usize,
    pub still_through: usize,
}

impl Window {
    pub fn observed(w: &World<'_>) -> Option<Self> {
        let raw = w.other_raw;
        if raw["behaviorFuncRaw"] != 0x021103b8 || raw["behaviorStepRaw"] != 3 {
            return None;
        }
        let guard = raw["damageCooldownRaw"].as_u64()?;
        if !(1..=60).contains(&guard) {
            return None;
        }
        for (player, raw) in [(w.me, w.raw), (w.other, w.other_raw)] {
            if player["found"] != 1
                || player["dead"] != 0
                || player["visual"]["starInvincible"] != 0
                || raw["controlStateRaw"] != 0
                || raw["updateLockedRaw"] != 0
                || raw["transitioningRaw"] != 0
                || raw["damageStateRaw"] != 0
                || !matches!(raw["currentPowerupRaw"].as_i64(), Some(0..=2))
                || raw["currentPowerupRaw"] != raw["requestedPowerupRaw"]
                || !flag(&raw["contactState"]["found"])
                || raw["contactState"]["colliderRotationRaw"] != 0
            {
                return None;
            }
        }
        let clock = &raw["knockbackClock"];
        if raw["physicsFlagRaw"] != 1024
            || !matches!(raw["animationIDRaw"].as_i64(), Some(19 | 45))
            || clock["settings"] != 0x4001e000
            || raw["collisionFlagRaw"].as_i64()? & 0x8001 == 0
            || w.other["vel"]["x"] != 0
            || w.other["vel"]["y"] != -8192
            || raw["contactState"]["targetHorizontalVelocityRaw"] != 0
        {
            return None;
        }
        Some(Self {
            protected_at_start: guard as usize,
            still_through: crate::junior::self_forecast::hit_animation_updates_left(clock)?,
        })
    }

    pub fn contacts_disabled(&self, frame: usize) -> bool {
        // On the tick of expiry the body callback may already run. The final
        // clamped animation pose still belongs to the lock. The update after
        // it writes 60 to +79c (US ov10 021105c8..021105d0).
        frame < self.protected_at_start
            || (frame > self.still_through && frame <= self.still_through + 60)
    }
}
