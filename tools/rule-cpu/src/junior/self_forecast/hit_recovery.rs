//! Recovery from the ordinary bump handler (US 021106D8). Its clip and
//! motion identify the recovery state, not which actor caused contact.
use crate::junior::observation::flag;
use crate::junior::types::World;

#[derive(Clone, Copy)]
pub(super) struct HitRecovery {
    phase: u8,
    remaining: usize,
    pause_at: usize,
    pub initial_lift_vx: Option<f64>,
}

/// Contact runs after position integration. On the impact sample the previous
/// floor and horizontal velocity are still visible; +B4 already holds the
/// impulse. At the next update floor friction runs once before takeoff.
pub(super) fn ground_lift(w: &World<'_>) -> Option<f64> {
    let r = w.raw;
    if !w.motion.grounded
        || w.motion.vy != 3.
        || r["behaviorFuncRaw"] != 0x021106d8
        || r["behaviorStepRaw"] != 3
        || !matches!(r["animationIDRaw"].as_i64(), Some(59 | 60))
        || r["fireRecoilClock"]["position"] != 0
        || r["contactState"]["revision"] != 1
        || r["contactState"]["fixedPointShift"] != 12
        || r["contactState"]["found"] != true
        || !flag(&w.me["contact"]["tileGround"])
    {
        return None;
    }
    let target = r["contactState"]["targetHorizontalVelocityRaw"].as_i64()?;
    matches!(target, -6144 | 6144).then_some(target as f64 / 4096.)
}

impl HitRecovery {
    pub fn from_fire(grounded: bool, against_facing: bool) -> Self {
        Self {
            phase: if grounded { 3 } else { 1 },
            remaining: if grounded { 48 } else { 60 },
            pause_at: if against_facing { 42 } else { 40 },
            initial_lift_vx: None,
        }
    }
    pub fn from_ground_side(impulse: f64) -> Self {
        Self {
            phase: 3,
            remaining: 48,
            pause_at: 0,
            initial_lift_vx: Some(impulse),
        }
    }

    pub fn observed(w: &World<'_>) -> Option<Self> {
        Self::observed_body(w, super::upright_shell(w))
    }

    /// Only the locked prefix is used when forecasting a rival. A shell
    /// wearer standing upright uses the same body sensors and recovery clip.
    pub fn observed_body(w: &World<'_>, upright_shell: bool) -> Option<Self> {
        let raw = w.raw;
        if raw["behaviorFuncRaw"] != 0x021106d8
            || raw["physicsFlagRaw"] != 0x400
            || raw["controlStateRaw"] != 0
            || raw["transitioningRaw"] != 0
            || raw["requestedPowerupRaw"] != w.form
            || !(matches!(w.form, 0..=2) || upright_shell && w.form == 5)
            || !super::sensors_and_state(w, 0x400)
        {
            return None;
        }
        let phase = u8::try_from(raw["behaviorStepRaw"].as_u64()?).ok()?;
        let (frames, pause_frame) = match (raw["animationIDRaw"].as_i64()?, phase) {
            (59 | 60, 3) => (24, 0),
            (19, 1..=3) => (30, 9),
            (45, 1..=3) => (30, 10),
            _ => return None,
        };
        let initial_lift_vx = ground_lift(w);
        if w.motion.grounded {
            if !flag(&w.me["contact"]["tileGround"])
                || (w.motion.vy != -2. && initial_lift_vx.is_none())
            {
                return None;
            }
        } else if raw["actionFlagRaw"] != 0x100000
            || raw["contactState"]["found"] != true
            || raw["contactState"]["revision"] != 1
        {
            return None;
        }
        let clock = &raw["fireRecoilClock"];
        if clock["settings"].as_u64()? & 0x3fff_ffff != frames * 4096 {
            return None;
        }
        Some(Self {
            phase,
            remaining: super::hit_animation_updates_left(clock)?,
            pause_at: ((frames - pause_frame) * 2) as usize,
            initial_lift_vx,
        })
    }

    /// Called before this update's acceleration. The phase-2 transition
    /// checks the *previous* effective horizontal speed and pauses the clip
    /// even on the update that enters phase 3 (02110938..02110964).
    pub fn releases(&mut self, grounded: bool, vx: f64) -> bool {
        match self.phase {
            1 => {
                self.remaining = self.remaining.saturating_sub(1);
                if self.remaining <= self.pause_at {
                    self.phase = 2;
                }
            }
            2 => {
                if grounded && vx.abs() < 0.5 {
                    self.phase = 3;
                }
            }
            _ if self.remaining == 0 => return true,
            _ => self.remaining -= 1,
        }
        false
    }
}
