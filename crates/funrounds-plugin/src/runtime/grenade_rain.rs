// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, Runtime, grenade_factory};
use crate::fault::Fault;
use crate::{game::LivePlayer, imomoe_native_base, s2sdk};
use funrounds_core::{GrenadeKind, GrenadeRainAttribution, GrenadeRainSettings, GrenadeSet, PlayerTask, RoundGeneration};
use plugify::Vec3;
use rand::seq::{IteratorRandom, SliceRandom};

#[derive(Default)]
pub(crate) struct Rain {
    due: Option<(RoundGeneration, f64)>,
}

impl Rain {
    fn ready(&mut self, round: RoundGeneration, now: f64, interval: f32) -> bool {
        if !now.is_finite() {
            return false;
        }
        let ready = self.due.is_some_and(|(current, due)| current == round && now >= due);
        if ready || self.due.is_none_or(|(current, _)| current != round) {
            self.due = Some((round, now + f64::from(interval)));
        }
        ready
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Action {
    pub(super) task: PlayerTask,
    player: LivePlayer,
    pub(super) kind: GrenadeKind,
    settings: GrenadeRainSettings,
}

pub(crate) fn capability(damage: bool, reasons: &mut Vec<String>) -> (GrenadeSet, GrenadeSet) {
    let mut factory = crate::capability::Probe::default();
    crate::capability::imports!(factory; __s2sdk_GetGameTime, __s2sdk_GetClientEyePosition);
    factory.require(
        unsafe {
            imomoe_native_base::__imomoe_native_base_HasPlayerMovementHullSupport.is_some_and(|probe| probe())
                && std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull)
                    .read()
                    .is_some()
        },
        "native overhead hull trace",
    );
    let mut rain_caps = GrenadeSet::default();
    let mut self_damage_caps = GrenadeSet::default();
    if !factory.record("grenade_rain", reasons) {
        return (rain_caps, self_damage_caps);
    }
    for kind in GrenadeSet::ALL.iter() {
        let mut probe = crate::capability::Probe::default();
        probe.require(
            grenade_factory::available(kind, false),
            format!("native grenade factory:{}", kind.item_id()),
        );
        if probe.record("grenade_rain", reasons) {
            rain_caps.insert(kind);
        }
    }

    let mut force = crate::capability::Probe::default();
    force.require(damage, "hook:entity_damage");
    let (bypass, clear) = unsafe {
        (
            imomoe_native_base::__imomoe_native_base_ShouldBypassSelfDamageForRain,
            imomoe_native_base::__imomoe_native_base_ClearMolotovRainTracking,
        )
    };
    force.require(bypass.is_some() && clear.is_some(), "native rain inferno lineage");
    if force.record("grenade_rain_self_damage", reasons) {
        for kind in rain_caps.intersection(GrenadeSet::FIRE).iter() {
            let mut probe = crate::capability::Probe::default();
            probe.require(
                grenade_factory::available(kind, true),
                format!("native rain inferno lineage:{}", kind.item_id()),
            );
            if probe.record("grenade_rain_self_damage", reasons) {
                self_damage_caps.insert(kind);
            }
        }
    }
    (rain_caps, self_damage_caps)
}

pub(crate) fn bypass_self_damage(inflictor: i32, victim: i32) -> bool {
    unsafe { imomoe_native_base::__imomoe_native_base_ShouldBypassSelfDamageForRain.is_some_and(|probe| probe(inflictor, victim)) }
}

impl Runtime {
    pub(super) fn clear_grenade_rain(&mut self) {
        if self.grenade_rain.due.take().is_some()
            && let Some(clear) = unsafe { imomoe_native_base::__imomoe_native_base_ClearMolotovRainTracking }
        {
            unsafe { clear() };
        }
    }

