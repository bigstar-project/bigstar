use super::Goal;
use super::World;
use crate::junior::observation::{solid, wrap};

use serde_json::Value;

// The result is a place to approach on foot. A bounce, a player or a moving
// shell can change the race; no overlap or pickup credit is awarded here.
fn first_support(
    mut x: f64,
    mut feet: f64,
    vx: f64,
    mut down: f64,
    tile: impl Fn(f64, f64) -> Option<bool>,
) -> Option<(f64, f64)> {
    for _ in 0..96 {
        down = (down + 0.1875).min(4.0);
        let next_x = x + vx;
        let next_feet = feet + down;
        // A solid side in the direction of travel makes the outgoing path
        // ambiguous. Reconsider after the observed horizontal reversal.
        if tile(next_x + vx.signum() * 6.0, feet - 8.0)? {
            return None;
        }
        if down > 0.0 && tile(next_x, next_feet)? {
            if tile(next_x, feet)? {
                return None;
            }
            let surface = (next_feet / 16.0).floor() * 16.0;
            return Some((next_x, surface - 2.0));
        }
        x = next_x;
        feet = next_feet;
    }
    None
}

// Object 34 does not bounce off tiles during its initial rise (overlay 20,
// 02131DE0..02131E68). A brick crossed on that ascent can be the very
// platform on which the star subsequently lands.

// When a bounce makes the landing uncertain, a runner on an unobstructed
// floor can still advance underneath the star and reconsider in six frames.

fn shadow_on_floor(
    player_x: f64,
    floor: f64,
    star: &Goal,
    tile: impl Fn(f64, f64) -> Option<bool>,
) -> Option<(f64, f64)> {
    let height = floor - star.depth;
    let dx = wrap(star.x + 18.0 * star.vx, player_x);
    if !(16.0..=160.0).contains(&height) || dx.abs() > 152.0 {
        return None;
    }
    let target_x = player_x + dx;
    let steps = (dx.abs() / 4.0).ceil().max(1.0) as usize;
    for i in 0..=steps {
        let x = player_x + dx * i as f64 / steps as f64;
        if !tile(x, floor + 1.0)? || tile(x, floor - 8.0)? || tile(x, floor - 22.0)? {
            return None;
        }
    }
    // A separate elevated support can catch the star above our lane.
    let mut y = star.depth + 2.0;
    while y < floor {
        if tile(target_x, y)? {
            return None;
        }
        y += 8.0;
    }
    Some((target_x, floor - 2.0))
}

pub(super) fn approach(world: &World<'_>, entity: &Value, mut goal: Goal) -> Goal {
    if entity["category"].as_str() != Some("dropped_star_item")
        || entity["objectId"].as_i64() != Some(34)
        || entity["state"].as_i64() != Some(1)
        || goal.vx.abs() != 1.0
        || !(-9.0..=4.0).contains(&goal.vy)
        || (wrap(world.motion.x, goal.x).abs() < 24.0
            && (world.motion.depth - 14.0 - goal.depth).abs() < 30.0)
    {
        return goal;
    }

    let tile = |x: f64, y: f64| {
        let cell = (
            ((x / 16.0).floor() as i64).rem_euclid(64),
            (y / 16.0).floor() as i64,
        );
        world.navigator.mask(cell).map(|m| solid(Some(m)))
    };
    let target =
        first_support(goal.x, goal.depth, goal.vx, goal.vy, tile).map(|pos| ("drop-support", pos));

    let target = target.or_else(|| {
        if !world.motion.grounded {
            return None;
        }
        shadow_on_floor(world.motion.x, world.motion.depth, &goal, tile)
            .map(|pos| ("drop-shadow", pos))
    });
    if let Some((name, (x, depth))) = target {
        // Keep this separate from the live actor identity so an old prediction
        // cannot be mistaken for an observed collectible in the overlap model.
        goal.id = format!("{name}:{}", entity["actorGuid"]);
        goal.x = x;
        goal.depth = depth;
        goal.vx = 0.0;
        goal.vy = 0.0;
    }
    goal
}
