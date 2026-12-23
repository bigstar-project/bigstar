use crate::junior::types::{Goal, GoalKind, World};
use crate::junior::{actors, observation::*};
use serde_json::Value;

pub(super) const NATURAL_STAR_RECT: &str = "verified_us_natural_star_rom_rect_link_unobserved";
pub(super) const STANDARD_ITEM_RECT: &str =
    "verified_us_standard_item31_rom_rect_phase_scoped_link_unobserved";

pub(crate) fn grounded_star_finish(
    w: &World<'_>,
    original: &crate::junior::types::Candidate,
    old: &crate::junior::types::Assessment,
) -> Option<(
    crate::junior::types::Candidate,
    crate::junior::types::Assessment,
)> {
    let goal = &original.goal;
    let held = *original.inputs.first()?;
    let dx = wrap(goal.x, w.motion.x);
    if goal.kind != GoalKind::NaturalStar
        || goal.vx != 0.
        || goal.vy != 0.
        || !w.motion.grounded
        || !flag(&w.me["contact"]["tileGround"])
        || !(1. ..=32.).contains(&(goal.depth - w.motion.depth))
        || dx.abs() > 48.
        || held & 3 == 0
        || held & !(3 | 48 | 2048) != 0
        || w.previous & 3 != 0
        || w.pending_inputs.iter().any(|k| k & 3 != 0)
        || held & 48 != buttons(dx.signum() as i64)
        || !(super::ordinary_state(w) || crate::junior::self_forecast::walking_shell_climb(w))
        || !flag(&w.other["found"])
        || (!flag(&w.other["dead"]) && delta(&w.other["pos"], &w.me["pos"]).0.abs() < 96.)
        || crate::junior::candidates::nearby_opposing_shot(w)
    {
        return None;
    }
    let body = super::geometry::Body::player(w.me, w.form);
    let pickup = shape(w, goal);
    if !body.known || pickup.source != NATURAL_STAR_RECT {
        return None;
    }
    let inside = |p: &crate::junior::physics::Point| {
        let (x, y) = body.center(p.state);
        wrap(x, goal.x + pickup.cx).abs() < body.hw + pickup.hw
            && (y - goal.depth + pickup.cy).abs() < body.hh + pickup.hh
    };
    let contact = |path: &[crate::junior::physics::Point]| {
        path.windows(2)
            .take(w.input_delay + 3 * w.step)
            .position(|pair| inside(&pair[0]) && inside(&pair[1]))
    };
    let mut walking = original.clone();
    walking.inputs = vec![held & !3; w.step];
    walking.id = format!("grounded_star_finish:{}", goal.id);
    let mut score = super::evaluate(w, &walking);
    let at = contact(&score.points)?;
    let handoff = (at + 2).max(w.input_delay + w.step);
    if contact(&old.points).is_some_and(|other| other <= at + w.step)
        || score.immediate_danger
        || score.points.len() < handoff
        || !score.points[..handoff]
            .iter()
            .all(|p| p.state.grounded && p.state.depth == w.motion.depth)
        || super::risk_until_handoff(w, &score.points, handoff)
            > super::risk_until_handoff(w, &old.points, handoff)
    {
        return None;
    }
    walking.reason = "Continue along the supported surface into the lower natural star".into();
    score.components["grounded_pickup_frames"] = serde_json::json!([at + 1, at + 2]);
    Some((walking, score))
}

#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub cx: f64,
    pub cy: f64,
    pub hw: f64,
    pub hh: f64,
    pub source: &'static str,
}

fn standard_item(world: &World<'_>, g: &Goal) -> Option<Shape> {
    let wanted = g.id.strip_prefix("entity:")?;
    let mut matches = array(&world.decision["observation"]["entities"])
        .iter()
        .filter(|e| match e["actorGuid"].as_u64() {
            Some(guid) => wanted.parse::<u64>() == Ok(guid),
            None => e["actorGuid"].as_str() == Some(wanted),
        });
    let e = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let settings = u32::try_from(e["settings"].as_i64()?).ok()?;
    let kind = e["itemKindRaw"].as_i64()?;
    let x = e["pos"]["x"].as_i64()? as f64 / 4096.0;
    let depth = -e["pos"]["y"].as_i64()? as f64 / 4096.0;
    let vx = e["vel"]["x"].as_i64()?;
    let vy = e["vel"]["y"].as_i64()?;
    if e["objectId"].as_i64() != Some(31)
        || !matches!(e["state"].as_i64(), Some(1..=3))
        || !matches!(kind, 0 | 1)
        || !matches!(settings & 31, 0 | 9)
        || (settings >> 28) & 7 != 0
        || !g.x.is_finite()
        || !g.depth.is_finite()
        || wrap(x, g.x).abs() > 0.001
        || (depth - g.depth).abs() > 0.001
        || !known_standard_phase(world, e, kind, vx, vy)
    {
        return None;
    }
    // US object31 profile -> onCreate 0x020d141c -> config 0x02121564.
    // Special settings 5/25 replace the rectangle; spawn mode 3 has different
    // link timing. The falling model excludes the animated-scale display phase.
    // Shape is not link/pickup evidence: track still gates emerging registration
    // and leaves currently rolling/static items as unsupported current anchors.
    Some(Shape {
        cx: 0.0,
        cy: 8.0,
        hw: 7.0,
        hh: 8.0,
        source: STANDARD_ITEM_RECT,
    })
}

