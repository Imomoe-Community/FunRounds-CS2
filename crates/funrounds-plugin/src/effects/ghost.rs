// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    effects::transmit::{TransmitLease, TransmitPair},
    fault::{Fault, Mechanism},
    game::LivePlayer,
    identification::{ghost_opponents, teammates_are_enemies},
    imomoe_native_base, s2sdk,
};
use funrounds_core::{GhostFrame, GhostHopInput, GhostPose, GhostState, PlayerIdentity, RoundGeneration, v2};
use plugify::{Arr, Str, Vec3};
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};
use v2::GhostSettings;
#[cfg(test)]
use v2::GhostTeamFilter;

#[cfg(test)]
const IN_ATTACK: u64 = 1 << 0;
const IN_DUCK: u64 = 1 << 2;
const IN_FORWARD: u64 = 1 << 3;
const IN_BACK: u64 = 1 << 4;
#[cfg(test)]
const IN_USE: u64 = 1 << 5;
const IN_MOVELEFT: u64 = 1 << 9;
const IN_MOVERIGHT: u64 = 1 << 10;
#[cfg(test)]
const IN_ATTACK2: u64 = 1 << 11;
const IN_RELOAD: u64 = 1 << 13;
const IN_SPEED: u64 = 1 << 16;
const FL_ONGROUND: i32 = 1 << 0;
const FL_DUCKING: i32 = 1 << 1;
const WEAPON_CLASS: &str = "CBasePlayerWeapon";
const CCS_WEAPON_CLASS: &str = "CCSWeaponBase";
const WEAPON_IN_RELOAD: &str = "m_bInReload";
pub(crate) fn visibility_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_GetClientButtons, __s2sdk_GetClientFlags, __s2sdk_GetClientAbsVelocity,
        __s2sdk_GetClientActiveWeapon, __s2sdk_IsValidEntHandle, __s2sdk_GetEntityOwner,
        __s2sdk_GetClientWeapons, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2,
        __s2sdk_GetClientTeam, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetMaxClients,
        __s2sdk_GetHiddenTransmitEntities, __s2sdk_HideTransmitEntity, __s2sdk_ShowTransmitEntity,
        __s2sdk_FindConVar, __s2sdk_GetConVarValue,
        __s2sdk_PlayerSlotToEntHandle,
        __s2sdk_GetClientSteamID64, __s2sdk_IsFakeClient,
        __s2sdk_GetClientPawn, __s2sdk_GetClientHealth, __s2sdk_GetEntityClassname, __s2sdk_GetEntSchemaEnt2,
    );
    probe.require(
        unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetSchemaOffset).read().is_some() },
        "import:GetSchemaOffset",
    );
    probe.require(
        reload_schema_class().is_some(),
        "schema:CBasePlayerWeapon.m_bInReload|CCSWeaponBase.m_bInReload",
    );
    probe.include(crate::identification::opponent_probe());
    let has_support = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasGhostVisibilitySupport).read() };
    let set_targets = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetGhostVisibilityTargets).read() };
    probe.require(has_support.is_some(), "import:HasGhostVisibilitySupport");
    probe.require(set_targets.is_some(), "import:SetGhostVisibilityTargets");
    if let (Some(has_support), Some(_)) = (has_support, set_targets) {
        probe.require(unsafe { has_support() }, "signature:CCSBot::IsVisiblePlayer");
    }
    let radar_support = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasGhostRadarSupport).read() };
    probe.require(radar_support.is_some(), "import:HasGhostRadarSupport");
    probe.require(
        unsafe {
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetGhostRadarTargets)
                .read()
                .is_some()
        },
        "import:SetGhostRadarTargets",
    );
    if let Some(radar_support) = radar_support {
        probe.require(unsafe { radar_support() }, "native:GhostRadarMessageAndSpottedState");
    }
    probe.include(passive_sound_message_probe());
    probe.include(passive_noise_probe());
    probe
}

fn passive_sound_message_probe() -> Probe {
    let mut probe = Probe::default();
    let support = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasGhostPassiveSoundMessageSupport).read() };
    probe.require(support.is_some(), "import:HasGhostPassiveSoundMessageSupport");
    if let Some(support) = support {
        probe.require(unsafe { support() }, "native:GhostPassiveSoundMessages");
    }
    probe
}

fn passive_noise_probe() -> Probe {
    let mut probe = Probe::default();
    let support = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasGhostPassiveNoiseSupport).read() };
    probe.require(support.is_some(), "import:HasGhostPassiveNoiseSupport");
    if let Some(support) = support {
        probe.require(unsafe { support() }, "native:GhostPassiveNoise");
    }
    probe
}

#[derive(Clone, Copy)]
pub(crate) struct GhostBreathSource {
    pub identity: PlayerIdentity,
    pub round: RoundGeneration,
    pub player: LivePlayer,
    pub settings: GhostSettings,
}

#[derive(Clone, Copy)]
struct BreathState {
    identity: PlayerIdentity,
    round: RoundGeneration,
    player: LivePlayer,
    next_emit_at: f32,
    playing: bool,
}

impl BreathState {
    fn matches(self, source: GhostBreathSource) -> bool {
        self.identity == source.identity && self.round == source.round && self.player == source.player
    }
}

#[derive(Default)]
pub(crate) struct GhostRuntime {
    published_targets: BTreeMap<i32, i32>,
    transmit_targets: BTreeMap<i32, i32>,
    target_update_pending: bool,
    empty_target_clear_pending: bool,
    transmit: TransmitLease,
    breaths: HashMap<i32, BreathState>,
    radar_targets: BTreeMap<i32, (i32, u64)>,
    radar_update_pending: bool,
}

impl GhostRuntime {
    pub(crate) fn publish_targets(&mut self, desired: &[(i32, i32, bool)]) -> Result<(), Fault> {
        // The provider's ghost target list also suppresses native passive noise.
        self.publish_target_map(normalize_targets(
            desired.iter().filter_map(|&(slot, pawn, suppress)| suppress.then_some((slot, pawn))),
        ))?;
        self.transmit_targets = normalize_targets(desired.iter().map(|&(slot, pawn, _)| (slot, pawn)));
        self.sync_transmit_targets()
    }

    fn publish_target_map(&mut self, desired: BTreeMap<i32, i32>) -> Result<(), Fault> {
        if self.empty_target_clear_pending {
            if let Err(error) = publish_native_targets(&[]) {
                self.target_update_pending = true;
                return Err(Fault::mechanism(Mechanism::GhostVisibility, error));
            }
            self.published_targets.clear();
            self.target_update_pending = false;
            self.empty_target_clear_pending = false;
        }
        if desired == self.published_targets && !self.target_update_pending {
            return Ok(());
        }
        let handles = desired.values().copied().filter(|handle| *handle != -1).collect::<Vec<_>>();
        if let Err(error) = publish_native_targets(&handles) {
            self.target_update_pending = true;
            return Err(Fault::mechanism(Mechanism::GhostVisibility, error));
        }
        self.published_targets = desired;
        self.target_update_pending = false;
        Ok(())
    }

    pub(crate) fn discard_map_state(&mut self) {
        // A full entity handle can be reused on the next map. Never restore or stop
        // resources through old-map handles; drop their ownership and clear the
        // native exact-handle snapshot instead.
        let had_native_targets = !self.published_targets.is_empty() || self.target_update_pending || self.empty_target_clear_pending;
        self.breaths.clear();
        let had_radar = !self.radar_targets.is_empty() || self.radar_update_pending;
        self.radar_targets.clear();
        self.radar_update_pending = had_radar;
        if had_radar {
            let _ = self.publish_radar_map(BTreeMap::new());
        }
        self.transmit = TransmitLease::default();
        self.transmit_targets.clear();
        self.published_targets.clear();
        self.target_update_pending = false;
        if !had_native_targets {
            self.empty_target_clear_pending = false;
            return;
        }
        self.empty_target_clear_pending = true;
        if publish_native_targets(&[]).is_ok() {
            self.empty_target_clear_pending = false;
        } else {
            self.target_update_pending = true;
        }
    }

    // Radar uses every active Ghost source, not the alpha-zero BOT/transmit list.
    pub(crate) fn sync_radar(&mut self, sources: &[GhostBreathSource], hidden_pawns: &[(i32, i32)]) -> Result<(), Fault> {
        if sources.is_empty() && hidden_pawns.is_empty() && self.radar_targets.is_empty() && !self.radar_update_pending {
            return Ok(());
        }
        let ghosts = sources
            .iter()
            .filter_map(|source| {
                let player = source.player;
                (source.settings.hide_on_radar
                    && ghost_source_matches(source)
                    && LivePlayer::resolve(player.slot) == Some(player)
                    && source.settings.team_filter.matches_team(s2sdk::GetClientTeam(player.slot) as i32))
                .then_some((player.slot, player.pawn_handle))
            })
            .collect::<Vec<_>>();
        let players = (0..s2sdk::GetMaxClients())
            .filter(|&slot| s2sdk::IsClientInGame(slot))
            .map(|slot| (slot, s2sdk::GetClientTeam(slot) as i32, LivePlayer::resolve(slot).is_some()))
            .collect::<Vec<_>>();
        let mut desired = desired_radar_targets(&ghosts, &players, teammates_are_enemies()?)
            .map_err(|error| Fault::mechanism(Mechanism::GhostVisibility, error))?;
        for &(slot, handle) in hidden_pawns {
            if handle != -1 {
                desired.insert(slot, (handle, u64::MAX));
            }
        }
        self.publish_radar_map(desired)
    }

