use crate::junior::physics::{ground_velocity, Motion};
use crate::junior::types::World;

#[derive(Clone, Copy)]
enum Phase {
    Braking,
    Stopped(u8),
    Restart(u8),
}

#[derive(Clone, Copy)]
pub(super) struct GroundSkid {
    phase: Phase,
    entry_side: i64,
}

impl GroundSkid {
    pub fn entering(side: i64) -> Self {
        Self {
            phase: Phase::Braking,
            entry_side: side,
        }
    }

    pub fn observed(w: &World<'_>) -> Option<Self> {
        let raw = w.raw;
        if !w.motion.grounded || raw["behaviorFuncRaw"] != 0x02114978 {
            return None;
        }
        let clock = &raw["groundSkidClock"];
        let phase = match (
            raw["behaviorStepRaw"].as_i64()?,
            raw["animationIDRaw"].as_i64()?,
        ) {
            (2, 12) => Phase::Braking,
            (3, 12) if w.motion.vx == 0. && clock["settings"] == 0x40002000 => Phase::Stopped(
                u8::try_from(clock["stopTicks"].as_u64()?)
                    .ok()
                    .filter(|n| (1..=8).contains(n))?,
            ),
            (4, 13) if clock["settings"] == 0x40019000 && clock["speed"] == 16384 => {
                let position = clock["position"].as_i64()?;
                if !(0..25 * 4096).contains(&position) {
                    return None;
                }
                Phase::Restart(((25 * 4096 - 1 - position + 16383) / 16384) as u8)
            }
            _ => return None,
        };
        let entry_side = match clock["entryDirectionRaw"].as_i64() {
            Some(0) => 1,
            Some(1) => -1,
            _ if matches!(phase, Phase::Braking) && w.motion.vx != 0. => {
                -w.motion.vx.signum() as i64
            }
            _ => return None,
        };
        Some(Self { phase, entry_side })
    }

    /// US 02114BC4 waits for zero target velocity, then starts the stop
    /// clock at eight. Button release can exit braking on that same update.
    pub fn advance(&mut self, s: &mut Motion, direction: i64, run: bool) -> Option<i64> {
        s.turn_remaining = 0;
        match self.phase {
            Phase::Braking if direction == 0 => {
                if s.vx != 0. {
                    s.facing = s.vx.signum() as i64;
                }
                s.vx = ground_velocity(s.vx, 0, run);
                return Some(s.facing * 0x3000);
            }
            Phase::Braking => {
                if s.vx == 0. {
                    self.phase = Phase::Stopped(8);
                } else {
                    s.vx = (s.vx.abs() - 0.09375).max(0.).copysign(s.vx);
                }
            }
            Phase::Stopped(ticks) if ticks > 1 => {
                self.phase = Phase::Stopped(ticks - 1);
            }
            Phase::Restart(0) => {
                if direction != 0 {
                    s.facing = direction;
                }
                s.vx = ground_velocity(s.vx, direction, run);
                // 02114D9C uses the original turn direction to pick 0x5000
                // or -0x5000 regardless of the currently pressed direction.
                return Some(self.entry_side * 0x5000);
            }
            Phase::Stopped(_) | Phase::Restart(_) => {
                let target = direction as f64 * if run { 3. } else { 1.5 };
                s.vx += (target - s.vx).clamp(-0.25, 0.25);
                self.phase = Phase::Restart(match self.phase {
                    Phase::Restart(n) => n - 1,
                    _ => 6,
                });
            }
        }
        if direction != 0 {
            s.facing = direction;
        }
        None
    }
}
