//! Use the rise of a cancellable ground pound to let an incoming shot pass
//! underneath. Forecast the descent as well: otherwise it is easy to fall
//! onto the same projectile a few ticks later.
use super::{contact, flights, Assessment, Body, Candidate, Flight, Point, World};
use crate::junior::observation::{array, flag, wrap};
use crate::junior::{
    evaluation::{opponent, ordinary_state, potential_pickup_frame, pound_landing},
    types::GoalKind,
};

const PRESS_DOWN: i64 = 128;
const PRESS_UP: i64 = 64;
const CHECK: usize = 42;

#[derive(Default)]
pub(crate) struct State(Option<Dodge>);
#[derive(Clone, Copy)]
pub(crate) struct Dodge {
    start: i64,
    form: i64,
    pub x: f64,
    pub hit: usize,
    pub landing: usize,
}

impl State {
    pub(crate) fn control(
        &mut self,
        w: &World<'_>,
        base: &Candidate,
        old: &Assessment,
    ) -> Option<(i64, &'static str, Dodge)> {
        if let Some(saved) = self.0.take() {
            let dt = w.frame - saved.start;
            if saved.form == w.form
                && !flag(&w.me["dead"])
                && w.raw["damageStateRaw"] == 0
                && wrap(w.motion.x, saved.x).abs() < 1.
            {
                if (dt == 6 && w.previous == PRESS_DOWN)
                    || (dt == 12 && w.raw["behaviorFuncRaw"] == 0x0211_1f78)
                {
                    self.0 = Some(saved);
                    return Some((0, "rise", saved));
                }
                if dt == 18
                    && w.raw["behaviorFuncRaw"] == 0x0211_1f78
                    && w.raw["behaviorStepRaw"] == 2
                {
                    return Some((PRESS_UP, "cancel", saved));
                }
            }
        }
        let planned = choose(w, base, old)?;
        self.0 = Some(planned);
        Some((PRESS_DOWN, "stop", planned))
    }
}

fn trajectory(w: &World<'_>, body: Body) -> Option<Vec<Point>> {
    let mut path = { pound_landing::descent(w, body, CHECK, 16. ..=64.)? };
    let floor = path.last()?.state.depth;
    // Up on decision 4 releases the pound on update 24. Native descent then
    // slows by 1408/4096 per update until the regular fall speed is reached.
    let mut last = path[22].state;
    for p in &mut path[23..] {
        p.state.vy = (last.vy + 1408. / 4096.).min(-4.);
        p.state.depth = (last.depth - p.state.vy).min(floor);
        p.was_grounded = last.grounded;
        p.state.grounded = p.state.depth == floor;
        last = p.state;
    }
    let land = path.iter().position(|p| p.state.grounded)?;
    path.truncate(land + 1);
    Some(path)
}

fn clears(w: &World<'_>, body: Body, flight: &Flight, path: &[Point]) -> bool {
    if contact(w, flight, body, path, 1.).is_some() {
        return false;
    }
    // A truncated track is only acceptable once the ball has passed and
    // is moving away from the stationary landing column.
    let n = flight.track.points.len();
    if n >= path.len() {
        return true;
    }
    let Some(&(end, _)) = flight.track.points.last() else {
        return false;
    };
    let dx = wrap(end, flight.origin.0);
    n >= 6 && dx.abs() >= 3.5 && wrap(end, path[5].state.x) * dx.signum() > body.hw + 8.
}

fn next_release(w: &World<'_>) -> Option<Flight> {
    use crate::junior::evaluation::projectile_motion::{project, scheduled::scheduled_shot};
    let clock = &w.other_raw["fireThrowClock"];
    if clock["position"] != 16384 || clock["speed"] != 4096 {
        return None;
    }
    let (_, x, feet, vx) = scheduled_shot(w, 1)?;
    // The rendered hand node can lag for the second player. In 128
    // identifiable births in the captured windows the offsets
    // from the previous feet and the windup direction agree in Q12.
    let origin = (x, feet - 37361. / 4096.);
    let mut track = project::<true>(origin, (vx, -3.), CHECK - 1, &|key| {
        super::observed_tile(w, key)
    });
    track.points.insert(0, origin);
    Some(Flight {
        origin,
        track,
        chasing: false,
    })
}

// A walking Goomba can be separated from the landing by a row of bricks.
// Only rely on it when visible over the walker's entire reach and neither
// player is in a position to hit that ceiling during the stopped descent.
fn above_ceiling(w: &World<'_>, e: &serde_json::Value, body: Body, path: &[Point]) -> Option<bool> {
    use crate::junior::observation::terrain_cell;
    if e["goombaBehaviorFunctionRaw"] != 0x020e1538
        || !matches!(e["vel"]["x"].as_i64(), Some(-2048 | 2048))
        || e["vel"]["y"] != 0
        || e["npcCollidedGroupsRaw"] != 0
        || e["npcStompTriggerRaw"] != 0
        || e["entityUpdateStateRaw"] != 0
    {
        return Some(false);
    }
    let top = -e["pos"]["y"].as_f64()? / 4096.;
    let x = e["pos"]["x"].as_f64()? / 4096.;
    let reach = path.len() as f64 * 0.5 + 1.;
    let rival_x = w.other["pos"]["x"].as_f64()? / 4096.;
    // The ordinary horizontal model caps dash speed at 3 px per frame.
    // Do not rely on that cap for special forms or an already faster rival.
    if top.rem_euclid(16.) != 0.
        || !matches!(w.other_raw["currentPowerupRaw"].as_i64(), Some(0..=2))
        || flag(&w.other["visual"]["starInvincible"])
        || w.other["vel"]["x"].as_f64()?.abs() > 3. * 4096.
        || wrap(rival_x, x).abs() <= reach + 16. + path.len() as f64 * 3.
        || path
            .iter()
            .any(|p| p.state.depth - body.cy - body.hh <= top + 16.)
    {
        return Some(false);
    }
    let left = ((x - reach) / 16.).floor() as i64;
    let right = ((x + reach) / 16.).floor() as i64;
    Some((left..=right).all(|col| {
        let dx = wrap(col as f64 * 16. + 8., w.motion.x);
        let dy = top - w.motion.depth;
        terrain_cell(w.me, dx, dy + 1.) == Some(0x8011)
            && terrain_cell(w.me, dx, dy - 1.) == Some(0)
    }))
}

