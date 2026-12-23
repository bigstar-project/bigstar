//! Limited known wall slide / verified locked ascent, then ordinary motion.
//! This never infers entry from ordinary air, wall grace, a successful shot,
//! actor interaction, item collection or a safe complete match.
use crate::junior::{observation::*, physics::*};
use serde::Serialize;
use serde_json::Value;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum Phase {
    Slide,
    Preparation,
    Locked,
    Ordinary,
}

#[derive(Clone, Copy, Debug)]
pub struct Seed {
    pub motion: Motion,
    pub phase: Phase,
    pub form: i64,
    pub previous: i64,
    pub wall_left: bool,
    pub wall_right: bool,
}

impl Seed {
    pub fn observed(d: &Value, player: usize) -> Result<Self, &'static str> {
        let me = &d["observation"]["players"][player];
        let raw = &d["runtimePlayers"][player];
        let label = &d["observation"]["labels"][format!("player{player}")];
        if me["found"].as_i64() != Some(1)
            || me["dead"].as_i64() != Some(0)
            || raw["found"].as_i64() != Some(1)
            || !matches!(raw["currentPowerupRaw"].as_i64(), Some(0..=2))
            || raw["damageStateRaw"].as_i64() != Some(0)
            || raw["updateLockedRaw"].as_i64() != Some(0)
            || !matches!(raw["physicsFlagRaw"].as_i64(), Some(0 | 2 | 128 | 130))
            || label["source"].as_str() != Some("player")
            || label["valid"].as_i64() != Some(1)
            || label["held"].as_i64().is_none()
        {
            return Err("unsupported_or_missing_current_state");
        }
        let phase = match (
            raw["behaviorFuncRaw"].as_i64(),
            raw["actionFlagRaw"].as_i64(),
            raw["behaviorStepRaw"].as_i64(),
        ) {
            (Some(0x021133cc), Some(0x100004), Some(1)) => Phase::Slide,
            (Some(0x021135b8), Some(0x100020), Some(1)) => Phase::Locked,
            _ => return Err("requires_observed_slide_or_locked_state"),
        };
        if ["wallLeft", "wallRight", "tileGround"]
            .iter()
            .any(|k| !matches!(me["contact"][k].as_i64(), Some(0 | 1)))
            || me["contact"]["tileGround"].as_i64() != Some(0)
            || !matches!(raw["facing"].as_i64(), Some(-1 | 1))
            || [
                "edgeGrab",
                "water",
                "liquid",
                "quicksand",
                "rope",
                "pole",
                "slipperyGround",
            ]
            .iter()
            .any(|k| me["contact"][k].as_i64() != Some(0))
            || ["x", "y"]
                .iter()
                .any(|k| me["pos"][k].as_i64().is_none() || me["vel"][k].as_i64().is_none())
        {
            return Err("unsupported_or_missing_motion");
        }
        let height = if int(&raw["currentPowerupRaw"]) == 0 {
            16
        } else {
            27
        };
        for (name, values) in [
            ("bottom", [-20480, 16384, 0]),
            ("top", [-8192, 4096, height * 4096]),
            (
                "side",
                [16384, if height == 16 { 45056 } else { 77824 }, 32768],
            ),
        ] {
            let sensor = &me["collisionSensors"][name];
            if sensor["found"].as_i64() != Some(1)
                || sensor["fixedPointShift"].as_i64() != Some(12)
                || ["value1", "value2", "value3"]
                    .iter()
                    .zip(values)
                    .any(|(key, value)| sensor[key].as_i64() != Some(value))
            {
                return Err("unsupported_or_missing_collision_sensors");
            }
        }
        Ok(Self {
            motion: Motion {
                x: num(&me["pos"]["x"]) / 4096.0,
                depth: -num(&me["pos"]["y"]) / 4096.0,
                vx: num(&me["vel"]["x"]) / 4096.0,
                vy: num(&me["vel"]["y"]) / 4096.0,
                grounded: false,
                facing: int(&raw["facing"]),
                turn_remaining: 0,
                edge_remaining: 0,
            },
            phase,
            form: int(&raw["currentPowerupRaw"]),
            previous: int(&label["held"]),
            wall_left: flag(&me["contact"]["wallLeft"]),
            wall_right: flag(&me["contact"]["wallRight"]),
        })
    }
}

#[derive(Serialize)]
pub struct Sample {
    #[serde(flatten)]
    pub point: Point,
    pub phase: Phase,
}
#[derive(Serialize)]
pub struct Forecast {
    pub points: Vec<Sample>,
    pub reason: &'static str,
    pub ordinary_start: Option<usize>,
}

