//! The US fire-throw action snaps the body yaw at entry. A player who lands
//! during the wind-up keeps that heading, even while still travelling backwards.
use crate::junior::physics::Motion;
use crate::junior::types::World;

#[derive(Default)]
pub(super) struct ThrowSteering {
    age: Option<u8>,
    free_slots: usize,
    release_side: Option<i64>,
}

impl ThrowSteering {
    pub fn body_yaw(&self) -> Option<i64> {
        self.release_side.map(|side| side * 0x3000)
    }

    pub fn observed(w: &World<'_>, inputs: &[i64], in_recoil: bool) -> Self {
        let raw = w.raw;
        if w.form != 2 || raw["transitioningRaw"] != 0 || raw["requestedPowerupRaw"] != 2 {
            return Self::default();
        }
        // A slot that was free at observation stays available until a new
        // throw claims it. A later disappearance isn't assumed in this model.
        let free_slots = || {
            if inputs
                .iter()
                .zip(std::iter::once(&w.previous).chain(inputs))
                .any(|(next, prev)| *next & 2048 != 0 && *prev & 2048 == 0)
            {
                crate::junior::evaluation::own_projectiles(w)
                    .map_or(0, |n| 2_usize.saturating_sub(n))
            } else {
                0
            }
        };
        if raw["behaviorFuncRaw"] == 0x02110dc0 && raw["behaviorStepRaw"] == 1 {
            let clock = &raw["fireThrowClock"];
            let pos = clock["position"].as_i64();
            if raw["animationIDRaw"] == 18
                && clock["settings"] == 0x40014000_i64
                && clock["speed"] == 4096
                && pos.is_some_and(|p| (0..20 * 4096).contains(&p))
            {
                return Self {
                    age: pos.map(|p| (p >> 12) as u8),
                    // Before frame five this animation still owes its shot.
                    free_slots: free_slots()
                        .saturating_sub(usize::from(pos.is_some_and(|p| p < 5 * 4096))),
                    release_side: match clock["releaseDirectionRaw"].as_i64() {
                        Some(0) => Some(1),
                        Some(1) => Some(-1),
                        _ => None,
                    },
                };
            }
            return Self::default();
        }
        if !in_recoil
            && !matches!(
                raw["behaviorFuncRaw"].as_i64(),
                Some(0x02115aac | 0x021135b8)
            )
        {
            return Self::default();
        }
        Self {
            age: None,
            free_slots: free_slots(),
            release_side: None,
        }
    }

    pub fn step(&mut self, fresh_run: bool, s: Motion, free: bool) -> (bool, Option<i64>) {
        if fresh_run && free && self.age.is_none() && self.free_slots > 0 {
            self.free_slots -= 1;
            self.age = Some(0);
            // The throw latches the previous heading even if the same button
            // sample steers the player in the opposite direction.
            self.release_side = Some(s.facing);
        }
        let Some(age) = self.age else {
            return (false, None);
        };
        // The handler checks the body frame before advancing it. From frame
        // five a moving grounded player may return to locomotion. In the air
        // the equivalent test is at frame ten. A stationary clip can finish.
        let active = free
            && age < 20
            && if s.grounded {
                age < 5 || s.vx == 0.
            } else {
                age < 10
            };
        self.age = active.then_some(age + 1);
        // The ground exit switches action before position integration. Its
        // first horizontal step already uses the new buttons without a yaw
        // delay, including a reversal on the very frame after touchdown.
        (
            active || (free && s.grounded && age >= 5),
            (active && age == 4).then_some(self.release_side).flatten(),
        )
    }
}
