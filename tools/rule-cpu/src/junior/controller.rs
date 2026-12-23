//! Bounded proposals share one evaluator, followed by one committed command.
use crate::junior::{
    candidates, evaluation, reserve,
    types::{Assessment, Candidate, World},
};
use crate::junior::{navigation::GrassNavigator, observation::*, physics::Motion};
use serde_json::{json, Value};

pub const POLICY_VERSION: &str = "stride22";

pub struct PlannerRule {
    carry: evaluation::carry_star::State,

    transit: crate::junior::bank_momentum::Transit,

    second_box: crate::junior::second_box::State,

    enemy_brake: evaluation::enemy_air_brake::State,

    dodge: evaluation::airborne_route::rise::State,

    fire_recoil: evaluation::fire_recoil::State,

    star_landing: Option<evaluation::star_landing::Landing>,

    under_blocks: evaluation::airborne_route::under_blocks::State,

    shaft_trip: crate::junior::shaft_star::round_trip::State,

    overhead_mini: evaluation::overhead_mini::State,

    retreat_cycle: crate::junior::retreat_cycle::State,

    two_jump: crate::junior::two_jump::State,

    waypoint_climb: crate::junior::waypoint_climb::State,

    stalled_star: crate::junior::stalled_star::State,

    near_star: crate::junior::near_star::State,

    gap_crossing: crate::junior::shot_over_gap::Crossing,

    spawn_shaft: crate::junior::spawn_shaft::State,

    spawn_exit: crate::junior::spawn_exit::State,

    block_flower: crate::junior::block_flower::State,
    player: usize,
    navigator: GrassNavigator,
    active: Option<(i64, Candidate)>,

    last_frame: i64,
    committed: u64,
    reserve: reserve::State,

    pub trace: Value,
}

impl PlannerRule {
    pub fn new(player: usize, period: i64) -> Result<Self, String> {
        if player > 1 || period <= 0 {
            return Err("Invalid player or period".into());
        }
        Ok(Self {
            carry: Default::default(),

            shaft_trip: Default::default(),

            overhead_mini: Default::default(),

            retreat_cycle: Default::default(),

            two_jump: Default::default(),

            waypoint_climb: Default::default(),

            stalled_star: Default::default(),

            near_star: Default::default(),

            transit: Default::default(),

            gap_crossing: Default::default(),

            spawn_shaft: Default::default(),

            spawn_exit: Default::default(),

            block_flower: Default::default(),

            player,

            fire_recoil: Default::default(),

            star_landing: None,

            under_blocks: Default::default(),

            enemy_brake: Default::default(),

            dodge: Default::default(),

            second_box: Default::default(),
            navigator: GrassNavigator::default(),

            active: None,

            last_frame: -1,
            committed: 0,
            reserve: reserve::State::default(),

            trace: json!({}),
        })
    }

    pub fn reset(&mut self) {
        {
            self.carry = Default::default();
        }

        {
            self.star_landing = None;
        }

        {
            self.fire_recoil = Default::default();
        }

        {
            self.under_blocks = Default::default();
        }

        {
            self.overhead_mini = Default::default();
        }

        {
            self.retreat_cycle = Default::default();
        }

        {
            self.two_jump = Default::default();
        }

        {
            self.waypoint_climb = Default::default();
        }

        {
            self.stalled_star = Default::default();
        }

        {
            self.near_star = Default::default();
        }

        {
            self.transit = Default::default();
        }

        {
            self.gap_crossing = Default::default();
        }

        {
            self.spawn_shaft = Default::default();
        }

        {
            self.spawn_exit = Default::default();
        }

        {
            self.block_flower = Default::default();
        }
        self.navigator = GrassNavigator::default();

        {
            self.second_box = Default::default();
        }

        {
            self.enemy_brake = Default::default();
        }

        {
            self.dodge = Default::default();
        }

        self.active = None;
        self.last_frame = -1;
        self.committed = 0;
        self.reserve = reserve::State::default();

        self.trace = json!({});
    }

