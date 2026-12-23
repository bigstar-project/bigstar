use crate::junior::navigation::Waypoint;
use crate::junior::types::{Goal, World};

pub(crate) fn route(
    w: &World<'_>,
    goal: &Goal,
    origin: (f64, f64),
    target: (f64, f64),
    under: bool,
) -> Option<Waypoint> {
    route_from(w, goal, origin, target, under, false)
}

pub(crate) fn remaining_route(
    w: &World<'_>,
    goal: &Goal,
    origin: (f64, f64),
    target: (f64, f64),
    under: bool,
) -> Option<Waypoint> {
    let consistent = false;

    route_from(w, goal, origin, target, under, consistent)
}

fn route_from(
    w: &World<'_>,
    goal: &Goal,
    origin: (f64, f64),
    target: (f64, f64),
    under: bool,
    comparing_endpoints: bool,
) -> Option<Waypoint> {
    // Within one decision each endpoint can use the same human-observed final
    // jumps. Crossing the approach radius must not erase a reachable shortcut.

    if goal.kind == crate::junior::types::GoalKind::NaturalStar
        && matches!(w.form, 0..=2)
        && goal.vx == 0.
        && goal.vy == 0.
        && !under
        && (comparing_endpoints || crate::junior::observation::wrap(goal.x, origin.0).abs() >= 144.)
    {
        let entries = takeoffs(goal.x, goal.depth);
        if !entries.is_empty() {
            return w
                .navigator
                .route_with_takeoffs(origin, target, under, entries);
        }
    }

    w.navigator
        .route(origin.0, origin.1, target.0, target.1, under)
}

pub(crate) fn takeoffs(x: f64, depth: f64) -> &'static [(i64, i64, u16)] {
    type Entry = (i64, i64, u16);
    #[derive(serde::Deserialize)]
    struct Site {
        star: [i64; 2],
        takeoffs: Vec<Entry>,
    }
    static SITES: std::sync::OnceLock<Vec<Site>> = std::sync::OnceLock::new();
    let sites = SITES.get_or_init(|| {
        serde_json::from_str(include_str!("star_takeoffs.json"))
            .expect("embedded grass final jumps")
    });
    let x = x.rem_euclid(1024.);
    sites
        .iter()
        .find(|s| (x - s.star[0] as f64).abs() < 0.01 && (depth - s.star[1] as f64).abs() < 0.01)
        .map_or(&[], |s| &s.takeoffs)
}