    fn publish_radar_map(&mut self, desired: BTreeMap<i32, (i32, u64)>) -> Result<(), Fault> {
        if desired.is_empty() && self.radar_targets.is_empty() && !self.radar_update_pending {
            return Ok(());
        }
        self.radar_update_pending = true;
        let Some(publish) = (unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetGhostRadarTargets).read() }) else {
            return Err(Fault::mechanism(
                Mechanism::GhostVisibility,
                "native Ghost radar publisher is unavailable",
            ));
        };
        let handles = Arr::from(desired.values().map(|&(handle, _)| handle).collect::<Vec<_>>());
        let masks = Arr::from(desired.values().map(|&(_, mask)| mask).collect::<Vec<_>>());
        if !unsafe { publish(&handles, &masks) } {
            return Err(Fault::mechanism(
                Mechanism::GhostVisibility,
                "native Ghost radar publication/restore failed",
            ));
        }
        // Publish unchanged selections too: native refreshes current connection fingerprints.
        self.radar_targets = desired;
        self.radar_update_pending = false;
        Ok(())
    }

    pub(crate) fn sync_breaths(&mut self, sources: &[GhostBreathSource], now: f32) -> Result<(), Fault> {
        if !now.is_finite() {
            return Err(Fault::mechanism(
                Mechanism::GhostBreath,
                "game time is not finite during ghost breath update",
            ));
        }
        let desired = sources
            .iter()
            .copied()
            .filter(|source| source.settings.breath_interval > 0.0 && source.player.pawn_handle != -1)
            .map(|source| (source.player.slot, source))
            .collect::<HashMap<_, _>>();
        let stale = self
            .breaths
            .iter()
            .filter_map(|(slot, breath)| desired.get(slot).is_none_or(|source| !breath.matches(*source)).then_some(*slot))
            .collect::<Vec<_>>();
        for slot in stale {
            self.stop_breath(slot);
        }

        for source in desired.values().copied() {
            let slot = source.player.slot;
            self.breaths.entry(slot).or_insert(BreathState {
                identity: source.identity,
                round: source.round,
                player: source.player,
                next_emit_at: now,
                playing: false,
            });
            let breath = self.breaths.get_mut(&slot).expect("ghost breath source was inserted");
            if now >= breath.next_emit_at {
                stop_clip(breath);
                breath.playing = crate::sounds::tactical(crate::sounds::GHOST_BREATH, source.player.pawn_handle, source.settings.breath_distance);
                breath.next_emit_at = now + source.settings.breath_interval;
            }
        }
        Ok(())
    }

    pub(crate) fn remove_player(&mut self, slot: i32) -> Result<(), Fault> {
        self.stop_breath(slot);
        self.transmit_targets.remove(&slot);
        let mut failure = None;
        if self.published_targets.contains_key(&slot) || self.target_update_pending || self.empty_target_clear_pending {
            let mut targets = self.published_targets.clone();
            targets.remove(&slot);
            if let Err(error) = self.publish_target_map(targets)
                && failure.is_none()
            {
                failure = Some(error);
            }
        }
        if !self.radar_targets.is_empty() || self.radar_update_pending {
            let mut desired = self.radar_targets.clone();
            desired.remove(&slot);
            if (0..64).contains(&slot) {
                for (_, mask) in desired.values_mut() {
                    *mask &= !(1_u64 << slot);
                }
                desired.retain(|_, (_, mask)| *mask != 0);
            }
            if let Err(error) = self.publish_radar_map(desired)
                && failure.is_none()
            {
                failure = Some(error);
            }
        }
        if let Err(error) = self.sync_transmit_targets()
            && failure.is_none()
        {
            failure = Some(error);
        }
        failure.map_or(Ok(()), Err)
    }

    pub(crate) fn clear(&mut self) -> Result<(), Fault> {
        self.transmit_targets.clear();
        let mut failure = None;
        for (_, mut breath) in self.breaths.drain() {
            stop_clip(&mut breath);
        }
        if let Err(error) = self.publish_target_map(BTreeMap::new())
            && failure.is_none()
        {
            failure = Some(error);
        }
        if let Err(error) = self.publish_radar_map(BTreeMap::new())
            && failure.is_none()
        {
            failure = Some(error);
        }
        if let Err(error) = self.transmit.clear().map_err(|error| Fault::mechanism(Mechanism::GhostVisibility, error))
            && failure.is_none()
        {
            failure = Some(error);
        }
        failure.map_or(Ok(()), Err)
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.published_targets.is_empty()
            && self.transmit_targets.is_empty()
            && !self.target_update_pending
            && !self.empty_target_clear_pending
            && self.transmit.is_empty()
            && self.breaths.is_empty()
            && self.radar_targets.is_empty()
            && !self.radar_update_pending
    }

    fn sync_transmit_targets(&mut self) -> Result<(), Fault> {
        if self.transmit_targets.is_empty() {
            return self.sync_transmit(std::iter::empty());
        }
        let max_clients = s2sdk::GetMaxClients();
        let players = (0..max_clients)
            .filter(|&slot| s2sdk::IsClientInGame(slot))
            .map(|slot| (slot, s2sdk::GetClientTeam(slot) as i32, LivePlayer::resolve(slot).is_some()))
            .collect::<Vec<_>>();
        // The pawn's transmit hide does not cover separately networked world attachments.
        let mut targets = Vec::new();
        for (&slot, &handle) in &self.transmit_targets {
            targets.push((slot, handle));
            let Some(player) = LivePlayer::resolve(slot).filter(|player| player.pawn_handle == handle) else {
                continue;
            };
            targets.extend(super::render::carried_renderables(player).into_iter().map(|entity| (slot, entity)));
        }
        let desired = desired_enemy_transmit_pairs(&targets, &players, teammates_are_enemies()?);
        self.sync_transmit(desired)
    }

    fn sync_transmit(&mut self, desired: impl IntoIterator<Item = TransmitPair>) -> Result<(), Fault> {
        self.transmit
            .sync(desired)
            .map_err(|error| Fault::mechanism(Mechanism::GhostVisibility, error))
    }

    fn stop_breath(&mut self, slot: i32) {
        if let Some(mut breath) = self.breaths.remove(&slot) {
            stop_clip(&mut breath);
        }
    }
}

fn ghost_source_matches(source: &GhostBreathSource) -> bool {
    source.identity.pawn_handle == source.player.pawn_handle as u32
}

fn stop_clip(breath: &mut BreathState) {
    if std::mem::take(&mut breath.playing) {
        crate::sounds::stop(crate::sounds::GHOST_BREATH, breath.player.pawn_handle);
    }
}

fn publish_native_targets(handles: &[i32]) -> Result<(), &'static str> {
    let Some(set_targets) = (unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetGhostVisibilityTargets).read() }) else {
        return Err("native ghost target publisher is unavailable");
    };
    let handles = Arr::from(handles.to_vec());
    if unsafe { set_targets(&handles) } {
        Ok(())
    } else {
        Err("native ghost target publication failed")
    }
}

fn normalize_targets(targets: impl Iterator<Item = (i32, i32)>) -> BTreeMap<i32, i32> {
    targets.filter(|(_, handle)| *handle != -1).collect()
}

fn desired_enemy_transmit_pairs(targets: &[(i32, i32)], players: &[(i32, i32, bool)], ffa: bool) -> Vec<TransmitPair> {
    targets
        .iter()
        .filter(|&&(owner_slot, handle)| {
            handle != -1
                && players
                    .iter()
                    .any(|&(slot, team, alive)| slot == owner_slot && matches!(team, 2 | 3) && alive)
        })
        .flat_map(|&(owner_slot, handle)| {
            let owner_team = players
                .iter()
                .find_map(|&(slot, team, alive)| (slot == owner_slot && alive).then_some(team));
            players.iter().filter_map(move |&(slot, team, alive)| {
                (alive && matches!(team, 2 | 3) && owner_team.is_some_and(|owner_team| ghost_opponents(owner_slot, owner_team, slot, team, ffa)))
                    .then_some(TransmitPair::new(slot, handle))
            })
        })
        .collect()
}

fn desired_radar_targets(ghosts: &[(i32, i32)], players: &[(i32, i32, bool)], ffa: bool) -> Result<BTreeMap<i32, (i32, u64)>, &'static str> {
    let mut desired = BTreeMap::new();
    for &(owner, handle) in ghosts {
        let mut mask = 0_u64;
        for pair in desired_enemy_transmit_pairs(&[(owner, handle)], players, ffa) {
            if !(0..64).contains(&pair.recipient_slot) {
                return Err("Ghost radar supports recipient slots 0 through 63");
            }
            mask |= 1_u64 << pair.recipient_slot;
        }
        if mask != 0 {
            desired.insert(owner, (handle, mask));
        }
    }
    Ok(desired)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GhostEffect {
    state: GhostState,
    alpha: u8,
}

impl Default for GhostEffect {
    fn default() -> Self {
        Self {
            state: GhostState::default(),
            alpha: 127,
        }
    }
}

impl GhostEffect {
    pub(crate) fn reset(&mut self) {
        self.state = GhostState::default();
        self.alpha = 127;
    }

    pub(crate) fn update(&mut self, player: LivePlayer, settings: GhostSettings, now: f32, can_boost: bool) -> u8 {
        let buttons = s2sdk::GetClientButtons(player.slot, 0);
        let flags = s2sdk::GetClientFlags(player.slot);
        let weapon_reloading = active_weapon_reloading(player);
        let mut velocity = s2sdk::GetClientAbsVelocity(player.slot);
        let grounded = flags & FL_ONGROUND != 0;
        let crouching = buttons & IN_DUCK != 0 || (grounded && flags & FL_DUCKING != 0);
        let get_angles = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetClientEyeAngles).read() };
        let set_velocity = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_SetClientAbsVelocity).read() };
        let yaw_degrees = get_angles.map_or(f32::NAN, |f| unsafe { f(player.slot) }.y);
        let wish_forward = if buttons & IN_FORWARD != 0 { 1.0 } else { 0.0 } - if buttons & IN_BACK != 0 { 1.0 } else { 0.0 };
        let wish_right = if buttons & IN_MOVERIGHT != 0 { 1.0 } else { 0.0 } - if buttons & IN_MOVELEFT != 0 { 1.0 } else { 0.0 };
        if let Some((vx, vy)) = self.state.hop_velocity_v2(
            settings,
            GhostHopInput {
                grounded,
                crouching,
                wish_forward,
                wish_right,
                yaw_degrees,
                vx: velocity.x,
                vy: velocity.y,
                vz: velocity.z,
                can_boost: can_boost && set_velocity.is_some(),
            },
            now,
        ) && let Some(apply_velocity) = set_velocity
        {
            velocity.x = vx;
            velocity.y = vy;
            unsafe { apply_velocity(player.slot, &velocity) };
            clear_ghost_hop_stamina(player.pawn_handle);
        }
        let input = frame(buttons, flags, weapon_reloading, velocity);
        self.alpha = self.state.alpha_v2(settings, input, now);
        self.alpha
    }

    pub(crate) fn fully_invisible(&self) -> bool {
        self.alpha == 0
    }
}

