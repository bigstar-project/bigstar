//! Use the wall kick controller only for a confirmed slide in a deep shaft.
mod fsm;

use crate::junior::controller::PlannerRule;
use crate::junior::observation::{solid, terrain_cell};
use serde_json::{json, Value};
use std::time::Instant;

const VERSION: &str = "bowser_jr_wall_v1";

fn phase(d: &Value, player: usize) -> &'static str {
    let raw = &d["runtimePlayers"][player];
    let keys = ["behaviorFuncRaw", "actionFlagRaw", "behaviorStepRaw"];
    if raw["found"].as_i64() != Some(1) || keys.iter().any(|k| raw[k].as_i64().is_none()) {
        "unknown"
    } else if keys.map(|k| raw[k].as_i64().unwrap()) == [0x021133cc, 0x100004, 1] {
        "slide"
    } else {
        "known_other"
    }
}

pub(crate) fn observed_slide(d: &Value, player: usize) -> bool {
    phase(d, player) == "slide"
}

fn grass_stage(d: &Value) -> bool {
    let stage = &d["observation"]["stage"];
    stage["group"].as_i64() == Some(9)
        && stage["id"].as_i64() == Some(0)
        // Preserve Python's == 1 semantics for this one field.
        && (stage["vsMode"].as_i64() == Some(1) || stage["vsMode"] == true)
}

/// On Grassland the ordinary ground surface is at depth 272. Only take
/// control after descending to that level inside a narrow, open-bottom shaft.
/// Both banks must be present in the current terrain observation.
fn deep_grass_pit(me: &Value) -> bool {
    let Some(raw_y) = me["pos"]["y"].as_i64() else {
        return false;
    };
    let depth = -raw_y as f64 / 4096.0;
    if depth < 272.0 {
        return false;
    }
    let tile = |dx: f64, y: f64| terrain_cell(me, dx, y - depth).map(|m| solid(Some(m)));
    [280.0, 296.0, 312.0]
        .iter()
        .all(|&y| tile(0.0, y) == Some(false))
        && [-1.0, 1.0].iter().all(|&sign| {
            [16.0, 32.0, 48.0].iter().any(|&dx| {
                [280.0, 296.0]
                    .iter()
                    .all(|&y| tile(sign * dx, y) == Some(true))
            })
        })
}

pub struct ObservedWallRouter {
    player: usize,

    base: PlannerRule,
    wall: Option<fsm::Loop>,
    generation: Option<Value>,
    last_frame: Option<i64>,
    planner_frame: Option<i64>,
    backend: Option<&'static str>,
    armed: bool,
    entries: u64,
    skipped: u64,
    epoch: u64,
    active_start: Option<i64>,

    pub trace: Value,
}

impl ObservedWallRouter {
    pub fn new(player: usize, period: i64) -> Result<Self, String> {
        if player > 1 || period != 60 {
            return Err("Wall router requires player0/1 and period60".into());
        }
        Ok(Self {
            player,

            base: PlannerRule::new(player, period)?,
            wall: None,
            generation: None,
            last_frame: None,
            planner_frame: None,
            backend: None,
            armed: true,
            entries: 0,
            skipped: 0,
            epoch: 0,
            active_start: None,

            trace: json!({}),
        })
    }

    fn release(&mut self, observed: &str) {
        self.wall = None;
        self.active_start = None;
        self.armed = observed == "known_other";
    }

    pub fn reset(&mut self) {
        self.release("known_other");
        self.base.reset();
        self.trace = json!({});
        self.generation = None;
        self.last_frame = None;
        self.planner_frame = None;
        self.backend = None;
        self.entries = 0;
        self.skipped = 0;

        self.epoch += 1;
    }

