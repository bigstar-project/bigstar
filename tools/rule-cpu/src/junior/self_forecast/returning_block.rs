//! Grassland bricks and used boxes return to their original cell after a bump.
use crate::junior::observation::array;
use crate::junior::types::World;
use serde_json::Value;

const PIXEL: i64 = 4096;
const TILE: i64 = 16 * PIXEL;

pub(super) struct Block {
    column: i64,
    row: i64,
    mask: i64,
    returns_in: usize,
}

impl Block {
    fn observed(entity: &Value) -> Option<Self> {
        if entity["objectId"] != 240 || entity["state"] != 1 || entity["vel"]["x"] != 0 {
            return None;
        }
        let mask = match entity["settings"].as_i64()? {
            0x108002f | 0x109002f => 0x8011,
            0x1080000 | 0x1090000 | 0x10d0000 | 0x1080002 | 0x1090002 | 0x10d0002 => 0x8009,
            _ => return None,
        };
        let fixed = |v: &Value| i32::try_from(v.as_i64()?).ok().map(i64::from);
        let x = fixed(&entity["pos"]["x"])?;
        let y = fixed(&entity["pos"]["y"])?;
        let delta = 8192 - fixed(&entity["vel"]["y"])?;
        if delta % 1152 != 0 || x.rem_euclid(TILE) != 8 * PIXEL {
            return None;
        }
        let age = delta / 1152;
        if !(1..=13).contains(&age) {
            return None;
        }
        // The sprite is anchored at the integer bottom of the original cell.
        // Use both its velocity and displacement to identify the return tick.
        let bottom = -y + 8192 * age - 576 * age * (age + 1);
        if bottom % TILE != 0 {
            return None;
        }
        Some(Self {
            column: x.div_euclid(TILE).rem_euclid(64),
            row: bottom / TILE - 1,
            mask,
            returns_in: (14 - age) as usize,
        })
    }
}

pub(super) fn observed(world: &World<'_>) -> Vec<Block> {
    array(&world.decision["observation"]["entities"])
        .iter()
        .filter_map(Block::observed)
        .filter(|block| world.navigator.mask((block.column, block.row)) == Some(0))
        .collect()
}

pub(super) fn restored(blocks: &[Block], frame: usize, x: f64, depth: f64) -> Option<i64> {
    blocks.iter().find_map(|b| {
        (frame >= b.returns_in
            && (depth / 16.).floor() as i64 == b.row
            && ((x / 16.).floor() as i64).rem_euclid(64) == b.column)
            .then_some(b.mask)
    })
}
