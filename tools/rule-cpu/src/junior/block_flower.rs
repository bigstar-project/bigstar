//! Back out from under a block before jumping onto its flower.

mod spare_approach;

mod stock_runup;

use crate::junior::{
    evaluation,
    types::{Assessment, Candidate, Goal, GoalKind, World},
};
use crate::junior::{
    navigation::GrassNavigator,
    observation::{array, buttons, solid, wrap},
    physics::Motion,
};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct State {
    active: Option<Climb>,

    retry: Option<(i64, i64)>,
}

struct Climb {
    guid: i64,
    goal: Goal,
    edge: f64,
    outward: i64,
    floor: f64,
    start: i64,
    braking: bool,
    jump: Option<i64>,

    spare_route: Option<stock_runup::Route>,
}

use crate::junior::evaluation::flower_surface::flower_top;

fn live_item<'a>(world: &'a World<'_>, guid: i64) -> Option<&'a Value> {
    array(&world.decision["observation"]["entities"])
        .iter()
        .find(|e| e["actorGuid"] == guid)
}

fn chosen_spare_flower(world: &World<'_>, goal: &Goal, active: Option<&Climb>) -> bool {
    if world.form != 2 || !matches!(world.raw["inventoryPowerupRaw"].as_i64(), Some(0 | 1)) {
        return false;
    }
    let guid = match goal.kind {
        GoalKind::Equipment => goal
            .id
            .strip_prefix("entity:")
            .and_then(|id| id.parse().ok()),
        GoalKind::Hold | GoalKind::Landing | GoalKind::Patrol => active.map(|c| c.guid),
        _ => None,
    };
    guid.is_some_and(|id| {
        active.is_none_or(|c| c.guid == id)
            && live_item(world, id).is_some_and(|item| {
                matches!(item["settings"].as_i64(), Some(0x80000 | 0x90000))
                    && flower_top(item, true).is_some()
            })
    })
}

fn occupied(nav: &GrassNavigator, x: f64, y: f64) -> Option<bool> {
    nav.mask((
        ((x / 16.0).floor() as i64).rem_euclid(64),
        (y / 16.0).floor() as i64,
    ))
    .map(|m| solid(Some(m)))
}

impl Climb {
    fn start(world: &World<'_>, goal: &Goal, emerging: bool) -> Option<Self> {
        if goal.kind != GoalKind::Equipment {
            return None;
        }
        let guid = goal.id.strip_prefix("entity:")?.parse().ok()?;
        let top = flower_top(live_item(world, guid)?, emerging)?;
        let mut arrival = goal.clone();
        arrival.depth = top;
        arrival.vy = 0.;
        Self::from_geometry(world.navigator, &world.motion, world.frame, &arrival, guid)
    }

    fn from_geometry(
        nav: &GrassNavigator,
        motion: &Motion,
        frame: i64,
        goal: &Goal,
        guid: i64,
    ) -> Option<Self> {
        let floor = motion.depth;
        if !motion.grounded
            || !(48.0..=72.0).contains(&(floor - goal.depth))
            || wrap(goal.x, motion.x).abs() > 100.0
        {
            return None;
        }
        if occupied(nav, goal.x, goal.depth + 1.0) != Some(true)
            || occupied(nav, goal.x, goal.depth - 1.0) != Some(false)
        {
            return None;
        }
        // Use the live merged tile map: breakable blocks can shorten either edge.
        let middle = (goal.x / 16.0).floor() * 16.0 + 8.0;
        let approach = |dir: i64| -> Option<(f64, i64, f64)> {
            let mut center = middle;
            for _ in 0..8 {
                if !occupied(nav, center + 16.0 * dir as f64, goal.depth + 1.0)? {
                    let edge = center + 8.0 * dir as f64;
                    let plant = edge + 26.0 * dir as f64;
                    let dx = wrap(plant, motion.x);
                    if dx.abs() > 100.0 {
                        return None;
                    }
                    for i in 0..=(dx.abs() / 4.0).ceil() as usize {
                        let x = motion.x + dx.signum() * (4.0 * i as f64).min(dx.abs());
                        if !occupied(nav, x, floor + 1.0)? || occupied(nav, x, floor - 8.0)? {
                            return None;
                        }
                    }
                    // No side wall or overhead at the outer takeoff position.
                    for off in [10.0, 24.0, 34.0] {
                        for y in (goal.depth as i64 - 24..floor as i64).step_by(8) {
                            if occupied(nav, edge + off * dir as f64, y as f64)? {
                                return None;
                            }
                        }
                    }
                    return Some((edge, dir, dx.abs()));
                }
                center += 16.0 * dir as f64;
            }
            None
        };
        let (edge, outward, _) = [-1, 1]
            .into_iter()
            .filter_map(approach)
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        Some(Self {
            guid,
            goal: goal.clone(),
            edge,
            outward,
            floor,
            start: frame,
            braking: false,
            jump: None,

            spare_route: None,
        })
    }

