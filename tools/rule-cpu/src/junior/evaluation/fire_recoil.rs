//! Forecast the vulnerable part of a normal fire hit from the observed game state.

pub(crate) mod pound;
use super::{contact, geometry::Body, opponent::Nominal};
use crate::junior::types::{Assessment, Candidate, GoalKind, World};
use crate::junior::{observation::*, physics::Motion};

const FIRE_RECOIL: i64 = 0x021106d8;
const Q: f64 = 4096.;

#[derive(Clone, Copy)]
struct Sample {
    frame: i64,
    stars: i64,
    behavior: i64,
    animation: i64,
    phase: i64,
}

impl Sample {
    fn read(world: &World<'_>) -> Option<Self> {
        Some(Self {
            frame: world.frame,
            stars: world.other_stars,
            behavior: world.other_raw["behaviorFuncRaw"].as_i64()?,
            animation: world.other_raw["animationIDRaw"].as_i64()?,
            phase: world.other_raw["behaviorStepRaw"].as_i64()?,
        })
    }
}

#[derive(Default)]
pub(crate) struct State {
    previous: Option<Sample>,
    earliest_exit: Option<i64>,
}

impl State {
    fn horizon(&mut self, world: &World<'_>) -> Option<usize> {
        let legacy = self.observe(Sample::read(world), world.step, world.input_delay);
        if let Some(clock) = world.other_raw.get("fireRecoilClock") {
            self.earliest_exit?; // Requires the observed scoring hit and continuous reaction.
            let updates = animation_updates_left(clock)?;
            return (updates > world.input_delay).then_some(updates.min(contact::RECOIL_FRAMES));
        }
        legacy
    }

    fn observe(
        &mut self,
        sample: Option<Sample>,
        step: usize,
        input_delay: usize,
    ) -> Option<usize> {
        let previous = std::mem::replace(&mut self.previous, sample);
        self.earliest_exit = previous
            .zip(sample)
            .and_then(|(old, now)| Self::recovery_bound(old, now, step, self.earliest_exit));
        // The callback can enable contact protection on the exit frame itself.
        let in_recoil = self.earliest_exit? - sample?.frame - 1;
        (in_recoil > input_delay as i64)
            .then(|| (in_recoil as usize).min(super::contact::FORECAST_FRAMES))
    }

    fn recovery_bound(old: Sample, now: Sample, step: usize, bound: Option<i64>) -> Option<i64> {
        if now.frame - old.frame != step as i64 || now.behavior != FIRE_RECOIL {
            return None;
        }
        // US overlay 10, 021106D8: clips start at 0 and play at half speed.
        // Air hits freeze at clip frame 9 or 10 until grounded and slow enough.
        // Ground-entry clips start directly in phase 3. See fire-recoil-window.md.
        let (clip_frames, wait_at) = match (now.animation, now.phase) {
            (59 | 60, 3) => (24, None),
            (19, 1..=3) => (30, Some(9)),
            (45, 1..=3) => (30, Some(10)),
            _ => return None,
        };
        let earliest = if old.behavior == FIRE_RECOIL {
            if old.animation != now.animation || old.phase > now.phase {
                return None;
            }
            bound?
        } else {
            // Reusing the same body animation can preserve its playhead.
            if old.stars <= now.stars || old.animation == now.animation {
                return None;
            }
            // The hit could have occurred on the first frame after old, with
            // one half-frame update already visible in that first snapshot.
            old.frame + 1 + 2 * clip_frames
        };
        if let Some(held_frame) = wait_at.filter(|_| now.phase <= 2) {
            // Even immediate landing cannot skip the rest of this animation.
            return Some(earliest.max(now.frame + 2 * (clip_frames - held_frame)));
        }
        Some(earliest)
    }

