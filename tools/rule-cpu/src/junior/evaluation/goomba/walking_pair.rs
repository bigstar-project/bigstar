use super::super::{
    geometry::{swept, Body},
    initial_point,
};
use super::branches_for_groups;
use crate::junior::types::World;
use crate::junior::{observation::*, physics::Point};
use serde_json::Value;

/// In native replays a walking Goomba kept its speed as a walking Koopa turned.
/// This is one plausible continuation during their overlap, in addition to the
/// existing uncertainty cost. Do not extrapolate a shell, a fall or a stomp.
pub(in crate::junior::evaluation) fn side_contact(
    w: &World<'_>,
    goomba: &Value,
    points: &[Point],
    body: Body,
    enemy: Body,
) -> Option<usize> {
    if goomba["category"] != "enemy_goomba"
        || goomba["npcCollidedGroupsRaw"] != 16
        || goomba["goombaBehaviorFunctionRaw"] != 0x020e1538
        || !matches!(goomba["vel"]["x"].as_i64(), Some(-2048 | 2048))
        || goomba["vel"]["y"] != 0
        || goomba["npcPlayerContactXRaw"] != 0
        || goomba["npcPlayerContactYRaw"] != 0
        || goomba["pos"]["x"].as_i64().is_none()
        || goomba["pos"]["y"].as_i64().is_none()
        || !body.known
        || !enemy.known
        || w.raw["damageCooldownRaw"] != 0
        || !matches!(w.form, 0..=2)
    {
        return None;
    }
    let paired = array(&w.decision["observation"]["entities"])
        .iter()
        .any(|other| {
            if other["objectId"] != 94
                || other["category"] != "enemy_koopa"
                || other["koopaShellModeRaw"] != 0
                || !matches!(
                    other["koopaBehaviorFunctionRaw"].as_i64(),
                    Some(0x020dfc58 | 0x020df644)
                )
                || other["npcContactFound"] != 1
                || other["pos"]["x"].as_i64().is_none()
                || other["pos"]["y"].as_i64().is_none()
                || other["npcCollidedGroupsRaw"] != 16
                || other["entityUpdateStateRaw"] != 0
                || other["entityUpdateStateFound"] != 1
                || other["npcStompTriggerRaw"] != 0
                || other["npcPlayerContactXRaw"] != 0
                || other["npcPlayerContactYRaw"] != 0
                || other["vel"]["y"] != 0
                || !matches!(other["vel"]["x"].as_i64(), Some(-2048 | 0 | 2048))
            {
                return false;
            }
            let (dx, dy) = delta(&other["pos"], &goomba["pos"]);
            dx.abs() <= 24. && dy.abs() <= 1.
        });
    if !paired {
        return None;
    }
    let count = points.len().min(24);
    let tracks = branches_for_groups(w, goomba, count, 16)?;
    let mut player = initial_point(w.motion).state;
    let mut npc = (
        num(&goomba["pos"]["x"]) / 4096. + enemy.cx,
        -num(&goomba["pos"]["y"]) / 4096. - enemy.cy,
    );
    for (i, (point, &(x, depth))) in points.iter().zip(tracks.first()?).enumerate() {
        let next = (x + enemy.cx, depth - enemy.cy);
        let centers = [body.center(player), body.center(point.state)];
        if swept(
            centers,
            [npc, next],
            (body.hw + enemy.hw + 1., body.hh + enemy.hh + 1.),
        ) {
            let from_above = !point.state.grounded
                && point.state.depth > player.depth
                && centers[0].1 + body.hh <= npc.1 - enemy.hh + 1.;
            return (!from_above).then_some(i + 1);
        }
        player = point.state;
        npc = next;
    }
    None
}