    pub fn act(&mut self, d: &Value, frame: i64, previous: i64) -> i64 {
        if frame <= self.last_frame {
            self.reset();
        }

        if self.last_frame >= 0 && frame - self.last_frame != 6 {
            {
                self.block_flower = Default::default();
            }
            self.active = None;
        }
        self.last_frame = frame;
        let obs = &d["observation"];

        let me = &obs["players"][self.player];
        let other = &obs["players"][self.player ^ 1];
        let raw = &d["runtimePlayers"][self.player];
        let other_raw = &d["runtimePlayers"][self.player ^ 1];

        if flag(&me["found"]) && flag(&me["dead"]) {
            self.spawn_exit.observe_death(frame);
        }
        self.reserve.observe(me, raw);
        self.reserve.observe_mega(frame, me, raw);
        if obs["stage"]["group"].as_i64() != Some(9)
            || obs["stage"]["id"].as_i64() != Some(0)
            || !flag(&me["found"])
            || flag(&me["dead"])
        {
            self.active = None;
            self.trace = json!({"policy":POLICY_VERSION, "held":0, "target":"wait", "reason":"inactive_stage_or_player"});
            return 0;
        }
        // Both fresh local maps are integrated before ANY goal is considered.

        for p in array(&obs["players"]) {
            if flag(&p["found"]) {
                self.navigator.update(p);
            }
        }
        let Some(delay @ 0..=3) = d["time"]["inputDelay"].as_u64() else {
            self.active = None;
            self.trace = json!({"policy":POLICY_VERSION, "held":0, "target":"wait", "reason":"unsupported_input_delay"});
            return 0;
        };

        let grounded = match (
            raw["collisionFlagRaw"].as_i64(),
            raw["actionFlagRaw"].as_i64(),
        ) {
            (Some(c), Some(a)) => c & 0x8001 != 0 && a & 4 == 0,
            _ => flag(&me["contact"]["tileGround"]),
        };
        let motion = Motion {
            x: num(&me["pos"]["x"]) / 4096.0,
            depth: -num(&me["pos"]["y"]) / 4096.0,
            vx: num(&me["vel"]["x"]) / 4096.0,
            vy: num(&me["vel"]["y"]) / 4096.0,
            grounded,
            facing: int(&raw["facing"]),
            turn_remaining: 0,
            edge_remaining: 0,
        };

        let pending_inputs = vec![previous; delay as usize];

        let pending_inputs = if delay == 2 {
            crate::junior::input_step::tail(d, self.player, previous)
                .map(|keys| keys[1..].to_vec())
                .unwrap_or(pending_inputs)
        } else {
            pending_inputs
        };
        let world = World {
            decision: d,
            player: self.player,
            frame,
            previous,
            step: 6,
            horizon: 72,
            input_delay: delay as usize,
            pending_inputs,
            me,
            other,
            raw,
            other_raw,
            motion,
            form: int(&raw["currentPowerupRaw"]),
            stars: int(&me["battleStars"]),
            other_stars: int(&other["battleStars"]),
            navigator: &self.navigator,
        };

        self.carry.observe(&world);

        if let Some((held, phase)) = self.second_box.choose(&world) {
            self.active = None;
            self.committed += 1;
            let (target, plan) = self.second_box.trace_target();
            self.trace = json!({"policy": POLICY_VERSION, "target": target, "plan": plan,
                "phase": phase, "held": held, "committed_decisions": self.committed});
            return held;
        }

        let mut plans = candidates::generate(&world);

        if let Some((start, plan)) = &self.active {
            let elapsed = frame.saturating_sub(*start) as usize;
            let recheck_flower = plan.id.starts_with("place_own_award:");

            let timed_star = (plan.id.starts_with("running_relaunch:"))
                || plan.id.starts_with("drop_course:")
                || plan.id.starts_with("land_on_previous_waypoint:");
            if elapsed > 0 && elapsed < plan.inputs.len() && !recheck_flower && !timed_star {
                // Refresh moving goals and discard plans for vanished targets.
                if let Some(goal) = plans.iter().map(|p| &p.goal).find(|g| g.id == plan.goal.id) {
                    let mut continuation = plan.clone();
                    continuation.id = format!(
                        "continue:{}",
                        reserve::continuation_id(plan.id.trim_start_matches("continue:"))
                    );
                    continuation.goal = goal.clone();
                    continuation.inputs = plan.inputs[elapsed..].to_vec();
                    continuation.reason =
                        "remaining selected sequence, evaluated on fresh observation".into();
                    plans.push(continuation);
                }
            }
        }

        self.retreat_cycle
            .filter(&world, &mut plans, self.trace["target"].as_str());
        let (mut plans, mut assessments) = assess_plans(&world, plans);
        let Some(index) = select(&plans, &assessments) else {
            self.active = None;
            self.trace = json!({"policy":POLICY_VERSION, "held":0, "target":"wait", "reason":"no_finite_plan"});
            return 0;
        };

        let index =
            candidates::prefer_supported_drop(&world, &plans, &assessments, index).unwrap_or(index);

        let bank_route = self
            .transit
            .choose(&world, &plans[index], &assessments[index]);

        let index = if let Some((plan, score)) = bank_route {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let flower_choice = self
            .block_flower
            .choose(&world, &mut plans, &mut assessments, index);

        let index = flower_choice.unwrap_or(index);

        let attempt_descent = false;

        let attempt_descent = attempt_descent
            || crate::junior::shaft_star::clear_entry_window(&world, &plans, self.active.as_ref());

        let descent = attempt_descent
            .then(|| crate::junior::shaft_star::descent(&world, &plans))
            .flatten();

        let descent = self
            .shaft_trip
            .choose(&world, &plans, self.active.as_ref())
            .or(descent);

        let descent =
            crate::junior::shaft_star::approach_wall(&world, self.active.as_ref()).or(descent);

        let index = if let Some((plan, assessment)) = descent {
            plans.push(plan);
            assessments.push(assessment);
            plans.len() - 1
        } else {
            index
        };

        let mini_release = if reserve::mini::eligible(&self.reserve, &world) {
            reserve::append_at(&world, &mut plans, &mut assessments, index).ok()
        } else {
            None
        };

        let index = mini_release.unwrap_or(index);

        let upgrade_ready = self.reserve.reason(&world) == "eligible_stock_release_opportunity";

        let upgrade_ready = upgrade_ready || self.reserve.mega_exit_ready(&world);

        let upgrade_release = upgrade_ready
            .then(|| reserve::append_at(&world, &mut plans, &mut assessments, index).ok())
            .flatten();

        let index = upgrade_release.unwrap_or(index);

        let index = if let Some((plan, score)) =
            self.waypoint_climb
                .choose(&world, &plans, index, &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = self.active.as_ref().and_then(|last| {
            crate::junior::waypoint_climb::airborne_landing::follow(
                &world,
                &plans[index],
                &assessments[index],
                last,
            )
        }) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::grounded_star_finish(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = self.spawn_exit.choose(&world, &plans, index) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = self.spawn_shaft.choose(&world, &plans) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            self.near_star
                .choose(&world, &plans, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            self.two_jump
                .choose(&world, &plans, index, &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = crate::junior::running_relaunch::choose(
            &world,
            &plans[index],
            &assessments[index],
            &plans,
            self.active.as_ref(),
        ) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            crate::junior::aerial_stomp::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = evaluation::drop_course::choose(
            &world,
            &plans[index],
            &assessments[index],
            self.active.as_ref(),
        ) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::drop_course::alternate::choose(&world, &plans, &assessments, index)
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::drop_course::pair::choose(&world, &plans, &assessments, index)
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            self.overhead_mini
                .choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::rolling_mini::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::falling_blue_shell::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = self.active.as_ref().and_then(|previous| {
            evaluation::falling_blue_shell::resume(
                &world,
                &plans[index],
                &assessments[index],
                previous,
            )
        }) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            self.gap_crossing
                .choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::mega_carrier::choose(&world, &plans[index], &plans)
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::ground_mushroom::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            self.reserve
                .return_flower_elapsed(frame)
                .and_then(|elapsed| {
                    evaluation::return_flower::choose(
                        &world,
                        elapsed,
                        &plans[index],
                        &assessments[index],
                    )
                }) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if flag(&world.me["contact"]["tileGround"])
            || flag(&world.me["contact"]["colliderGround"])
        {
            evaluation::carrier_route(&world, &plans, &assessments, index).unwrap_or(index)
        } else {
            index
        };

        let index =
            if let Some(chosen) = self.fire_recoil.choose(&world, &plans, &assessments, index) {
                chosen
            } else {
                index
            };

        let index = if let Some((plan, score)) =
            evaluation::airborne_route::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let remaining_landing = self
            .star_landing
            .as_ref()
            .and_then(|landing| landing.next(&world, &assessments[index]));

        let index = if let Some((plan, score)) = remaining_landing.or_else(|| {
            let selected =
                evaluation::star_landing::choose(&world, &plans[index], &assessments[index]);

            {
                self.star_landing = selected
                    .as_ref()
                    .and_then(|(p, a)| evaluation::star_landing::Landing::new(&world, p, a));
            }
            selected
        }) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) = evaluation::change_bank::choose(
            &world,
            &plans[index],
            &assessments[index],
            self.active.as_ref(),
        ) {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            crate::junior::upper_post::choose_for_score(&world, &plans[index], self.active.as_ref())
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        if let Some((held, phase, dodge)) =
            self.dodge
                .control(&world, &plans[index], &assessments[index])
        {
            self.active = None;
            self.committed += 1;
            self.trace = json!({"policy": POLICY_VERSION, "plan":"rise_over_incoming_shot",
                "target":"landing", "phase":phase, "held":held, "stopped_x":dodge.x,
                "landing_in_at_start":dodge.landing, "expected_hit_in_at_start":dodge.hit,
                "ordinary_plan":plans[index].id, "committed_decisions":self.committed});
            return held;
        }

        if let Some((held, phase, landing)) = self
            .enemy_brake
            .control(&world, &assessments[index].components["risk"])
        {
            self.active = None;
            self.committed += 1;
            self.trace = json!({"policy": POLICY_VERSION, "plan": landing.plan,
                "target": "landing", "phase": phase, "held": held, "landing_x": landing.x,
                "ordinary_plan": plans[index].id, "committed_decisions": self.committed});
            return held;
        }

        if plans[index].inputs[0] & 1024 == 0 {
            if let Some(hit) = evaluation::fire_recoil::pound::intercept(&world) {
                self.active = None;
                self.committed += 1;
                self.trace = json!({"policy":POLICY_VERSION,"plan":"pound_during_fire_recoil",
                    "target":"attack","held":128,"contact_in":hit,
                    "ordinary_plan":plans[index].id,"committed_decisions":self.committed});
                return 128;
            }

            if let Some(setup) =
                evaluation::fire_recoil::pound::line_up(&world, plans[index].inputs[0])
            {
                self.active = None;
                self.committed += 1;
                self.trace = json!({"policy":POLICY_VERSION,"plan":"line_up_for_recoil_pound",
                    "target":"attack","held":setup.held,"contact_in":setup.at,"lead":setup.lead,
                    "ordinary_plan":plans[index].id,"committed_decisions":self.committed});
                return setup.held;
            }
        }

        if plans[index].inputs[0] & 1024 == 0 {
            if let Some(hit) = evaluation::strike_rival_footing::intercept(&world) {
                self.active = None;
                self.committed += 1;
                self.trace = json!({"policy":POLICY_VERSION,"plan":"strike_rival_footing",
                    "target":"attack","held":hit.held,"contact_in":hit.at,"brick":hit.tile,
                    "ordinary_plan":plans[index].id,"committed_decisions":self.committed});
                return hit.held;
            }
        }

        let award = {
            let flight = evaluation::coin_special::landing::choose(
                &world,
                &plans[index],
                &assessments[index],
            );

            let flight = flight.or_else(|| {
                let available = evaluation::coin_special::placement::choose(
                    &world,
                    &plans[index],
                    &assessments[index],
                    self.active.as_ref(),
                );

                let available = available.filter(|(fast, score)| {
                    evaluation::coin_special::placement::challenge::warranted(
                        &world,
                        fast,
                        score,
                        self.active.as_ref(),
                    )
                });

                available.filter(|(fast, score)| {
                    !evaluation::coin_special::placement::defer::can_wait(
                        &world,
                        &plans[index],
                        &assessments[index],
                        fast,
                        score,
                    )
                })
            });
            flight.or_else(|| {
                evaluation::coin_special::catch(&world, &plans[index], &assessments[index])
            })
        };

        let index = if let Some((plan, score)) = award {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let index = if let Some((plan, score)) =
            evaluation::contest_bonus::choose(&world, &plans[index], &assessments[index])
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        let vault = evaluation::mega_escape::vault::choose(
            &world,
            &plans[index],
            &assessments[index],
            self.active.as_ref(),
        );

        let escape = vault.or_else(|| {
            evaluation::mega_escape::choose(&world, &plans[index], &assessments[index])
        });

        let index = if let Some((plan, score)) = escape {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        if let Some(run) = evaluation::mega_carrier::pursuit::command(&world, &plans) {
            self.active = None;
            self.committed += 1;
            self.trace = json!({"policy": POLICY_VERSION, "held":run.held,
                "target":run.target, "plan":run.id, "aim_x":run.x,
                "stop_x":run.stop_x, "ordinary_plan":plans[index].id,
                "committed_decisions":self.committed});
            return run.held;
        }

        let index = if let Some((plan, score)) =
            self.stalled_star
                .choose(&world, &plans, index, self.active.as_ref())
        {
            plans.push(plan);
            assessments.push(score);
            plans.len() - 1
        } else {
            index
        };

        if let Some(contact) = evaluation::walker_overlap::rescue(&world, plans[index].inputs[0]) {
            self.active = None;
            self.committed += 1;
            self.trace = json!({"policy": POLICY_VERSION, "plan":"step_on_walker",
                "target":"landing", "held":contact.held, "guid":contact.guid,
                "contact_in":contact.at, "overlap":contact.overlap,
                "ordinary_plan":plans[index].id, "committed_decisions":self.committed});
            return contact.held;
        }

        if let Some(check) = evaluation::incoming_burst::check(&world, plans[index].inputs[0])
            .filter(|check| check.jump)
        {
            let held = plans[index].inputs[0] | 2;
            self.active = None;
            self.committed += 1;
            self.trace = json!({"policy": POLICY_VERSION, "plan":"jump_before_burst",
                "target":"landing", "held":held, "burst":check,
                "ordinary_plan":plans[index].id, "committed_decisions":self.committed});
            return held;
        }

        let (index, planned_edge) = {
            let allow = true;

            let pick = None;

            let pick = pick.or_else(|| {
                if !allow
                    || plans.iter().any(|p| {
                        matches!(
                            p.goal.kind,
                            crate::junior::types::GoalKind::DroppedStar
                                | crate::junior::types::GoalKind::NaturalStar
                        )
                    })
                {
                    return None;
                }
                let (p, s) = self
                    .carry
                    .choose(&world, &plans[index], &assessments[index])?;
                let edge = crate::junior::input_step::command_edge(&p.inputs[..world.step]).ok()?;
                Some((p, s, edge))
            });

            let pick = pick.or_else(|| {
                if !allow {
                    return None;
                }
                let (p, s) =
                    self.under_blocks
                        .choose(&world, &plans[index], &assessments[index])?;
                let edge = crate::junior::input_step::command_edge(&p.inputs[..world.step]).ok()?;
                Some((p, s, edge))
            });

            let pick = pick.or_else(|| {
                if !allow {
                    return None;
                }
                let (p, s) = evaluation::approach_screen::choose(
                    &world,
                    &plans,
                    &assessments[index],
                    index,
                )?;
                let edge = crate::junior::input_step::command_edge(&p.inputs[..world.step]).ok()?;
                Some((p, s, edge))
            });

            if let Some((plan, score, edge)) = pick {
                plans.push(plan);
                assessments.push(score);
                (plans.len() - 1, edge)
            } else {
                (index, None)
            }
        };
        let chosen = plans[index].clone();

        let held = chosen.inputs[0];
        let assessment = &assessments[index];

        let mut order: Vec<usize> = (0..plans.len())
            .filter(|&i| assessments[i].score.is_finite())
            .collect();
        order.sort_by(|&a, &b| compare(&plans[b], &assessments[b], &plans[a], &assessments[a]));
        let top: Vec<_> = order.into_iter().take(6).map(|i| json!({
            "id":plans[i].id,"goal":plans[i].goal.id,"score":assessments[i].score,
            "tactical_score":assessments[i].tactical_score,
            "danger":assessments[i].immediate_danger,"held":plans[i].inputs[0],
            "forecast":assessments[i].forecast_reason,"components":assessments[i].components,
        })).collect();
        self.committed += 1;
        let release_proposed = mini_release.is_some() || upgrade_release.is_some();
        let reserve_selected = self.reserve.commit_if_sent(frame, release_proposed, held);
        self.trace = json!({
            "policy":POLICY_VERSION, "held":held, "target":chosen.goal.kind,
            "grounded":motion.grounded, "goal":chosen.goal, "plan":chosen.id,
            "score":assessment.score,"tactical_score":assessment.tactical_score,"components":assessment.components,
            "immediate_danger":assessment.immediate_danger,
            "forecast":assessment.forecast_reason,"predicted_frames":assessment.predicted_frames,
            "candidate_count":plans.len(),"top":top,"committed_decisions":self.committed,
            "selected_reason":chosen.reason,"selected_length":chosen.inputs.len(),
            "selected_prefix":chosen.inputs.iter().take(world.step).collect::<Vec<_>>(),
            "predicted_end":assessment.points.last().map(|p|p.state),
        });

        if let Some(edge) = planned_edge {
            self.trace["step_edge"] = json!(edge);
        }

        // A later hazard response may have replaced the entire climb.
        // Never replay a reserved edge from a discarded candidate.

        if mini_release.is_some() && reserve_selected {
            self.trace["mini_stock_release"] = json!(true);
        }

        if upgrade_release.is_some() && reserve_selected {
            self.trace["stock_upgrade_from_form"] = json!(world.form);
        }

        // Nothing after this commit may override the selected input.
        // These maneuvers keep their own progress and check every new
        // observation. A generic continuation would outlive a cancelled jump.
        let monitored = (chosen.id == "release_jump_under_mini")
            || (chosen.id.starts_with("jump_rolling_mini:"))
            || (chosen.id.starts_with("steer_rolling_mini:"))
            || (chosen.id.starts_with("two_jump_"));
        let monitored = monitored
            || (chosen.id.ends_with(":brake_for_star_platform"))
            || (chosen.id.starts_with("climb_star_waypoint:"));

        let monitored = monitored || chosen.id == evaluation::mega_escape::PLAN;

        let monitored = monitored || chosen.id.starts_with("pass_under_shots:");

        let monitored = monitored || chosen.id == evaluation::carry_star::PLAN;

        self.active = (!monitored).then_some((frame, chosen));
        held
    }
}

/// The exact production filter, common evaluation and bounded extra pass.
/// The caller supplies fresh proposals and, if available, its refreshed suffix.
pub(crate) fn assess_plans(
    world: &World<'_>,
    mut plans: Vec<Candidate>,
) -> (Vec<Candidate>, Vec<Assessment>) {
    plans.retain(|p| {
        p.inputs.len() >= world.step
            && p.inputs.iter().take(world.step).all(|v| *v == p.inputs[0])
            && p.inputs
                .iter()
                .all(|v| *v >= 0 && *v & !4095 == 0 && *v & 48 != 48 && *v & 192 != 192)
    });
    let board = evaluation::prepare_board(world);
    let mut score = evaluation::decision_scorer(world, board.as_ref());
    let mut assessments: Vec<_> = plans.iter().map(&mut score).collect();
    // A second bounded proposal pass composes RUN re-presses with already
    // evaluated motion. Originals and the active suffix remain candidates.
    // These variants receive the same evaluator, with no input override.
    let pulse_plans = { candidates::pulse_variants(world, &plans, &assessments) };
    for plan in pulse_plans {
        assessments.push(score(&plan));
        plans.push(plan);
    }

    (plans, assessments)
}

pub(crate) fn compare(
    a: &Candidate,
    ea: &Assessment,
    b: &Candidate,
    eb: &Assessment,
) -> std::cmp::Ordering {
    (!ea.immediate_danger)
        .cmp(&!eb.immediate_danger)
        .then(ea.score.total_cmp(&eb.score))
        // No epsilon: approximate equality is not transitive and can make a
        // tournament's winner depend on proposal enumeration order.
        .then(ea.tactical_score.cmp(&eb.tactical_score))
        // Only a machine-checked derivative of the old winner can receive
        // this opportunity; it cannot override danger, main score or shooting.
        .then(reserve::opportunity(ea).cmp(&reserve::opportunity(eb)))
        // A speculative RUN release must not win just because its ID sorts
        // first when no additional shooting opportunity was established.
        .then((!candidates::is_pulse_variant(a)).cmp(&!candidates::is_pulse_variant(b)))
        // A deterministic tie break independent of generation order.
        .then(b.id.cmp(&a.id))
}

pub(crate) fn select(plans: &[Candidate], assessments: &[Assessment]) -> Option<usize> {
    (0..plans.len())
        .filter(|&i| assessments[i].score.is_finite())
        .max_by(|&a, &b| compare(&plans[a], &assessments[a], &plans[b], &assessments[b]))
}