    fn next(&mut self, world: &World<'_>, emerging: bool) -> Option<(i64, &'static str)> {
        let e = live_item(world, self.guid)?;
        let ix = e["pos"]["x"].as_f64()? / 4096.;
        let top = flower_top(e, emerging);

        let top = top?;
        if wrap(ix, self.goal.x).abs() > 1.0 || (top - self.goal.depth).abs() > 1.0 {
            return None;
        }

        if let Some(route) = &self.spare_route {
            return route.next(world).map(|(mask, _)| {
                let phase = if world.form == 1 {
                    "first_flower_approach"
                } else {
                    "spare_flower_approach"
                };
                (mask, phase)
            });
        }

        let selected = self.input(&world.motion, world.frame, world.previous, top)?;

        Some(selected)
    }

    fn input(
        &mut self,
        motion: &Motion,
        frame: i64,
        previous: i64,
        top: f64,
    ) -> Option<(i64, &'static str)> {
        if frame - self.start > 150 || motion.depth > self.floor + 5.0 {
            return None;
        }
        let distance = wrap(motion.x, self.edge) * self.outward as f64;
        if self.jump.is_none() {
            if !motion.grounded || distance > 52.0 {
                return None;
            }
            self.braking |= distance >= 18.0;
            if !self.braking {
                return Some((buttons(self.outward) | 2048, "run_outside_edge"));
            }
            if motion.vx * self.outward as f64 > 0.15 {
                return Some((buttons(-self.outward) | 2048, "turn_at_edge"));
            }
            if distance < 12.0 || previous & 3 != 0 {
                return None;
            }
            self.jump = Some(frame);
        }
        let since = frame - self.jump?;
        if since > 84 || (since > 12 && motion.grounded && motion.depth > top + 5.0) {
            return None;
        }
        let run = buttons(-self.outward) | 2048;
        Some(if since < 36 && (since <= 6 || !motion.grounded) {
            (run | 2, "jump_inward")
        } else {
            (run, "cross_block_top")
        })
    }
}

impl State {
    pub(crate) fn choose(
        &mut self,
        world: &World<'_>,
        plans: &mut Vec<Candidate>,
        scores: &mut Vec<Assessment>,
        winner: usize,
    ) -> Option<usize> {
        let original = &plans[winner].goal;
        let mut climb = self.active.take();

        let detour = false;

        let spare = detour || chosen_spare_flower(world, original, climb.as_ref());

        let emerging = spare;
        let eligible = world.form == 1 || spare;

        if !eligible
            || scores[winner].immediate_danger
            || world.raw["damageStateRaw"].as_i64() != Some(0)
            || world.raw["updateLockedRaw"].as_i64() != Some(0)
            || !matches!(
                world.raw["physicsFlagRaw"].as_i64(),
                Some(0 | 2 | 128 | 130)
            )
        {
            return None;
        }
        if climb.is_none() {
            let next = Climb::start(world, original, emerging)?;
            if self
                .retry
                .is_some_and(|(id, when)| id == next.guid && world.frame < when)
            {
                return None;
            }

            let next = if spare {
                let mut next = next;
                let coarse = || spare_approach::search(world, &next, &scores[winner]);

                let route = coarse();
                next.spare_route = route;
                if next.spare_route.is_none() {
                    self.retry = Some((next.guid, world.frame + 3 * world.step as i64));
                    return None;
                }
                next
            } else {
                next
            };
            {
                self.retry = Some((next.guid, world.frame + 180));
            }
            climb = Some(next);
        }
        let mut climb = climb?;
        let (held, phase) = climb.next(world, emerging)?;
        let inputs = vec![held; world.step];

        let plan = Candidate {
            id: format!("{}:climb:{phase}", climb.goal.id),
            goal: climb.goal.clone(),
            inputs,
            reason: format!("climb onto an observed flower platform: {phase}"),
        };
        let score = evaluation::evaluate(world, &plan);
        if score.immediate_danger || !score.score.is_finite() {
            return None;
        }

        self.active = Some(climb);
        let i = plans.len();
        plans.push(plan);
        scores.push(score);
        Some(i)
    }
}