fn static_tile(mask: Option<i64>) -> Result<bool, &'static str> {
    let mask = mask.ok_or("unknown_terrain")?;
    // Current breakable/box solids remain geometrically usable only under the
    // explicit no-external-terrain-change assumption. Ceiling hits stop below.
    if mask & (32 | 256 | 512 | 1024 | 2048 | 8192) != 0 {
        return Err("special_or_partial_terrain");
    }
    Ok(solid(Some(mask)))
}

fn known_region(
    a: Motion,
    b: Motion,
    height: f64,
    tile: &impl Fn(i64, i64) -> Option<i64>,
) -> Result<(), &'static str> {
    for x in (((a.x.min(b.x) - 9.0) / 16.0).floor() as i64)
        ..=(((a.x.max(b.x) + 8.0) / 16.0).floor() as i64)
    {
        for y in (((a.depth.min(b.depth) - height - 1.0) / 16.0).floor() as i64)
            ..=(((a.depth.max(b.depth) + 16.0) / 16.0).floor() as i64)
        {
            static_tile(tile(x.rem_euclid(64), y))?;
        }
    }
    Ok(())
}

pub fn forecast(seed: Seed, inputs: &[i64], tile: &impl Fn(i64, i64) -> Option<i64>) -> Forecast {
    forecast_inner(seed, inputs, tile)
}

