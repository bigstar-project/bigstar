use crate::junior::{
    navigation::GrassNavigator,
    physics::{Motion, Point},
};
use serde::Serialize;
use serde_json::Value;

/// An immutable observation shared by every candidate and its evaluator.
/// Inputs are DS bitmasks. Coordinates are world pixels, depth grows downward.
pub struct World<'a> {
    pub decision: &'a Value,
    pub player: usize,
    pub frame: i64,
    pub previous: i64,

    pub step: usize,
    pub horizon: usize,
    pub input_delay: usize,
    /// Previously submitted input still pending before a new command applies.
    pub pending_inputs: Vec<i64>,
    pub me: &'a Value,
    pub other: &'a Value,
    pub raw: &'a Value,
    pub other_raw: &'a Value,
    pub motion: Motion,
    pub form: i64,
    pub stars: i64,
    pub other_stars: i64,
    /// Controller-owned evidence, revalidated against this current observation.
    pub navigator: &'a GrassNavigator,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    NaturalStar,
    DroppedStar,
    Equipment,
    Box,
    Attack,
    Retreat,
    Patrol,
    Hold,
    Landing,
}

#[derive(Clone, Debug, Serialize)]

pub struct Goal {
    pub id: String,
    pub kind: GoalKind,
    pub x: f64,
    pub depth: f64,
    pub vx: f64,
    pub vy: f64,
    /// Hand-authored utility, subject to native validation; not a reward event.
    pub value: f64,
    pub waypoint: Option<(f64, f64)>,
    pub waypoint_jump: bool,
}

#[derive(Clone, Debug, Serialize)]

pub struct Candidate {
    pub id: String,
    pub goal: Goal,
    /// Future submitted input from now, excluding the already pending prefix.
    /// Hold the first value for the next decision step; then re-evaluate.
    pub inputs: Vec<i64>,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    /// Larger is better. Must remain finite even for a rejected candidate.
    pub score: f64,
    /// Ordinal opportunity used ONLY after exactly equal primary scores.
    /// This is neither a hit probability nor an additive combat reward.
    pub tactical_score: u8,
    pub immediate_danger: bool,
    pub forecast_reason: String,
    pub predicted_frames: usize,
    pub components: Value,
    #[serde(skip)]
    pub points: Vec<Point>,
}
