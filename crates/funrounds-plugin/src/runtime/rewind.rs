// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, recipes::Participant, spatial_transfer};
use crate::s2sdk;
use funrounds_core::{TemporalFrame, TemporalHistory, v2::RuleAction};
use std::collections::HashMap;

// At 64 Hz this covers the maximum lookback plus the sample preceding it.
const HISTORY_CAPACITY: usize = 1024;
const SAMPLE_SLACK_SECONDS: f64 = 0.25;

#[derive(Default)]
pub(super) struct State(HashMap<i32, (Participant, f64, TemporalHistory)>);

impl State {
    pub(super) fn forget(&mut self, slot: i32) {
        self.0.remove(&slot);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn is_clean(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn frame(&self, participant: Participant, now: f32, seconds_ago: f64) -> Option<TemporalFrame> {
        let (owner, _, history) = self.0.get(&participant.player.slot)?;
        (*owner == participant)
            .then(|| history.at_or_before(participant.task, f64::from(now), seconds_ago))
            .flatten()
    }
}

pub(super) fn capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = spatial_transfer::probe();
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe;
        __s2sdk_GetClientAbsOrigin, __s2sdk_GetClientAbsVelocity, __s2sdk_GetClientHealth, __s2sdk_SetClientHealth,
        __s2sdk_GetEntityMoveType, __s2sdk_GetGameTickCount, __s2sdk_GetGameTime, __s2sdk_TeleportEntity);
    probe.schema("CBaseEntity", "m_fFlags");
    probe.record("temporal_rewind", reasons)
}

impl Runtime {
    pub(super) fn refresh_rewind_capability(&mut self) {
        if self.faults.capabilities().temporal_rewind
            || self.faults.recovery == crate::fault::Recovery::Stopped
            || !self
                .controller
                .pending_config()
                .or(self.controller.config())
                .is_some_and(|config| config.active_modes().any(|mode| super::mode_demands(config, mode, "temporal_rewind")))
        {
            return;
        }
        if capability(&mut Vec::new()) && self.faults.enable_temporal_rewind() {
            self.capability_reasons.retain(|reason| !reason.starts_with("temporal_rewind:"));
            self.publish_capabilities();
        }
    }

    pub(super) fn record_rewind_history(&mut self, now: f32, tick: i32) {
        let now = f64::from(now);
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(participant) = Participant::resolve(self, slot).filter(|p| self.visual_effect_ready(p.task, p.player)) else {
                self.rewind.forget(slot);
                continue;
            };
            let max_seconds = self
                .player_state(participant.player)
                .into_iter()
                .flat_map(|state| &state.rules)
                .flat_map(|rule| rule.iter_actions())
                .filter_map(|action| match action {
                    RuleAction::TemporalRewind { seconds_ago, .. } => Some(*seconds_ago),
                    _ => None,
                })
                .fold(0.0_f64, f64::max);
            if max_seconds <= 0.0 {
                self.rewind.forget(slot);
                continue;
            }
            let new_history = || {
                (
                    participant,
                    max_seconds,
                    TemporalHistory::new(participant.task, max_seconds + SAMPLE_SLACK_SECONDS, HISTORY_CAPACITY).expect("validated v2 rewind bounds"),
                )
            };
            let track = self.rewind.0.entry(slot).or_insert_with(new_history);
            if track.0 != participant || track.1 < max_seconds {
                *track = new_history();
            }
            let _ = track.2.record(
                participant.task,
                TemporalFrame {
                    tick,
                    time: now,
                    origin: s2sdk::GetClientAbsOrigin(slot).into(),
                    velocity: s2sdk::GetClientAbsVelocity(slot).into(),
                    eye_angles: s2sdk::GetClientEyeAngles(slot).into(),
                    health: s2sdk::GetClientHealth(slot),
                },
            );
        }
    }
}