fn forecast_inner(seed: Seed, inputs: &[i64], tile: &impl Fn(i64, i64) -> Option<i64>) -> Forecast {
    let mut out = Forecast {
        points: vec![],
        reason: "horizon",
        ordinary_start: None,
    };
    if !matches!(seed.form, 0..=2)
        || !matches!(seed.phase, Phase::Slide | Phase::Locked)
        || seed.motion.grounded
        || seed.motion.turn_remaining != 0
        || seed.motion.edge_remaining != 0
        || [
            seed.motion.x,
            seed.motion.depth,
            seed.motion.vx,
            seed.motion.vy,
        ]
        .iter()
        .any(|x| !x.is_finite())
        || inputs.len() > 108
        || inputs
            .iter()
            .any(|h| *h < 0 || h & !(3 | 16 | 32 | 2048) != 0 || h & 48 == 48)
    {
        out.reason = "unsupported_seed_or_inputs";
        return out;
    }
    let (mut s, mut previous, mut phase) = (seed.motion, seed.previous, seed.phase);
    let (mut left, mut right) = (seed.wall_left, seed.wall_right);
    let side = i64::from(right) - i64::from(left);
    let height = if seed.form == 0 { 16.0 } else { 27.0 };
    if phase == Phase::Slide && side == 0 {
        out.reason = "wall_grace_unobserved";
        return out;
    }
    let fault = Cell::new(None);
    let occupied = |x: f64, y: f64| match static_tile(tile(
        ((x / 16.0).floor() as i64).rem_euclid(64),
        (y / 16.0).floor() as i64,
    )) {
        Ok(value) => value,
        Err(reason) => {
            fault.set(Some(reason));
            false
        }
    };
    for (i, &held) in inputs.iter().enumerate() {
        if seed.form == 2 && held & 2048 != 0 && previous & 2048 == 0 {
            out.reason = "possible_fire_cancels_lock";
            return out;
        }
        if phase == Phase::Locked && s.vy < 0.75 {
            out.ordinary_start = Some(i + 1);
            // Stop before any possible future fire edge, not after blindly
            // forecasting a shot as ordinary movement. Other forms cannot fire.
            let n = if seed.form == 2 {
                inputs[i..]
                    .iter()
                    .scan(previous, |last, h| {
                        let edge = *h & 2048 != 0 && *last & 2048 == 0;
                        *last = *h;
                        Some(edge)
                    })
                    .position(|x| x)
                    .unwrap_or(inputs.len() - i)
            } else {
                inputs.len() - i
            };
            let (tail, reason) = forecast_edge_skid(
                s,
                previous,
                &inputs[i..i + n],
                &occupied,
                ForecastOptions {
                    height,
                    counter_landing_turn: true,
                },
            );
            for p in tail {
                if let Err(reason) = known_region(s, p.state, height, tile) {
                    out.reason = reason;
                    return out;
                }
                // The shared ordinary model only lands while crossing a tile
                // top vertically. Entering its interior laterally AFTER that
                // crossing has a different native correction (177/3982).
                // Preserve the verified prefix instead of advertising false
                // free flight or inventing an exact upward floor snap.
                if !p.state.grounded
                    && p.state.vy <= 0.0
                    && [-5.0, 0.0, 4.0].iter().any(|x| {
                        let column = ((p.state.x + x) / 16.0).floor() as i64;
                        let row = (p.state.depth / 16.0).floor() as i64;
                        (row as f64 * 16.0) < s.depth
                            && static_tile(tile(column.rem_euclid(64), row)) == Ok(true)
                    })
                {
                    out.reason = "late_lateral_floor_entry_unmodelled";
                    return out;
                }
                if p.contact == Some("ceiling") {
                    out.reason = "ordinary_ceiling_unmodelled";
                    return out;
                }
                s = p.state;
                out.points.push(Sample {
                    point: p,
                    phase: Phase::Ordinary,
                });
            }
            out.reason = if reason == "horizon" && i + n < inputs.len() {
                "possible_fire_cancels_lock"
            } else {
                reason
            };
            return out;
        }
        let before = s;
        let mut launch = false;
        let reported_phase;
        if phase == Phase::Preparation {
            if held & 3 == 0 {
                out.reason = "preparation_jump_release_unverified";
                return out;
            }
            // Formula reused from the existing ordinary-form wall model. This
            // is not Mini/giant or an inferred ordinary-air wall-entry model.
            s.vx = -(side as f64) * 2.25;
            s.x += s.vx;
            s.vy = vertical_step(3.5, held & 3 != 0);
            s.depth -= s.vy;
            left = false;
            right = false;
            phase = Phase::Locked;
            reported_phase = Phase::Locked;
            launch = true;
        } else if phase == Phase::Slide {
            let direction = i64::from(held & 16 != 0) - i64::from(held & 32 != 0);
            if direction != side {
                out.reason = "wall_departure_grace_unobserved";
                return out;
            }
            let sensor = if side > 0 { 8.0 } else { -9.0 };
            if ![4.0, height - 8.0]
                .iter()
                .any(|h| occupied(s.x + sensor, s.depth - h))
            {
                out.reason = fault.get().unwrap_or("lost_wall_grace_unobserved");
                return out;
            }
            if s.vx * (side as f64) > 0.0 {
                s.vx = 0.0;
            }
            s.vx = if held & 2048 != 0 {
                horizontal_run_step(s.vx, side)
            } else {
                horizontal_walk_step(s.vx, side)
            };
            s.x += s.vx;
            let boundary = ((s.x + sensor) / 16.0).floor() * 16.0;
            s.x = if side > 0 {
                s.x.min(boundary - 7.0 - 1.0 / 4096.0)
            } else {
                s.x.max(boundary + 24.0)
            };
            if held & 3 != 0 && previous & 3 == 0 {
                s.vy = 0.0;
                s.facing = -side;
                phase = Phase::Preparation;
            } else {
                s.vy = if s.vy < -2.5 {
                    (-2.5_f64).min(s.vy + 0.34375)
                } else {
                    (-2.5_f64).max(s.vy - 0.34375)
                };
                s.depth -= s.vy;
            }
            reported_phase = phase;
        } else {
            if s.vx > 0.0 && right || s.vx < 0.0 && left {
                s.vx = 0.0;
            }
            s.x += s.vx;
            s.vy = vertical_step(s.vy, held & 3 != 0);
            s.depth -= s.vy;
            left = [4.0, height - 8.0]
                .iter()
                .any(|h| occupied(s.x - 9.0, s.depth - h));
            right = [4.0, height - 8.0]
                .iter()
                .any(|h| occupied(s.x + 8.0, s.depth - h));
            if right {
                s.x =
                    s.x.min(((s.x + 8.0) / 16.0).floor() * 16.0 - 7.0 - 1.0 / 4096.0);
            }
            if left {
                s.x = s.x.max(((s.x - 9.0) / 16.0).floor() * 16.0 + 24.0);
            }
            reported_phase = Phase::Locked;
        }
        if let Err(reason) = known_region(before, s, height, tile) {
            out.reason = reason;
            return out;
        }
        if [-5.0, 0.0, 4.0].iter().any(|x| {
            [1.0, 8.0, 16.0]
                .iter()
                .any(|y| occupied(s.x + x, s.depth + y))
        }) {
            out.reason = "wall_phase_floor_proximity";
            return out;
        }
        if [-2.0, 0.0, 1.0]
            .iter()
            .any(|x| occupied(s.x + x, s.depth - height))
        {
            out.reason = "wall_phase_ceiling";
            return out;
        }
        if let Some(reason) = fault.get() {
            out.reason = reason;
            return out;
        }
        out.points.push(Sample {
            point: Point {
                state: s,
                contact: None,
                launch,
                was_grounded: false,
            },
            phase: reported_phase,
        });
        previous = held;
    }
    out
}
