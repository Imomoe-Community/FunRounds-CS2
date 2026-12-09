// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    fault::{Fault, Mechanism, PlayerFailure, PlayerResult, Scope},
    game::{FrozenView, LivePlayer, live_entity_pointer},
    runtime::{
        leases::{Lease, Leases, Resource},
        potato_mine::{self, Fuse},
    },
    s2sdk,
};
use funrounds_core::{InspectEdge, PlayerIdentity, PlayerTask};
use plugify::{Str, Vec3, Vec4};

pub(crate) mod chicken_pose;
pub(crate) mod death_presentation;
pub(crate) mod disguise;
pub(crate) mod equipment;
mod ghost;
mod movement;
mod recoil;
mod render;
mod silhouette_glow;
#[cfg(test)]
mod tests;
mod third_person;
pub(crate) mod transmit;
mod view;
mod vitals;
pub(crate) mod weapon_rules;

pub(crate) use ghost::{GhostBreathSource, GhostRuntime, visibility_probe as ghost_visibility_probe};
pub(crate) use movement::TemporaryMovementOwner;
use movement::*;
pub(crate) use recoil::{firearm_event, recoil_shake_probe};
pub(crate) use render::{BodyRender, body_probe as body_render_probe, carried_renderables, probe as translucent_probe};
pub(crate) use silhouette_glow::{
    SilhouetteGlowRuntime, TargetSnapshot as SilhouetteTargetSnapshot, ViewerSnapshot as SilhouetteViewerSnapshot, probe as silhouette_glow_probe,
    spectated_target_pawn as silhouette_glow_spectated_target_pawn,
};
pub(crate) use third_person::{
    Placement as CameraPlacement, ThirdPerson, discard_map_targets as discard_third_person_map_targets, probe as third_person_probe,
    probe_camera as disguise_camera_probe,
};
pub(crate) use view::{crosshair_probe, fov_probe, hide_all_hud_probe, is_scoped_weapon, no_scope_probe};
pub(crate) use vitals::read_max_health;
use vitals::*;
pub(crate) use weapon_rules::{fast_switch_probe, single_shot_probe};

pub(crate) fn c4_removal_probe() -> crate::capability::Probe {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetClientWeapons, __s2sdk_RemoveWeapon, __s2sdk_IsValidEntHandle, __s2sdk_GetEntityClassname,
        __s2sdk_RemoveEntity, __s2sdk_GetEntityOwner, __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchema2,
    );
    probe.schema("CEntityInstance", "m_pEntity");
    probe.schema("CEntityIdentity", "m_flags");
    probe
}

#[unsafe(no_mangle)]
pub(crate) static mut __s2sdk_GetWeaponItemDefinition: Option<unsafe extern "C" fn(i32) -> u16> = None;

// The current Effect already owns the exact player life and round.
struct TimedChicken {
    until: f32,
}

pub struct Effect {
    pub attributes: funrounds_core::LifeAttributes,
    mode_id: String,
    pub identity: PlayerIdentity,
    pub round: funrounds_core::RoundGeneration,
    pub(crate) state: funrounds_core::v2::ResolvedPlayerState,
    pub(crate) layers: crate::runtime::player_overlay::LifeLayers,
    landed_grounded: Option<bool>,
    footsteps_suppressed: bool,
    player: LivePlayer,

    health: i32,
    armor: i32,
    max_health: Option<i32>,
    max_health_restore: Option<VitalRestore<i32>>,
    helmet: bool,
    gravity: f32,
    gravity_written: Option<f32>,
    gravity_relinquished: bool,
    temporary_movement: Option<TemporaryMovement>,
    movement_hold: Option<f32>,
    ice_view: Option<FrozenView>,
    attack_hold_until: Option<f32>,
    movement_wait_for_release: u64,
    was_on_ladder: bool,
    speed: f32,
    base_speed: f32,
    speed_written: Option<crate::game::VelocityWrite>,
    overlay_speed_sync: bool,
    speed_relinquished: bool,
    round_movement: funrounds_core::MovementScale,
    pub(crate) blocks_move_input: bool,
    movement_scale: Option<funrounds_core::MovementScale>,
    devour_speed_scale: Option<f32>,
    next_decay: f32,
    pub(crate) overlay_body_restore_pending: bool,
    unfinished_recomposition: Option<Box<OverlayRollback>>,
    color: Option<OwnedRgb>,
    replacement: Option<equipment::EquipmentReplacement>,
    overlay_weapons: Vec<equipment::OverlayWeapon>,
    overlay_ground_knives: Vec<i32>,
    birth_ground_knives: u8,
    pub(crate) drawn_loadout_weapons: Vec<String>,
    vital_restores: Option<VitalRestores>,
    retirement: Retirement,
    pending_loadout: Option<PendingLoadout>,
    pub(crate) ground_knife_origin: Option<plugify::Vec3>,
    upgraded_weapon: Option<(i32, String, u16)>,
    translucent: Option<render::Translucent>,
    ghost: Option<ghost::GhostEffect>,
    view: view::ViewEffects,
    third_person: third_person::ThirdPerson,
    leases: Leases,
    chicken_body: chicken_pose::Body,
    timed_chicken: Option<TimedChicken>,
    pub(crate) potato_mine: Option<Fuse>,
    mine_retiring: bool,
    mine_inspect: InspectEdge,
    mine_disguise: Option<disguise::Disguise>,
    mine_movement: potato_mine::Movement,
    mine_scale: Option<(f32, f32)>,
    pub(crate) launcher: crate::runtime::launcher::Input,
    weapon_rules: weapon_rules::WeaponRules,
}

#[derive(Default, PartialEq, Eq)]
enum Retirement {
    #[default]
    Active,
    AbortedBirth {
        connection: PlayerIdentity,
    },
    PawnProperties,
}

#[derive(Clone)]
struct PendingLoadout {
    mode_id: String,
    loadout: funrounds_core::v2::LoadoutPack,
    team: s2sdk::CSTeam,
    remaining: Vec<equipment::EquipmentRequest>,
}

impl Effect {
    pub fn capture(
        player: LivePlayer,
        identity: PlayerIdentity,
        round: funrounds_core::RoundGeneration,
        mode: &funrounds_core::v2::Mode,
        attributes: funrounds_core::LifeAttributes,
        state: funrounds_core::v2::ResolvedPlayerState,
        layers: crate::runtime::player_overlay::LifeLayers,
    ) -> PlayerResult<Self> {
        let color = state.visual.rgba.map(|_| {
            let color = s2sdk::GetClientRenderColor(player.slot);
            OwnedRgb {
                original: [color.x, color.y, color.z],
                written: [None; 3],
            }
        });
        Ok(Self {
            attributes,
            mode_id: mode.id.clone(),
            identity,
            round,
            state: state.clone(),
            layers,
            landed_grounded: None,
            footsteps_suppressed: false,
            player,

            health: s2sdk::GetClientHealth(player.slot),
            armor: s2sdk::GetClientArmor(player.slot),
            max_health: (state.modifiers.health > attributes.health)
                .then(|| read_max_health(player).map_err(|error| PlayerFailure::failed("loadout.snapshot", error)))
                .transpose()?,
            max_health_restore: None,
            helmet: player.helmet().map_err(|error| PlayerFailure::failed("loadout.snapshot", error))?,
            gravity: s2sdk::GetClientGravity(player.slot),
            gravity_written: None,
            gravity_relinquished: false,
            temporary_movement: None,
            movement_hold: None,
            ice_view: None,
            attack_hold_until: None,
            movement_wait_for_release: 0,
            was_on_ladder: false,
            speed: s2sdk::GetClientSpeed(player.slot),
            base_speed: state.modifiers.speed,
            speed_written: None,
            overlay_speed_sync: false,
            speed_relinquished: false,
            round_movement: Default::default(),
            blocks_move_input: false,
            movement_scale: None,
            devour_speed_scale: None,
            next_decay: s2sdk::GetGameTime() + state.mechanisms.health_decay.map_or(f32::INFINITY, |decay| decay.interval),
            overlay_body_restore_pending: false,
            unfinished_recomposition: None,
            color,
            replacement: None,
            overlay_weapons: Vec::new(),
            overlay_ground_knives: Vec::new(),
            birth_ground_knives: 0,
            drawn_loadout_weapons: Vec::new(),
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: state.visual.ghost.map(|_| render::Translucent::new(player, identity, round)),
            ghost: None,
            view: view::ViewEffects::capture(player, identity, round, state.visual)?,
            third_person: third_person::ThirdPerson::default(),
            leases: Leases::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_retiring: false,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: weapon_rules::WeaponRules::default(),
        })
    }