    pub fn act(&mut self, d: &Value, frame: i64, previous: i64) -> i64 {
        let correction = super::starman::corrected(d);
        let d = correction.as_ref().unwrap_or(d);
        // Relative spacing controls the wall sequence. Becoming active after
        // loading or a missing actor need not fall on frame zero modulo six.
        let started = Instant::now();
        let generation = &d["time"]["generation"];
        if self
            .generation
            .as_ref()
            .is_some_and(|old| old != generation)
            || self.last_frame.is_some_and(|last| frame <= last)
        {
            self.reset();
        }
        self.generation = Some(generation.clone());
        let observed = phase(d, self.player);
        let mut event = Value::Null;
        let mut attempted = false;
        if self.wall.is_some() && self.last_frame.is_some_and(|last| frame != last + 6) {
            event = json!({"kind":"activation_end","reason":"decision_gap","start":self.active_start,"frame":frame});
            self.release(observed);
        }
        self.last_frame = Some(frame);
        if self.wall.is_none() && observed == "known_other" {
            self.armed = true;
        }
        if self.wall.is_some() && !grass_stage(d) {
            event = json!({"kind":"activation_end","reason":"stage_guard","start":self.active_start,"frame":frame});
            self.release(observed);
        }
        let entry = self.wall.is_none() && self.armed && observed == "slide" && grass_stage(d);

        let within_pit = entry.then(|| deep_grass_pit(&d["observation"]["players"][self.player]));
        if entry && within_pit != Some(false) {
            self.wall = Some(fsm::Loop::default());
            attempted = true;
        }
        let advice = if let Some(wall) = &mut self.wall {
            wall.act(d, self.player, frame, previous)
        } else {
            Value::Null
        };
        if !advice.is_null() {
            if attempted && advice["held"].as_i64().is_some() {
                self.active_start = Some(frame);
                self.entries += 1;
                event = json!({"kind":"activation_start","entry":self.entries,"frame":frame});
            } else if attempted {
                event = json!({"kind":"entry_rejected","reason":advice["reason"],"frame":frame});
                self.wall = None;
            }
            if self.active_start.is_some()
                && (advice["finished"] == true || advice["disabled"] == true)
            {
                event = json!({"kind":"activation_end","reason":advice["reason"],"start":self.active_start,"frame":frame});
                self.release(observed);
            }
        }
        let chosen = advice["held"].as_i64();
        let returning = chosen.is_none() && self.backend == Some("wall");
        let gap = self.planner_frame.map(|last| frame - last);
        let held = if let Some(held) = chosen {
            self.skipped += 1;
            self.trace = json!({"policy":VERSION,"target":"wall_recovery","target_kind":"wall_recovery",
                "decision_contract":"observed_wall_fsm_not_goal_candidate",
                "plan_id":format!("wall_{}",advice["action"].as_str().unwrap_or("prefix")),"held":held});
            held
        } else {
            let held = self.base.act(d, frame, previous);
            self.trace = self.base.trace.clone();
            self.planner_frame = Some(frame);
            held
        };
        self.trace["wallRouter"] = json!({"version":VERSION,"backend":if chosen.is_some(){"wall"}else{"v15"},
            "event":event,"advice":advice,"activation":self.entries,"activation_start":self.active_start,
            "armed":self.armed,"generation":generation,"epoch":self.epoch,
            "returning_to_planner":returning,"planner_frame_gap":if returning{gap}else{None},
            "skipped_planner_decisions":self.skipped,"actual_previous_submitted":previous,
            "planner_resume":"retained navigator; native frame gap invalidates active suffix",
            "skipped_map_observations_preserved":false,"shadow_act":false,
            "timing_source":"in-process router elapsed; no secondary process or IPC",
            "router_wall_nanos":started.elapsed().as_nanos() as u64});
        self.trace["held"] = held.into();
        self.trace["wallRouter"]["deep_pit_entry"] = json!(within_pit);
        self.trace["decisionFrame"] = frame.into();
        if chosen.is_none() {
            self.skipped = 0;
        }
        self.backend = Some(if chosen.is_some() { "wall" } else { "v15" });
        held
    }
}
