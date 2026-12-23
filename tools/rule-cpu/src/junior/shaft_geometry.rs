//! Measured geometry of the grass stage shafts.
use crate::junior::{navigation::GrassNavigator, observation::solid};

pub(crate) fn banks(nav: &GrassNavigator, x: f64) -> Option<(f64, f64)> {
    let tile = (x / 16.).floor() as i64;
    for left in [tile - 1, tile] {
        // The standard grass shafts are two open columns flanked by solid
        // ground below floor height. Unknown tiles cannot confirm a route.
        if (17..=19).all(|y| {
            (-1..=2).all(|i| {
                nav.mask(((left + i).rem_euclid(64), y))
                    .is_some_and(|m| solid(Some(m)) == (i == -1 || i == 2))
            })
        }) {
            return Some((left as f64 * 16., (left + 2) as f64 * 16.));
        }
    }
    None
}
