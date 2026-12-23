//! Hit a ready equipment block from above when the player needs its item.
//! Predict where horizontal motion stops when Down takes effect.
use crate::junior::observation::{array, buttons, flag, wrap};
use crate::junior::{self_forecast, types::World};

mod downward_flower;

struct Approach {
    start: i64,
    x: f64,
    top: f64,
    inputs: Vec<i64>,
    path: Vec<(f64, f64)>,
}

#[derive(Default)]
pub(crate) struct State {
    approach: Option<Approach>,
    retry_after: i64,

    exit: Option<downward_flower::Route>,
}

fn clear(w: &World<'_>) -> bool {
    let near = |e: &serde_json::Value, radius: f64, height: f64| {
        e["pos"]["x"]
            .as_f64()
            .zip(e["pos"]["y"].as_f64())
            .is_some_and(|(x, y)| {
                wrap(x / 4096., w.motion.x).abs() < radius
                    && (y / -4096. - w.motion.depth).abs() < height
            })
    };
    let observation = &w.decision["observation"];
    let star = &observation["targets"]["bigStarActor"];
    let wants_flower = w.form == 1
        && w.raw["requestedPowerupRaw"] == 1
        && w.raw["inventoryPowerupRaw"]
            .as_i64()
            .is_some_and(|v| v != 2);
    let wants_mushroom = false;
    (wants_flower || wants_mushroom)
        && w.raw["damageStateRaw"] == 0
        && w.raw["updateLockedRaw"] == 0
        && w.raw["controlStateRaw"] == 0
        && flag(&w.other["found"])
        && !near(w.other, 128., 120.)
        && !crate::junior::candidates::nearby_opposing_shot(w)
        && !(flag(&star["found"]) && near(star, 52., 56.))
        && !array(&observation["entities"]).iter().any(|e| {
            e["state"] == 1
                && match e["category"].as_str() {
                    Some("enemy_goomba" | "enemy_koopa") => near(e, 52., 60.),
                    Some("dropped_star_item") => near(e, 64., 72.),
                    _ => {
                        e["objectId"] == 31
                            && (e["itemKindRaw"] == 1 || (wants_mushroom && e["itemKindRaw"] == 0))
                            && near(e, 80., 96.)
                    }
                }
        })
}

fn find(w: &World<'_>, target: f64, top: f64) -> Option<Approach> {
    let dx = wrap(target, w.motion.x);
    let run = buttons(dx.signum() as i64) | 2048;
    let mut best = None;
    let mut quality = f64::INFINITY;
    for approach in (0..=48).step_by(w.step) {
        if approach == 0 && w.previous & 3 != 0 {
            continue;
        }
        for brake in [0, 6, 12, 18] {
            if brake > approach {
                continue;
            }
            for airborne in [12, 18, 24] {
                if (approach + airborne) as f64 >= quality {
                    continue;
                }
                for drift in [2048, run] {
                    let mut inputs = vec![run; approach - brake];
                    inputs.extend(std::iter::repeat_n(
                        buttons(-dx.signum() as i64) | 2048,
                        brake,
                    ));
                    inputs.extend(std::iter::repeat_n(drift | 2, airborne));
                    let mut applied = w.pending_inputs.clone();
                    applied.extend(&inputs);
                    let (points, _) = self_forecast::forecast(w, &applied);
                    let Some(stop) = points.get(applied.len() - 1).map(|p| p.state) else {
                        continue;
                    };
                    let miss = wrap(stop.x, target).abs();
                    if !(30. ..=76.).contains(&(top - stop.depth))
                        || stop.vy < 0.
                        || stop.vx.abs() > 1.5
                        || stop.grounded
                        || miss > 4.
                        || !points.iter().any(|p| p.launch)
                        || (stop.depth.ceil() as i64..top as i64)
                            .step_by(4)
                            .any(|y| w.navigator.occupied(stop.x, y as f64))
                    {
                        continue;
                    }
                    let cost = inputs.len() as f64 + miss;
                    if cost < quality {
                        quality = cost;
                        best = Some(Approach {
                            start: w.frame,
                            x: target,
                            top,
                            inputs,
                            path: points.iter().map(|p| (p.state.x, p.state.depth)).collect(),
                        });
                    }
                }
            }
        }
    }
    best
}

impl State {
    // The first natural pickup restores the blocks. A 0:0 score after
    // a trade is not a new opening. Only gate *new* preparatory trips.

    pub(crate) fn trace_target(&self) -> (&'static str, &'static str) {
        if self.exit.is_some() {
            return ("equipment", "downward_flower_exit");
        }

        ("box", "second_box_pound")
    }

    pub(crate) fn choose(&mut self, w: &World<'_>) -> Option<(i64, &'static str)> {
        if let Some(mut route) = self
            .exit
            .take()
            .or_else(|| downward_flower::Route::observe(w))
        {
            if let Some(action) = route.act(w) {
                self.approach = None;
                self.exit = Some(route);
                return Some(action);
            }
        }
        let active = self.approach.take();
        if !clear(w) {
            return None;
        }

        let flight = match active {
            Some(old) => old,
            None => {
                if w.frame < self.retry_after || !w.motion.grounded {
                    return None;
                }

                let &(bx, by) = w.navigator.boxes.iter().find(|&&(x, y)| {
                    w.navigator.box_active.get(&(x, y)) == Some(&true)
                        && (w.motion.depth - (y * 16) as f64).abs() < 2.
                        && wrap((x * 16 + 8) as f64, w.motion.x).abs() < 60.
                })?;
                self.retry_after = w.frame + 18;
                find(w, (bx * 16 + 8) as f64, (by * 16) as f64)?
            }
        };
        let t = usize::try_from(w.frame - flight.start).ok()?;
        let cell = (
            ((flight.x / 16.).floor() as i64).rem_euclid(64),
            (flight.top / 16.).floor() as i64,
        );
        if w.navigator.box_active.get(&cell) != Some(&true) || t > flight.inputs.len() + 60 {
            return None;
        }
        let (held, phase) = if t < flight.inputs.len() {
            if t > 0 {
                let (x, y) = *flight.path.get(t - 1)?;
                if w.previous != flight.inputs[t - 1]
                    || wrap(x, w.motion.x).abs() > 2.
                    || (y - w.motion.depth).abs() > 2.
                {
                    return None;
                }
            }
            (flight.inputs[t], "align_above_ready_box")
        } else if t == flight.inputs.len() {
            let predicted_x = w.motion.x + w.motion.vx * w.input_delay as f64;
            if w.motion.grounded
                || wrap(predicted_x, flight.x).abs() > 6.
                || flight.top - w.motion.depth < 24.
            {
                return None;
            }
            self.retry_after = w.frame + 90;
            (128, "pound_ready_box")
        } else {
            if wrap(w.motion.x, flight.x).abs() > 10. {
                return None;
            }
            (0, "await_box_item")
        };
        self.approach = Some(flight);
        Some((held, phase))
    }
}