    pub(super) fn update_grenade_rain(&mut self, now: f64) {
        if !self.classic_enabled() || !super::active_combat_phase(self.controller.phase()) {
            return;
        }
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.grenade_rain) else {
            return;
        };
        if !self.grenade_rain.ready(self.controller.generation(), now, settings.interval_seconds) {
            return;
        }
        let mut eligible = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|player| matches!(s2sdk::GetClientTeam(player.slot) as i32, 2 | 3))
            .filter_map(|player| self.combat_task(player).map(|task| (player, task)))
            .collect::<Vec<_>>();
        eligible.shuffle(&mut self.rng);
        for (player, task) in eligible.into_iter().take(usize::from(settings.targets)) {
            let kind = settings
                .grenades
                .iter()
                .choose(&mut self.rng)
                .expect("configured grenade rain is nonempty");
            self.engine_actions.push(EngineAction::GrenadeRain(Action {
                task,
                player,
                kind,
                settings,
            }));
        }
    }

    pub(super) fn grenade_rain_action_valid(&self, action: Action) -> bool {
        self.classic_enabled()
            && super::active_combat_phase(self.controller.phase())
            && self.controller.current_mode().and_then(|mode| mode.world.grenade_rain) == Some(action.settings)
            && self.combat_task(action.player) == Some(action.task)
            && LivePlayer::resolve(action.player.slot) == Some(action.player)
            && matches!(s2sdk::GetClientTeam(action.player.slot) as i32, 2 | 3)
    }
}

fn overhead_position(player: LivePlayer) -> Option<Vec3> {
    let start = s2sdk::GetClientEyePosition(player.slot);
    let end = Vec3 { z: start.z + 192.0, ..start };
    let mins = Vec3 { x: -8.0, y: -8.0, z: -8.0 };
    let maxs = Vec3 { x: 8.0, y: 8.0, z: 8.0 };
    let mut position = Vec3::default();
    let mut fraction = 0.0;
    let mut hit = false;
    let mut entity = -1;
    let mut start_solid = false;
    let mut normal = Vec3::default();
    (imomoe_native_base::TracePlayerMovementHull(
        player.pawn_handle,
        &start,
        &end,
        &mins,
        &maxs,
        &mut position,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut start_solid,
        &mut normal,
    ) && !hit
        && !start_solid
        && fraction == 1.0)
        .then_some(end)
}

pub(crate) fn execute(action: Action, current: impl Fn() -> bool) -> Result<(), Fault> {
    let Some(position) = overhead_position(action.player) else {
        if crate::logging::debug_enabled() {
            crate::logging::emit!(
                Debug,
                "grenade",
                "grenade rain skipped task={:?}: overhead hull blocked or unavailable",
                action.task
            );
        }
        return Ok(());
    };
    let thrower = match action.settings.attribution {
        GrenadeRainAttribution::World => -1,
        GrenadeRainAttribution::Target => action.player.pawn_handle,
    };
    if !current() {
        return Ok(());
    }
    let velocity = Vec3 {
        z: -action.settings.fall_speed,
        ..Vec3::default()
    };
    let handle = grenade_factory::create(
        action.kind,
        &position,
        &velocity,
        thrower,
        action.settings.fire_grenades().contains(action.kind) && action.settings.forces_own_inferno_damage(),
    );
    if handle == -1 {
        return Err(Fault::operation_for_slot(
            "grenade_rain.spawn",
            action.player.slot,
            format!("native {} factory did not return a live projectile", action.kind.item_id()),
        ));
    }
    if crate::logging::debug_enabled() {
        crate::logging::emit!(
            Debug,
            "grenade",
            "grenade rain task={:?} kind={} projectile={handle} thrower={thrower} position={position:?} velocity={:?}",
            action.task,
            action.kind.item_id(),
            s2sdk::GetEntityAbsVelocity(handle)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Rain;
    use funrounds_core::v2::{Capabilities, RoundController};

    #[test]
    fn a_new_round_waits_one_interval_and_late_updates_do_not_spawn_a_backlog() {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        let mut rain = Rain::default();
        let round = controller.generation();
        assert!(!rain.ready(round, 20.0, 4.0));
        assert!(!rain.ready(round, 23.99, 4.0));
        assert!(rain.ready(round, 24.0, 4.0));
        assert!(rain.ready(round, 40.0, 4.0));
        assert!(!rain.ready(round, 40.0, 4.0));
        controller.reset();
        let next_round = controller.generation();
        assert!(!rain.ready(next_round, 44.0, 4.0));
        assert!(rain.ready(next_round, 48.0, 4.0));
    }
}