    pub(crate) fn choose(
        &mut self,
        w: &World<'_>,
        plans: &[Candidate],
        scores: &[Assessment],
        selected: usize,
    ) -> Option<usize> {
        let horizon = self.horizon(w)?;
        if w.other_stars == 0
            || !super::ordinary_state(w)
            || { w.raw["damageCooldownRaw"] != 0 }
            || flag(&w.other["dead"])
            || w.other_raw["damageCooldownRaw"] != 0
            || w.other_raw["physicsFlagRaw"] != 1024
            || !matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2))
            || flag(&w.other["visual"]["starInvincible"])
        {
            return None;
        }
        let (dx, dy) = delta(&w.other["pos"], &w.me["pos"]);
        if dx.abs() > 80. || dy.abs() > 64. {
            return None;
        }
        let nominal = if flag(&w.other["contact"]["tileGround"]) {
            grounded_path(w, horizon)?
        } else {
            {
                return None;
            }
        };
        let body = Body::player(w.me, w.form);
        let enemy = Body::player(w.other, int(&w.other_raw["currentPowerupRaw"]));
        let stomp = |score: &Assessment| {
            let event = contact::on_fire_recoil(w, &score.points, body, enemy, &nominal)
                .first_effective_event?;
            (event.kind == contact::EventKind::SelfStompPossible && !event.in_pending_input_prefix)
                .then_some(event.frame)
        };
        let old = &scores[selected];
        if stomp(old).is_some() || plans[selected].inputs[0] & 1024 != 0 {
            return None;
        }
        let pickup = |i: usize| {
            scores[i].components["target"]["potential_overlap_frame"]
                .as_u64()
                .filter(|_| {
                    matches!(
                        plans[i].goal.kind,
                        GoalKind::DroppedStar | GoalKind::NaturalStar
                    )
                })
        };
        // A short route to an actual star takes precedence over a possible
        // second attack, unless the new plan reaches that same star as well.
        let soon = pickup(selected).filter(|n| *n <= horizon as u64);
        (0..plans.len())
            .filter_map(|i| {
                let a = &scores[i];
                if plans[i].inputs[0] == plans[selected].inputs[0]
                    || plans[i].inputs[0] & 1024 != 0
                    || !a.score.is_finite()
                    || a.immediate_danger
                    || !matches!(
                        plans[i].goal.kind,
                        GoalKind::Attack | GoalKind::DroppedStar | GoalKind::NaturalStar
                    )
                    || a.components["unknown_terrain_fraction"] != 0.0
                    || a.components["unsupported_descent_penalty"] != 0.0
                    || a.components["risk"]["pit_penalty"] != 0.0
                    || !a.components["risk"]["entities"]
                        .as_array()
                        .is_some_and(|v| v.is_empty())
                    || soon.is_some_and(|at| {
                        plans[i].goal.id != plans[selected].goal.id
                            || !pickup(i).is_some_and(|other| other <= at + w.step as u64)
                    })
                {
                    return None;
                }
                Some((i, stomp(a)?))
            })
            .min_by(|(a, ta), (b, tb)| {
                ta.cmp(tb).then_with(|| {
                    crate::junior::controller::compare(
                        &plans[*b],
                        &scores[*b],
                        &plans[*a],
                        &scores[*a],
                    )
                })
            })
            .map(|(i, _)| i)
    }
}

// In phase 3 each game update either exits an already finished clip or advances
// it once. In phases 1/2 landing can delay that exit, so this is a lower bound.
use crate::junior::self_forecast::hit_animation_updates_left as animation_updates_left;

fn grounded_path(w: &World<'_>, frames: usize) -> Option<Nominal> {
    let p = w.other;
    let depth_raw = p["pos"]["y"].as_i64()?.checked_neg()?;
    if depth_raw % (16 * 4096) != 0 || p["vel"]["y"] != -8192 {
        return None;
    }
    let mut x = p["pos"]["x"].as_i64()?;
    let mut vx = p["vel"]["x"].as_i64()?;
    if vx.unsigned_abs() > 4 * 4096 {
        return None;
    }
    let depth = depth_raw as f64 / Q;
    let mut points = Vec::with_capacity(frames);
    for _ in 0..frames {
        vx = (crate::junior::self_forecast::ground_recoil_velocity(vx as f64 / Q) * Q) as i64;
        x += vx;
        let pos = x as f64 / Q;
        let flat = [-6., 0., 6.].iter().all(|dx| {
            let col = (((pos + dx) / 16.).floor() as i64).rem_euclid(64);
            let row = depth_raw / (16 * 4096);
            let floor = w.navigator.mask((col, row));
            floor.is_some_and(|mask| {
                solid(Some(mask)) && mask & (4 | 8 | 16 | 32 | 512 | 4096 | 8192 | 16384) == 0
            }) && [1, 2]
                .iter()
                .all(|dy| w.navigator.mask((col, row - dy)) == Some(0))
        });
        if !flat {
            break;
        }
        points.push(Motion {
            x: pos,
            depth,
            vx: vx as f64 / Q,
            vy: -2.,
            grounded: true,
            facing: int(&w.other_raw["facing"]),
            turn_remaining: 0,
            edge_remaining: 0,
        });
    }
    (!points.is_empty()).then_some(Nominal {
        points,
        held: None,
        reason: "observed_grounded_fire_recoil",
    })
}
