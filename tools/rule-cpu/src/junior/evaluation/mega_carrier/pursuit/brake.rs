//! Grounded Mega only. Model the two queued updates, the slow body turn,
//! then reverse thrust. Distances are for open ground; terrain destruction
//! can reduce speed, so steering is revisited on every decision.
use super::World;

const FULL: i64 = 0x3800;
const ROTATE: i64 = 0x1600;

struct Motion {
    speed: i64, // signed Q12 pixels / frame
    yaw: i64,
    facing: i64,
    turning: bool,
}

impl Motion {
    fn coast(&mut self) {
        let friction = if self.speed * self.facing < 0 {
            320
        } else {
            144
        };
        self.speed = (self.speed.abs() - friction).max(0) * self.speed.signum();
    }

    fn advance(&mut self, dir: i64) {
        if self.turning {
            if dir != 0 {
                self.facing = dir;
            }
            let target = self.facing * FULL;
            self.yaw += (target - self.yaw).clamp(-ROTATE, ROTATE);
            self.turning = self.yaw != target;
            if self.turning {
                self.coast();
                return;
            }
        } else if dir != 0 && dir != self.facing {
            self.turning = true;
            self.coast();
            return;
        }
        if dir == 0 {
            self.coast();
        } else {
            let thrust = match self.speed * dir {
                ..0 => 768,
                0..2048 => 1024,
                _ => 176,
            };
            self.speed = (self.speed + thrust * dir).clamp(-12288, 12288);
        }
    }

    /// Estimate the extremum rather than counting a step in the new direction.
    fn brake(mut self, queued: &[i64]) -> (i64, usize) {
        let mut distance = 0;
        for held in queued {
            let dir = match held & 48 {
                16 => 1,
                32 => -1,
                _ => 0,
            };
            self.advance(dir);
            distance += self.speed;
        }
        let forward = self.speed.signum();
        if forward == 0 {
            return (distance, queued.len());
        }
        // Even the longest observed turn needs only six coasting frames,
        // then a speed of 3 decelerates completely in at most 16 updates.
        for t in 1..=22 {
            self.advance(-forward);
            if self.speed * forward <= 0 {
                return (distance, queued.len() + t);
            }
            distance += self.speed;
        }
        (distance, queued.len() + 22)
    }
}

pub(super) fn stop(w: &World<'_>) -> Option<(f64, f64)> {
    let yaw = i64::from(u16::try_from(w.raw["turnAngleRaw"].as_u64()?).ok()? as i16);
    let facing = w.raw["facing"].as_i64()?;
    if !(-FULL..=FULL).contains(&yaw) || !matches!(facing, -1 | 1) || w.raw["facingKnown"] != true {
        return None;
    }
    let state = Motion {
        speed: w.me["vel"]["x"].as_i64()?,
        facing,
        yaw,
        turning: w.raw["behaviorFuncRaw"] == 0x02114978 && w.raw["behaviorStepRaw"] == 1,
    };
    let (distance, time) = state.brake(&w.pending_inputs);
    Some((w.motion.x + distance as f64 / 4096., time as f64))
}