    pub(crate) fn takeover(&mut self, player: LivePlayer, identity: PlayerIdentity, round: funrounds_core::RoundGeneration) -> Result<(), Fault> {
        if self.round != round || self.identity.pawn_handle != identity.pawn_handle || player.pawn_handle as u32 != identity.pawn_handle {
            return Err(Fault::cancelled("effect pawn changed during bot takeover"));
        }
        // A takeover may replace the controller while retaining this exact pawn.
        // Move the lease to the new current LivePlayer before trying to restore it.
        self.launcher.clear();
        self.launcher = Default::default();
        if self.potato_mine.is_some() || self.mine_retiring {
            self.restore_presentation(Scope::Mechanism(Mechanism::PotatoMine))?;
        }
        self.mine_inspect = Default::default();
        self.release_ice()?;
        let old_task = self.lease_task();
        let camera = self.leases.held(old_task, Resource::Camera);
        let render = self.leases.held(old_task, Resource::RenderTransmit);
        let movement = self.leases.held(old_task, Resource::Movement);
        self.leases.retire(old_task);
        self.player = player;
        self.identity = identity;
        self.third_person.reset_creation_refusal();
        for lease in [camera, render, movement].into_iter().flatten() {
            self.leases.claim(Lease {
                task: self.lease_task(),
                ..lease
            });
        }
        self.movement_wait_for_release |= (1 << 1) | (1 << 5);
        self.release_temporary_movement()?;
        self.weapon_rules.takeover(player, false, self.state.loadout.ammo);
        if let Some(translucent) = &mut self.translucent {
            translucent.takeover(player, identity, round)?;
        }
        if let Some(ghost) = &mut self.ghost {
            ghost.reset();
        }
        if let Err(fault) = self.view.takeover(player, identity, round, self.state.visual.fov) {
            if !matches!(fault.scope, Scope::Operation(_)) {
                return Err(fault);
            }
            crate::logging::warning("player", i64::from(player.slot), "fov_takeover", &fault.to_string());
        }
        if let Some(timed) = &mut self.timed_chicken {
            timed.until = 0.0;
        }
        self.chicken_body.takeover(player, identity, round)?;
        self.attack_hold_until = None;
        self.weapon_rules.release_attack_hold();
        if let Some(until) = &mut self.movement_hold {
            *until = 0.0;
        }
        self.release_inactive_recipe_controls();
        self.leases.release_owner(self.lease_task(), Mechanism::VisualInvisibility);
        Ok(())
    }

    pub fn update_view(&mut self, now: f32, round: funrounds_core::RoundGeneration) -> Result<Option<i32>, Fault> {
        self.view
            .update(self.player, self.identity, round, self.state.mechanisms.no_scope.is_some())?;
        self.update_fixed_gravity_after_ladder()?;
        if let Some(disguise) = &mut self.mine_disguise {
            disguise.update_hidden_render(self.player, self.identity, round)?;
        }
        if self.is_chicken()
            && let Err(error) = self.chicken_body.update_hidden_render(self.player, self.identity, round)
        {
            if self.state.mechanisms.chicken_pose.is_some() {
                return Err(error);
            }
            self.fail_timed_chicken(error);
        }
        let full = self.full_attack_gate(now);
        let fan = self.state.mechanisms.knife_fan;
        let weapon = self
            .weapon_rules
            .update_attack_gate(self.player, self.state.mechanisms.no_scope.is_some(), full, fan.is_some());
        Ok(fan.and_then(|settings| self.weapon_rules.sample_knife_fan(self.player, settings, weapon, full.is_some(), now)))
    }