fn clear_ghost_hop_stamina(pawn_handle: i32) {
    let (Some(lookup), Some(set_float), Some(to_ptr), Some(to_handle), Some(get_schema)) = (unsafe {
        (
            std::ptr::addr_of!(s2sdk::__s2sdk_GetSchemaOffset).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_SetEntSchemaFloat2).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_EntHandleToEntPointer).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_EntPointerToEntHandle).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_GetEntSchema2).read(),
        )
    }) else {
        return;
    };
    let pawn_class = Str::from_str("CBasePlayerPawn");
    let services_field = Str::from_str("m_pMovementServices");
    let move_class = Str::from_str("CCSPlayer_MovementServices");
    let stamina_field = Str::from_str("m_flStamina");
    if unsafe { lookup(&pawn_class, &services_field) < 0 || lookup(&move_class, &stamina_field) < 0 } {
        return;
    }
    let pawn = unsafe { to_ptr(pawn_handle) };
    if pawn == 0 || unsafe { to_handle(pawn) } != pawn_handle {
        return;
    }
    let movement = unsafe { get_schema(pawn, &pawn_class, &services_field, 0) } as usize;
    if movement != 0 {
        unsafe { set_float(movement, &move_class, &stamina_field, 0.0, true, 0) };
    }
}

fn frame(buttons: u64, flags: i32, weapon_reloading: bool, velocity: Vec3) -> GhostFrame {
    let on_ground = flags & FL_ONGROUND != 0;
    let ducking = if on_ground {
        flags & FL_DUCKING != 0 || buttons & IN_DUCK != 0
    } else {
        buttons & IN_DUCK != 0
    };
    GhostFrame {
        pose: if on_ground && velocity.x.is_finite() && velocity.y.is_finite() && velocity.x * velocity.x + velocity.y * velocity.y < 1.0 {
            GhostPose::Still
        } else if ducking {
            GhostPose::Crouching
        } else if !on_ground {
            GhostPose::Normal
        } else if buttons & IN_SPEED != 0 {
            GhostPose::SlowWalking
        } else {
            GhostPose::Normal
        },
        horizontal_speed: if velocity.x.is_finite() && velocity.y.is_finite() {
            velocity.x.hypot(velocity.y)
        } else {
            f32::NAN
        },
        grounded: on_ground,
        crouching: buttons & IN_DUCK != 0,
        reloading: buttons & IN_RELOAD != 0 || weapon_reloading,
    }
}

fn active_weapon_reloading(player: LivePlayer) -> bool {
    let Some(class) = reload_schema_class() else { return false };
    let weapon = s2sdk::GetClientActiveWeapon(player.slot);
    if !s2sdk::IsValidEntHandle(weapon) || s2sdk::GetEntityOwner(weapon) != player.pawn_handle {
        return false;
    }
    let Some(pointer) = crate::game::live_entity_pointer(weapon) else {
        return false;
    };
    s2sdk::GetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(WEAPON_IN_RELOAD), 0) != 0
}