fn known_standard_phase(world: &World<'_>, e: &Value, kind: i64, vx: i64, vy: i64) -> bool {
    let occupied = |x, y| world.navigator.occupied(x, y);
    match (
        e["itemBehaviorFunctionRaw"].as_i64(),
        e["itemBehaviorStepRaw"].as_i64(),
        kind,
    ) {
        // Zero frames queries the existing model's input contract only. The
        // actual forecast (including registration timing) stays in goals::track.
        (Some(0x020d438c), Some(0), 0) => actors::emerging(e, &occupied, 0).is_some(),
        (Some(0x020d3e88), Some(1), 1) => actors::falling_flower(e, &occupied, 0).is_some(),
        (Some(0x020d3a30), Some(1), 0) => {
            e["itemRollingSuppressedRaw"].as_i64() == Some(0)
                && matches!(
                    (e["itemDirectionRaw"].as_i64(), vx),
                    (Some(0), 4096) | (Some(1), -4096)
                )
                && (-16384..=0).contains(&vy)
        }
        (Some(0x020d3cbc), Some(1), 1) => vx == 0 && vy == 0,
        _ => false,
    }
}

pub(super) fn shape(world: &World<'_>, g: &Goal) -> Shape {
    let point = Shape {
        cx: 0.0,
        cy: 0.0,
        hw: 0.0,
        hh: 0.0,
        source: "point_proxy_only",
    };
    let observation = &world.decision["observation"];
    if g.kind == GoalKind::Equipment
        && observation["stage"]["group"].as_i64() == Some(9)
        && observation["stage"]["id"].as_i64() == Some(0)
        && observation["stage"]["vsMode"].as_i64() == Some(1)
    {
        return standard_item(world, g).unwrap_or(point);
    }
    let target = &observation["targets"]["bigStarActor"];
    if g.kind != GoalKind::NaturalStar
        || !flag(&target["found"])
        || observation["stage"]["group"].as_i64() != Some(9)
        || observation["stage"]["id"].as_i64() != Some(0)
        || observation["stage"]["vsMode"].as_i64() != Some(1)
        || wrap(num(&target["pos"]["x"]) / 4096.0, g.x).abs() > 0.001
        || (-num(&target["pos"]["y"]) / 4096.0 - g.depth).abs() > 0.001
    {
        return point;
    }
    let matches = array(&observation["entities"])
        .iter()
        .filter(|e| {
            text(&e["category"])=="big_star_actor" && e["objectId"].as_i64()==Some(34)
            && e["settings"].as_i64()==Some(1)
            // Reader packs state byte and destroy byte into u16; 257 is not
            // active state 1. Scale and collider link status are not observed.
            && matches!(e["state"].as_i64(),Some(1..=3))
            && e["pos"]["x"]==target["pos"]["x"] && e["pos"]["y"]==target["pos"]["y"]
            && e["vel"]["x"].as_i64()==Some(0) && e["vel"]["y"].as_i64()==Some(0)
        })
        .count();
    if matches != 1 {
        return point;
    }
    // Verified US execution ROM: overlay20 object34 onCreate -> AcConfig
    // 0x02132f18 -> ActiveCollider::init copies FxRect to active+0x14..0x20.
    // Rectangle cx=0, cy=+13 (up), half-width=12, half-height=15 pixels.
    // See natural-star-rom-geometry.json. This is geometric potential only:
    // collider link occurs after expansion and is NOT visible in this schema.
    Shape {
        cx: 0.0,
        cy: 13.0,
        hw: 12.0,
        hh: 15.0,
        source: NATURAL_STAR_RECT,
    }
}
