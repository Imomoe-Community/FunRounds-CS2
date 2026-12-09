// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::spatial_transfer;
use crate::{RUNTIME, capability::Probe, chicken_entities, game::LivePlayer, s2sdk};
use funrounds_core::{PlayerTask, WorldChicken};
use plugify::{Str, Vec3};

pub(super) fn capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_FindEntityByClassname, __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle, __s2sdk_SetEntSchema2,
        __s2sdk_GetEntSchema2, __s2sdk_TeleportEntity, __s2sdk_RemoveEntity, __s2sdk_GetEntityAbsOrigin);
    probe.include(spatial_transfer::probe());
    for field in ["m_bTakesDamage", "m_iHealth", "m_lifeState"] {
        probe.schema("CBaseEntity", field);
    }
    probe.record("leave_chicken", reasons)
}

#[derive(Default)]
pub(super) struct State {
    owned: Vec<i32>,
    retired: Vec<i32>,
    timed: Vec<(PlayerTask, i32, f32)>,
}

impl State {
    pub(super) fn retire(&mut self) {
        self.retired.append(&mut self.owned);
        self.retired.extend(self.timed.drain(..).map(|(_, handle, _)| handle));
    }

    pub(super) fn is_clean(&self) -> bool {
        self.owned.is_empty() && self.timed.is_empty() && self.retired.is_empty()
    }

    pub(super) fn take_retired(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.retired)
    }

    pub(super) fn expire(&mut self, now: f32) {
        for (_, handle, until) in self
            .timed
            .extract_if(.., |(_, handle, until)| !s2sdk::IsValidEntHandle(*handle) || now >= *until)
        {
            if now >= until {
                self.retired.push(handle);
            }
        }
    }
}

fn world_chickens() -> Vec<i32> {
    let name = Str::from_str("chicken");
    let mut handles = Vec::new();
    let mut last = -1;
    loop {
        last = s2sdk::FindEntityByClassname(last, &name);
        if !s2sdk::IsValidEntHandle(last) {
            break;
        }
        handles.push(last);
    }
    handles.sort_unstable();
    handles
}

impl State {
    fn has_budget(&self, owner: PlayerTask, config: WorldChicken, chickens: &[i32]) -> bool {
        let owned = self
            .timed
            .iter()
            .filter(|(task, handle, _)| {
                task.round == owner.round && task.player.same_connection(owner.player) && chickens.binary_search(handle).is_ok()
            })
            .count();
        owned < config.max_owned.get() as usize && chickens.len() < config.max_total_world.get() as usize
    }

    pub(super) fn placement(
        &self,
        owner: PlayerTask,
        anchor: LivePlayer,
        corpse_origin: Option<Vec3>,
        config: WorldChicken,
        phase: f32,
    ) -> Option<Vec3> {
        let chickens = world_chickens();
        if !self.has_budget(owner, config, &chickens) {
            return None;
        }
        spatial_transfer::chicken_ring(anchor, corpse_origin, config.placement, phase, &chickens)
    }
}

pub(super) fn spawn_near(
    owner: PlayerTask,
    anchor: LivePlayer,
    corpse_origin: Option<Vec3>,
    config: WorldChicken,
    phase: f32,
    current: impl Fn(&super::Runtime) -> bool,
) -> Result<i32, String> {
    let at = {
        let lock = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        lock.as_ref()
            .filter(|rt| current(rt))
            .and_then(|rt| rt.leave_chicken.placement(owner, anchor, corpse_origin, config, phase))
    }
    .ok_or("world chicken budget, participant or placement unavailable")?;
    let handle = chicken_entities::spawn(at)?;
    let mut lock = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    let mut chickens = world_chickens();
    chickens.retain(|&existing| existing != handle);
    if let Some(rt) = lock
        .as_mut()
        .filter(|rt| current(rt) && rt.leave_chicken.has_budget(owner, config, &chickens))
    {
        rt.leave_chicken.timed.push((owner, handle, s2sdk::GetGameTime() + config.ttl_seconds));
        if rt.diagnostics() {
            let at: [f32; 3] = at.into();
            crate::logging::emit!(Debug, "chicken", "world_chicken near={} handle={handle} origin={at:?}", anchor.slot);
        }
        Ok(handle)
    } else {
        drop(lock);
        chicken_entities::remove(handle);
        Err("world chicken participant or budget changed during spawn".into())
    }
}

pub(super) fn spawn(task: PlayerTask, player: LivePlayer, at: Vec3) {
    let eligible = |rt: &super::Runtime| rt.followup_life_current(task, player) && rt.controller.capabilities().leave_chicken;
    if !RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(eligible) {
        return;
    }
    let anchor: [f32; 3] = at.into();
    let slot = player.slot;
    if let Err(reason) = spatial_transfer::chicken_anchor(player, at, &world_chickens()) {
        crate::logging::emit!(Debug, "chicken", "leave_chicken slot={slot} skipped={reason} anchor={anchor:?}");
        return;
    }
    // Dispatch and teleport can emit synchronous callbacks. The rewind lock
    // must be free; retire a partial/stale birth rather than adopt it.
    let h = match chicken_entities::spawn(at) {
        Ok(h) => h,
        Err(error) => {
            crate::logging::emit!(Warn, "chicken", "leave_chicken slot={slot} failed={error} anchor={anchor:?}");
            return;
        }
    };
    let keep = RUNTIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
        .filter(|rt| eligible(rt))
        .is_some_and(|rt| {
            rt.leave_chicken.owned.push(h);
            true
        });
    if keep {
        let born: [f32; 3] = s2sdk::GetEntityAbsOrigin(h).into();
        crate::logging::emit!(Debug, "chicken", "leave_chicken slot={slot} born={h} anchor={anchor:?} origin={born:?}");
    } else {
        chicken_entities::remove(h);
        crate::logging::emit!(Debug, "chicken", "leave_chicken slot={slot} discarded=stale handle={h}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_drains_only_owned_handles_once() {
        let mut state = State {
            owned: vec![-5, 0x10001],
            retired: Vec::new(),
            timed: Vec::new(),
        };
        state.retire();
        state.retire();
        assert!(!state.is_clean());
        assert_eq!(state.take_retired(), [-5, 0x10001]);
        assert!(state.is_clean());
    }
}
