//! Research only: observed wall states, six-frame commitments, no utility change.
use crate::junior::self_forecast::wall::{self, Phase, Seed};
use crate::junior::{navigation::GrassNavigator, observation::*, physics::Motion};
use serde_json::{json, Value};

const STEP: i64 = 6;
const LIMIT: i64 = 180;

#[derive(Clone, Copy)]
struct Expected {
    frame: i64,
    motion: Motion,
    phase: Phase,
    held: i64,
}

#[derive(Default)]
pub(super) struct Loop {
    start: Option<i64>,
    last_frame: Option<i64>,
    form: Option<i64>,
    expected: Option<Expected>,
    disabled: Option<&'static str>,
    ever_issued: bool,
    nav: GrassNavigator,
}

fn motion(decision: &Value, player: usize) -> Motion {
    let me = &decision["observation"]["players"][player];
    let raw = &decision["runtimePlayers"][player];
    Motion {
        x: num(&me["pos"]["x"]) / 4096.0,
        depth: -num(&me["pos"]["y"]) / 4096.0,
        vx: num(&me["vel"]["x"]) / 4096.0,
        vy: num(&me["vel"]["y"]) / 4096.0,
        grounded: int(&raw["collisionFlagRaw"]) & 0x8001 != 0
            && int(&raw["actionFlagRaw"]) & 4 == 0,
        facing: int(&raw["facing"]),
        turn_remaining: 0,
        edge_remaining: 0,
    }
}

fn matches(a: Motion, b: Motion) -> bool {
    wrap(a.x, b.x).abs() < 0.5 / 4096.0
        && [a.depth - b.depth, a.vx - b.vx, a.vy - b.vy]
            .iter()
            .all(|x| x.abs() < 0.5 / 4096.0)
        && a.grounded == b.grounded
        && a.facing == b.facing
}

impl Loop {
    fn fallback(&mut self, mut trace: Value, reason: &'static str) -> Value {
        self.expected = None;
        trace["reason"] = reason.into();
        trace["held"] = Value::Null;
        trace
    }

