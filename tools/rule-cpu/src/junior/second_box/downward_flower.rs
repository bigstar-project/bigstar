//! A flower knocked out of the bottom of a block drops vertically.
//! Leave the solid row before turning underneath it.
use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::{
    candidates, evaluation,
    types::{Candidate, Goal, GoalKind, World},
};

pub(super) struct Route {
    guid: i64,
    x: f64,
    top: f64,
    floor: f64,
    edge: f64,
    side: i64,
    cleared: bool,
    started: i64,
    last: i64,
}

fn exit_edge(w: &World<'_>, x: f64, top: f64, floor: f64, side: i64) -> Option<f64> {
    let dir = side as f64;
    let mut edge = x + 8. * dir;
    for _ in 0..6 {
        if !evaluation::known_tile(w, edge + dir, top + 4.)? {
            let outer = edge + 16. * dir;
            // All tiles under the edge and on the return path must be known.
            for t in 0..=((outer - x).abs() / 8.).ceil() as usize {
                let px = x + dir * t as f64 * 8.;
                if evaluation::known_tile(w, px, floor + 2.) != Some(true)
                    || evaluation::known_tile(w, px, floor - 12.) != Some(false)
                {
                    return None;
                }
            }
            for y in ((top + 4.) as i64..floor as i64).step_by(8) {
                if evaluation::known_tile(w, outer, y as f64) != Some(false) {
                    return None;
                }
            }
            return Some(edge);
        }
        edge += 16. * dir;
    }
    None
}

impl Route {
    pub(super) fn observe(w: &World<'_>) -> Option<Self> {
        if w.form != 1
            || !w.motion.grounded
            || !matches!(w.raw["physicsFlagRaw"].as_i64(), Some(2 | 130 | 132))
        {
            return None;
        }
        let item = array(&w.decision["observation"]["entities"])
            .iter()
            .find(|e| {
                e["objectId"] == 31
                    && e["itemKindRaw"] == 1
                    && e["state"] == 1
                    && matches!(e["settings"].as_i64(), Some(0xc0000 | 0xd0000))
                    && e["itemBehaviorFunctionRaw"] == 0x020d4340
                    && e["itemRollingSuppressedRaw"] == 1
                    && e["vel"]["x"] == 0
                    && e["vel"]["y"] == -1280
                    && e["pos"]["x"]
                        .as_f64()
                        .is_some_and(|x| wrap(x / 4096., w.motion.x).abs() <= 16.)
            })?;
        let x = item["pos"]["x"].as_f64()? / 4096.;
        let emergence = item["itemEmergenceTargetYRaw"].as_i64()? as i32;
        let top = -(emergence as f64) / 4096. - 32.;
        let tile = (
            ((x / 16.).floor() as i64).rem_euclid(64),
            (top / 16.).floor() as i64,
        );
        if !w.navigator.boxes.contains(&tile) || (w.motion.depth - top).abs() > 2. {
            return None;
        }
        let mut floor = top + 32.;
        while !evaluation::known_tile(w, x, floor + 2.)? {
            floor += 16.;
            if floor - top > 96. {
                return None;
            }
        }
        let (side, edge) = [-1, 1]
            .into_iter()
            .filter_map(|side| exit_edge(w, x, top, floor, side).map(|edge| (side, edge)))
            .min_by(|a, b| {
                wrap(a.1, w.motion.x)
                    .abs()
                    .total_cmp(&wrap(b.1, w.motion.x).abs())
            })?;
        Some(Self {
            guid: item["actorGuid"].as_i64()?,
            x,
            top,
            floor,
            edge,
            side,
            cleared: false,
            started: w.frame,
            last: w.frame,
        })
    }

    pub(super) fn act(&mut self, w: &World<'_>) -> Option<(i64, &'static str)> {
        if w.form != 1
            || w.raw["requestedPowerupRaw"] != 1
            || flag(&w.me["dead"])
            || w.raw["damageStateRaw"] != 0
            || w.raw["updateLockedRaw"] != 0
            || w.raw["transitioningRaw"] != 0
            || w.frame - self.started > 180
            || !(w.frame == self.started || w.frame == self.last + w.step as i64)
            || candidates::nearby_opposing_shot(w)
        {
            return None;
        }
        let item = array(&w.decision["observation"]["entities"])
            .iter()
            .find(|e| {
                e["actorGuid"] == self.guid
                    && e["objectId"] == 31
                    && e["itemKindRaw"] == 1
                    && e["state"] == 1
            })?;
        let item_depth = -item["pos"]["y"].as_f64()? / 4096.;
        if item_depth < self.top + 12. || item_depth > self.floor + 4. {
            return None;
        }
        self.last = w.frame;
        // The centre crossing the tile boundary can be either too early or too
        // late. Test this reversal with the existing horizontal momentum, foot
        // width and pending controller input before committing to it.
        if !self.cleared
            && wrap(w.motion.x, self.edge).abs() <= 32.
            && matches!(w.raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
        {
            let mut applied = w.pending_inputs.clone();
            applied.resize(96, buttons(-self.side) | 2048);
            let (points, _) = crate::junior::self_forecast::forecast(w, &applied);
            self.cleared = points
                .iter()
                .any(|p| p.state.depth >= self.floor - 12. && wrap(p.state.x, self.x).abs() <= 10.);
        }
        if self.cleared
            && w.motion.grounded
            && (w.motion.depth - self.top).abs() <= 2.
            && w.motion.vx * (self.side as f64) < -0.5
            && wrap(w.motion.x, self.edge) * (self.side as f64) < -6.
        {
            self.cleared = false;
        }
        let (dir, phase) = if w.motion.depth >= self.top + 32. {
            (
                crate::junior::observation::direction(wrap(self.x, w.motion.x), 3.),
                "return_under_flower",
            )
        } else if self.cleared {
            (-self.side, "turn_below_box_edge")
        } else {
            (self.side, "walk_off_box_for_flower")
        };
        let held = buttons(dir) | 2048;
        let plan = Candidate {
            id: "downward_flower_exit".into(),
            reason: phase.into(),
            inputs: vec![held; w.step],
            goal: Goal {
                id: format!("entity:{}", self.guid),
                kind: GoalKind::Equipment,
                x: self.x,
                depth: item_depth,
                vx: 0.,
                vy: 0.,
                value: 100.,
                waypoint: None,
                waypoint_jump: false,
            },
        };
        let forecast = evaluation::evaluate(w, &plan);
        if forecast.immediate_danger {
            return None;
        }
        Some((held, phase))
    }
}
