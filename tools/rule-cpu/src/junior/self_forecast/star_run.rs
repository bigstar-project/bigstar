//! Starman steering at the ordinary top speed. The extra acceleration is
//! applied on the ground, never to a jump's first airborne update.
use super::{starman_motion, World};

#[derive(Clone, Copy, Default)]
pub(super) struct Dash(usize);

impl Dash {
    pub(super) fn observed(w: &World<'_>) -> Self {
        if !starman_motion(w) {
            return Self::default();
        }
        match w.raw.get("starmanTimerRaw") {
            // Legacy archives predate the timer. Like the somersault probes
            // they can only extrapolate the observed power state.
            None => Self(usize::MAX),
            Some(t) => Self(
                t.as_u64()
                    .filter(|&n| n <= 600)
                    .unwrap_or(0)
                    .saturating_sub(11) as usize,
            ),
        }
    }

    pub(super) fn speed(
        self,
        frame: usize,
        old: f64,
        ordinary: f64,
        direction: i64,
        run: bool,
    ) -> f64 {
        if frame > self.0 {
            return ordinary;
        }
        // US PlayerBase::constantsSuper + 0x10 is 0x4800. At exactly
        // 0x3000 the next dash step is still +0x60, NOT +0xc00.
        let forward = old * direction as f64 > 0. && run;
        if old.abs() > 3. {
            if forward {
                return (old.abs() + 0.75).min(4.5).copysign(old);
            }
            return (old.abs() - 0.75).max(3.).copysign(old);
        } else if forward && ordinary.abs() == 3. {
            return (old.abs() + 0.0234375).copysign(old);
        }
        ordinary
    }
}