    pub(super) fn act(&mut self, d: &Value, player: usize, frame: i64, previous: i64) -> Value {
        let me = &d["observation"]["players"][player];
        let raw = &d["runtimePlayers"][player];
        let label = &d["observation"]["labels"][format!("player{player}")];
        let delay = d["time"]["inputDelay"].as_u64();
        let mut trace = json!({"mode":"wall_closed_loop_research", "frame":frame,
            "previous_submitted":previous,"current_ram_held":label["held"],
            "held":null,"finished":false,"future_observation_used":false,
            "death_plane_used":false,"support_72_proven":false});
        let start = *self.start.get_or_insert(frame);
        if frame - start >= LIMIT {
            trace["finished"] = true.into();
            return self.fallback(trace, "duration_limit");
        }
        if me["dead"].as_i64() == Some(1) {
            trace["finished"] = true.into();
            return self.fallback(trace, "dead");
        }
        if self.last_frame.is_some_and(|last| frame != last + STEP) {
            self.disabled = Some("decision_time_discontinuity");
        }
        self.last_frame = Some(frame);
        if !matches!(delay, Some(0..=3)) || frame % STEP != 0 {
            self.disabled = Some("unsupported_timing");
        }
        if me["found"].as_i64() != Some(1)
            || raw["found"].as_i64() != Some(1)
            || !matches!(raw["currentPowerupRaw"].as_i64(), Some(0..=2))
            || raw["damageStateRaw"].as_i64() != Some(0)
            || raw["updateLockedRaw"].as_i64() != Some(0)
            || me["dead"].as_i64() != Some(0)
        {
            self.disabled = Some("unsupported_or_missing_current_state");
        }
        if let Some(form) = raw["currentPowerupRaw"].as_i64() {
            if self.form.is_some_and(|old| form != old) {
                self.disabled = Some("form_changed");
            }
            self.form.get_or_insert(form);
        }
        if label["source"].as_str() != Some("player")
            || label["valid"].as_i64() != Some(1)
            || label["held"].as_i64() != Some(previous)
        {
            return self.fallback(trace, "current_input_not_verified");
        }
        for p in array(&d["observation"]["players"]) {
            self.nav.update(p);
        }
        let current = motion(d, player);
        trace["current"] = json!(current);
        if self.ever_issued && current.grounded {
            let known_full = [-7.0, 0.0, 7.0].iter().all(|dx| {
                let col = ((current.x + dx) / 16.0).floor() as i64;
                let row = ((current.depth + 0.5) / 16.0).floor() as i64;
                self.nav
                    .mask((col.rem_euclid(64), row))
                    .is_some_and(|m| m & 1 != 0 && m & (32 | 256 | 512 | 1024 | 2048 | 8192) == 0)
            });
            trace["observed_full_support"] = known_full.into();
            if known_full && self.disabled.is_none() {
                trace["finished"] = true.into();
                return self.fallback(trace, "observed_known_support");
            }
        }
        if let Some(reason) = self.disabled {
            trace["disabled"] = true.into();
            return self.fallback(trace, reason);
        }
        let observed = Seed::observed(d, player);
        let evidence = self.expected.take();
        if let Some(expected) = evidence {
            let phase_match = observed
                .as_ref()
                .is_ok_and(|seed| seed.phase == expected.phase);
            let motion_match = matches(expected.motion, current);
            let input_match = expected.held == previous;
            trace["previous_proof"] = json!({"expected_frame":expected.frame,
                "expected_motion":expected.motion,"expected_phase":expected.phase,
                "motion_match":motion_match,"phase_match":phase_match,
                "input_match":input_match});
            if expected.frame != frame || !motion_match || !input_match {
                return self.fallback(trace, "previous_prediction_mismatch");
            }
            // Ordinary-phase predictions do not grant a new wall scratch state.
            if !phase_match {
                return self.fallback(trace, "phase_handoff_not_verified");
            }
        }
        let seed = match observed {
            Ok(seed) => seed,
            Err(reason) => return self.fallback(trace, reason),
        };
        let held = match seed.phase {
            Phase::Slide => {
                if seed.wall_left == seed.wall_right {
                    return self.fallback(trace, "ambiguous_slide_wall");
                }
                let into = if seed.wall_left { 32 } else { 16 };
                // Never introduce a RUN edge; preserve the currently applied bit.
                let run = previous & 2048;
                if previous & 3 != 0 {
                    trace["action"] = "release_jump_into_observed_wall".into();
                    into | run
                } else {
                    trace["action"] = "new_jump_into_observed_wall".into();
                    into | run | 2
                }
            }
            Phase::Locked => {
                if !evidence.is_some_and(|e| e.phase == Phase::Locked) {
                    return self.fallback(trace, "cold_locked_not_accepted");
                }
                trace["action"] = "continue_verified_launch_direction".into();
                let away = if seed.motion.facing < 0 { 32 } else { 16 };
                away | (previous & (2048 | 3))
            }
            _ => return self.fallback(trace, "unsupported_phase"),
        };
        let delay = delay.expect("validated timing") as usize;
        let mut applied = vec![previous; delay];
        applied.extend(std::iter::repeat_n(held, STEP as usize - delay));
        let forecast = wall::forecast(seed, &applied, &|x, y| self.nav.mask((x, y)));
        trace["applied_next6"] = json!(applied);
        trace["forecast_reason"] = forecast.reason.into();
        trace["forecast_points"] = json!(forecast.points);
        if forecast.points.len() != STEP as usize {
            return self.fallback(trace, "next_commit_not_fully_predicted");
        }
        let last = forecast.points.last().expect("six points");
        self.expected = Some(Expected {
            frame: frame + STEP,
            motion: last.point.state,
            phase: last.phase,
            held,
        });
        self.ever_issued = true;
        trace["held"] = held.into();
        trace["reason"] = "observed_phase_and_full_next6_prefix".into();
        trace
    }
}
