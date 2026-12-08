// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::Runtime;
use crate::{RUNTIME, capability::Probe, game::LivePlayer};
use funrounds_core::PlayerTask;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Participant {
    pub(super) player: LivePlayer,
    pub(super) task: PlayerTask,
}

impl Participant {
    pub(super) fn capture(runtime: &Runtime, player: LivePlayer) -> Option<Self> {
        let task = runtime.combat_task(player)?;
        player.pawn_controller()?;
        Some(Self { player, task })
    }

    pub(super) fn resolve(runtime: &Runtime, slot: i32) -> Option<Self> {
        Self::capture(runtime, LivePlayer::resolve(slot)?)
    }

    pub(super) fn current(self, runtime: &Runtime) -> bool {
        runtime.followup_life_current(self.task, self.player)
    }
}

pub(super) fn inspect_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = super::chrono::stasis::inspect_probe();
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe; __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname);
    probe.record("rule_inspect", reasons)
}

pub(super) fn transfer_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = super::spatial_transfer::behind_probe();
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe; __s2sdk_GetClientAbsVelocity, __s2sdk_GetEntityMoveType);
    probe.schema("CBaseEntity", "m_fFlags");
    probe.schema("CCSPlayerPawn", "m_bIsDefusing");
    probe.record("spatial_transfer", reasons)
}

pub(super) fn movement_hold_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::game::bot_takeover_probe();
    crate::capability::imports!(probe; __s2sdk_GetEntityMoveType, __s2sdk_SetEntityMoveType, __s2sdk_GetEntSchema2);
    probe.schema("CBaseEntity", "m_fFlags");
    probe.record("target_movement_hold", reasons)
}

pub(super) fn view_turn_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_GetClientEyeAngles);
    probe.require(
        unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SnapPlayerViewAngles).read() }.is_some(),
        "native:SnapPlayerViewAngles",
    );
    probe.record("view_turn", reasons)
}

pub(crate) fn runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
    RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut().map(f)
}