fn reload_schema_class() -> Option<&'static str> {
    static CLASS: OnceLock<Option<&'static str>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let lookup = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetSchemaOffset).read() }?;
        [WEAPON_CLASS, CCS_WEAPON_CLASS]
            .into_iter()
            .find(|&class| unsafe { lookup(&Str::from_str(class), &Str::from_str(WEAPON_IN_RELOAD)) } >= 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, PlayerTracker, v2::RoundController};
    use std::sync::Mutex;

    #[cfg(test)]
    const IN_JUMP: u64 = 1 << 1;
    const MOVING: Vec3 = Vec3 { x: 100.0, y: 0.0, z: 0.0 };
    const STILL: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

    #[derive(Clone, Debug, PartialEq)]
    enum SoundCall {
        Emit {
            at: f32,
            handle: i32,
            cue: String,
            distance: f32,
            tactical: bool,
        },
        Stop {
            at: f32,
            handle: i32,
            cue: String,
        },
    }

    static MOCK_NOW: Mutex<f32> = Mutex::new(0.0);
    static MOCK_SOUND_CALLS: Mutex<Vec<SoundCall>> = Mutex::new(Vec::new());
    static MOCK_HIDDEN: Mutex<BTreeMap<i32, std::collections::BTreeSet<i32>>> = Mutex::new(BTreeMap::new());
    static MOCK_SHOW_CALLS: Mutex<Vec<TransmitPair>> = Mutex::new(Vec::new());
    static MOCK_NATIVE_TARGETS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    static MOCK_TARGET_CALLS: Mutex<Vec<Vec<i32>>> = Mutex::new(Vec::new());
    static MOCK_FAIL_TARGET_UPDATE: Mutex<bool> = Mutex::new(false);
    static MOCK_PLAYER_ID_CALLS: Mutex<Vec<(i32, u64, String)>> = Mutex::new(Vec::new());
    static MOCK_LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static MOCK_PASSIVE_SOUND_SUPPORT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    type RadarCall = (Vec<i32>, Vec<u64>);
    static MOCK_RADAR_CALLS: Mutex<Vec<RadarCall>> = Mutex::new(Vec::new());
    static MOCK_RADAR_FAIL: Mutex<bool> = Mutex::new(false);

    unsafe extern "C" fn mock_print(message: &Str) {
        MOCK_LOGS.lock().unwrap().push(message.to_string());
    }

    unsafe extern "C" fn mock_max_clients() -> i32 {
        3
    }

    unsafe extern "C" fn mock_is_client_in_game(slot: i32) -> bool {
        matches!(slot, 1 | 2)
    }

    unsafe extern "C" fn mock_spatial(cue: &Str, handle: i32, distance: f32, tactical: bool) -> bool {
        MOCK_SOUND_CALLS.lock().unwrap().push(SoundCall::Emit {
            at: *MOCK_NOW.lock().unwrap(),
            handle,
            cue: cue.as_str().to_owned(),
            distance,
            tactical,
        });
        true
    }

    unsafe extern "C" fn mock_stop(cue: &Str, handle: i32) -> bool {
        MOCK_SOUND_CALLS.lock().unwrap().push(SoundCall::Stop {
            at: *MOCK_NOW.lock().unwrap(),
            handle,
            cue: cue.as_str().to_owned(),
        });
        true
    }

    unsafe extern "C" fn mock_send_convar(slot: i32, handle: u64, value: &Str) {
        MOCK_PLAYER_ID_CALLS.lock().unwrap().push((slot, handle, value.as_str().to_owned()));
    }

    unsafe extern "C" fn mock_get_hidden(slot: i32) -> Arr<i32> {
        let handles: Vec<i32> = MOCK_HIDDEN
            .lock()
            .unwrap()
            .get(&slot)
            .map(|entities| entities.iter().copied().collect())
            .unwrap_or_default();
        Arr::from(handles)
    }

    unsafe extern "C" fn mock_hide(slot: i32, handle: i32) {
        MOCK_HIDDEN.lock().unwrap().entry(slot).or_default().insert(handle);
    }

    unsafe extern "C" fn mock_show(slot: i32, handle: i32) {
        MOCK_SHOW_CALLS.lock().unwrap().push(TransmitPair::new(slot, handle));
        if let Some(entities) = MOCK_HIDDEN.lock().unwrap().get_mut(&slot) {
            entities.remove(&handle);
        }
    }

    unsafe extern "C" fn mock_set_native_targets(handles: &Arr<i32>) -> bool {
        let handles = handles.iter().copied().collect::<Vec<_>>();
        MOCK_TARGET_CALLS.lock().unwrap().push(handles.clone());
        if *MOCK_FAIL_TARGET_UPDATE.lock().unwrap() {
            return false;
        }
        *MOCK_NATIVE_TARGETS.lock().unwrap() = handles;
        true
    }

    unsafe extern "C" fn mock_set_radar(handles: &Arr<i32>, masks: &Arr<u64>) -> bool {
        MOCK_RADAR_CALLS
            .lock()
            .unwrap()
            .push((handles.iter().copied().collect(), masks.iter().copied().collect()));
        !*MOCK_RADAR_FAIL.lock().unwrap()
    }

    unsafe extern "C" fn mock_passive_sound_support() -> bool {
        MOCK_PASSIVE_SOUND_SUPPORT.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn passive_sound_message_probe_requires_the_export_and_a_ready_native_filter() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _reset = ResetGhostImports;

        unsafe {
            imomoe_native_base::__imomoe_native_base_HasGhostPassiveSoundMessageSupport = None;
        }
        let mut missing_import = Vec::new();
        assert!(!passive_sound_message_probe().record("ghost_visibility", &mut missing_import));
        assert_eq!(missing_import, ["ghost_visibility:[import:HasGhostPassiveSoundMessageSupport]"]);

        unsafe {
            imomoe_native_base::__imomoe_native_base_HasGhostPassiveSoundMessageSupport = Some(mock_passive_sound_support);
        }
        MOCK_PASSIVE_SOUND_SUPPORT.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut unsupported = Vec::new();
        assert!(!passive_sound_message_probe().record("ghost_visibility", &mut unsupported));
        assert_eq!(unsupported, ["ghost_visibility:[native:GhostPassiveSoundMessages]"]);

        MOCK_PASSIVE_SOUND_SUPPORT.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut ready = Vec::new();
        assert!(passive_sound_message_probe().record("ghost_visibility", &mut ready));
        assert!(ready.is_empty());
    }

    #[test]
    fn passive_noise_probe_requires_the_export_and_a_ready_native_filter() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _reset = ResetGhostImports;

        unsafe {
            imomoe_native_base::__imomoe_native_base_HasGhostPassiveNoiseSupport = None;
        }
        let mut missing_import = Vec::new();
        assert!(!passive_noise_probe().record("ghost_visibility", &mut missing_import));
        assert_eq!(missing_import, ["ghost_visibility:[import:HasGhostPassiveNoiseSupport]"]);

        unsafe {
            imomoe_native_base::__imomoe_native_base_HasGhostPassiveNoiseSupport = Some(mock_passive_sound_support);
        }
        MOCK_PASSIVE_SOUND_SUPPORT.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut unsupported = Vec::new();
        assert!(!passive_noise_probe().record("ghost_visibility", &mut unsupported));
        assert_eq!(unsupported, ["ghost_visibility:[native:GhostPassiveNoise]"]);

        MOCK_PASSIVE_SOUND_SUPPORT.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut ready = Vec::new();
        assert!(passive_noise_probe().record("ghost_visibility", &mut ready));
        assert!(ready.is_empty());
    }

    struct ResetGhostImports;

    impl Drop for ResetGhostImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetMaxClients = None;
                s2sdk::__s2sdk_IsClientInGame = None;
                s2sdk::__s2sdk_GetClientWeapons = None;
                s2sdk::__s2sdk_GetEntityOwner = None;
                crate::sounds::__imomoe_sounds_PlaySpatialCue = None;
                crate::sounds::__imomoe_sounds_StopCue = None;
                s2sdk::__s2sdk_SendConVarValue = None;
                s2sdk::__s2sdk_PrintToServer = None;
                s2sdk::__s2sdk_GetHiddenTransmitEntities = None;
                s2sdk::__s2sdk_HideTransmitEntity = None;
                s2sdk::__s2sdk_ShowTransmitEntity = None;
                imomoe_native_base::__imomoe_native_base_SetGhostVisibilityTargets = None;
                imomoe_native_base::__imomoe_native_base_SetGhostRadarTargets = None;
                imomoe_native_base::__imomoe_native_base_HasGhostPassiveSoundMessageSupport = None;
                imomoe_native_base::__imomoe_native_base_HasGhostPassiveNoiseSupport = None;
            }
            MOCK_SOUND_CALLS.lock().unwrap().clear();
            MOCK_HIDDEN.lock().unwrap().clear();
            MOCK_SHOW_CALLS.lock().unwrap().clear();
            MOCK_NATIVE_TARGETS.lock().unwrap().clear();
            MOCK_TARGET_CALLS.lock().unwrap().clear();
            MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
            MOCK_LOGS.lock().unwrap().clear();
            MOCK_RADAR_CALLS.lock().unwrap().clear();
            *MOCK_RADAR_FAIL.lock().unwrap() = false;
            *MOCK_FAIL_TARGET_UPDATE.lock().unwrap() = false;
            MOCK_PASSIVE_SOUND_SUPPORT.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn install_mock_imports() {
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();
        crate::test_support::init_plugify_uint64_vectors();
        *MOCK_NOW.lock().unwrap() = 0.0;
        MOCK_SOUND_CALLS.lock().unwrap().clear();
        MOCK_HIDDEN.lock().unwrap().clear();
        MOCK_SHOW_CALLS.lock().unwrap().clear();
        MOCK_NATIVE_TARGETS.lock().unwrap().clear();
        MOCK_TARGET_CALLS.lock().unwrap().clear();
        *MOCK_FAIL_TARGET_UPDATE.lock().unwrap() = false;
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(mock_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(mock_is_client_in_game);
            crate::sounds::__imomoe_sounds_PlaySpatialCue = Some(mock_spatial);
            crate::sounds::__imomoe_sounds_StopCue = Some(mock_stop);
            s2sdk::__s2sdk_SendConVarValue = Some(mock_send_convar);
            s2sdk::__s2sdk_PrintToServer = Some(mock_print);
            s2sdk::__s2sdk_GetHiddenTransmitEntities = Some(mock_get_hidden);
            s2sdk::__s2sdk_HideTransmitEntity = Some(mock_hide);
            s2sdk::__s2sdk_ShowTransmitEntity = Some(mock_show);
            imomoe_native_base::__imomoe_native_base_SetGhostVisibilityTargets = Some(mock_set_native_targets);
            imomoe_native_base::__imomoe_native_base_SetGhostRadarTargets = Some(mock_set_radar);
        }
    }

    fn breath_source(interval: f32) -> GhostBreathSource {
        let mut players = PlayerTracker::default();
        assert!(players.connect(1));
        let identity = players.spawn(1, 1, 0x8000_0011).unwrap();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        GhostBreathSource {
            identity,
            round,
            player: LivePlayer {
                slot: 1,
                controller_handle: 0x8000_0022u32 as i32,
                pawn_handle: identity.pawn_handle as i32,
            },
            settings: GhostSettings {
                breath_interval: interval,
                ..GhostSettings::default()
            },
        }
    }

    fn participant(slot: i32) -> LivePlayer {
        LivePlayer {
            slot,
            controller_handle: 100 + slot,
            pawn_handle: 200 + slot,
        }
    }

    #[test]
    fn ghost_target_reclaims_do_not_write_to_console() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut runtime = GhostRuntime::default();
        let handle = 0x8000_0011u32 as i32;
        runtime.publish_target_map(BTreeMap::from([(1, handle)])).unwrap();
        let pair = TransmitPair::new(2, handle);
        runtime.sync_transmit([pair]).unwrap();
        MOCK_HIDDEN.lock().unwrap().clear();
        runtime.sync_transmit([pair]).unwrap();
        assert!(MOCK_HIDDEN.lock().unwrap()[&2].contains(&handle));
        runtime.sync_transmit([]).unwrap();
        crate::logging::poll();
        assert!(MOCK_LOGS.lock().unwrap().is_empty());
    }

    #[test]
    fn radar_masks_are_per_ghost_and_only_include_live_opponents_with_full_64_bit_slots() {
        let ghosts = [(0, -2), (1, 201), (7, 207), (8, -1)];
        let players = [
            (0, 2, true),
            (1, 3, true),
            (2, 2, true),
            (3, 3, true),
            (4, 1, true),
            (5, 3, false),
            (7, 2, false),
            (63, 3, true),
        ];
        assert_eq!(
            desired_radar_targets(&ghosts, &players, false).unwrap(),
            BTreeMap::from([(0, (-2, (1_u64 << 1) | (1 << 3) | (1 << 63))), (1, (201, (1_u64 << 0) | (1 << 2))),])
        );
        assert!(desired_radar_targets(&[(0, -2)], &[(0, 2, true), (64, 3, true)], false).is_err());
        assert!(
            desired_radar_targets(&[(0, -2)], &[(0, 2, true), (64, 3, false)], false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn radar_publish_refreshes_connections_and_retries_failed_clear_before_clean() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut runtime = GhostRuntime::default();
        let desired = BTreeMap::from([(0, (-2, 1_u64 << 63))]);
        runtime.publish_radar_map(desired.clone()).unwrap();
        runtime.publish_radar_map(desired).unwrap();
        assert_eq!(
            *MOCK_RADAR_CALLS.lock().unwrap(),
            [(vec![-2], vec![1_u64 << 63]), (vec![-2], vec![1_u64 << 63])]
        );
        assert!(!runtime.is_clean());
        *MOCK_RADAR_FAIL.lock().unwrap() = true;
        assert!(runtime.clear().is_err());
        assert!(!runtime.is_clean());
        *MOCK_RADAR_FAIL.lock().unwrap() = false;
        runtime.clear().unwrap();
        assert!(runtime.is_clean());
        assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
        runtime.publish_radar_map(BTreeMap::from([(0, (-2, 1_u64 << 63))])).unwrap();
        runtime.discard_map_state();
        assert!(runtime.is_clean());
        assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
    }

    #[test]
    fn ffa_enemy_pairs_exclude_self_dead_sources_and_observers_but_include_slot_63() {
        let players = [(0, 2, true), (1, 2, true), (2, 3, true), (3, 2, false), (4, 1, true), (63, 2, true)];
        let pairs = desired_enemy_transmit_pairs(&[(0, -2), (3, 203), (4, 204)], &players, true);
        assert_eq!(pairs, [TransmitPair::new(1, -2), TransmitPair::new(2, -2), TransmitPair::new(63, -2)]);
        assert_eq!(
            desired_radar_targets(&[(0, -2)], &players, true).unwrap(),
            BTreeMap::from([(0, (-2, (1_u64 << 1) | (1 << 2) | (1 << 63)))])
        );
        assert!(desired_radar_targets(&[(0, -2)], &[(0, 2, true), (64, 2, true)], true).is_err());
    }

    #[test]
    fn both_ghost_teams_hide_their_pawns_from_each_other_but_not_observers() {
        let players = [(1, 2, true), (2, 3, true), (3, 1, false)];
        assert_eq!(
            desired_enemy_transmit_pairs(&[(1, 1001), (2, 1002)], &players, false),
            [TransmitPair::new(2, 1001), TransmitPair::new(1, 1002)]
        );
    }

    fn sync_breaths_at(runtime: &mut GhostRuntime, sources: &[GhostBreathSource], now: f32) {
        *MOCK_NOW.lock().unwrap() = now;
        runtime.sync_breaths(sources, now).unwrap();
    }

    #[test]
    fn maps_crouch_jump_slow_walk_and_reveal_buttons_to_ghost_frame() {
        let crouch_jump = frame(IN_DUCK | IN_JUMP, 0, false, MOVING);
        assert_eq!(crouch_jump.pose, GhostPose::Crouching);
        assert!(!crouch_jump.grounded);
        assert!(crouch_jump.crouching);
        assert!(frame(IN_DUCK, 0, false, MOVING).crouching, "jump button is unnecessary");
        assert!((crouch_jump.horizontal_speed - 100.0).abs() < f32::EPSILON);

        let airborne_stale_duck_flag = frame(0, FL_DUCKING, false, MOVING);
        assert_eq!(airborne_stale_duck_flag.pose, GhostPose::Normal);

        let airborne_uncrouch = frame(IN_JUMP, 0, false, MOVING);
        assert_eq!(airborne_uncrouch.pose, GhostPose::Normal);

        let airborne_slow_walk = frame(IN_SPEED, 0, false, MOVING);
        assert_eq!(airborne_slow_walk.pose, GhostPose::Normal);

        assert_eq!(frame(0, FL_ONGROUND, false, STILL).pose, GhostPose::Still);
        assert_eq!(frame(IN_SPEED, FL_ONGROUND, false, STILL).pose, GhostPose::Still);
        assert_eq!(frame(IN_DUCK, FL_ONGROUND | FL_DUCKING, false, STILL).pose, GhostPose::Still);
        assert_eq!(frame(0, FL_ONGROUND | FL_DUCKING, false, STILL).pose, GhostPose::Still);
        assert_eq!(frame(0, FL_ONGROUND, false, MOVING).pose, GhostPose::Normal);
        assert_eq!(frame(IN_DUCK, FL_ONGROUND | FL_DUCKING, false, MOVING).pose, GhostPose::Crouching);

        let slow_walk = frame(IN_SPEED, FL_ONGROUND, false, MOVING);
        assert_eq!(slow_walk.pose, GhostPose::SlowWalking);
        assert_eq!(slow_walk.horizontal_speed, 100.0);

        let grounded_stale_duck = frame(0, FL_ONGROUND | FL_DUCKING, false, MOVING);
        assert_eq!(grounded_stale_duck.pose, GhostPose::Crouching);

        let actions = frame(IN_ATTACK | IN_ATTACK2 | IN_RELOAD | IN_USE, 0, false, MOVING);
        assert!(actions.reloading);
    }

    #[test]
    fn airborne_release_and_shift_share_the_speed_gate() {
        let settings = GhostSettings::default();
        let mut state = GhostState::default();

        for (buttons, flags) in [(0, FL_DUCKING), (IN_SPEED, 0), (IN_SPEED, FL_ONGROUND), (IN_DUCK, FL_ONGROUND)] {
            for (speed, expected) in [(0.0, 0), (50.0, 32), (100.0, 64), (150.0, 95), (200.0, 127), (250.0, 127)] {
                // Vertical velocity never changes the horizontal speed gate.
                let input = frame(buttons, flags, false, Vec3 { x: speed, y: 0.0, z: 300.0 });
                assert_eq!(state.alpha_v2(settings, input, 1.0), expected, "{input:?}");
            }
        }
    }

    #[test]
    fn released_reload_button_stays_revealed_until_native_reload_ends_then_delay_expires() {
        let settings = GhostSettings::default();
        let mut state = GhostState::default();
        let crouching = FL_ONGROUND | FL_DUCKING;

        // R is released, but the active weapon's native reload state is still set.
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, true, MOVING), 1.0), 127);
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, true, MOVING), 1.1), 127);
        // Native reload finished: the 0.25-second release delay still reveals the player, then falls back to speed-based alpha.
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, false, MOVING), 1.2), 127);
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, false, MOVING), 1.44), 127);
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, false, MOVING), 1.45), 64);
        assert_eq!(state.alpha_v2(settings, frame(0, crouching, false, STILL), 1.46), 0);
    }

    #[test]
    fn bot_visibility_is_suppressed_only_for_fully_invisible_alpha() {
        let mut ghost = GhostEffect::default();
        assert!(!ghost.fully_invisible());
        ghost.alpha = 13;
        assert!(!ghost.fully_invisible());
        ghost.alpha = 0;
        assert!(ghost.fully_invisible());
        ghost.reset();
        assert!(!ghost.fully_invisible());
    }

    #[test]
    fn published_targets_keep_serial_bits_and_drop_only_the_invalid_sentinel() {
        let targets = normalize_targets([(1, -13), (2, -1), (3, 42)].into_iter());
        assert_eq!(targets, BTreeMap::from([(1, -13), (3, 42)]));
    }

    #[test]
    fn sync_breaths_calls_provider_at_10_and_20_second_cadences_and_stops_on_disable() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;

        let source_10 = breath_source(10.0);
        let mut runtime_10 = GhostRuntime::default();
        sync_breaths_at(&mut runtime_10, &[source_10], 0.0);
        sync_breaths_at(&mut runtime_10, &[source_10], 9.999);
        sync_breaths_at(&mut runtime_10, &[source_10], 10.0);
        sync_breaths_at(&mut runtime_10, &[], 11.0);
        assert_eq!(
            *MOCK_SOUND_CALLS.lock().unwrap(),
            [
                SoundCall::Emit {
                    at: 0.0,
                    handle: source_10.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                    distance: source_10.settings.breath_distance,
                    tactical: true,
                },
                SoundCall::Stop {
                    at: 10.0,
                    handle: source_10.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                },
                SoundCall::Emit {
                    at: 10.0,
                    handle: source_10.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                    distance: source_10.settings.breath_distance,
                    tactical: true,
                },
                SoundCall::Stop {
                    at: 11.0,
                    handle: source_10.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                },
            ]
        );
        assert!(runtime_10.breaths.is_empty());

        MOCK_SOUND_CALLS.lock().unwrap().clear();
        let source_20 = breath_source(20.0);
        let mut runtime_20 = GhostRuntime::default();
        sync_breaths_at(&mut runtime_20, &[source_20], 0.0);
        sync_breaths_at(&mut runtime_20, &[source_20], 19.999);
        sync_breaths_at(&mut runtime_20, &[source_20], 20.0);
        sync_breaths_at(&mut runtime_20, &[], 21.0);
        assert_eq!(
            *MOCK_SOUND_CALLS.lock().unwrap(),
            [
                SoundCall::Emit {
                    at: 0.0,
                    handle: source_20.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                    distance: source_20.settings.breath_distance,
                    tactical: true,
                },
                SoundCall::Stop {
                    at: 20.0,
                    handle: source_20.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                },
                SoundCall::Emit {
                    at: 20.0,
                    handle: source_20.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                    distance: source_20.settings.breath_distance,
                    tactical: true,
                },
                SoundCall::Stop {
                    at: 21.0,
                    handle: source_20.player.pawn_handle,
                    cue: crate::sounds::GHOST_BREATH.to_owned(),
                },
            ]
        );
        assert!(runtime_20.breaths.is_empty());
    }

    #[test]
    fn map_discard_drops_old_leases_and_retries_native_empty_snapshot_before_new_targets() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;

        let source = breath_source(20.0);
        let old_handle = source.player.pawn_handle;
        let new_handle = 0x8000_0033u32 as i32;
        let old_pair = TransmitPair::new(4, old_handle);
        let mut runtime = GhostRuntime::default();
        runtime.transmit.sync([old_pair]).unwrap();
        runtime.published_targets.insert(source.player.slot, old_handle);
        runtime.breaths.insert(
            source.player.slot,
            BreathState {
                identity: source.identity,
                round: source.round,
                player: source.player,
                next_emit_at: 20.0,
                playing: true,
            },
        );
        *MOCK_NATIVE_TARGETS.lock().unwrap() = vec![old_handle];
        *MOCK_FAIL_TARGET_UPDATE.lock().unwrap() = true;

        runtime.discard_map_state();
        assert!(runtime.breaths.is_empty());
        assert!(runtime.transmit.is_empty());
        assert!(runtime.published_targets.is_empty());
        assert!(runtime.empty_target_clear_pending);
        assert_eq!(*MOCK_NATIVE_TARGETS.lock().unwrap(), [old_handle]);
        assert_eq!(*MOCK_TARGET_CALLS.lock().unwrap(), [Vec::<i32>::new()]);
        assert!(MOCK_SHOW_CALLS.lock().unwrap().is_empty());
        assert!(MOCK_SOUND_CALLS.lock().unwrap().is_empty());
        assert!(MOCK_HIDDEN.lock().unwrap()[&old_pair.recipient_slot].contains(&old_handle));

        *MOCK_FAIL_TARGET_UPDATE.lock().unwrap() = false;
        runtime
            .publish_target_map(BTreeMap::from([(source.player.slot + 1, new_handle)]))
            .unwrap();
        assert_eq!(
            *MOCK_TARGET_CALLS.lock().unwrap(),
            [Vec::<i32>::new(), Vec::<i32>::new(), vec![new_handle]]
        );
        assert_eq!(*MOCK_NATIVE_TARGETS.lock().unwrap(), [new_handle]);
        assert_eq!(runtime.published_targets, BTreeMap::from([(source.player.slot + 1, new_handle)]));
        assert!(!runtime.empty_target_clear_pending);
        assert!(MOCK_SHOW_CALLS.lock().unwrap().is_empty());
        assert!(MOCK_SOUND_CALLS.lock().unwrap().is_empty());
    }

    #[test]
    fn normal_clear_stops_current_clip_releases_owned_transmit_and_clears_native_targets() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;

        let source = breath_source(10.0);
        let handle = source.player.pawn_handle;
        let pair = TransmitPair::new(4, handle);
        let mut runtime = GhostRuntime::default();
        runtime.publish_target_map(BTreeMap::from([(source.player.slot, handle)])).unwrap();
        runtime.breaths.insert(
            source.player.slot,
            BreathState {
                identity: source.identity,
                round: source.round,
                player: source.player,
                next_emit_at: 10.0,
                playing: true,
            },
        );
        runtime.transmit.sync([pair]).unwrap();

        runtime.clear().unwrap();

        assert!(runtime.is_clean());
        assert!(MOCK_NATIVE_TARGETS.lock().unwrap().is_empty());
        assert_eq!(*MOCK_TARGET_CALLS.lock().unwrap(), [vec![handle], Vec::<i32>::new()]);
        assert_eq!(
            *MOCK_SOUND_CALLS.lock().unwrap(),
            [SoundCall::Stop {
                at: 0.0,
                handle,
                cue: crate::sounds::GHOST_BREATH.to_owned(),
            }]
        );
        assert_eq!(*MOCK_SHOW_CALLS.lock().unwrap(), [pair]);
        assert!(
            !MOCK_HIDDEN
                .lock()
                .unwrap()
                .get(&pair.recipient_slot)
                .is_some_and(|entities| entities.contains(&handle))
        );
    }

    #[test]
    fn only_live_enemy_players_receive_ghost_transmit_hides() {
        let ghosts = [(2, 0x8000_0011u32 as i32)];
        let players = [
            (2, 2, true),  // ghost itself
            (3, 2, true),  // same-team player
            (4, 3, true),  // live enemy
            (5, 3, false), // dead enemy spectating
            (6, 1, false), // free observer
            (7, 1, true),  // any non-playing observer-like slot
        ];

        assert_eq!(
            desired_enemy_transmit_pairs(&ghosts, &players, false),
            [TransmitPair::new(4, ghosts[0].1)]
        );
        let ct_ghost = [(4, 0x8000_0022u32 as i32)];
        assert_eq!(
            desired_enemy_transmit_pairs(&ct_ghost, &players, false),
            [TransmitPair::new(2, ct_ghost[0].1), TransmitPair::new(3, ct_ghost[0].1)]
        );
        let both_teams = [(2, ghosts[0].1), (4, ct_ghost[0].1)];
        assert_eq!(
            desired_enemy_transmit_pairs(&both_teams, &players, false),
            [
                TransmitPair::new(4, ghosts[0].1),
                TransmitPair::new(2, ct_ghost[0].1),
                TransmitPair::new(3, ct_ghost[0].1),
            ]
        );
    }

    mod takeover_regression {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

        static FFA: AtomicBool = AtomicBool::new(false);
        static TAKEOVER_SLOT: AtomicI32 = AtomicI32::new(-1);
        static TAKEOVER_HEALTH: AtomicI32 = AtomicI32::new(100);
        static STALE_OWNER: AtomicBool = AtomicBool::new(false);
        static FAKE_RECEIVER: AtomicBool = AtomicBool::new(false);
        static SAME_TEAM_SLOT_ZERO: AtomicBool = AtomicBool::new(false);
        static WEAPONS: Mutex<BTreeMap<i32, Vec<i32>>> = Mutex::new(BTreeMap::new());
        static WEAPON_OWNERS: Mutex<BTreeMap<i32, i32>> = Mutex::new(BTreeMap::new());
        static MAX_CLIENTS: AtomicI32 = AtomicI32::new(3);
        static ALL_CLIENTS_IN_GAME: AtomicBool = AtomicBool::new(false);

        unsafe extern "C" fn max_clients() -> i32 {
            MAX_CLIENTS.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            if ALL_CLIENTS_IN_GAME.load(Ordering::Relaxed) {
                (0..MAX_CLIENTS.load(Ordering::Relaxed)).contains(&slot)
            } else {
                matches!(slot, 1 | 2)
            }
        }

        unsafe extern "C" fn alive(slot: i32) -> bool {
            slot != TAKEOVER_SLOT.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn health(slot: i32) -> i32 {
            if slot == TAKEOVER_SLOT.load(Ordering::Relaxed) {
                TAKEOVER_HEALTH.load(Ordering::Relaxed)
            } else {
                100
            }
        }
        unsafe extern "C" fn fake(slot: i32) -> bool {
            slot == 2 && FAKE_RECEIVER.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn controller(slot: i32) -> i32 {
            100 + slot
        }
        unsafe extern "C" fn pawn(slot: i32) -> usize {
            (200 + slot) as usize
        }
        unsafe extern "C" fn to_handle(ptr: usize) -> i32 {
            ptr as i32
        }
        unsafe extern "C" fn to_pointer(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn valid(handle: i32) -> bool {
            (100..=204).contains(&handle) || WEAPON_OWNERS.lock().unwrap().contains_key(&handle)
        }
        unsafe extern "C" fn classname(_: i32) -> Str {
            Str::from_str("player")
        }
        unsafe extern "C" fn offset(_: &Str, _: &Str) -> i32 {
            0
        }
        unsafe extern "C" fn life_state(_: usize, _: &Str, _: &Str, _: i32) -> i64 {
            0
        }
        unsafe extern "C" fn owner(ptr: usize, _: &Str, _: &Str, _: i32) -> i32 {
            let slot = ptr as i32 - 200;
            if slot == TAKEOVER_SLOT.load(Ordering::Relaxed) && STALE_OWNER.load(Ordering::Relaxed) {
                -1
            } else {
                100 + slot
            }
        }
        unsafe extern "C" fn steam(slot: i32) -> u64 {
            1000 + slot as u64
        }
        unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
            match slot {
                1 => s2sdk::CSTeam::T,
                0 if SAME_TEAM_SLOT_ZERO.load(Ordering::Relaxed) => s2sdk::CSTeam::T,
                3 => s2sdk::CSTeam::Spectator,
                _ => s2sdk::CSTeam::CT,
            }
        }
        unsafe extern "C" fn find_cvar(name: &Str) -> u64 {
            if name.to_string() == "mp_teammates_are_enemies" { 74 } else { 73 }
        }
        unsafe extern "C" fn value(handle: u64) -> Str {
            if handle == 74 && FFA.load(Ordering::Relaxed) {
                Str::from_str("true")
            } else {
                Str::from_str("0")
            }
        }

        unsafe extern "C" fn weapons(slot: i32) -> Arr<i32> {
            Arr::from(WEAPONS.lock().unwrap().get(&slot).cloned().unwrap_or_default())
        }

        unsafe extern "C" fn entity_owner(handle: i32) -> i32 {
            WEAPON_OWNERS.lock().unwrap().get(&handle).copied().unwrap_or(-1)
        }

        struct Scene {
            _reset: ResetGhostImports,
        }
        impl Scene {
            fn install() -> Self {
                install_mock_imports();
                FFA.store(false, Ordering::Relaxed);
                TAKEOVER_SLOT.store(-1, Ordering::Relaxed);
                TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
                STALE_OWNER.store(false, Ordering::Relaxed);
                FAKE_RECEIVER.store(false, Ordering::Relaxed);
                SAME_TEAM_SLOT_ZERO.store(false, Ordering::Relaxed);
                MAX_CLIENTS.store(3, Ordering::Relaxed);
                ALL_CLIENTS_IN_GAME.store(false, Ordering::Relaxed);
                WEAPONS.lock().unwrap().clear();
                WEAPON_OWNERS.lock().unwrap().clear();
                unsafe {
                    s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
                    s2sdk::__s2sdk_IsClientInGame = Some(in_game);
                    s2sdk::__s2sdk_IsClientAlive = Some(alive);
                    s2sdk::__s2sdk_GetClientHealth = Some(health);
                    s2sdk::__s2sdk_IsFakeClient = Some(fake);
                    s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
                    s2sdk::__s2sdk_GetClientPawn = Some(pawn);
                    s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
                    s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_pointer);
                    s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
                    s2sdk::__s2sdk_GetEntityClassname = Some(classname);
                    s2sdk::__s2sdk_GetSchemaOffset = Some(offset);
                    s2sdk::__s2sdk_GetEntSchema2 = Some(life_state);
                    s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(owner);
                    s2sdk::__s2sdk_GetClientWeapons = Some(weapons);
                    s2sdk::__s2sdk_GetEntityOwner = Some(entity_owner);
                    s2sdk::__s2sdk_GetClientSteamID64 = Some(steam);
                    s2sdk::__s2sdk_GetClientTeam = Some(team);
                    s2sdk::__s2sdk_FindConVar = Some(find_cvar);
                    s2sdk::__s2sdk_GetConVarValue = Some(value);
                }
                Self { _reset: ResetGhostImports }
            }
        }
        impl Drop for Scene {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_GetMaxClients = None;
                    s2sdk::__s2sdk_IsClientInGame = None;
                    s2sdk::__s2sdk_IsClientAlive = None;
                    s2sdk::__s2sdk_GetClientHealth = None;
                    s2sdk::__s2sdk_IsFakeClient = None;
                    s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
                    s2sdk::__s2sdk_GetClientPawn = None;
                    s2sdk::__s2sdk_EntPointerToEntHandle = None;
                    s2sdk::__s2sdk_EntHandleToEntPointer = None;
                    s2sdk::__s2sdk_IsValidEntHandle = None;
                    s2sdk::__s2sdk_GetEntityClassname = None;
                    s2sdk::__s2sdk_GetSchemaOffset = None;
                    s2sdk::__s2sdk_GetEntSchema2 = None;
                    s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
                    s2sdk::__s2sdk_GetEntSchemaArraySize2 = None;
                    s2sdk::__s2sdk_GetClientWeapons = None;
                    s2sdk::__s2sdk_GetEntityOwner = None;
                    s2sdk::__s2sdk_GetClientSteamID64 = None;
                    s2sdk::__s2sdk_GetClientTeam = None;
                    s2sdk::__s2sdk_FindConVar = None;
                    s2sdk::__s2sdk_GetConVarValue = None;
                }
            }
        }
        fn source() -> GhostBreathSource {
            let mut source = breath_source(0.0);
            source.player = participant(1);
            source.identity.pawn_handle = 201;
            source
        }
        fn sync(runtime: &mut GhostRuntime, names: &mut crate::identification::Identification) {
            names.sync_opponents(&[source().player], &[]).unwrap();
            runtime.publish_targets(&[(1, 201, false)]).unwrap();
        }
        fn receiver_hidden() -> bool {
            MOCK_HIDDEN.lock().unwrap().get(&2).is_some_and(|handles| handles.contains(&201))
        }

        #[test]
        fn carried_world_items_follow_full_owner_lists_and_only_live_enemy_transmit_leases() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            MAX_CLIENTS.store(5, Ordering::Relaxed);
            ALL_CLIENTS_IN_GAME.store(true, Ordering::Relaxed);
            SAME_TEAM_SLOT_ZERO.store(true, Ordering::Relaxed);
            TAKEOVER_SLOT.store(4, Ordering::Relaxed);
            TAKEOVER_HEALTH.store(0, Ordering::Relaxed);

            let carried = 0x0001_0042;
            let reused_index_new_serial = 0x0002_0042;
            let stale_owner = 0x0001_0050;
            let externally_hidden = 0x0001_0060;
            const WORLD_WEARABLE: i32 = 0x0001_0070;
            const STALE_WEARABLE: i32 = 0x0001_0080;
            unsafe extern "C" fn wearable_count(pawn: usize, _: &Str, field: &Str) -> i32 {
                if pawn == 201 && field.as_str() == "m_hMyWearables" { 3 } else { 0 }
            }
            unsafe extern "C" fn schema_handle(ptr: usize, class: &Str, field: &Str, index: i32) -> i32 {
                if field.as_str() == "m_hMyWearables" {
                    [WORLD_WEARABLE, STALE_WEARABLE, -1][index as usize]
                } else {
                    unsafe { owner(ptr, class, field, index) }
                }
            }
            unsafe {
                s2sdk::__s2sdk_GetEntSchemaArraySize2 = Some(wearable_count);
                s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(schema_handle);
            }
            WEAPONS.lock().unwrap().insert(1, vec![carried, stale_owner, externally_hidden]);
            WEAPON_OWNERS.lock().unwrap().extend([
                (carried, 201),
                (stale_owner, 202),
                (externally_hidden, 201),
                (reused_index_new_serial, 201),
                (WORLD_WEARABLE, 201),
                (STALE_WEARABLE, 202),
            ]);
            // This pair belongs to another system, so the Ghost lease must never show it.
            MOCK_HIDDEN.lock().unwrap().entry(2).or_default().insert(externally_hidden);

            let mut runtime = GhostRuntime::default();
            runtime.publish_targets(&[(1, 201, true)]).unwrap();
            let hidden = MOCK_HIDDEN.lock().unwrap();
            assert_eq!(
                hidden[&2],
                std::collections::BTreeSet::from([201, carried, externally_hidden, WORLD_WEARABLE])
            );
            assert!(!hidden.get(&1).is_some_and(|entities| entities.contains(&WORLD_WEARABLE)));
            assert!(!hidden.get(&0).is_some_and(|entities| entities.contains(&201)));
            assert!(!hidden.get(&0).is_some_and(|entities| entities.contains(&carried)));
            assert!(!hidden.get(&3).is_some_and(|entities| entities.contains(&201)));
            assert!(!hidden.get(&4).is_some_and(|entities| entities.contains(&201)));
            assert!(
                !hidden[&2].contains(&stale_owner),
                "inventory membership without current-pawn ownership is insufficient"
            );
            drop(hidden);

            // FFA makes the same-team alive client hostile, but not the observer or dead enemy.
            FFA.store(true, Ordering::Relaxed);
            runtime.publish_targets(&[(1, 201, true)]).unwrap();
            let hidden = MOCK_HIDDEN.lock().unwrap();
            assert_eq!(
                hidden[&0],
                std::collections::BTreeSet::from([201, carried, externally_hidden, WORLD_WEARABLE])
            );
            assert!(!hidden.get(&3).is_some_and(|entities| entities.contains(&201)));
            assert!(!hidden.get(&4).is_some_and(|entities| entities.contains(&201)));
            drop(hidden);

            // A serial-reused entity index must release the prior full handle and claim only
            // the replacement whose owner and inventory now both match the Ghost pawn.
            FFA.store(false, Ordering::Relaxed);
            WEAPONS
                .lock()
                .unwrap()
                .insert(1, vec![carried, stale_owner, externally_hidden, reused_index_new_serial]);
            WEAPON_OWNERS.lock().unwrap().remove(&carried);
            runtime.publish_targets(&[(1, 201, true)]).unwrap();
            let hidden = MOCK_HIDDEN.lock().unwrap();
            assert_eq!(
                hidden[&2],
                std::collections::BTreeSet::from([201, externally_hidden, reused_index_new_serial, WORLD_WEARABLE])
            );
            assert!(!hidden.get(&0).is_some_and(|entities| entities.contains(&201)));
            assert!(!hidden.get(&0).is_some_and(|entities| entities.contains(&reused_index_new_serial)));
            assert!(MOCK_SHOW_CALLS.lock().unwrap().contains(&TransmitPair::new(2, carried)));
            assert!(MOCK_SHOW_CALLS.lock().unwrap().contains(&TransmitPair::new(0, carried)));
            assert!(!MOCK_SHOW_CALLS.lock().unwrap().contains(&TransmitPair::new(2, externally_hidden)));
            drop(hidden);

            MOCK_SHOW_CALLS.lock().unwrap().clear();
            runtime.publish_targets(&[]).unwrap();
            assert!(runtime.is_clean());
            let shown = MOCK_SHOW_CALLS.lock().unwrap();
            assert!(shown.contains(&TransmitPair::new(2, 201)));
            assert!(shown.contains(&TransmitPair::new(2, reused_index_new_serial)));
            assert!(shown.contains(&TransmitPair::new(2, WORLD_WEARABLE)));
            assert!(!shown.contains(&TransmitPair::new(2, externally_hidden)));
            assert!(MOCK_HIDDEN.lock().unwrap()[&2].contains(&externally_hidden));
        }

        #[test]
        fn effective_ffa_rule_updates_same_team_transmit_radar_and_names_without_changing_sources() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            let mut names = crate::identification::Identification::default();
            let mut runtime = GhostRuntime::default();
            unsafe extern "C" fn in_game(slot: i32) -> bool {
                (0..3).contains(&slot)
            }
            unsafe {
                s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            }
            let mut ghost = source();
            ghost.player = participant(0); // CT Ghost; slot 2 is also CT.
            ghost.identity.pawn_handle = 200;
            ghost.settings.team_filter = GhostTeamFilter::CounterTerrorists;
            let sync = |runtime: &mut GhostRuntime, names: &mut crate::identification::Identification| {
                runtime.publish_targets(&[(0, 200, true)]).unwrap();
                runtime.sync_radar(&[ghost], &[]).unwrap();
                names.sync_opponents(&[ghost.player], &[]).unwrap();
            };
            sync(&mut runtime, &mut names);
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![200], vec![1 << 1])));
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(1, 73, "1".into())]);
            assert!(!MOCK_HIDDEN.lock().unwrap().get(&2).is_some_and(|h| h.contains(&200)));
            FFA.store(true, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![200], vec![(1 << 1) | (1 << 2)])));
            assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "2".into())));
            assert!(MOCK_HIDDEN.lock().unwrap().get(&2).unwrap().contains(&200));
            assert!(!MOCK_HIDDEN.lock().unwrap().get(&0).is_some_and(|h| h.contains(&200)));
            // Existing takeover-aware liveness also applies to same-team hostiles.
            TAKEOVER_SLOT.store(2, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert!(MOCK_HIDDEN.lock().unwrap().get(&2).unwrap().contains(&200));
            FFA.store(false, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![200], vec![1 << 1])));
            assert!(!MOCK_HIDDEN.lock().unwrap().get(&2).is_some_and(|h| h.contains(&200)));
            assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "0".into())));
            runtime.clear().unwrap();
            assert!(runtime.is_clean());
        }

        #[test]
        fn radar_uses_all_sources_without_breath_or_alpha_and_handles_takeover_death_and_retirement() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            let mut runtime = GhostRuntime::default();
            runtime.sync_radar(&[source()], &[]).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![201], vec![1_u64 << 2])));
            // No alpha-zero/BOT-visibility targets are published; radar still protects this Ghost.
            assert!(runtime.published_targets.is_empty());
            TAKEOVER_SLOT.store(2, Ordering::Relaxed);
            runtime.sync_radar(&[source()], &[]).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![201], vec![1_u64 << 2])));
            TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
            runtime.sync_radar(&[source()], &[]).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
            TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
            runtime.sync_radar(&[source()], &[]).unwrap();
            runtime.remove_player(2).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
            runtime.sync_radar(&[source()], &[]).unwrap();
            runtime.remove_player(1).unwrap();
            assert!(runtime.is_clean());
        }

        #[test]
        fn ct_takeover_preserves_name_override_and_transmit_then_restores_on_death() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            let mut names = crate::identification::Identification::default();
            let mut runtime = GhostRuntime::default();
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".to_owned())]);
            assert!(receiver_hidden());
            MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
            TAKEOVER_SLOT.store(2, Ordering::Relaxed);
            assert_eq!(LivePlayer::resolve(2), Some(participant(2)));
            sync(&mut runtime, &mut names);
            assert!(
                MOCK_PLAYER_ID_CALLS.lock().unwrap().is_empty(),
                "a live takeover must not restore the override to zero"
            );
            assert!(receiver_hidden());
            TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "0".to_owned())]);
            assert!(!receiver_hidden());
        }

        #[test]
        fn ct_takeover_without_a_lease_gets_override_but_stale_owner_and_fake_client_do_not() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            TAKEOVER_SLOT.store(2, Ordering::Relaxed);
            let mut names = crate::identification::Identification::default();
            let mut runtime = GhostRuntime::default();
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".to_owned())]);
            assert!(receiver_hidden());
            MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
            STALE_OWNER.store(true, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "0".to_owned())]);
            assert!(!receiver_hidden());
            MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
            STALE_OWNER.store(false, Ordering::Relaxed);
            FAKE_RECEIVER.store(true, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert!(MOCK_PLAYER_ID_CALLS.lock().unwrap().is_empty());
            assert!(
                receiver_hidden(),
                "BOTs still receive the entity-hide policy, not a client ConVar override"
            );
        }

        #[test]
        fn a_live_ghost_takeover_remains_an_identification_and_transmit_source() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            TAKEOVER_SLOT.store(1, Ordering::Relaxed);
            assert_eq!(LivePlayer::resolve(1), Some(participant(1)));
            let mut names = crate::identification::Identification::default();
            let mut runtime = GhostRuntime::default();
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".to_owned())]);
            assert!(receiver_hidden());
            MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
            STALE_OWNER.store(true, Ordering::Relaxed);
            sync(&mut runtime, &mut names);
            assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "0".to_owned())]);
            assert!(!receiver_hidden());
        }

        #[test]
        fn sync_radar_merges_and_clears_extra_hidden_pawns() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _scene = Scene::install();
            let mut runtime = GhostRuntime::default();

            runtime.sync_radar(&[source()], &[(2, 202)]).unwrap();
            assert_eq!(
                MOCK_RADAR_CALLS.lock().unwrap().last(),
                Some(&(vec![201, 202], vec![1_u64 << 2, u64::MAX]))
            );

            runtime.sync_radar(&[], &[(2, 202)]).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![202], vec![u64::MAX])));

            runtime.sync_radar(&[], &[]).unwrap();
            assert_eq!(MOCK_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
            assert!(runtime.is_clean());
        }
    }

    #[test]
    fn attack_and_use_buttons_do_not_override_a_hidden_pose_but_reload_does() {
        let settings = GhostSettings::default();
        for buttons in [IN_ATTACK, IN_ATTACK2, IN_USE, IN_ATTACK | IN_USE] {
            let mut state = GhostState::default();
            let input = frame(buttons, FL_ONGROUND, false, Vec3 { x: 0.0, y: 0.0, z: 0.0 });
            assert_eq!(state.alpha_v2(settings, input, 1.0), 0);
        }
        for (buttons, weapon_reloading) in [(IN_RELOAD, false), (0, true)] {
            let mut state = GhostState::default();
            let input = frame(buttons, FL_ONGROUND, weapon_reloading, Vec3 { x: 0.0, y: 0.0, z: 0.0 });
            assert_eq!(state.alpha_v2(settings, input, 1.0), settings.normal_alpha);
        }
    }

    #[test]
    fn ghost_effect_update_boosts_backwards_crouch_hop_and_holds_landing_stealth() {
        use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        static BUTTONS: AtomicU64 = AtomicU64::new(0);
        static FLAGS: AtomicI32 = AtomicI32::new(FL_ONGROUND | FL_DUCKING);
        static YAW_BITS: AtomicU64 = AtomicU64::new(0);
        static VEL: Mutex<Vec3> = Mutex::new(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
        static APPLIED: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());
        static STAMINA_WRITES: Mutex<Vec<f64>> = Mutex::new(Vec::new());

        unsafe extern "C" fn mock_buttons(_: i32, _: i32) -> u64 {
            BUTTONS.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn mock_flags(_: i32) -> i32 {
            FLAGS.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn mock_active_weapon(_: i32) -> i32 {
            -1
        }
        unsafe extern "C" fn mock_valid(_: i32) -> bool {
            false
        }
        unsafe extern "C" fn mock_vel(_: i32) -> Vec3 {
            *VEL.lock().unwrap()
        }
        unsafe extern "C" fn mock_set_vel(_: i32, v: &Vec3) {
            APPLIED.lock().unwrap().push(*v);
            *VEL.lock().unwrap() = *v;
        }
        unsafe extern "C" fn mock_angles(_: i32) -> Vec3 {
            Vec3 {
                x: 0.0,
                y: f32::from_bits(YAW_BITS.load(Ordering::Relaxed) as u32),
                z: 0.0,
            }
        }
        unsafe extern "C" fn mock_offset(_: &Str, _: &Str) -> i32 {
            8
        }
        unsafe extern "C" fn mock_to_ptr(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn mock_to_handle(ptr: usize) -> i32 {
            ptr as i32
        }
        unsafe extern "C" fn mock_get_schema(ptr: usize, _: &Str, field: &Str, _: i32) -> i64 {
            if ptr == 201 && field.as_str() == "m_pMovementServices" { 901 } else { 0 }
        }
        unsafe extern "C" fn mock_set_float(ptr: usize, _: &Str, field: &Str, value: f64, _: bool, _: i32) {
            if ptr == 901 && field.as_str() == "m_flStamina" {
                STAMINA_WRITES.lock().unwrap().push(value);
            }
        }

        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_GetClientButtons = None;
                    s2sdk::__s2sdk_GetClientFlags = None;
                    s2sdk::__s2sdk_GetClientActiveWeapon = None;
                    s2sdk::__s2sdk_IsValidEntHandle = None;
                    s2sdk::__s2sdk_GetClientAbsVelocity = None;
                    s2sdk::__s2sdk_SetClientAbsVelocity = None;
                    s2sdk::__s2sdk_GetClientEyeAngles = None;
                    s2sdk::__s2sdk_GetSchemaOffset = None;
                    s2sdk::__s2sdk_EntHandleToEntPointer = None;
                    s2sdk::__s2sdk_EntPointerToEntHandle = None;
                    s2sdk::__s2sdk_GetEntSchema2 = None;
                    s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
                }
                APPLIED.lock().unwrap().clear();
                STAMINA_WRITES.lock().unwrap().clear();
            }
        }

        let _restore = Restore;
        unsafe {
            s2sdk::__s2sdk_GetClientButtons = Some(mock_buttons);
            s2sdk::__s2sdk_GetClientFlags = Some(mock_flags);
            s2sdk::__s2sdk_GetClientActiveWeapon = Some(mock_active_weapon);
            s2sdk::__s2sdk_IsValidEntHandle = Some(mock_valid);
            s2sdk::__s2sdk_GetClientAbsVelocity = Some(mock_vel);
            s2sdk::__s2sdk_SetClientAbsVelocity = Some(mock_set_vel);
            s2sdk::__s2sdk_GetClientEyeAngles = Some(mock_angles);
            s2sdk::__s2sdk_GetSchemaOffset = Some(mock_offset);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(mock_to_ptr);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(mock_to_handle);
            s2sdk::__s2sdk_GetEntSchema2 = Some(mock_get_schema);
            s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(mock_set_float);
        }

        let settings = GhostSettings::default();
        let mut tracker = PlayerTracker::default();
        tracker.connect(1);
        let id = tracker.spawn(1, 1, 201).unwrap();
        let player = LivePlayer {
            slot: 1,
            controller_handle: 101,
            pawn_handle: id.pawn_handle as i32,
        };
        let mut effect = GhostEffect::default();

        // Grounded crouched tick before jump.
        BUTTONS.store(IN_DUCK | IN_BACK, Ordering::Relaxed);
        FLAGS.store(FL_ONGROUND | FL_DUCKING, Ordering::Relaxed);
        *VEL.lock().unwrap() = STILL;
        assert_eq!(effect.update(player, settings, 1.00, true), 0);

        // Takeoff backwards while crouched -> boosted to (-260, 0) and stays alpha 0 on first air tick.
        BUTTONS.store(IN_DUCK | IN_BACK | IN_JUMP, Ordering::Relaxed);
        FLAGS.store(0, Ordering::Relaxed);
        *VEL.lock().unwrap() = Vec3 { x: -30.0, y: 0.0, z: 240.0 };
        assert_eq!(effect.update(player, settings, 1.02, true), 0);
        assert!(effect.fully_invisible());
        assert_eq!(*APPLIED.lock().unwrap(), [Vec3 { x: -260.0, y: 0.0, z: 240.0 }]);
        assert_eq!(*STAMINA_WRITES.lock().unwrap(), [0.0]);

        // Landing while holding crouch stays invisible throughout grace window even above reveal threshold.
        FLAGS.store(FL_ONGROUND | FL_DUCKING, Ordering::Relaxed);
        *VEL.lock().unwrap() = Vec3 { x: -240.0, y: 0.0, z: 0.0 };
        assert_eq!(effect.update(player, settings, 1.40, true), 0);
        assert!(effect.fully_invisible());

        // When can_boost == false, velocity is left untouched even on crouch jump takeoff.
        APPLIED.lock().unwrap().clear();
        FLAGS.store(0, Ordering::Relaxed);
        *VEL.lock().unwrap() = Vec3 { x: -40.0, y: 0.0, z: 240.0 };
        effect.update(player, settings, 1.45, false);
        assert!(APPLIED.lock().unwrap().is_empty());

        // Forward crouch-hop under default Backwards direction does not boost and reveals by speed.
        FLAGS.store(FL_ONGROUND | FL_DUCKING, Ordering::Relaxed);
        BUTTONS.store(IN_DUCK | IN_FORWARD, Ordering::Relaxed);
        *VEL.lock().unwrap() = STILL;
        effect.update(player, settings, 2.00, true);
        BUTTONS.store(IN_DUCK | IN_FORWARD | IN_JUMP, Ordering::Relaxed);
        FLAGS.store(0, Ordering::Relaxed);
        *VEL.lock().unwrap() = Vec3 { x: 160.0, y: 0.0, z: 240.0 };
        assert_eq!(effect.update(player, settings, 2.02, true), 102);
        assert!(APPLIED.lock().unwrap().is_empty());

        // Backwards crouch-hop then spinning 180 degrees mid-air to face travel direction breaks stealth immediately.
        FLAGS.store(FL_ONGROUND | FL_DUCKING, Ordering::Relaxed);
        BUTTONS.store(IN_DUCK | IN_BACK, Ordering::Relaxed);
        YAW_BITS.store(0.0f32.to_bits() as u64, Ordering::Relaxed);
        *VEL.lock().unwrap() = STILL;
        effect.update(player, settings, 3.00, true);
        BUTTONS.store(IN_DUCK | IN_BACK | IN_JUMP, Ordering::Relaxed);
        FLAGS.store(0, Ordering::Relaxed);
        *VEL.lock().unwrap() = Vec3 { x: -30.0, y: 0.0, z: 240.0 };
        assert_eq!(effect.update(player, settings, 3.02, true), 0);
        YAW_BITS.store(180.0f32.to_bits() as u64, Ordering::Relaxed);
        assert_eq!(effect.update(player, settings, 3.05, true), 127);
    }
}