fn choose(w: &World<'_>, base: &Candidate, old: &Assessment) -> Option<Dodge> {
    if w.step != 6
        || w.input_delay != 2
        || w.motion.grounded
        || w.stars <= 0
        || (w.motion.vy > 0.)
        || !ordinary_state(w)
        || w.raw["controlStateRaw"] != 0
        || w.raw["damageCooldownRaw"] != 0
        || w.raw["behaviorFuncRaw"] != 0x0211_35b8
        || w.raw["physicsFlagRaw"] != 2
        || w.raw["requestedPowerupRaw"] != w.form
        || w.previous & PRESS_DOWN != 0
        || base.inputs.first()? & (128 | 1024) != 0
        || flag(&w.me["visual"]["starInvincible"])
    {
        return None;
    }
    let body = Body::player(w.me, w.form);
    if !body.known {
        return None;
    }
    let shots = flights(w)?;

    let hit = shots
        .iter()
        .filter_map(|f| contact(w, f, body, &old.points, 0.))
        .min()?;
    // Wait for a newer measurement for far shots. It takes 7 updates to
    // change velocity and we must have the next 6-frame input available.
    if !(7..=24).contains(&hit) {
        return None;
    }
    let path = trajectory(w, body)?;
    let stop = path[5].state;

    let shots = {
        let mut observed = shots;
        if observed.len() == 1 {
            observed.extend(next_release(w));
        }
        observed
    };
    if !shots.iter().all(|f| clears(w, body, f, &path)) {
        return None;
    }
    if matches!(
        base.goal.kind,
        GoalKind::DroppedStar | GoalKind::NaturalStar
    ) && potential_pickup_frame(w, &base.goal, &old.points).is_some_and(|t| t <= path.len())
        && potential_pickup_frame(w, &base.goal, &path).is_none()
    {
        return None;
    }
    let rival = opponent::forecast(w, path.len());
    if !flag(&w.other["dead"]) && flag(&w.other["found"]) {
        let x = w.other["pos"]["x"].as_f64()? / 4096.;
        // If only one projectile is visible, a second can arrive as we drop.
        // Reserve a full 26 ticks (up cancellation, then delayed steering)
        // plus muzzle and body offsets. Reassess on the next observation.
        let locked_through_landing = false;
        if shots.len() < 2
            && !locked_through_landing
            && wrap(x, stop.x).abs() <= 26. * 3.625 + 15. + body.hw + 3.
        {
            return None;
        }
        if wrap(x, stop.x).abs() < 40.
            || (rival.points.len() < 24 && wrap(x, stop.x).abs() < 96.)
            || rival.points.iter().zip(&path).any(|(a, b)| {
                wrap(a.x, b.state.x).abs() < 20. && (a.depth - b.state.depth).abs() < 36.
            })
        {
            return None;
        }
    }
    for e in array(&w.decision["observation"]["entities"]) {
        if e["state"] != 1
            || !matches!(e["category"].as_str(), Some("enemy_goomba" | "enemy_koopa"))
        {
            continue;
        }
        let gap = wrap(e["pos"]["x"].as_f64()? / 4096., stop.x).abs();
        let rate = (e["vel"]["x"].as_f64()? / 4096.).abs().max(0.5);
        if gap <= body.hw + 11. + rate * path.len() as f64 {
            // A moving enemy on a higher row may share our horizontal
            // column. Check *where it is at the same time*, including every
            // plausible pause or turn, through our return to the floor.
            let enemy = Body::npc(e);
            if e["category"] != "enemy_goomba" || !enemy.known {
                return None;
            }
            if above_ceiling(w, e, body, &path)? {
                continue;
            }
            let tracks = crate::junior::evaluation::goomba::branches(w, e, path.len())?;
            if tracks.is_empty()
                || tracks.iter().any(|track| {
                    track.len() != path.len()
                        || track.iter().zip(&path).any(|(&(x, y), p)| {
                            let (cx, cy) = body.center(p.state);
                            wrap(cx, x + enemy.cx).abs() <= body.hw + enemy.hw + 2.
                                && (cy - (y - enemy.cy)).abs() <= body.hh + enemy.hh + 2.
                        })
                })
            {
                return None;
            }
        }
    }
    Some(Dodge {
        start: w.frame,
        form: w.form,
        x: stop.x,
        landing: path.len(),
        hit,
    })
}
