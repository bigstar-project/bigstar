//! Wall eligibility, the short contact memory on each side, and the jump from a slide.
use crate::junior::physics::Motion;
use crate::junior::types::World;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    Ordinary,
    Slide(i64),
    Leave(i64),
    Prepare(i64),
    Kick(i64),
}

#[derive(Clone, Copy)]
pub(super) struct AirWall {
    pub form: i64,
    pub eligible: i64,
    pub near_floor: bool,
    grace: [u8; 2],
    phase: Step,
}

impl AirWall {
    pub fn sliding(&self) -> bool {
        matches!(self.phase, Step::Slide(_))
    }

    pub fn observed(w: &World<'_>) -> Option<Self> {
        Self::read(w, false)
    }

    fn read(w: &World<'_>, powered: bool) -> Option<Self> {
        let contact = &w.raw["contactState"];
        if contact["revision"] != 1 || contact["found"] != true {
            return None;
        }
        let timer = |name: &str| contact[name].as_u64().filter(|t| *t <= 16).map(|t| t as u8);
        let flags = w.raw["collisionFlagRaw"].as_i64()?;
        let phase = match (
            w.raw["behaviorFuncRaw"].as_i64()?,
            w.raw["actionFlagRaw"].as_i64()?,
        ) {
            (0x021133cc, 0x100004) => Step::Slide(w.motion.facing),
            (0x02113150, 0x100004) => Step::Prepare(-w.motion.facing),
            (0x021135b8, 0x100000 | 0x100020) | (0x02115aac | 0x02114978, 0 | 0x100000) => {
                Step::Ordinary
            }
            (0x021106d8, 0 | 0x100000) => Step::Ordinary,
            (0x02115aac | 0x02114978, 2)
                if powered && w.motion.grounded && super::starman_motion(w) =>
            {
                Step::Ordinary
            }

            (0x02110dc0, 0x100000)
                if w.form == 2
                    && super::spawn_pipe::registered(w).iter().any(|pipe| {
                        pipe.top < w.motion.depth
                            && w.motion.depth < pipe.bottom
                            && pipe.overlap(w.motion.x - 16., w.motion.x + 16.)
                    }) =>
            {
                Step::Ordinary
            }
            (0x021135b8, 0)
                if w.motion.grounded
                    && (super::edge_landing::EdgeLanding::observed(w).playing()
                        || (w.motion.vy == -2.
                            && w.raw["behaviorStepRaw"] == 2
                            && matches!(w.raw["animationIDRaw"].as_i64(), Some(6 | 87))
                            && w.me["contact"]["tileGround"] == 1)) =>
            {
                Step::Ordinary
            }
            _ => return None,
        };
        Some(Self {
            form: w.form,
            eligible: i64::from(flags & 16 != 0) - i64::from(flags & 8 != 0),
            near_floor: flags & 0x0800_0000 != 0,
            grace: [
                timer("wallSlideLeftTimerRaw")?,
                timer("wallSlideRightTimerRaw")?,
            ],
            phase,
        })
    }

    pub fn advance(&mut self, s: Motion, direction: i64, fresh_jump: bool, locked: bool) -> Step {
        let step = match self.phase {
            Step::Prepare(side) => Step::Kick(side),
            Step::Slide(side)
                if !self.near_floor
                    // Off the wall, the native update decrements the timer
                    // before testing jump. A last observed 1 expires now.
                    && self.grace[usize::from(side > 0)] > u8::from(self.eligible != side) =>
            {
                if fresh_jump {
                    Step::Prepare(side)
                } else {
                    Step::Slide(side)
                }
            }
            Step::Slide(side) => Step::Leave(side),
            Step::Ordinary if !s.grounded && !locked && !self.near_floor => {
                if direction != 0
                    && direction == self.eligible
                    && s.facing == direction
                    && (s.vy < 0. || fresh_jump)
                {
                    if s.vy < 0. {
                        Step::Slide(direction)
                    } else {
                        Step::Kick(direction)
                    }
                } else if fresh_jump && self.grace != [0, 0] {
                    let side = if self.grace[0] > 0 { -1 } else { 1 };
                    // First eligible contact while the airborne handler is still
                    // active. The US game can dispatch preparation and launch in
                    // the same update. An already active slide takes an extra tick.
                    if self.eligible == side
                        && self.grace[usize::from(side > 0)] == 16
                        && direction == -side
                        && s.facing == side
                        && s.vy < 0.
                    {
                        Step::Kick(side)
                    } else {
                        Step::Prepare(side)
                    }
                } else {
                    Step::Ordinary
                }
            }
            _ => Step::Ordinary,
        };
        self.phase = if matches!(step, Step::Leave(_)) {
            Step::Ordinary
        } else {
            step
        };
        step
    }

    pub fn after_rebound(&mut self) {
        self.phase = Step::Ordinary;
    }

    pub fn collide(&mut self, eligible: i64, dir: i64, s: Motion, near_floor: bool, ceiling: bool) {
        self.eligible = eligible;
        self.near_floor = near_floor;
        for (index, direction) in [-1, 1].into_iter().enumerate() {
            self.grace[index] = if s.grounded || ceiling || matches!(self.phase, Step::Kick(_)) {
                0
            } else if eligible == direction && dir == direction && s.vy < 0. {
                16
            } else {
                self.grace[index].saturating_sub(1)
            };
        }
        if s.grounded {
            self.phase = Step::Ordinary;
        }
    }
}