    pub(crate) fn update_fast_switch<'a>(
        &'a mut self,
        player: LivePlayer,
        deadlines: impl FnOnce(i32) -> weapon_rules::AttackDeadlines<'a>,
    ) -> Result<(), Fault> {
        let launcher = &mut self.launcher;
        let view = &mut self.view;
        self.weapon_rules.update_fast_switch(player, |weapon| {
            let [primary, secondary] = deadlines(weapon);
            [launcher.deadline(weapon).or(primary), view.secondary_deadline(weapon).or(secondary)]
        })
    }

    pub(crate) fn fire_rate(&mut self) -> &mut weapon_rules::fire_rate::State {
        &mut self.weapon_rules.fire_rate
    }

    pub(crate) fn effective_ammo(&self) -> funrounds_core::Ammo {
        self.weapon_rules.effective_ammo(self.state.loadout.ammo)
    }

    pub(crate) fn weapon_rules(&mut self) -> &mut weapon_rules::WeaponRules {
        &mut self.weapon_rules
    }

    pub(crate) fn holds_primary_attack(&self, weapon: i32) -> bool {
        self.weapon_rules.holds_primary(weapon)
    }

    pub(crate) fn is_chicken(&self) -> bool {
        self.chicken_body.applied_to(self.player.pawn_handle)
    }

    pub(crate) fn retain_chicken_death_render(&mut self, death: &mut death_presentation::DeathPresentation) {
        if let Some(body) = self.chicken_body.take_death_render() {
            death.retain_body(body, Mechanism::ChickenPose);
        }
    }

    pub(crate) fn retain_stasis_death_render(&mut self, death: &mut death_presentation::DeathPresentation) {
        if let Some(body) = self.translucent.as_mut().and_then(render::Translucent::detach_body) {
            death.retain_body(body, Mechanism::TemporalStasis);
        }
    }

    pub(crate) fn request_timed_chicken(&mut self, until: f32) -> bool {
        if self.timed_chicken.is_some() {
            return false;
        }
        self.third_person.retry_creation(Mechanism::ChickenPose);
        self.timed_chicken = Some(TimedChicken { until });
        true
    }

    pub(crate) fn cancel_timed_chicken(&mut self) {
        if let Some(lease) = &mut self.timed_chicken {
            lease.until = 0.0;
        }
    }

    fn fail_timed_chicken(&mut self, error: Fault) {
        crate::logging::emit!(Debug, "player", "target_chicken cancelled slot={}: {error}", self.player.slot);
        self.cancel_timed_chicken();
    }

    pub(crate) fn presentation_needs_update(&self, now: f32) -> bool {
        let timed = self.timed_chicken.as_ref();
        if self.mine_retiring || timed.is_some_and(|lease| now >= lease.until) {
            return true;
        }
        let chicken = self.state.mechanisms.chicken_pose.is_some() || timed.is_some();
        let owner = if self.mine_disguise.is_some() {
            Mechanism::PotatoMine
        } else if chicken {
            Mechanism::ChickenPose
        } else if self.state.visual.third_person.is_some() {
            Mechanism::ThirdPerson
        } else {
            // A cancelled request can still owe a partially created camera.
            return !self.third_person.is_clean();
        };
        if self.third_person.creation_refused(owner) {
            return false;
        }
        self.third_person.needs_update(self.player)
            || ((chicken || self.mine_disguise.is_some())
                && !self.third_person.is_clean()
                && self.mine_disguise.as_ref().map_or_else(
                    || {
                        self.chicken_body
                            .needs_update(self.player, now, self.state.mechanisms.chicken_pose.unwrap_or_default())
                    },
                    |disguise| disguise.static_needs_update(self.player, potato_mine::VISUAL_CENTER_Z),
                ))
    }

    pub(crate) fn set_devour_speed_scale(&mut self, scale: Option<f32>) {
        if self.devour_speed_scale != scale {
            self.devour_speed_scale = scale;
            self.overlay_speed_sync = true;
        }
    }

    fn devour_captured(&self) -> bool {
        self.leases
            .held(self.lease_task(), Resource::FireGate)
            .is_some_and(|lease| lease.owner == Mechanism::Devour)
    }

    pub(crate) fn acquire_devour_leases(&mut self) -> bool {
        let task = self.lease_task();
        let mut claimed = Vec::new();
        for resource in [Resource::Camera, Resource::Movement, Resource::RenderTransmit, Resource::FireGate] {
            let lease = Lease {
                task,
                resource,
                owner: Mechanism::Devour,
            };
            if !self.leases.claim(lease) {
                for rollback in claimed {
                    self.leases.release(rollback);
                }
                return false;
            }
            claimed.push(lease);
        }
        self.weapon_rules.update_attack_gate(
            self.player,
            self.state.mechanisms.no_scope.is_some(),
            Some(weapon_rules::FullAttackGate::Rolling(Mechanism::Devour)),
            false,
        );
        true
    }

    pub(crate) fn release_devour_leases(&mut self) {
        self.weapon_rules.restore_rolling_attacks(Mechanism::Devour);
        self.leases.release_owner(self.lease_task(), Mechanism::Devour);
    }

    fn lease_task(&self) -> PlayerTask {
        PlayerTask {
            round: self.round,
            player: self.identity,
        }
    }

    fn restore_camera(&mut self) -> Result<(), Fault> {
        self.third_person.restore()?;
        if self.third_person.is_clean()
            && let Some(lease) = self.leases.held(self.lease_task(), Resource::Camera)
            && lease.owner != Mechanism::Devour
        {
            self.leases.release(lease);
        }
        Ok(())
    }

    fn present_camera(&mut self, placement: third_person::Placement, current: &impl Fn() -> bool) -> Result<(), Fault> {
        if !current() {
            return Err(Fault::cancelled("camera life changed before lease acquisition"));
        }
        let task = self.lease_task();
        let owner = placement.owner();
        if self.leases.held(task, Resource::Camera).is_some_and(|lease| lease.owner != owner) {
            self.restore_camera()?;
        }
        let lease = Lease {
            task,
            resource: Resource::Camera,
            owner,
        };
        if !self.leases.claim(lease) {
            return Err(Fault::cancelled("previous camera owner is still restoring its view"));
        }
        let result = self.third_person.update(self.player, placement, current);
        if self.third_person.is_clean() {
            self.leases.release(lease);
        }
        result
    }

    pub(crate) fn update_presentation(&mut self, current: impl Fn() -> bool) -> Result<(), Fault> {
        if self.mine_retiring {
            self.restore_presentation(Scope::Operation("potato_mine.retire"))?;
            if self.mine_retiring {
                return Ok(());
            }
        }
        if let Some(settings) = self.state.mechanisms.potato_mine.filter(|_| self.potato_mine.is_some()) {
            return self.present_potato_mine(settings, current);
        }
        if self.state.mechanisms.chicken_pose.is_some() {
            if self.timed_chicken.as_ref().is_some_and(|lease| s2sdk::GetGameTime() >= lease.until) {
                self.timed_chicken = None;
            }
            return self.present_chicken(current);
        }
        if self.timed_chicken.is_some() {
            if !current() {
                return Err(Fault::cancelled("target chicken life changed before presentation"));
            }
            let now = s2sdk::GetGameTime();
            if self.timed_chicken.as_ref().is_some_and(|lease| now < lease.until) {
                let initial = !self.is_chicken();
                // A chicken that another owner created has no restorable model in this Effect.
                if initial && s2sdk::GetEntityModel(self.player.pawn_handle).as_str() == chicken_pose::MODEL {
                    self.timed_chicken = None;
                    crate::logging::emit!(Debug, "player", "target_chicken skipped slot={} external model", self.player.slot);
                    return Ok(());
                }
                let prepared = if initial { self.prepare_timed_chicken_render(now) } else { Ok(()) };
                match prepared.and_then(|()| self.present_chicken(&current)) {
                    Ok(()) => return Ok(()),
                    Err(error) if error.scope == Scope::Global => return Err(error),
                    Err(error) => self.fail_timed_chicken(error),
                }
            }
            self.restore_presentation(Scope::Operation("target_chicken.restore"))?;
            if !self.third_person.is_clean() || !self.chicken_body.is_clean() {
                return Ok(());
            }
            self.timed_chicken = None;
            self.release_inactive_recipe_controls();
            if current()
                && let Err(error) = self.update_translucent(now, self.round)
            {
                crate::logging::emit!(Warn, "player", "target_chicken render return pending slot={}: {error}", self.player.slot);
            }
            return Ok(());
        }
        if let Some(settings) = self.state.visual.third_person {
            self.present_camera(third_person::Placement::ThirdPerson(settings), &current)
        } else {
            self.restore_camera()
        }
    }

    pub(crate) fn sample_mine_inspect(&mut self, input: i32) -> bool {
        matches!(input, 0 | 1) && self.mine_inspect.update(input == 1)
    }

    pub(crate) fn request_mine(&mut self) -> bool {
        const INSPECT: Resource = Resource::InspectKey;
        if self.mine_retiring
            || equipment::active_knife(self.player).is_none()
            || !self.can_hold_movement()
            || [
                INSPECT,
                Resource::Camera,
                Resource::RenderTransmit,
                Resource::FireGate,
                Resource::Movement,
            ]
            .into_iter()
            .any(|resource| !self.recipe_resource_free(resource))
        {
            return false;
        }
        self.leases.claim(Lease {
            task: self.lease_task(),
            resource: INSPECT,
            owner: Mechanism::PotatoMine,
        });
        self.third_person.retry_creation(Mechanism::PotatoMine);
        self.potato_mine = Some(Fuse::Requested);
        true
    }

    #[cfg(test)]
    pub(crate) fn root_mine_movement_fixture(&mut self, now: f32, delay: f32) -> Result<(), Fault> {
        self.leases.claim(Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner: Mechanism::PotatoMine,
        });
        self.mine_movement.freeze(self.player.pawn_handle)?;
        self.potato_mine = Some(Fuse::rooted_at(now, delay));
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn root_mine_fixture_with_scale(&mut self, now: f32) -> Result<(), Fault> {
        self.leases.claim(Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner: Mechanism::PotatoMine,
        });
        self.root_mine_movement()?;
        self.potato_mine = Some(Fuse::rooted_at(now, 1.0));
        Ok(())
    }

    pub(crate) fn cancel_unstarted_mine(&mut self) {
        self.potato_mine = None;
        let task = self.lease_task();
        for resource in [Resource::InspectKey, Resource::RenderTransmit, Resource::FireGate, Resource::Movement] {
            self.leases.release(Lease {
                task,
                resource,
                owner: Mechanism::PotatoMine,
            });
        }
        // The camera lease belongs to restore_camera if a native handle was acquired.
    }

    fn present_potato_mine(&mut self, settings: funrounds_core::v2::PotatoMineSettings, current: impl Fn() -> bool) -> Result<(), Fault> {
        use potato_mine::{MODEL, VISUAL_CENTER_Z, VISUAL_SCALE};
        let owner = Mechanism::PotatoMine;
        let rooting = matches!(self.potato_mine, Some(Fuse::Requested));
        let task = self.lease_task();
        if rooting {
            if equipment::active_knife(self.player).is_none()
                || !self.can_hold_movement()
                || [Resource::Camera, Resource::RenderTransmit, Resource::FireGate, Resource::Movement]
                    .into_iter()
                    .any(|resource| !self.recipe_resource_free(resource))
            {
                self.cancel_unstarted_mine();
                return Ok(());
            }
            for resource in [Resource::RenderTransmit, Resource::FireGate, Resource::Movement] {
                self.leases.claim(Lease { task, resource, owner });
            }
        }
        if let Err(fault) = self.present_camera(third_person::Placement::PotatoEyes, &current) {
            if rooting {
                self.cancel_unstarted_mine();
            }
            return Err(fault);
        }
        let player = self.player;
        if !current() || LivePlayer::resolve(player.slot) != Some(player) {
            if rooting {
                self.cancel_unstarted_mine();
            }
            return Err(Fault::cancelled("mine life changed during camera setup"));
        }
        if rooting && !self.third_person.owns_view(player) {
            // An existing external view may take priority; the request owns no pawn writes yet.
            self.cancel_unstarted_mine();
            return Ok(());
        }
        if rooting {
            if !self.can_hold_movement() {
                self.restore_presentation(Scope::Mechanism(owner))?;
                return Ok(());
            }
            potato_mine::ensure_fire_gate()?;
            self.root_mine_movement()?;
        }
        let presentation = self.mine_disguise.get_or_insert_with(|| disguise::Disguise::new(owner)).present_static(
            player,
            task,
            MODEL,
            VISUAL_CENTER_Z,
            VISUAL_SCALE,
            &current,
        );
        if let Err(error) = presentation {
            if rooting && matches!(error.scope, Scope::Operation(_)) && current() {
                self.mine_retiring = true;
                self.restore_presentation(Scope::Operation("potato_mine.restore"))
                    .map_err(|fault| fault.context(error.to_string()))?;
            }
            return Err(error);
        }
        if rooting {
            self.weapon_rules
                .update_attack_gate(player, false, Some(weapon_rules::FullAttackGate::Rolling(Mechanism::PotatoMine)), false);
            self.potato_mine = Some(Fuse::rooted_at(s2sdk::GetGameTime(), settings.arm_seconds));
        }
        Ok(())
    }

    fn prepare_timed_chicken_render(&mut self, now: f32) -> Result<(), Fault> {
        let mut base = self
            .state
            .visual
            .rgba
            .map(|rgba| rgba[3])
            .or_else(|| self.state.visual.ghost.map(|ghost| ghost.normal_alpha));
        if let Some(render) = &mut self.translucent {
            // Return human-body writes before the chicken renderer captures the same fields,
            // but keep the still-active demands for the proxy and for the return to human.
            render.restore_render_writes().map_err(|error| render.restore_fault(error))?;
            base = render.visual_alpha(now, base, || self.player.pawn_controller().is_some());
        }
        self.chicken_body.set_visual_hidden(base == Some(0))
    }

    fn present_chicken(&mut self, current: impl Fn() -> bool) -> Result<(), Fault> {
        use third_person::Placement;
        self.present_camera(Placement::ChickenEyes, &current)?;
        if !self.third_person.owns_view(self.player) {
            // The host's view wins until it lets go; no body lease has been acquired here.
            return Ok(());
        }
        if !current() || LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("chicken pose identity changed after camera creation"));
        }
        if !self.leases.claim(Lease {
            task: self.lease_task(),
            resource: Resource::RenderTransmit,
            owner: Mechanism::ChickenPose,
        }) {
            return Err(Fault::cancelled("chicken pose could not acquire the render lease"));
        }
        self.chicken_body
            .set_chicken(self.player)
            .map_err(|error| Fault::mechanism(Mechanism::ChickenPose, error))?;
        let settings = self.state.mechanisms.chicken_pose.unwrap_or_default();
        self.chicken_body.update_visual(self.player, settings.walk_speed, &current)?;
        self.chicken_body.update_hidden_render(self.player, self.identity, self.round)?;
        if let Err(fault) = self.chicken_body.update_accessory(self.player, &current) {
            if !matches!(fault.scope, Scope::Operation(_)) {
                return Err(fault);
            }
            crate::logging::warning("player", i64::from(self.player.slot), "chicken_accessory", &fault.to_string());
        }
        if !current() {
            return Err(Fault::cancelled("chicken pose identity changed during presentation"));
        }
        self.chicken_body.sync_audience(self.player)?;
        self.chicken_body.sync_footsteps(self.player, settings.suppress_footsteps)?;
        self.chicken_body
            .play_call(self.player, s2sdk::GetGameTime(), settings.call_cooldown_seconds);
        Ok(())
    }

    pub fn release_inactive_weapon_gates(&mut self, round: funrounds_core::RoundGeneration, now: f32) -> Result<(), Fault> {
        self.weapon_rules
            .release_inactive_attack_hold(self.player, self.full_attack_gate(now), self.state.mechanisms.knife_fan.is_some());
        self.view.release_inactive_secondary(self.player, self.identity, round)
    }

    pub fn release_unowned_translucent_renderables(&mut self, round: funrounds_core::RoundGeneration) -> Result<(), Fault> {
        if let Some(translucent) = &mut self.translucent {
            translucent.release_unowned_renderables(round)?;
        }
        Ok(())
    }

    pub(crate) fn active_ghost(&self) -> Option<funrounds_core::v2::GhostSettings> {
        // The resolved pack contains the winning ghost override, including an
        // explicit clear. A team-filter miss must not reveal a lower layer.
        self.state.visual.ghost.filter(|settings| ghost_targets_slot(*settings, self.player.slot))
    }

    pub(crate) fn active_silhouette_glow(&self) -> Option<funrounds_core::v2::SilhouetteGlowSettings> {
        self.state.visual.silhouette_glow
    }

    pub(crate) fn disguise_proxy_handle(&self) -> Option<i32> {
        self.chicken_body
            .disguise_proxy()
            .or_else(|| self.mine_disguise.as_ref().and_then(|disguise| disguise.proxy()))
    }

    pub(crate) fn can_hold_movement(&self) -> bool {
        self.movement_hold.is_none()
            && s2sdk::GetEntityMoveType(self.player.pawn_handle) == s2sdk::MoveType::Walk
            && FrozenView::active(self.player.pawn_handle) == Some(false)
    }

    pub(crate) fn can_grant_movement_hold(&self) -> bool {
        self.recipe_resource_free(Resource::Movement) && self.can_hold_movement()
    }

    pub(crate) fn can_become_timed_chicken(&self, shared_fire: bool) -> bool {
        self.timed_chicken.is_none()
            && !self.is_chicken()
            && self.state.mechanisms.chicken_pose.is_none()
            && self.state.visual.third_person.is_none()
            && self.state.visual.rgba.is_none_or(|rgba| rgba[3] == u8::MAX)
            && self.state.mechanisms.potato_mine.is_none()
            && !self.state.mechanisms.silent_footsteps
            && [Resource::Camera, Resource::RenderTransmit]
                .into_iter()
                .all(|resource| self.recipe_resource_free(resource))
            && self.can_hold_fire(Mechanism::ChickenPose)
            && (shared_fire || self.recipe_resource_free(Resource::FireGate))
            && self.ghost.is_none()
            && self.active_ghost().is_none()
            && s2sdk::GetEntityModel(self.player.pawn_handle).as_str() != chicken_pose::MODEL
    }

    pub(crate) fn recipe_resource_owner(&self, resource: Resource) -> Option<Mechanism> {
        self.leases.held(self.lease_task(), resource).map(|lease| lease.owner)
    }

    pub(crate) fn hud_effects(&self) -> [(&'static str, Option<f32>); 3] {
        [
            (
                "hud.effect.invisible",
                self.translucent.as_ref().and_then(render::Translucent::hidden_until),
            ),
            ("hud.effect.chicken", self.timed_chicken.as_ref().map(|chicken| chicken.until)),
            (
                "hud.effect.control",
                self.movement_hold.into_iter().chain(self.attack_hold_until).reduce(f32::max),
            ),
        ]
    }

    pub(crate) fn recipe_resource_free(&self, resource: Resource) -> bool {
        self.recipe_resource_owner(resource).is_none()
    }

    pub(crate) fn claim_recipe_resource(&mut self, lease: Lease) -> bool {
        self.recipe_resource_free(lease.resource) && self.leases.claim(lease)
    }

    pub(crate) fn release_recipe_resource(&mut self, lease: Lease) {
        self.leases.release(lease);
    }

    pub(crate) fn expire_recipe_holds(&mut self, now: f32) -> Result<(), Fault> {
        if self.ice_frozen() {
            return if self.attack_hold_until.is_none_or(|until| now >= until) {
                self.release_ice()
            } else {
                Ok(())
            };
        }
        let movement = self.expire_movement_hold(now);
        if self.attack_hold_until.is_some_and(|until| now >= until) {
            self.release_recipe_attack();
        }
        self.release_inactive_recipe_controls();
        movement
    }

    fn release_inactive_recipe_controls(&mut self) {
        let task = self.lease_task();
        if self.attack_hold_until.is_none()
            && let Some(lease) = self.leases.held(task, Resource::FireGate)
            && (lease.owner == Mechanism::TargetAttackHold || (lease.owner == Mechanism::ChickenPose && self.timed_chicken.is_none()))
        {
            self.leases.release(lease);
        }
    }

    pub(crate) fn release_recipe_attack(&mut self) {
        self.weapon_rules.release_full_attack_hold();
        self.attack_hold_until = None;
    }

    pub(crate) fn grant_movement_hold(&mut self, until: f32) -> Result<bool, Fault> {
        self.acquire_movement_hold(until, Mechanism::TargetMovementHold)
    }

    fn acquire_movement_hold(&mut self, until: f32, owner: Mechanism) -> Result<bool, Fault> {
        let pawn = self.player.pawn_handle;
        let lease = Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner,
        };
        if !self.can_grant_movement_hold() || !self.leases.claim(lease) {
            return Ok(false);
        }
        s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::None);
        if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None {
            self.leases.release(lease);
            return Err(Fault::operation_for_slot(
                "rules.movement_hold",
                self.player.slot,
                format!("pawn={pawn}: could not acquire movement hold"),
            ));
        }
        self.movement_hold = Some(until);
        Ok(true)
    }

    pub(crate) fn ice_frozen(&self) -> bool {
        self.ice_view.is_some()
    }

    pub(crate) fn can_freeze_with_ice(&self) -> bool {
        self.temporary_movement_owner().is_none()
            && self.can_grant_movement_hold()
            && self
                .recipe_resource_owner(Resource::FireGate)
                .is_none_or(|owner| owner == Mechanism::GrenadeLauncher)
    }

    pub(crate) fn freeze_with_ice(&mut self, until: f32, no_scope: bool) -> Result<bool, Fault> {
        let owner = Mechanism::GrenadeLauncherIce;
        if !self.acquire_movement_hold(until, owner)? {
            return Ok(false);
        }
        let player = self.player;
        let view = self.ice_view.insert(FrozenView::default());
        if let Err(error) = view.acquire(player.pawn_handle) {
            let mut fault = Fault::operation_for_slot("grenade_launcher.ice_view", player.slot, error);
            if let Err(restore) = self.release_ice() {
                fault = fault.context(restore.to_string());
            }
            return Err(fault);
        }
        // The frozen view may fail to apply; only hand off the launcher once it is ready.
        self.disarm_launcher();
        self.weapon_rules
            .update_attack_gate(player, no_scope, Some(weapon_rules::FullAttackGate::Rolling(owner)), false);
        let task = self.lease_task();
        self.leases.claim(Lease {
            task,
            resource: Resource::FireGate,
            owner,
        });
        self.attack_hold_until = Some(until);
        Ok(true)
    }

    fn release_ice(&mut self) -> Result<(), Fault> {
        let Some(view) = &mut self.ice_view else { return Ok(()) };
        let view = view.restore(self.player.pawn_handle).map_err(str::to_owned);
        let movement = self.release_movement_hold().map_err(|error| error.to_string());
        self.weapon_rules.restore_rolling_attacks(Mechanism::GrenadeLauncherIce);
        finish_rollback([view, movement].into_iter()).map_err(|error| {
            Fault::operation_for_slot(
                "grenade_launcher.ice_release",
                self.player.slot,
                format!("pawn={}: {error}", self.player.pawn_handle),
            )
        })?;
        self.attack_hold_until = None;
        self.ice_view = None;
        self.leases.release_owner(self.lease_task(), Mechanism::GrenadeLauncherIce);
        Ok(())
    }

    pub(crate) fn mine_rooted(&self) -> bool {
        self.potato_mine.is_some_and(Fuse::rooted)
    }

    pub(crate) fn mine_retiring(&self) -> bool {
        self.mine_retiring
    }

    pub(crate) fn mine_scale_settled(&self) -> bool {
        self.mine_scale.is_none()
    }

    pub(crate) fn settle_mine_scale_for_overlay(&mut self) -> Result<(), Fault> {
        self.mine_retiring = true;
        self.restore_mine_scale()
            .map_err(|error| Fault::operation_for_slot("potato_mine.retire", self.player.slot, error))
    }

    pub(crate) fn disarm_launcher(&mut self) {
        self.launcher.clear();
        self.leases.release_owner(self.lease_task(), Mechanism::GrenadeLauncher);
    }

    fn full_attack_gate(&self, now: f32) -> Option<weapon_rules::FullAttackGate> {
        if self.devour_captured() {
            Some(weapon_rules::FullAttackGate::Rolling(Mechanism::Devour))
        } else if self.mine_rooted() {
            Some(weapon_rules::FullAttackGate::Rolling(Mechanism::PotatoMine))
        } else {
            self.attack_hold_until.filter(|&until| now < until).map(|_| {
                if self.ice_frozen() {
                    weapon_rules::FullAttackGate::Rolling(Mechanism::GrenadeLauncherIce)
                } else {
                    weapon_rules::FullAttackGate::Recipe
                }
            })
        }
    }

    pub(crate) fn attack_hold(&self, now: f32) -> bool {
        self.ice_frozen() || self.attack_hold_until.is_some_and(|until| now < until)
    }

    pub(crate) fn assist_blocked(&self, now: f32) -> bool {
        self.has_pending_loadout() || self.attack_hold(now) || self.mine_rooted() || !self.chicken_body.is_clean() || !self.launcher.is_clean()
    }

    pub(crate) fn movement_blocked(&self) -> bool {
        self.blocks_move_input || self.movement_hold.is_some() || self.temporary_movement.is_some() || !self.mine_movement.is_clean()
    }

    pub(crate) fn can_hold_fire(&self, owner: Mechanism) -> bool {
        !self.ice_frozen() && self.recipe_resource_owner(Resource::FireGate).is_none_or(|holder| holder == owner)
    }

    pub(crate) fn grant_attack_hold(&mut self, until: f32, owner: Mechanism) -> bool {
        if !self.can_hold_fire(owner)
            || !self.leases.claim(Lease {
                task: self.lease_task(),
                resource: Resource::FireGate,
                owner,
            })
        {
            return false;
        }
        if let Some(previous) = self.attack_hold_until {
            self.attack_hold_until = Some(previous.max(until));
        } else {
            self.attack_hold_until = Some(until);
            self.weapon_rules.block_attacks(self.player, self.state.mechanisms.no_scope.is_some());
        }
        true
    }

    pub(crate) fn expire_movement_hold(&mut self, now: f32) -> Result<(), Fault> {
        if self.movement_hold.is_some_and(|until| now >= until) {
            self.release_movement_hold()?;
        }
        Ok(())
    }

    pub(crate) fn release_movement_hold(&mut self) -> Result<(), Fault> {
        if self.movement_hold.is_none() {
            return Ok(());
        }
        let pawn = self.player.pawn_handle;
        let verified = if self.ice_frozen() {
            live_entity_pointer(pawn).is_some()
        } else {
            self.player.pawn_controller().is_some() || LivePlayer::resolve_pawn_owner(pawn).is_some()
        };
        if !verified && crate::game::pawn_is_living(pawn) {
            // A live pawn can temporarily have neither slot bound during takeover.
            return Ok(());
        }
        if verified && s2sdk::GetEntityMoveType(pawn) == s2sdk::MoveType::None {
            // Admission only takes Walk. A different movement type ends ownership.
            s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::Walk);
            if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk {
                return Err(Fault::operation_for_slot(
                    "rules.movement_release",
                    self.player.slot,
                    format!("pawn={pawn}: could not release pawn movement"),
                ));
            }
        }
        self.movement_hold = None;
        self.leases.release(Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner: Mechanism::TargetMovementHold,
        });
        Ok(())
    }

    pub(crate) fn grant_visual_hidden_until(&mut self, until: f32) {
        self.translucent
            .get_or_insert_with(|| render::Translucent::new(self.player, self.identity, self.round))
            .grant_visual_hidden_until(until);
    }

    pub(crate) fn set_stasis_tint(&mut self, active: bool) -> bool {
        if !active && self.translucent.is_none() {
            return false;
        }
        self.translucent
            .get_or_insert_with(|| render::Translucent::new(self.player, self.identity, self.round))
            .set_stasis_tint(active)
    }

    pub fn update_translucent(&mut self, now: f32, round: funrounds_core::RoundGeneration) -> Result<(), Fault> {
        let base = if let Some(settings) = self.active_ghost() {
            let can_boost = !self.blocks_move_input
                && self.temporary_movement.is_none()
                && !self.was_on_ladder
                && read_move_type(self.player).ok().is_none_or(|mt| mt != SOURCE2_MOVE_TYPE_LADDER);
            let ghost = self.ghost.get_or_insert_with(ghost::GhostEffect::default);
            Some(ghost.update(self.player, settings, now, can_boost))
        } else {
            self.ghost = None;
            self.state.visual.rgba.map(|rgba| rgba[3])
        };
        let base = self
            .translucent
            .as_mut()
            .map_or(base, |render| render.visual_alpha(now, base, || self.player.pawn_controller().is_some()));
        if self.is_chicken() {
            // The chicken renderer owns the hidden Pawn and original inventory.
            // This demand affects only its visible body and equipment proxies.
            if let Err(error) = self.chicken_body.set_visual_hidden(base == Some(0)) {
                if self.state.mechanisms.chicken_pose.is_some() {
                    return Err(error);
                }
                self.fail_timed_chicken(error);
            }
            if base.is_none() && !self.translucent.as_ref().is_some_and(render::Translucent::has_stasis_tint) {
                self.translucent = None;
            }
        } else if base.is_some() || self.translucent.as_ref().is_some_and(render::Translucent::has_stasis_tint) {
            self.translucent
                .get_or_insert_with(|| render::Translucent::new(self.player, self.identity, round))
                .update_alpha(self.identity, round, base)?;
        } else {
            if let Some(translucent) = &mut self.translucent {
                let restored = translucent.restore();
                restored.map_err(|error| translucent.restore_fault(error))?;
            }
            self.translucent = None;
        }
        if self.translucent.as_ref().is_none_or(|render| !render.visually_hidden()) {
            self.leases.release_owner(self.lease_task(), Mechanism::VisualInvisibility);
        }
        Ok(())
    }

    pub fn is_fully_invisible_ghost(&self) -> bool {
        self.ghost.as_ref().is_some_and(ghost::GhostEffect::fully_invisible)
    }

    pub fn pending_loadout_confirmation(&self) -> Option<&equipment::PendingEquipmentGrant> {
        self.replacement.as_ref()?.pending_confirmation()
    }

    pub fn has_pending_loadout(&self) -> bool {
        self.pending_loadout.is_some()
    }

    /// Confirm a deferred grant and finish the same loadout transaction on a later game frame.
    pub fn settle_pending_loadout(&mut self, handle: i32, current: impl Fn() -> bool) -> PlayerResult<()> {
        ensure_equipment_action_current(&current)?;
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before deferred equipment confirmation"));
        }
        let pending = self
            .pending_loadout_confirmation()
            .filter(|pending| pending.handle == handle)
            .cloned()
            .ok_or_else(|| PlayerFailure::stale("deferred equipment identity changed before confirmation"))?;
        if s2sdk::GetClientTeam(self.player.slot) as i32 != pending.team {
            return Err(PlayerFailure::stale("player team changed before deferred equipment confirmation"));
        }
        let current_tick = s2sdk::GetGameTickCount();
        if !equipment::confirmation_due(pending.issued_tick, current_tick) {
            return Err(PlayerFailure::stale(format!(
                "deferred equipment confirmation did not reach a later game tick: issued={} current={current_tick}",
                pending.issued_tick
            )));
        }

        let valid = s2sdk::IsValidEntHandle(pending.handle);
        let classname = valid.then(|| s2sdk::GetEntityClassname(pending.handle).to_string());
        let item_definition_reader = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        let item_definition = valid.then(|| unsafe { item_definition_reader(pending.handle) });
        let item_definition_label = equipment::item_definition_diagnostic(item_definition);
        let owner = valid.then(|| s2sdk::GetEntityOwner(pending.handle));
        let inventory = s2sdk::GetClientWeapons(self.player.slot).iter().copied().collect::<Vec<_>>();
        ensure_equipment_action_current(&current)?;
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed during deferred equipment confirmation"));
        }
        let readback = equipment::EquipmentGrantReadback {
            valid,
            handle: pending.handle,
            owner: owner.unwrap_or(-1),
            inventory: &inventory,
            classname: classname.as_deref().unwrap_or_default(),
            item_definition: item_definition.unwrap_or_default(),
            player_owner: self.player.pawn_handle,
        };
        let settled = self
            .replacement
            .as_mut()
            .is_some_and(|replacement| replacement.settle_pending_confirmation(&pending, readback));
        if !settled {
            let current_weapons = inventory
                .iter()
                .copied()
                .filter(|handle| s2sdk::IsValidEntHandle(*handle))
                .map(|handle| (handle, s2sdk::GetEntityClassname(handle).to_string()))
                .collect::<Vec<_>>();
            return Err(PlayerFailure::failed(
                "loadout.settlement",
                format!(
                    "deferred loadout confirmation failed slot={} requested={} handle={} valid={valid} returned_class={} expected_definition={:?} actual_definition={item_definition_label} owner={} pawn={} in_inventory={} current_weapons={current_weapons:?} issued_tick={} current_tick={current_tick}",
                    self.player.slot,
                    pending.requested,
                    pending.handle,
                    classname.as_deref().unwrap_or("<invalid-handle>"),
                    pending.expected_definition,
                    owner.unwrap_or(-1),
                    self.player.pawn_handle,
                    inventory.contains(&pending.handle),
                    pending.issued_tick,
                ),
            ));
        }
        let Some(work) = self.pending_loadout.take() else {
            return Err(PlayerFailure::failed(
                "loadout.settlement",
                format!(
                    "item={} handle={}: confirmation lost its pending loadout",
                    pending.requested, pending.handle
                ),
            ));
        };
        crate::logging::emit!(
            Debug,
            "equipment",
            "deferred loadout confirmed slot={} mode={} requested={} handle={} returned_class={} expected_definition={:?} actual_definition={item_definition_label} owner={} inventory=true issued_tick={} current_tick={current_tick}",
            self.player.slot,
            work.mode_id,
            pending.requested,
            pending.handle,
            classname.as_deref().expect("confirmed item classname"),
            pending.expected_definition,
            owner.expect("confirmed item owner"),
            pending.issued_tick,
        );
        self.grant_equipment_items(&work.remaining, &work.loadout, &work.mode_id, None, work.team, &current)?;
        if self.pending_loadout.is_some() {
            return Ok(());
        }
        if self.overlay_loadout_id().is_some() {
            Ok(())
        } else {
            self.apply_loadout_properties(&current)
        }
    }

    pub fn upgraded_weapon(&self) -> Option<(i32, String, u16)> {
        self.upgraded_weapon.clone()
    }

    pub fn replace_upgrade_weapon(&mut self, target: i32, equipment: &[String], current: impl Fn() -> bool) -> PlayerResult<i32> {
        ensure_equipment_action_current(&current)?;
        let loadout = self.state.loadout.clone();
        let mode_id = self.mode_id.clone();
        self.replace_weapon_inner(target, equipment, &loadout, &mode_id, &current)?;
        ensure_equipment_action_current(&current)?;
        let granted = self
            .replacement
            .as_ref()
            .and_then(equipment::EquipmentReplacement::latest_upgrade_grant)
            .filter(|handle| s2sdk::IsValidEntHandle(*handle))
            .ok_or_else(|| PlayerFailure::failed("loadout.upgrade", "upgrade grant was not a new matching weapon"))?;
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player changed before committing upgrade"));
        }
        let classname = s2sdk::GetEntityClassname(granted).to_string();
        let item_definition_reader = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        let item_definition = unsafe { item_definition_reader(granted) };
        commit_equipment_receipt(&mut self.replacement, &current)?;
        self.upgraded_weapon = Some((granted, classname, item_definition));
        Ok(granted)
    }

    pub fn equipment_restored(&self) -> bool {
        self.replacement.is_none()
    }

    pub(crate) fn recovery_complete(&self) -> bool {
        self.equipment_restored()
            && !self.has_vital_restores()
            && (!self.birth_aborted() || self.max_health_restore.is_none())
            && self.presentation_restored()
            && self.temporary_movement.is_none()
            && self.movement_hold.is_none()
            && !self.footsteps_suppressed
    }

    pub(crate) fn owns_live_pawn(&self) -> bool {
        LivePlayer::resolve(self.player.slot) == Some(self.player)
    }

    pub(crate) fn pawn_properties_retired(&self) -> bool {
        self.retirement == Retirement::PawnProperties
    }

    pub(crate) fn pawn_retry_pending(&self) -> bool {
        self.max_health_restore.is_some() || self.speed_written.is_some() || self.gravity_written.is_some() || !self.recovery_complete()
    }

    pub(crate) fn can_leave_round(&self) -> bool {
        self.pawn_properties_retired() || self.birth_aborted() && self.presentation_restored() && self.temporary_movement.is_none()
    }

    fn presentation_restored(&self) -> bool {
        self.third_person.is_clean()
            && self.chicken_body.is_clean()
            && self.mine_scale.is_none()
            && self.mine_disguise.is_none()
            && self.mine_movement.is_clean()
            && !self.weapon_rules.rolling_attack_held(Mechanism::PotatoMine)
            && !self.ice_frozen()
            && self.launcher.is_clean()
    }

    pub fn rollback_ready(&self) -> bool {
        self.replacement.as_ref().is_some_and(equipment::EquipmentReplacement::rollback_ready)
    }

    fn restore_presentation(&mut self, scope: Scope) -> Result<(), Fault> {
        self.potato_mine = None;
        self.weapon_rules.restore_rolling_attacks(Mechanism::PotatoMine);
        let movement = self.mine_movement.restore();
        let camera = self.restore_camera();
        let mine = self.mine_disguise.as_mut().map_or(Ok(()), disguise::Disguise::restore);
        if mine.is_ok() {
            self.mine_disguise = None;
        }
        let body = finish_rollback([movement, self.chicken_body.restore(), mine, self.restore_mine_scale()].into_iter());
        // The shared ChickenPose fire deadline can outlast its presentation.
        if self.third_person.is_clean()
            && self.chicken_body.is_clean()
            && let Some(lease) = self.leases.held(self.lease_task(), Resource::RenderTransmit)
            && lease.owner == Mechanism::ChickenPose
        {
            self.leases.release(lease);
        }
        if self.third_person.is_clean()
            && self.mine_disguise.is_none()
            && self.mine_scale.is_none()
            && self.mine_movement.is_clean()
            && !self.weapon_rules.rolling_attack_held(Mechanism::PotatoMine)
        {
            self.leases.release_owner(self.lease_task(), Mechanism::PotatoMine);
            self.mine_retiring = false;
        }
        match (camera, body) {
            (Err(camera), Err(body)) if camera.scope == Scope::Global => Err(camera.context(format!("disguise restore failed: {body}"))),
            (Err(camera), Err(body)) => Err(Fault::with_scope(scope, body).context(format!("camera restore failed: {camera}"))),
            (Err(error), Ok(())) => Err(error),
            (Ok(()), Err(error)) => Err(Fault::with_scope(scope, error)),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    fn restore_mine_scale(&mut self) -> Result<(), String> {
        if let Some((original, installed)) = self.mine_scale {
            let pawn = self.player.pawn_handle;
            if s2sdk::IsValidEntHandle(pawn) {
                let current = s2sdk::GetEntityModelScale(pawn);
                let failure = || format!("mine pawn scale restoration failed for slot {}", self.player.slot);
                if !current.is_finite() {
                    return Err(failure());
                }
                if (current - installed).abs() < 0.001 {
                    s2sdk::SetEntityModelScale(pawn, original);
                    let actual = s2sdk::GetEntityModelScale(pawn);
                    if !actual.is_finite() || (actual - original).abs() > 0.001 {
                        return Err(failure());
                    }
                }
            }
            self.mine_scale = None;
        }
        Ok(())
    }

    fn root_mine_movement(&mut self) -> Result<(), Fault> {
        if let Err(error) = self.mine_movement.freeze(self.player.pawn_handle).and_then(|()| self.apply_mine_scale()) {
            self.mine_retiring = true;
            self.restore_presentation(Scope::Operation("potato_mine.restore"))
                .map_err(|fault| fault.context(error.to_string()))?;
            return Err(error);
        }
        Ok(())
    }

    fn apply_mine_scale(&mut self) -> Result<(), Fault> {
        let pawn = self.player.pawn_handle;
        let fail = |reason| Fault::operation_for_slot("potato_mine.scale", self.player.slot, reason);
        let original = s2sdk::GetEntityModelScale(pawn);
        if !original.is_finite() {
            return Err(fail("mine pawn scale is unavailable"));
        }
        self.mine_scale = Some((original, potato_mine::SCALE));
        s2sdk::SetEntityModelScale(pawn, potato_mine::SCALE);
        let applied = s2sdk::GetEntityModelScale(pawn);
        if !applied.is_finite() || (applied - potato_mine::SCALE).abs() > 0.001 {
            return Err(fail("mine pawn scale was not applied"));
        }
        Ok(())
    }

    /// Stage equipment cleanup; previous weapons are granted later without holding `RUNTIME`.
    pub fn restore(&mut self, refills: &mut equipment::EquipmentLifecycle, round_transition: bool) -> Result<(), Fault> {
        self.fire_rate().cancel();
        let mut errors = Vec::new();
        self.launcher.clear();
        if let Err(error) = self.release_controls() {
            errors.push(error);
        }
        self.weapon_rules.restore(self.player, &mut refills.ammo_recovery);
        if let Some(translucent) = &mut self.translucent
            && let Err(error) = translucent.restore()
        {
            errors.push(error);
        }
        let live = self.owns_live_pawn();
        if live && self.vital_restores.is_none() {
            self.vital_restores = Some(VitalRestores {
                health: Some(VitalRestore::snapshot(self.health)),
                armor: Some(VitalRestore::snapshot(self.armor)),
                helmet: Some(VitalRestore::snapshot(self.helmet)),
            });
        }
        let pawn = self.restore_pawn_properties(live);
        if round_transition {
            // Never replay last round's health, armor or helmet after the next round begins.
            self.vital_restores = Some(VitalRestores::default());
        }
        self.retire_overlay_weapons(refills);
        self.cancel_loadout(refills, !round_transition);
        self.restore_owned_color();
        if let Err(error) = self.view.restore() {
            errors.push(error);
        }
        let presentation = self.restore_presentation(Scope::Round);
        let local = if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) };
        let other = self.finish_player_restore(Scope::Round, local, presentation);
        self.finish_pawn_restore(other, pawn)
    }

    /// Must run outside `RUNTIME`: `GiveNamedItem` can synchronously re-enter game callbacks.
    pub fn restore_previous(&mut self, current: impl Fn() -> bool) -> PlayerResult<()> {
        ensure_equipment_action_current(&current)?;
        let Some(replacement) = self.replacement.as_mut() else { return Ok(()) };
        if !replacement.rollback_ready() {
            return Err(PlayerFailure::stale("equipment rollback is not staged"));
        }
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before equipment rollback"));
        }
        replacement.restore_previous(self.player, &current)?;
        ensure_equipment_action_current(&current)?;
        if replacement.rollback_complete() {
            self.replacement = None;
        }
        Ok(())
    }

    fn release_controls(&mut self) -> Result<(), String> {
        if self.ice_frozen() {
            return self.release_ice().map_err(|error| error.to_string());
        }
        self.attack_hold_until = None;
        self.weapon_rules.release_attack_hold();
        self.release_movement_hold().map_err(|error| error.to_string())
    }

    pub fn restore_retired_state(&mut self, refills: &mut equipment::EquipmentLifecycle) -> Result<(), Fault> {
        self.fire_rate().cancel();
        self.weapon_rules.restore(self.player, &mut refills.ammo_recovery);
        let controls = self.release_controls();
        let pawn = self.restore_pawn_properties(false);
        self.retire_overlay_weapons(refills);
        self.cancel_loadout(refills, false);
        self.restore_owned_color();
        self.launcher.clear();
        let local = finish_rollback(
            [
                controls,
                self.translucent.as_mut().map_or(Ok(()), render::Translucent::restore),
                self.view.restore(),
            ]
            .into_iter(),
        );
        let scope = Scope::Operation("player_effect.retire");
        let presentation = self.restore_presentation(scope);
        let other = self.finish_player_restore(scope, local, presentation);
        self.finish_pawn_restore(other, pawn)
    }

    fn finish_pawn_restore(&mut self, other: Result<(), Fault>, pawn: Result<(), Fault>) -> Result<(), Fault> {
        match (other, pawn) {
            (Err(other), Err(pawn)) => Err(other.context(pawn)),
            (Err(other), _) => Err(other),
            (Ok(()), Err(error)) => {
                if !self.birth_aborted() && self.equipment_restored() && self.presentation_restored() {
                    self.retirement = Retirement::PawnProperties;
                }
                Err(error)
            }
            _ => Ok(()),
        }
    }

    fn finish_player_restore(&self, scope: Scope, local: Result<(), String>, presentation: Result<(), Fault>) -> Result<(), Fault> {
        let error = match (local, presentation) {
            (Err(local), Err(presentation)) if presentation.scope == Scope::Global => presentation.context(local),
            (Err(local), Err(presentation)) => Fault::with_scope(scope, local).context(format!("presentation restore failed: {presentation}")),
            (Err(error), Ok(())) => Fault::with_scope(scope, error),
            (Ok(()), Err(error)) => error,
            (Ok(()), Ok(())) => return Ok(()),
        };
        Err(error.context(format!(
            "player effect cleanup slot={} pawn={}",
            self.player.slot, self.player.pawn_handle
        )))
    }
}
