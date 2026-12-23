//! Older manual-play builds derived star power from the reserve slot.
//! Keep their raw captures intact. Only repair conflicting observations on
//! input to the planner. Current observers already supply the canonical bit.
use serde_json::Value;

pub(super) fn corrected(d: &Value) -> Option<Value> {
    let mut copy = None;
    for seat in 0..2 {
        let raw = &d["runtimePlayers"][seat];
        let visual = &d["observation"]["players"][seat]["visual"];
        let Some(physics) = raw["physicsFlagRaw"].as_u64() else {
            continue;
        };
        // US overlay 11, enable/disableStarmanState. See PlayerHasStarmanState
        // and the separate damage protection flags in NsmbAiObservation.cpp.
        let active = physics & 0x20 != 0;
        if visual["starInvincible"].as_u64() != Some(u64::from(!active)) {
            continue;
        }
        let fixed =
            &mut copy.get_or_insert_with(|| d.clone())["observation"]["players"][seat]["visual"];
        fixed["starInvincible"] = u64::from(active).into();
        let protection = [
            "damageCooldownRaw",
            "damageGuardFlagRaw",
            "damageGuardTimerRaw",
        ]
        .map(|field| raw[field].as_u64());
        if active
            || physics & 0x8000_0000 != 0
            || protection.iter().any(|v| v.is_some_and(|n| n != 0))
        {
            fixed["invincible"] = 1.into();
        } else if protection.iter().all(Option::is_some) {
            fixed["invincible"] = 0.into();
        }
    }
    copy
}
