// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    fault::{Fault, Mechanism, PlayerFailure, PlayerResult, Scope},
    game::{FrozenView, LivePlayer, live_entity_pointer},
    runtime::{
        leases::{InputKey, Lease, Leases, Resource},
        potato_mine::{self, Fuse},
    },
    s2sdk,
};
use funrounds_core::{GhostSettings, InspectEdge, Mode, PlayerCapabilities, PlayerIdentity, PlayerTask, TeamFilter};
use plugify::{Str, Vec3, Vec4};

pub(crate) mod chicken_pose;
pub(crate) mod death_presentation;
pub(crate) mod disguise;
pub(crate) mod equipment;
mod ghost;
mod recoil;
mod render;
mod third_person;
pub(crate) mod transmit;
mod view;
pub(crate) mod weapon_rules;
pub(crate) use ghost::{GhostBreathSource, GhostRuntime, team_names as ghost_team_names, visibility_probe as ghost_visibility_probe};
pub(crate) use recoil::{firearm_event, recoil_shake_probe};
pub(crate) use render::{body_probe as body_render_probe, probe as translucent_probe};
pub(crate) use third_person::{
    discard_map_targets as discard_third_person_map_targets, probe as third_person_probe, probe_camera as disguise_camera_probe,
};
pub(crate) use view::{crosshair_probe, fov_probe, hide_all_hud_probe, no_scope_probe};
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

fn self_push_suppressed(buttons: u64, flags: i32) -> bool {
    buttons & (4 | 0x10000) != 0 || flags & 2 != 0
}

fn self_push_velocity(before: Vec3, angles: Vec3, force: f32) -> Vec3 {
    let pitch = angles.x.to_radians();
    let yaw = angles.y.to_radians();
    Vec3 {
        x: before.x * 0.3 - pitch.cos() * yaw.cos() * force,
        y: before.y * 0.3 - pitch.cos() * yaw.sin() * force,
        z: before.z * 0.3 + pitch.sin() * force,
    }
}

const MAX_HEALTH_CLASS: &str = "CBaseEntity";
const MAX_HEALTH_FIELD: &str = "m_iMaxHealth";
const MOVE_TYPE_CLASS: &str = "CBaseEntity";
const MOVE_TYPE_FIELD: &str = "m_MoveType";
// SourceSDK's MOVETYPE_LADDER is 9; the generated Rust enum has a stale value of 8.
const SOURCE2_MOVE_TYPE_LADDER: i64 = 9;

// The current Effect already owns the exact player life and round.
struct TimedChicken {
    until: f32,
}

pub struct Effect {
    pub attributes: funrounds_core::LifeAttributes,
    pub identity: PlayerIdentity,
    pub round: funrounds_core::RoundGeneration,
    pub(crate) overlay: PlayerCapabilities,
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
    next_decay: f32,
    color: Option<OwnedRgb>,
    replacement: Option<equipment::EquipmentReplacement>,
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
    AbortedBirth,
    PawnProperties,
}

#[derive(Clone, Copy)]
struct VitalRestore<T> {
    original: T,
    // A committed life resets to its snapshot once. Writes and retries only restore the value we observed.
    written: Option<T>,
}

impl<T> VitalRestore<T> {
    fn snapshot(original: T) -> Self {
        Self { original, written: None }
    }

    fn owned(original: T, written: T) -> Self {
        Self {
            original,
            written: Some(written),
        }
    }
}

#[derive(Default)]
struct VitalRestores {
    health: Option<VitalRestore<i32>>,
    armor: Option<VitalRestore<i32>>,
    helmet: Option<VitalRestore<bool>>,
}

#[derive(Clone)]
struct PendingLoadout {
    mode: Mode,
    team: s2sdk::CSTeam,
    remaining: Vec<equipment::EquipmentRequest>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct OwnedRgb {
    original: [f32; 3],
    written: [Option<f32>; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemporaryMovementOwner {
    WallHang,
    Grapple,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TemporaryMovement {
    owner: TemporaryMovementOwner,
    previous_gravity: f32,
    releasing: bool,
    installed_gravity: f32,
}

impl Effect {
    pub fn capture(
        player: LivePlayer,
        identity: PlayerIdentity,
        round: funrounds_core::RoundGeneration,
        mode: &Mode,
        attributes: funrounds_core::LifeAttributes,
    ) -> PlayerResult<Self> {
        let color = mode.color.map(|_| {
            let color = s2sdk::GetClientRenderColor(player.slot);
            OwnedRgb {
                original: [color.x, color.y, color.z],
                written: [None; 3],
            }
        });
        Ok(Self {
            attributes,
            identity,
            round,
            overlay: PlayerCapabilities::default(),
            player,

            health: s2sdk::GetClientHealth(player.slot),
            armor: s2sdk::GetClientArmor(player.slot),
            max_health: mode_max_health(mode, attributes.health)
                .map(|_| read_max_health(player).map_err(|error| PlayerFailure::failed("loadout.snapshot", error)))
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
            base_speed: mode.speed,
            speed_written: None,
            overlay_speed_sync: false,
            speed_relinquished: false,
            round_movement: Default::default(),
            blocks_move_input: false,
            movement_scale: None,
            next_decay: s2sdk::GetGameTime() + mode.health_decay_settings.interval,
            color,
            replacement: None,
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: mode.translucent.then(|| render::Translucent::new(player, identity, round)),
            ghost: None,
            view: view::ViewEffects::capture(player, identity, round, mode)?,
            third_person: third_person::ThirdPerson::default(),
            leases: Leases::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: weapon_rules::WeaponRules::default(),
        })
    }

    pub(crate) fn takeover(
        &mut self,
        player: LivePlayer,
        identity: PlayerIdentity,
        round: funrounds_core::RoundGeneration,
        mode: &Mode,
    ) -> Result<(), Fault> {
        if self.round != round || self.identity.pawn_handle != identity.pawn_handle || player.pawn_handle as u32 != identity.pawn_handle {
            return Err(Fault::cancelled("effect pawn changed during bot takeover"));
        }
        // A takeover may replace the controller while retaining this exact pawn.
        // Move the lease to the new current LivePlayer before trying to restore it.
        self.launcher.clear();
        self.launcher = Default::default();
        if self.potato_mine.is_some() {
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
        self.weapon_rules.takeover(player, mode);
        if let Some(translucent) = &mut self.translucent {
            translucent.takeover(player, identity, round)?;
        }
        if let Some(ghost) = &mut self.ghost {
            ghost.reset();
        }
        self.view.takeover(player, identity, round, mode)?;
        if let Some(timed) = &mut self.timed_chicken {
            timed.until = 0.0;
        }
        self.chicken_body.takeover(player, identity, round)?;
        self.attack_hold_until = None;
        self.weapon_rules.release_attack_hold();
        let movement = self.release_movement_hold();
        self.release_inactive_recipe_controls();
        self.leases.release_owner(self.lease_task(), Mechanism::VisualInvisibility);
        movement
    }

    pub fn update_view(&mut self, mode: &Mode, now: f32, round: funrounds_core::RoundGeneration) -> Result<Option<i32>, Fault> {
        self.view.update(self.player, self.identity, round, mode)?;
        self.update_fixed_gravity_after_ladder(mode)?;
        if let Some(disguise) = &mut self.mine_disguise {
            disguise.update_hidden_render(self.player, self.identity, round)?;
        }
        if self.is_chicken()
            && let Err(error) = self.chicken_body.update_hidden_render(self.player, self.identity, round)
        {
            if mode.chicken_pose {
                return Err(error);
            }
            self.fail_timed_chicken(error);
        }
        let full = self.full_attack_gate(now);
        let fan = mode.knife_fan.is_some();
        let weapon = self.weapon_rules.update_attack_gate(self.player, mode.no_scope, full, fan);
        Ok(mode
            .knife_fan
            .and_then(|settings| self.weapon_rules.sample_knife_fan(self.player, settings, weapon, full.is_some(), now)))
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

    pub(crate) fn effective_ammo(&self, mode: &Mode) -> funrounds_core::Ammo {
        self.weapon_rules.effective_ammo(mode.ammo)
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

    pub(crate) fn presentation_needs_update(&self, mode: &Mode, now: f32) -> bool {
        let timed = self.timed_chicken.as_ref();
        if timed.is_some_and(|lease| now >= lease.until) {
            return true;
        }
        let chicken = mode.chicken_pose || timed.is_some();
        let owner = if self.mine_disguise.is_some() {
            Mechanism::PotatoMine
        } else if chicken {
            Mechanism::ChickenPose
        } else if mode.third_person.is_some() {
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
                    || self.chicken_body.needs_update(self.player, now),
                    |disguise| disguise.static_needs_update(self.player, potato_mine::VISUAL_CENTER_Z),
                ))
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

    pub(crate) fn update_presentation(&mut self, mode: &Mode, current: impl Fn() -> bool) -> Result<(), Fault> {
        if let Some(settings) = mode.potato_mine.filter(|_| self.potato_mine.is_some()) {
            return self.present_potato_mine(settings, current);
        }
        if mode.chicken_pose {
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
                let prepared = if initial { self.prepare_timed_chicken_render(mode, now) } else { Ok(()) };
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
                && let Err(error) = self.update_translucent(mode, now, self.round)
            {
                crate::logging::emit!(Warn, "player", "target_chicken render return pending slot={}: {error}", self.player.slot);
            }
            return Ok(());
        }
        if let Some(settings) = mode.third_person {
            self.present_camera(third_person::Placement::ThirdPerson(settings), &current)
        } else {
            self.restore_camera()
        }
    }

    pub(crate) fn sample_mine_inspect(&mut self, input: i32) -> bool {
        matches!(input, 0 | 1) && self.mine_inspect.update(input == 1)
    }

    pub(crate) fn request_mine(&mut self) -> bool {
        const INSPECT: Resource = Resource::InputKey(InputKey::Inspect);
        if equipment::active_knife(self.player).is_none()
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

    fn cancel_unstarted_mine(&mut self) {
        self.potato_mine = None;
        let task = self.lease_task();
        for resource in [
            Resource::InputKey(InputKey::Inspect),
            Resource::RenderTransmit,
            Resource::FireGate,
            Resource::Movement,
        ] {
            self.leases.release(Lease {
                task,
                resource,
                owner: Mechanism::PotatoMine,
            });
        }
        // The camera lease belongs to restore_camera if a native handle was acquired.
    }

    fn present_potato_mine(&mut self, settings: funrounds_core::PotatoMine, current: impl Fn() -> bool) -> Result<(), Fault> {
        use potato_mine::{MODEL, SCALE, VISUAL_CENTER_Z, VISUAL_SCALE};
        let owner = Mechanism::PotatoMine;
        let rooting = matches!(self.potato_mine, Some(Fuse::Requested));
        let task = self.lease_task();
        if rooting {
            if !settings.team.matches(s2sdk::GetClientTeam(self.player.slot) as i32)
                || equipment::active_knife(self.player).is_none()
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
            self.mine_movement.freeze(player.pawn_handle)?;
            let original = s2sdk::GetEntityModelScale(player.pawn_handle);
            s2sdk::SetEntityModelScale(player.pawn_handle, SCALE);
            let applied = s2sdk::GetEntityModelScale(player.pawn_handle);
            self.mine_scale = Some((original, applied));
            if (applied - SCALE).abs() > 0.001 {
                return Err(Fault::mechanism(owner, "mine pawn scale was not applied"));
            }
        }
        self.mine_disguise.get_or_insert_with(|| disguise::Disguise::new(owner)).present_static(
            player,
            task,
            MODEL,
            VISUAL_CENTER_Z,
            VISUAL_SCALE,
            &current,
        )?;
        if rooting {
            self.weapon_rules
                .update_attack_gate(player, false, Some(weapon_rules::FullAttackGate::Rolling(Mechanism::PotatoMine)), false);
            self.potato_mine = Some(Fuse::rooted_at(s2sdk::GetGameTime(), settings.arm_seconds));
        }
        Ok(())
    }

    fn prepare_timed_chicken_render(&mut self, mode: &Mode, now: f32) -> Result<(), Fault> {
        let mut base = mode.translucent.then_some(render::TRANSLUCENT_ALPHA);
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
        self.chicken_body.update_visual(self.player, &current)?;
        self.chicken_body.update_hidden_render(self.player, self.identity, self.round)?;
        self.chicken_body.update_accessory(self.player, &current)?;
        if !current() {
            return Err(Fault::cancelled("chicken pose identity changed during presentation"));
        }
        self.chicken_body.sync_audience(self.player)?;
        self.chicken_body.mute_footsteps(self.player)?;
        self.chicken_body.play_call(self.player, s2sdk::GetGameTime());
        Ok(())
    }

    fn update_fixed_gravity_after_ladder(&mut self, mode: &Mode) -> Result<(), Fault> {
        let LivePlayer { slot, pawn_handle, .. } = self.player;
        let gravity_fault = |detail: String| Fault::operation_for_slot("gravity.ladder", slot, format!("pawn={pawn_handle}: {detail}"));
        if self.temporary_movement.is_some_and(|state| state.releasing) {
            self.release_temporary_movement()?;
        }
        if let Some(temporary) = self.temporary_movement {
            if read_move_type(self.player).map_err(gravity_fault)? == SOURCE2_MOVE_TYPE_LADDER {
                self.was_on_ladder = true;
            }
            let current = s2sdk::GetClientGravity(self.player.slot);
            if speed_matches(current, temporary.installed_gravity) {
                return Ok(());
            }
            // Use the same ownership decision as explicit release: a ladder's
            // native reset must not revoke the mode's gravity for this life.
            self.release_temporary_movement()?;
        }
        if self.gravity_relinquished {
            return Ok(());
        }
        if mode.periodic_gravity.is_some() {
            if read_move_type(self.player).map_err(gravity_fault)? == SOURCE2_MOVE_TYPE_LADDER {
                self.was_on_ladder = true;
            }
            return Ok(());
        }
        if self.gravity_written.is_none() {
            self.was_on_ladder = false;
            return Ok(());
        }

        let move_type = read_move_type(self.player).map_err(gravity_fault)?;
        let current_gravity = s2sdk::GetClientGravity(self.player.slot);
        if move_type == SOURCE2_MOVE_TYPE_LADDER {
            self.was_on_ladder = true;
            if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written)) && !speed_matches(current_gravity, 1.0) {
                self.gravity_written = None;
                self.gravity_relinquished = true;
                self.was_on_ladder = false;
            }
            return Ok(());
        }

        let left_ladder = std::mem::replace(&mut self.was_on_ladder, false);
        if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written)) {
            if left_ladder && speed_matches(current_gravity, 1.0) {
                let target = adjusted_movement(self.base_gravity(mode), self.round_movement.gravity);
                self.write_owned_gravity(target);
            } else {
                self.gravity_written = None;
                self.gravity_relinquished = true;
            }
        }
        Ok(())
    }

    pub fn release_inactive_weapon_gates(&mut self, mode: Option<&Mode>, round: funrounds_core::RoundGeneration, now: f32) -> Result<(), Fault> {
        self.weapon_rules
            .release_inactive_attack_hold(self.player, self.full_attack_gate(now), mode.is_some_and(|mode| mode.knife_fan.is_some()));
        self.view.release_inactive_secondary(self.player, self.identity, round)
    }

    pub fn release_unowned_translucent_renderables(&mut self, round: funrounds_core::RoundGeneration) -> Result<(), Fault> {
        if let Some(translucent) = &mut self.translucent {
            translucent.release_unowned_renderables(round)?;
        }
        Ok(())
    }

    pub(crate) fn active_ghost(&self, mode: &Mode) -> Option<GhostSettings> {
        self.overlay
            .ghost
            .or(mode.ghost)
            .filter(|settings| ghost_targets_slot(*settings, self.player.slot))
    }

    fn base_speed(&self, mode: &Mode) -> Result<f32, &'static str> {
        self.base_speed_with_overlay(mode, self.overlay)
    }

    fn base_speed_with_overlay(&self, mode: &Mode, overlay: PlayerCapabilities) -> Result<f32, &'static str> {
        composed_speed(
            overlay.speed.unwrap_or(self.base_speed),
            ghost_speed_multiplier(overlay.ghost.or(mode.ghost), self.player.slot),
            1.0,
        )
    }

    fn base_gravity(&self, mode: &Mode) -> f32 {
        self.overlay.gravity.unwrap_or(mode.gravity)
    }

    pub(crate) fn set_movement_mutators(&mut self, mode: &Mode, movement: funrounds_core::MovementScale, speed_owned: bool) -> Result<(), Fault> {
        let previous = std::mem::replace(&mut self.round_movement, movement);
        if previous.gravity != movement.gravity {
            let target = adjusted_movement(self.base_gravity(mode), movement.gravity);
            self.set_resting_gravity(target);
        }
        if previous.speed != movement.speed {
            self.overlay_speed_sync = true;
            self.update_classic_speed(mode, None, speed_owned)?;
        }
        Ok(())
    }

    fn set_resting_gravity(&mut self, target: f32) {
        if self.gravity_relinquished {
            return;
        }
        if let Some(temporary) = &mut self.temporary_movement {
            // A role change during a pull changes the resting target, not the pull.
            temporary.previous_gravity = target;
            self.gravity_written = Some(target);
            return;
        }
        let current = s2sdk::GetClientGravity(self.player.slot);
        if speed_matches(current, self.gravity_written.unwrap_or(self.gravity)) || self.was_on_ladder && speed_matches(current, 1.0) {
            self.write_owned_gravity(target);
        } else {
            self.gravity_written = None;
            self.gravity_relinquished = true;
        }
    }

    fn movement_fault(&self, operation: &'static str, detail: String) -> Fault {
        Fault::operation_for_slot(operation, self.player.slot, format!("pawn={} {detail}", self.player.pawn_handle))
    }

    pub(crate) fn movement_mutator_applied(&self, mode: &Mode, ability: funrounds_core::Mutator) -> bool {
        use funrounds_core::Mutator;
        match ability {
            Mutator::Speed if self.blocks_move_input => true,
            Mutator::Speed if !self.speed_relinquished => {
                self.round_movement.speed.is_some()
                    && self.base_speed(mode).is_ok_and(|base| {
                        self.speed_owned_now(s2sdk::GetClientSpeed(self.player.slot))
                            && speed_matches(
                                self.speed_written.map_or(self.speed, |write| write.value),
                                adjusted_movement(base, self.round_movement.speed),
                            )
                    })
            }
            Mutator::Gravity if !self.gravity_relinquished && self.temporary_movement.is_none() => {
                self.round_movement.gravity.is_some()
                    && speed_matches(
                        s2sdk::GetClientGravity(self.player.slot),
                        adjusted_movement(self.base_gravity(mode), self.round_movement.gravity),
                    )
            }
            _ => false,
        }
    }

    pub(crate) fn personal_movement(&self) -> funrounds_core::MovementScale {
        funrounds_core::MovementScale {
            speed: self.round_movement.speed.map(|_| {
                if self.blocks_move_input {
                    return 0.0;
                }
                let current = s2sdk::GetClientSpeed(self.player.slot);
                self.speed_written
                    .filter(|_| !self.speed_relinquished && self.speed_owned_now(current))
                    .map_or(current, |write| write.value)
            }),
            gravity: self.round_movement.gravity.map(|_| s2sdk::GetClientGravity(self.player.slot)),
        }
    }

    pub(crate) fn set_overlay(&mut self, mode: &Mode, overlay: PlayerCapabilities, now: f32, speed_owned: bool) -> Result<(), Fault> {
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("player overlay pawn is no longer current"));
        }
        let previous = self.overlay;
        self.replace_overlay(mode, overlay, speed_owned)?;
        if previous.gravity != overlay.gravity {
            let scale = self.movement_scale.and_then(|state| state.gravity).unwrap_or(1.0);
            let target = composed_gravity(self.base_gravity(mode), scale).map_err(Fault::round)?;
            self.set_resting_gravity(adjusted_movement(target, self.round_movement.gravity));
        }
        if previous.ghost != overlay.ghost {
            self.update_translucent(mode, now, self.round)?;
        }
        Ok(())
    }

    fn replace_overlay(&mut self, mode: &Mode, overlay: PlayerCapabilities, speed_owned: bool) -> Result<(), Fault> {
        let previous = self.overlay;
        let speed_changed = (previous.speed != overlay.speed || previous.ghost != overlay.ghost)
            && self.base_speed(mode) != self.base_speed_with_overlay(mode, overlay);
        self.overlay = overlay;
        if speed_changed {
            self.overlay_speed_sync = true;
            self.update_classic_speed(mode, None, speed_owned)?;
        }
        Ok(())
    }

    pub(crate) fn can_hold_movement(&self) -> bool {
        self.movement_hold.is_none()
            && s2sdk::GetEntityMoveType(self.player.pawn_handle) == s2sdk::MoveType::Walk
            && FrozenView::active(self.player.pawn_handle) == Some(false)
    }

    pub(crate) fn can_become_timed_chicken(&self, mode: &Mode) -> bool {
        self.timed_chicken.is_none()
            && !self.is_chicken()
            && !mode.chicken_pose
            && mode.third_person.is_none()
            && self.ghost.is_none()
            && self.active_ghost(mode).is_none()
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

    pub(crate) fn finish_recipe_resource(&mut self, lease: Lease) {
        let chicken = lease.owner == Mechanism::ChickenPose && self.timed_chicken.is_some();
        let keep = match lease.resource {
            Resource::Camera => chicken,
            Resource::Movement => chicken || self.movement_hold.is_some(),
            Resource::InputKey(_) => false,
            Resource::RenderTransmit => chicken || self.translucent.as_ref().is_some_and(render::Translucent::visually_hidden),
            Resource::FireGate => self.attack_hold_until.is_some(),
        };
        if !keep {
            self.leases.release(lease);
        }
    }

    pub(crate) fn expire_recipe_holds(&mut self, now: f32) -> Result<(), Fault> {
        if self.ice_frozen() {
            return if self.attack_hold_until.is_none_or(|until| now >= until) {
                self.release_ice()
            } else {
                Ok(())
            };
        }
        self.expire_movement_hold(now)?;
        if self.attack_hold_until.is_some_and(|until| now >= until) {
            self.release_recipe_attack();
        }
        self.release_inactive_recipe_controls();
        Ok(())
    }

    fn release_inactive_recipe_controls(&mut self) {
        let task = self.lease_task();
        for (resource, active, owner) in [
            (Resource::Movement, self.movement_hold.is_some(), Mechanism::TargetMovementHold),
            (Resource::FireGate, self.attack_hold_until.is_some(), Mechanism::TargetAttackHold),
        ] {
            if !active
                && let Some(lease) = self.leases.held(task, resource)
                && (lease.owner == owner || (lease.owner == Mechanism::ChickenPose && self.timed_chicken.is_none()))
            {
                self.leases.release(lease);
            }
        }
    }

    pub(crate) fn release_recipe_attack(&mut self) {
        self.weapon_rules.release_full_attack_hold();
        self.attack_hold_until = None;
    }

    pub(crate) fn clear_recipe_invisibility(&mut self) {
        if let Some(render) = &mut self.translucent {
            render.clear_visual_hidden();
        }
    }

    pub(crate) fn grant_movement_hold(&mut self, until: f32) -> Result<bool, Fault> {
        let pawn = self.player.pawn_handle;
        if !self.can_hold_movement() {
            return Ok(false);
        }
        s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::None);
        if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None {
            return Err(Fault::mechanism(Mechanism::TargetMovementHold, "could not hold pawn movement"));
        }
        self.movement_hold = Some(until);
        Ok(true)
    }

    pub(crate) fn ice_frozen(&self) -> bool {
        self.ice_view.is_some()
    }

    pub(crate) fn can_freeze_with_ice(&self) -> bool {
        self.temporary_movement_owner().is_none()
            && self.recipe_resource_free(Resource::Movement)
            && self
                .recipe_resource_owner(Resource::FireGate)
                .is_none_or(|owner| owner == Mechanism::GrenadeLauncher)
            && self.can_hold_movement()
    }

    pub(crate) fn freeze_with_ice(&mut self, until: f32, no_scope: bool) -> Result<bool, Fault> {
        let owner = Mechanism::GrenadeLauncherIce;
        if !self.grant_movement_hold(until)? {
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
        self.launcher.clear();
        self.weapon_rules
            .update_attack_gate(player, no_scope, Some(weapon_rules::FullAttackGate::Rolling(owner)), false);
        let task = self.lease_task();
        self.leases.release(Lease {
            task,
            resource: Resource::FireGate,
            owner: Mechanism::GrenadeLauncher,
        });
        for resource in [Resource::Movement, Resource::FireGate] {
            self.leases.claim(Lease { task, resource, owner });
        }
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

    fn full_attack_gate(&self, now: f32) -> Option<weapon_rules::FullAttackGate> {
        if self.mine_rooted() {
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

    pub(crate) fn grant_attack_hold(&mut self, until: f32, no_scope: bool) {
        if let Some(previous) = self.attack_hold_until {
            self.attack_hold_until = Some(previous.max(until));
            return;
        }
        self.attack_hold_until = Some(until);
        self.weapon_rules.block_attacks(self.player, no_scope);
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
        let current = if self.ice_frozen() {
            live_entity_pointer(pawn).is_some()
        } else {
            LivePlayer::resolve_present(self.player.slot) == Some(self.player)
        };
        if current && s2sdk::GetEntityMoveType(pawn) == s2sdk::MoveType::None {
            // Admission only takes Walk. A different movement type ends ownership.
            s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::Walk);
            if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk {
                return Err(Fault::mechanism(Mechanism::TargetMovementHold, "could not release pawn movement"));
            }
        }
        self.movement_hold = None;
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

    pub fn update_translucent(&mut self, mode: &Mode, now: f32, round: funrounds_core::RoundGeneration) -> Result<(), Fault> {
        let base = if let Some(settings) = self.active_ghost(mode) {
            let ghost = self.ghost.get_or_insert_with(ghost::GhostEffect::default);
            Some(ghost.update(self.player, settings, now))
        } else {
            self.ghost = None;
            mode.translucent.then_some(render::TRANSLUCENT_ALPHA)
        };
        let base = self
            .translucent
            .as_mut()
            .map_or(base, |render| render.visual_alpha(now, base, || self.player.pawn_controller().is_some()));
        if self.is_chicken() {
            // The chicken renderer owns the hidden Pawn and original inventory.
            // This demand affects only its visible body and equipment proxies.
            if let Err(error) = self.chicken_body.set_visual_hidden(base == Some(0)) {
                if mode.chicken_pose {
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

    pub fn update_classic(&mut self, player: LivePlayer, mode: &Mode, now: f32, speed_owned: bool) -> Result<(), Fault> {
        if player != self.player {
            return Err(Fault::cancelled("player identity changed before classic update"));
        }
        let slot = player.slot;
        let health = if mode.health_decay && now >= self.next_decay {
            self.next_decay = now + mode.health_decay_settings.interval;
            let health = s2sdk::GetClientHealth(slot);
            let decayed = mode.health_decay_settings.decay(health, self.attributes.health);
            if decayed != health {
                s2sdk::SetClientHealth(slot, decayed);
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(Debug, "player", "classic decay slot={slot} before={health} after={decayed}");
                }
            }
            Some(decayed)
        } else {
            None
        };
        self.update_classic_speed(mode, health, speed_owned)
    }

    fn speed_owned_now(&self, current: f32) -> bool {
        self.speed_written.map_or_else(
            || speed_matches(current, self.speed),
            |write| write.owns(current, f64::from(s2sdk::GetGameTime())),
        )
    }

    fn owns_overlay_speed(&mut self) -> bool {
        if self.speed_relinquished {
            return false;
        }
        let overlay_speed =
            self.overlay_speed_sync || self.round_movement.speed.is_some() || self.overlay.speed.is_some() || self.overlay.ghost.is_some();
        if overlay_speed && !self.speed_owned_now(s2sdk::GetClientSpeed(self.player.slot)) {
            self.speed_written = None;
            self.speed_relinquished = true;
        }
        !self.speed_relinquished
    }

    fn update_classic_speed(&mut self, mode: &Mode, health: Option<i32>, speed_owned: bool) -> Result<(), Fault> {
        let slot = self.player.slot;
        if (self.overlay_speed_sync
            || self.round_movement.speed.is_some()
            || self.overlay.speed.is_some()
            || mode.health_speed
            || mode.periodic_speed.is_some()
            || !speed_matches(self.base_speed, 1.0)
            || ghost_speed_multiplier(self.overlay.ghost.or(mode.ghost), slot) != 1.0)
            && !speed_owned
        {
            let base_speed = self.base_speed(mode).map_err(Fault::round)?;
            let health_scale = if mode.health_speed {
                let health = health.unwrap_or_else(|| s2sdk::GetClientHealth(slot));
                mode.health_curve.scaling(health, self.attributes.health).1
            } else {
                1.0
            };
            let periodic_scale = if mode.periodic_speed.is_some() {
                self.movement_scale.and_then(|movement| movement.speed).unwrap_or(1.0)
            } else {
                1.0
            };
            let mechanism = if mode.health_speed {
                Some(Mechanism::HealthSpeed)
            } else {
                mode.periodic_speed.is_some().then_some(Mechanism::PeriodicSpeed)
            };
            let speed = composed_speed(base_speed, health_scale, periodic_scale)
                .map_err(|error| mechanism.map_or_else(|| Fault::round(error), |mechanism| Fault::mechanism(mechanism, error)))?;
            let adjusted = adjusted_movement(speed, self.round_movement.speed);
            self.blocks_move_input = adjusted == 0.0;
            // A zero native modifier also brakes external horizontal impulses. Zero the wish axes
            // instead, leaving native movement at the role's unmodified speed.
            if self.blocks_move_input && speed == 1.0 && self.speed_written.is_none() {
                self.overlay_speed_sync = false;
                return Ok(());
            }
            if !self.owns_overlay_speed() {
                return Ok(());
            }
            let speed = if self.blocks_move_input { speed } else { adjusted };
            self.apply_speed(speed);
            self.overlay_speed_sync = false;
        }
        Ok(())
    }

    fn apply_speed(&mut self, speed: f32) {
        let slot = self.player.slot;
        if !speed_matches(s2sdk::GetClientSpeed(slot), speed) {
            self.speed_written = Some(crate::game::VelocityWrite {
                value: speed,
                at: f64::from(s2sdk::GetGameTime()),
            });
            s2sdk::SetClientSpeed(slot, speed);
        }
    }

    pub fn update_periodic_movement(&mut self, movement: funrounds_core::MovementScale, mode: &Mode, speed_owned: bool) -> Result<(), Fault> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("player identity changed before periodic movement update"));
        }
        if movement.gravity.is_some() && self.temporary_movement.is_none() && !self.gravity_relinquished {
            let on_ladder = self.was_on_ladder
                && read_move_type(self.player).map_err(|detail| self.movement_fault("periodic_gravity.apply", detail))? == SOURCE2_MOVE_TYPE_LADDER;
            let current_gravity = s2sdk::GetClientGravity(self.player.slot);
            if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written))
                && !(self.was_on_ladder && speed_matches(current_gravity, 1.0))
            {
                self.gravity_written = None;
                self.gravity_relinquished = true;
            }
            if !on_ladder {
                self.was_on_ladder = false;
            }
        }
        let speed_owned = speed_owned || movement.speed.is_some() && !self.owns_overlay_speed();
        let periodic_speed = movement
            .speed
            .filter(|_| mode.periodic_speed.is_some() && !speed_owned)
            .map(|periodic_scale| {
                let health_scale = if mode.health_speed {
                    mode.health_curve
                        .scaling(s2sdk::GetClientHealth(self.player.slot), self.attributes.health)
                        .1
                } else {
                    1.0
                };
                let base_speed = self.base_speed(mode)?;
                composed_speed(base_speed, health_scale, periodic_scale)
            })
            .transpose()
            .map_err(|error| Fault::mechanism(Mechanism::PeriodicSpeed, error))?;
        let periodic_gravity = movement
            .gravity
            .filter(|_| mode.periodic_gravity.is_some())
            .map(|scale| composed_gravity(self.base_gravity(mode), scale))
            .transpose()
            .map_err(|error| Fault::mechanism(Mechanism::PeriodicGravity, error))?
            .filter(|_| self.temporary_movement.is_none() && !self.gravity_relinquished);
        if let Some(speed) = periodic_speed {
            self.apply_speed(speed);
        }
        if let Some(gravity) = periodic_gravity {
            self.write_owned_gravity(gravity);
        }
        self.movement_scale = Some(merge_movement_scale(self.movement_scale, movement));
        Ok(())
    }

    pub(crate) fn temporary_movement_owner(&self) -> Option<TemporaryMovementOwner> {
        self.temporary_movement.map(|state| state.owner)
    }

    pub(crate) fn movement_waits_for_release(&self, button_mask: u64) -> bool {
        self.movement_wait_for_release & button_mask != 0
    }

    pub(crate) fn observe_movement_buttons(&mut self, buttons: u64) {
        self.movement_wait_for_release &= buttons;
    }

    pub(crate) fn interrupt_temporary_movement(&mut self) -> Result<(), Fault> {
        let movement_buttons = (1 << 1) | (1 << 5);
        self.stop_temporary_movement(movement_buttons)
    }

    pub(crate) fn stop_temporary_movement(&mut self, wait_for_release: u64) -> Result<(), Fault> {
        self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & wait_for_release;
        self.release_temporary_movement()
    }

    pub(crate) fn acquire_temporary_movement(&mut self, owner: TemporaryMovementOwner, gravity: f32) -> Result<(), Fault> {
        let mechanism = match owner {
            TemporaryMovementOwner::WallHang => Mechanism::WallHang,
            TemporaryMovementOwner::Grapple => Mechanism::Grapple,
        };
        if !gravity.is_finite() {
            return Err(Fault::mechanism(mechanism, "temporary movement gravity is not finite"));
        }
        if let Some(existing) = self.temporary_movement {
            if existing.owner == owner && !existing.releasing {
                return Ok(());
            }
            self.release_temporary_movement()?;
        }
        if self.gravity_relinquished || LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("temporary movement pawn is stale or gravity ownership was relinquished"));
        }
        let previous = s2sdk::GetClientGravity(self.player.slot);
        if !previous.is_finite() {
            return Err(self.movement_fault("gravity.acquire", format!("{owner:?}: invalid snapshot {previous}")));
        }
        let lease = Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner: mechanism,
        };
        if !self.leases.claim(lease) {
            return Err(Fault::cancelled("previous movement owner is still active"));
        }
        if !speed_matches(previous, gravity) {
            s2sdk::SetClientGravity(self.player.slot, gravity);
        }
        self.temporary_movement = Some(TemporaryMovement {
            owner,
            previous_gravity: previous,
            releasing: false,
            installed_gravity: gravity,
        });
        Ok(())
    }

    fn clear_temporary_movement(&mut self) {
        if let Some(lease) = self.leases.held(self.lease_task(), Resource::Movement) {
            self.leases.release(lease);
        }
        self.temporary_movement = None;
    }

    pub(crate) fn release_temporary_movement(&mut self) -> Result<(), Fault> {
        let Some(state) = &mut self.temporary_movement else { return Ok(()) };
        state.releasing = true;
        let state = *state;
        if !s2sdk::IsValidEntHandle(self.player.pawn_handle)
            || s2sdk::EntHandleToEntPointer(self.player.pawn_handle) == 0
            || s2sdk::EntPointerToEntHandle(s2sdk::EntHandleToEntPointer(self.player.pawn_handle)) != self.player.pawn_handle
        {
            // The captured entity no longer exists; its old property cannot be reached or affect a new life.
            self.clear_temporary_movement();
            self.gravity_written = None;
            return Ok(());
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled(
                "captured movement pawn is still valid but no longer current; snapshot retained",
            ));
        }
        let current = s2sdk::GetClientGravity(self.player.slot);
        if !speed_matches(current, state.installed_gravity) {
            let ladder_reset = speed_matches(current, 1.0)
                && (self.was_on_ladder
                    || read_move_type(self.player).map_err(|error| self.movement_fault("gravity.release", error))? == SOURCE2_MOVE_TYPE_LADDER);
            if ladder_reset {
                self.was_on_ladder = true;
                self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & ((1 << 1) | (1 << 5));
            } else {
                // A second writer owns gravity now; do not reclaim it this life.
                self.clear_temporary_movement();
                self.gravity_written = None;
                self.gravity_relinquished = true;
                self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & ((1 << 1) | (1 << 5));
                return Ok(());
            }
        }
        let resumed = state.previous_gravity;
        if !speed_matches(current, resumed) {
            s2sdk::SetClientGravity(self.player.slot, resumed);
        }
        self.clear_temporary_movement();
        Ok(())
    }

    pub(crate) fn update_wall_hang(&mut self, enabled: bool) -> Result<(), Fault> {
        const IN_JUMP: u64 = 1 << 1;
        const ON_GROUND: i32 = 1;
        let active_owner = self.temporary_movement_owner();
        if (!enabled && active_owner.is_none()) || active_owner == Some(TemporaryMovementOwner::Grapple) {
            return Ok(());
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("player identity changed before wall-hang update"));
        }
        let buttons = s2sdk::GetClientButtons(self.player.slot, 0);
        self.observe_movement_buttons(buttons);
        if !enabled {
            self.movement_wait_for_release |= buttons & IN_JUMP;
            self.release_temporary_movement()?;
            return Ok(());
        }
        let jump_held = wall_hang_jump_held(self.player)?;
        if !crate::imomoe_native_base::HasPlayerMovementHullSupport() {
            return Err(Fault::mechanism(Mechanism::WallHang, "native movement-hull support became unavailable"));
        }
        if self.movement_waits_for_release(IN_JUMP) {
            return Ok(());
        }
        let walk = s2sdk::GetEntityMoveType(self.player.pawn_handle) == s2sdk::MoveType::Walk;
        let airborne = s2sdk::GetClientFlags(self.player.slot) & ON_GROUND == 0;
        if !walk || !airborne || !jump_held {
            if active_owner == Some(TemporaryMovementOwner::WallHang) {
                if !walk && jump_held {
                    self.movement_wait_for_release |= IN_JUMP;
                }
                self.release_temporary_movement()?;
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(
                        Debug,
                        "player",
                        "wall_hang=released slot={} pawn={} reason={}",
                        self.player.slot,
                        self.player.pawn_handle,
                        if !walk {
                            "movement_type"
                        } else if !airborne {
                            "landed"
                        } else {
                            "jump_released"
                        },
                    );
                }
            }
            return Ok(());
        }
        let touching_world = wall_hang_world_contact(self.player)?;
        if active_owner == Some(TemporaryMovementOwner::WallHang) {
            if !touching_world {
                self.release_temporary_movement()?;
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(
                        Debug,
                        "player",
                        "wall_hang=released slot={} pawn={} reason=contact_lost qualification_retained=1",
                        self.player.slot,
                        self.player.pawn_handle
                    );
                }
                return Ok(());
            }
            stop_temporary_player_velocity(self.player, Mechanism::WallHang)?;
        } else if touching_world {
            self.acquire_temporary_movement(TemporaryMovementOwner::WallHang, 0.0)?;
            stop_temporary_player_velocity(self.player, Mechanism::WallHang)?;
            if crate::logging::debug_enabled() {
                crate::logging::emit!(
                    Debug,
                    "player",
                    "wall_hang=latched slot={} pawn={} gravity=0",
                    self.player.slot,
                    self.player.pawn_handle
                );
            }
        }
        Ok(())
    }

    pub fn self_push(&mut self, player: LivePlayer, weapon: &str) -> Result<(), Fault> {
        if player != self.player || LivePlayer::resolve(player.slot) != Some(player) {
            return Err(Fault::cancelled("player identity changed before self-push"));
        }
        let name = if weapon.starts_with("weapon_") {
            weapon.to_owned()
        } else {
            format!("weapon_{weapon}")
        };
        let Some(force) = funrounds_core::self_push_force(&name) else {
            return Ok(());
        };
        let buttons = s2sdk::GetClientButtons(player.slot, 0);
        if self_push_suppressed(buttons, s2sdk::GetClientFlags(player.slot)) {
            return Ok(());
        }
        self.interrupt_temporary_movement()?;
        let before = s2sdk::GetClientAbsVelocity(player.slot);
        let angles = s2sdk::GetClientEyeAngles(player.slot);
        let velocity = self_push_velocity(before, angles, force);
        s2sdk::SetClientAbsVelocity(player.slot, &velocity);
        if crate::logging::debug_enabled() {
            crate::logging::emit!(
                Debug,
                "player",
                "classic push slot={} weapon={name} force={force} before={before:?} target={velocity:?}",
                player.slot
            );
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, mode: &Mode, equipment: &[String], current: impl Fn() -> bool) -> PlayerResult<()> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before applying effects"));
        }
        ensure_equipment_action_current(&current)?;
        self.vital_restores = Some(VitalRestores::default());
        self.replace_equipment_inner(equipment, mode, &current)?;
        if self.pending_loadout.is_some() {
            return Ok(());
        }
        self.apply_loadout_properties(mode, &current)
    }

    fn apply_loadout_properties(&mut self, mode: &Mode, current: &impl Fn() -> bool) -> PlayerResult<()> {
        ensure_equipment_action_current(current)?;
        let fail = |detail| PlayerFailure::failed("loadout.birth", detail);
        if let Some(max_health) = mode_max_health(mode, self.attributes.health) {
            self.write_owned_max_health(max_health).map_err(fail)?;
            ensure_equipment_action_current(current)?;
        }
        let player = self.player;
        let writes = self.vital_restores.as_mut().expect("birth writes were reserved before loadout");
        write_birth_value(
            &mut writes.health,
            self.attributes.health,
            current,
            || Ok(s2sdk::GetClientHealth(player.slot)),
            |value| {
                s2sdk::SetClientHealth(player.slot, value);
                Ok(())
            },
        )?;
        write_birth_value(
            &mut writes.armor,
            self.attributes.armor,
            current,
            || Ok(s2sdk::GetClientArmor(player.slot)),
            |value| {
                s2sdk::SetClientArmor(player.slot, value);
                Ok(())
            },
        )?;
        write_birth_value(
            &mut writes.helmet,
            self.attributes.helmet,
            current,
            || player.helmet(),
            |value| player.set_helmet(value),
        )?;
        let speed = self.base_speed(mode).map_err(|error| fail(error.into()))?;
        self.apply_speed(speed);
        ensure_equipment_action_current(current)?;
        self.write_owned_gravity(mode.gravity);
        ensure_equipment_action_current(current)?;
        if let (Some(_), Some(rgb)) = (&self.color, mode.color) {
            self.write_owned_rgb(rgb.map(f32::from));
            ensure_equipment_action_current(current)?;
        }
        self.view.apply(player, self.round, mode)?;
        ensure_equipment_action_current(current)
    }

    pub(crate) fn commit_birth(&mut self) {
        self.vital_restores = None;
        self.replacement = None;
    }

    pub(crate) fn abort_birth(&mut self, refills: &mut equipment::EquipmentLifecycle, current: bool) {
        self.retirement = Retirement::AbortedBirth;
        self.cancel_loadout(refills, current);
    }

    pub(crate) fn birth_aborted(&self) -> bool {
        self.retirement == Retirement::AbortedBirth
    }

    pub(crate) fn owns_aborted_birth_fov(&self, controller: i32) -> bool {
        self.birth_aborted() && self.view.owns_controller_fov(controller)
    }

    pub(crate) fn restore_aborted_birth(
        &mut self,
        refills: &mut equipment::EquipmentLifecycle,
        current: bool,
        same_connection: bool,
    ) -> Result<(), Fault> {
        self.weapon_rules.restore(self.player, &mut refills.ammo_recovery);
        if !current {
            // Only entity receipts can survive the old life. FOV belongs to the controller until that connection ends.
            self.vital_restores = None;
            self.cancel_loadout(refills, false);
            let scope = Scope::Operation("loadout.birth_rollback");
            let presentation = self.restore_presentation(scope);
            let local = self.view.restore_after_life(same_connection);
            return self.finish_player_restore(scope, local, presentation);
        }
        self.restore_owned_speed();
        self.restore_owned_gravity();
        self.restore_owned_color();
        let results = [self.restore_vital_values(), self.restore_owned_max_health(), self.view.restore()];
        let scope = Scope::Operation("loadout.birth_rollback");
        let presentation = self.restore_presentation(scope);
        self.finish_player_restore(scope, finish_rollback(results.into_iter()), presentation)
    }

    fn restore_vital_values(&mut self) -> Result<(), String> {
        let Some(writes) = &mut self.vital_restores else { return Ok(()) };
        let player = self.player;
        let results = [
            restore_vital_value(
                &mut writes.health,
                || Ok(s2sdk::GetClientHealth(player.slot)),
                |value| {
                    s2sdk::SetClientHealth(player.slot, value);
                    Ok(())
                },
            ),
            restore_vital_value(
                &mut writes.armor,
                || Ok(s2sdk::GetClientArmor(player.slot)),
                |value| {
                    s2sdk::SetClientArmor(player.slot, value);
                    Ok(())
                },
            ),
            restore_vital_value(&mut writes.helmet, || player.helmet(), |value| player.set_helmet(value)),
        ];
        finish_rollback(results.into_iter())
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
            work.mode.id,
            pending.requested,
            pending.handle,
            classname.as_deref().expect("confirmed item classname"),
            pending.expected_definition,
            owner.expect("confirmed item owner"),
            pending.issued_tick,
        );
        self.grant_equipment_items(&work.remaining, &work.mode, None, work.team, &current)?;
        if self.pending_loadout.is_some() {
            return Ok(());
        }
        self.apply_loadout_properties(&work.mode, &current)
    }

    pub fn upgraded_weapon(&self) -> Option<(i32, String, u16)> {
        self.upgraded_weapon.clone()
    }

    pub fn replace_upgrade_weapon(&mut self, target: i32, equipment: &[String], mode: &Mode, current: impl Fn() -> bool) -> PlayerResult<i32> {
        ensure_equipment_action_current(&current)?;
        self.replace_weapon_inner(target, equipment, mode, &current)?;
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

    pub fn lifesteal(&mut self, player: LivePlayer, health_damage: i32, armor_damage: i32, energy_shield: bool) -> PlayerResult<()> {
        if player != self.player || LivePlayer::resolve_present(player.slot) != Some(player) {
            return Err(PlayerFailure::stale("player identity changed before lifesteal"));
        }
        let fail = |detail| PlayerFailure::failed("combat.lifesteal", detail);
        self.write_owned_max_health(funrounds_core::LIFESTEAL_MAX_HEALTH).map_err(fail)?;
        let health = s2sdk::GetClientHealth(player.slot);
        if energy_shield {
            let (restored_health, _) = funrounds_core::lifesteal_recovery(health, 0, health_damage, 0);
            s2sdk::SetClientHealth(player.slot, restored_health);
            return Ok(());
        }
        let armor = s2sdk::GetClientArmor(player.slot);
        let (restored_health, restored_armor) = funrounds_core::lifesteal_recovery(health, armor, health_damage, armor_damage);
        if armor < 1 {
            let _ = s2sdk::GiveNamedItem(player.slot, &Str::from_str("item_assaultsuit"));
            if s2sdk::GetClientArmor(player.slot) < 1 || !player.helmet().map_err(fail)? {
                return Err(fail("item_assaultsuit did not enable armor and helmet for lifesteal".into()));
            }
        }
        s2sdk::SetClientHealth(player.slot, restored_health);
        s2sdk::SetClientArmor(player.slot, restored_armor);
        Ok(())
    }

    pub fn random_damage_heal(player: LivePlayer, amount: i32) -> PlayerResult<()> {
        if LivePlayer::resolve(player.slot) != Some(player) {
            return Err(PlayerFailure::stale("attacker changed before random-damage healing"));
        }
        player.add_health(amount);
        Ok(())
    }

    pub fn equipment_restored(&self) -> bool {
        self.replacement.is_none()
    }

    pub(crate) fn recovery_complete(&self) -> bool {
        self.equipment_restored()
            && self
                .vital_restores
                .as_ref()
                .is_none_or(|writes| writes.health.is_none() && writes.armor.is_none() && writes.helmet.is_none())
            && self.presentation_restored()
            && self.temporary_movement.is_none()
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
        if self.third_person.is_clean() && self.chicken_body.is_clean() {
            self.leases.release_owner(self.lease_task(), Mechanism::ChickenPose);
        }
        if self.third_person.is_clean()
            && self.mine_disguise.is_none()
            && self.mine_scale.is_none()
            && self.mine_movement.is_clean()
            && !self.weapon_rules.rolling_attack_held(Mechanism::PotatoMine)
        {
            self.leases.release_owner(self.lease_task(), Mechanism::PotatoMine);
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
            if s2sdk::IsValidEntHandle(pawn) && (s2sdk::GetEntityModelScale(pawn) - installed).abs() < 0.001 {
                s2sdk::SetEntityModelScale(pawn, original);
                if (s2sdk::GetEntityModelScale(pawn) - original).abs() > 0.001 {
                    return Err(format!("mine pawn scale restoration failed for slot {}", self.player.slot));
                }
            }
            self.mine_scale = None;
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

    pub(crate) fn restore_pawn_properties(&mut self, keep_life_vitals: bool) -> Result<(), Fault> {
        if !keep_life_vitals {
            self.vital_restores = None;
        }
        let movement = self.restore_pawn_movement();
        let vitals = finish_rollback([self.restore_owned_max_health(), self.restore_vital_values()].into_iter())
            .map_err(|detail| PlayerFailure::failed("player_effect.vitals_restore", detail).into_fault(self.identity));
        match (vitals, movement) {
            (Err(vitals), Err(movement)) => Err(vitals.context(movement)),
            (vitals, movement) => vitals.and(movement),
        }
    }

    fn restore_pawn_movement(&mut self) -> Result<(), Fault> {
        let temporary = self.release_temporary_movement();
        self.restore_owned_speed();
        self.restore_owned_gravity();
        temporary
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

    fn restore_owned_speed(&mut self) {
        let Some(speed) = owned_value_to_restore(Some(self.speed), self.player, LivePlayer::resolve_present(self.player.slot)) else {
            return;
        };
        if self.speed_written.is_none() || !self.speed_owned_now(s2sdk::GetClientSpeed(self.player.slot)) {
            self.speed_written = None;
            return;
        }
        s2sdk::SetClientSpeed(self.player.slot, speed);
        self.speed_written = None;
    }

    fn write_owned_max_health(&mut self, max_health: i32) -> Result<(), String> {
        let original = self.max_health.ok_or("max-health original value was not captured")?;
        let before = read_max_health(self.player)?;
        if before != max_health {
            write_max_health(self.player, max_health)?;
            self.max_health_restore = Some(VitalRestore::owned(original, max_health));
        } else if self.max_health_restore.is_some_and(|receipt| receipt.written != Some(before)) {
            self.max_health_restore = None;
        }
        Ok(())
    }

    fn restore_owned_max_health(&mut self) -> Result<(), String> {
        let player = self.player;
        if self.max_health_restore.is_some() && LivePlayer::resolve_present(player.slot) != Some(player) {
            self.max_health_restore = None;
        }
        restore_vital_value(
            &mut self.max_health_restore,
            || read_max_health(player),
            |value| write_max_health(player, value),
        )
    }

    fn write_owned_gravity(&mut self, gravity: f32) {
        if self.gravity_relinquished || self.temporary_movement.is_some() {
            return;
        }
        if !speed_matches(s2sdk::GetClientGravity(self.player.slot), gravity) {
            self.gravity_written = Some(gravity);
            s2sdk::SetClientGravity(self.player.slot, gravity);
        } else if self.gravity_written.is_some_and(|ours| !speed_matches(ours, gravity)) {
            self.gravity_written = None;
        }
    }

    fn restore_owned_gravity(&mut self) {
        if self.temporary_movement.is_some() || self.gravity_relinquished {
            return;
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return;
        }
        let Some(written) = self.gravity_written else { return };
        let current = s2sdk::GetClientGravity(self.player.slot);
        let ladder_reset_still_owned = self.was_on_ladder && speed_matches(current, 1.0);
        if !ladder_reset_still_owned && owned_float_to_restore(self.gravity, Some(written), current).is_none() {
            self.gravity_written = None;
            return;
        }
        s2sdk::SetClientGravity(self.player.slot, self.gravity);
        self.gravity_written = None;
        self.was_on_ladder = false;
    }

    fn write_owned_rgb(&mut self, rgb: [f32; 3]) {
        let Some(color) = self.color.as_mut() else { return };
        let before = s2sdk::GetClientRenderColor(self.player.slot);
        let current = [before.x, before.y, before.z];
        for i in 0..3 {
            if current[i] != rgb[i] {
                color.written[i] = Some(rgb[i]);
            } else if color.written[i] != Some(current[i]) {
                color.written[i] = None;
            }
        }
        if current != rgb {
            s2sdk::SetClientRenderColor(
                self.player.slot,
                &Vec4 {
                    x: rgb[0],
                    y: rgb[1],
                    z: rgb[2],
                    w: before.w,
                },
            );
        }
    }

    fn restore_owned_color(&mut self) {
        let Some(color) = self.color.as_mut() else { return };
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return;
        }
        let current = s2sdk::GetClientRenderColor(self.player.slot);
        let channels = [current.x, current.y, current.z];
        let restore = owned_rgb_to_restore(color.original, std::mem::take(&mut color.written), channels);
        if restore.iter().any(Option::is_some) {
            s2sdk::SetClientRenderColor(
                self.player.slot,
                &Vec4 {
                    x: restore[0].unwrap_or(current.x),
                    y: restore[1].unwrap_or(current.y),
                    z: restore[2].unwrap_or(current.z),
                    w: current.w,
                },
            );
        }
    }
}

fn speed_matches(actual: f32, expected: f32) -> bool {
    actual.is_finite() && (actual - expected).abs() <= 0.0001
}

fn ensure_equipment_action_current(current: &impl Fn() -> bool) -> PlayerResult<()> {
    if current() {
        Ok(())
    } else {
        Err(PlayerFailure::stale("equipment action became stale during engine call"))
    }
}

fn commit_equipment_receipt<T>(receipt: &mut Option<T>, current: &impl Fn() -> bool) -> PlayerResult<()> {
    ensure_equipment_action_current(current)?;
    *receipt = None;
    Ok(())
}

fn run_equipment_action<T>(current: &impl Fn() -> bool, action: impl FnOnce() -> T) -> PlayerResult<T> {
    ensure_equipment_action_current(current)?;
    let result = action();
    ensure_equipment_action_current(current)?;
    Ok(result)
}

fn write_birth_value<T: Copy + Eq>(
    written: &mut Option<VitalRestore<T>>,
    target: T,
    current: &impl Fn() -> bool,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> PlayerResult<()> {
    let fail = |detail| PlayerFailure::failed("loadout.birth", detail);
    ensure_equipment_action_current(current)?;
    let original = read().map_err(fail)?;
    if original != target {
        write(target).map_err(fail)?;
        *written = Some(VitalRestore::owned(original, target));
    }
    ensure_equipment_action_current(current)
}

fn restore_vital_value<T: Copy + Eq>(
    written: &mut Option<VitalRestore<T>>,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    let Some(receipt) = written.as_mut() else { return Ok(()) };
    let before = read()?;
    if before != receipt.original && receipt.written.is_none_or(|value| value == before) {
        receipt.written = Some(before);
        write(receipt.original)?;
    }
    *written = None;
    Ok(())
}

fn ghost_targets_slot(ghost: GhostSettings, slot: i32) -> bool {
    ghost.team != TeamFilter::None && ghost.team.matches(s2sdk::GetClientTeam(slot) as i32)
}

fn ghost_speed_multiplier(ghost: Option<GhostSettings>, slot: i32) -> f32 {
    ghost
        .filter(|settings| settings.speed_multiplier != 1.0 && ghost_targets_slot(*settings, slot))
        .map_or(1.0, |settings| settings.speed_multiplier)
}

fn composed_speed(base: f32, health: f32, periodic: f32) -> Result<f32, &'static str> {
    let speed = base * health * periodic;
    if !speed.is_finite() || speed <= 0.0 {
        return Err("combined movement speed must be finite and positive");
    }
    Ok(speed)
}

fn adjusted_movement(base: f32, draw: Option<f32>) -> f32 {
    draw.map_or(base, |value| ((f64::from(base) - 1.0) + f64::from(value)).max(0.0) as f32)
}

fn composed_gravity(base: f32, periodic: f32) -> Result<f32, &'static str> {
    let gravity = base * periodic;
    if !base.is_finite() || base <= 0.0 || !periodic.is_finite() || periodic <= 0.0 || !gravity.is_finite() || gravity <= 0.0 {
        return Err("combined movement gravity must be finite and positive");
    }
    Ok(gravity)
}

fn merge_movement_scale(current: Option<funrounds_core::MovementScale>, update: funrounds_core::MovementScale) -> funrounds_core::MovementScale {
    let current = current.unwrap_or(funrounds_core::MovementScale { speed: None, gravity: None });
    funrounds_core::MovementScale {
        speed: update.speed.or(current.speed),
        gravity: update.gravity.or(current.gravity),
    }
}

fn owned_float_to_restore(original: f32, written: Option<f32>, current: f32) -> Option<f32> {
    written.filter(|written| speed_matches(current, *written)).map(|_| original)
}

fn owned_rgb_to_restore(original: [f32; 3], written: [Option<f32>; 3], current: [f32; 3]) -> [Option<f32>; 3] {
    std::array::from_fn(|index| {
        written[index]
            .filter(|written| speed_matches(current[index], *written))
            .map(|_| original[index])
    })
}

fn mode_max_health(mode: &Mode, birth_health: i32) -> Option<i32> {
    if mode.lifesteal || mode.damage.random.is_some() {
        Some(funrounds_core::LIFESTEAL_MAX_HEALTH)
    } else if matches!(mode.self_damage, Some(funrounds_core::SelfDamage::MissPenalty)) && birth_health > 100 {
        Some(birth_health)
    } else {
        None
    }
}

fn max_health_pawn(player: LivePlayer) -> Result<usize, String> {
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err("player identity changed before max health access".into());
    }
    if s2sdk::GetSchemaOffset(&Str::from_str(MAX_HEALTH_CLASS), &Str::from_str(MAX_HEALTH_FIELD)) < 0 {
        return Err(format!("{MAX_HEALTH_CLASS}.{MAX_HEALTH_FIELD} schema unavailable"));
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err("player pawn handle changed before max health access".into());
    }
    Ok(pawn)
}

fn read_max_health(player: LivePlayer) -> Result<i32, String> {
    let pawn = max_health_pawn(player)?;
    let max_health = s2sdk::GetEntSchema2(pawn, &Str::from_str(MAX_HEALTH_CLASS), &Str::from_str(MAX_HEALTH_FIELD), 0);
    i32::try_from(max_health).map_err(|_| format!("invalid {MAX_HEALTH_CLASS}.{MAX_HEALTH_FIELD} value: {max_health}"))
}

fn read_move_type(player: LivePlayer) -> Result<i64, String> {
    // Cleanup also reads the captured pawn after death, before it is removed.
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err("player identity changed before move-type access".into());
    }
    if s2sdk::GetSchemaOffset(&Str::from_str(MOVE_TYPE_CLASS), &Str::from_str(MOVE_TYPE_FIELD)) < 0 {
        return Err(format!("{MOVE_TYPE_CLASS}.{MOVE_TYPE_FIELD} schema unavailable"));
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err("player pawn handle changed before move-type access".into());
    }
    Ok(s2sdk::GetEntSchema2(
        pawn,
        &Str::from_str(MOVE_TYPE_CLASS),
        &Str::from_str(MOVE_TYPE_FIELD),
        0,
    ))
}

fn wall_hang_jump_held(player: LivePlayer) -> Result<bool, Fault> {
    const IN_JUMP: i64 = 1 << 1;
    let fail = |reason: &str| Fault::mechanism(Mechanism::WallHang, reason);
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed before jump state read"));
    }
    for (class, field) in [
        ("CBasePlayerPawn", "m_pMovementServices"),
        ("CPlayer_MovementServices", "m_nQueuedButtonDownMask"),
        ("CPlayer_MovementServices", "m_nQueuedButtonChangeMask"),
        ("CPlayer_MovementServices", "m_nButtons"),
        ("CInButtonState", "m_pButtonStates"),
    ] {
        if s2sdk::GetSchemaOffset(&Str::from_str(class), &Str::from_str(field)) < 0 {
            return Err(fail("live player jump-input schema unavailable"));
        }
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err(Fault::cancelled("player pawn handle changed before jump state read"));
    }
    let movement = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_pMovementServices"), 0) as usize;
    if movement == 0 {
        return Err(fail("live player movement services unavailable"));
    }
    let button_state = s2sdk::GetEntSchema2(movement, &Str::from_str("CPlayer_MovementServices"), &Str::from_str("m_nButtons"), 0) as usize;
    if button_state == 0 {
        return Err(fail("live player button state unavailable"));
    }
    let queued_down = s2sdk::GetEntSchema2(
        movement,
        &Str::from_str("CPlayer_MovementServices"),
        &Str::from_str("m_nQueuedButtonDownMask"),
        0,
    );
    let queued_change = s2sdk::GetEntSchema2(
        movement,
        &Str::from_str("CPlayer_MovementServices"),
        &Str::from_str("m_nQueuedButtonChangeMask"),
        0,
    );
    let down = s2sdk::GetEntSchema2(button_state, &Str::from_str("CInButtonState"), &Str::from_str("m_pButtonStates"), 0);
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed while reading jump input"));
    }
    let held = if queued_change & IN_JUMP != 0 {
        queued_down & IN_JUMP != 0
    } else {
        down & IN_JUMP != 0
    };
    Ok(held)
}

fn wall_hang_world_contact(player: LivePlayer) -> Result<bool, Fault> {
    const SWEEP_DISTANCE: f32 = 2.0;
    const INSET: f32 = 0.5;
    const DIAGONAL: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const DIRECTIONS: [(f32, f32); 8] = [
        (1.0, 0.0),
        (DIAGONAL, DIAGONAL),
        (0.0, 1.0),
        (-DIAGONAL, DIAGONAL),
        (-1.0, 0.0),
        (-DIAGONAL, -DIAGONAL),
        (0.0, -1.0),
        (DIAGONAL, -DIAGONAL),
    ];
    let mechanism = Mechanism::WallHang;
    let fail = |reason: &str| Fault::mechanism(mechanism, reason);
    if LivePlayer::resolve_present(player.slot) != Some(player)
        || !s2sdk::IsValidEntHandle(player.pawn_handle)
        || s2sdk::EntHandleToEntPointer(player.pawn_handle) == 0
    {
        return Err(Fault::cancelled("wall-hang pawn identity changed before hull query"));
    }
    for (class, field) in [
        ("CBaseEntity", "m_pCollision"),
        ("CCollisionProperty", "m_vecMins"),
        ("CCollisionProperty", "m_vecMaxs"),
    ] {
        if s2sdk::GetSchemaOffset(&Str::from_str(class), &Str::from_str(field)) < 0 {
            return Err(fail("live pawn collision-hull schema unavailable"));
        }
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    let collision = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    if collision == 0 {
        return Err(fail("live pawn collision property unavailable"));
    }
    let entity_mins = s2sdk::GetEntSchemaVector3D2(collision, &Str::from_str("CCollisionProperty"), &Str::from_str("m_vecMins"), 0);
    let entity_maxs = s2sdk::GetEntSchemaVector3D2(collision, &Str::from_str("CCollisionProperty"), &Str::from_str("m_vecMaxs"), 0);
    if ![entity_mins.x, entity_mins.y, entity_mins.z, entity_maxs.x, entity_maxs.y, entity_maxs.z]
        .iter()
        .all(|value| value.is_finite())
        || entity_maxs.x <= entity_mins.x
        || entity_maxs.y <= entity_mins.y
        || entity_maxs.z - entity_mins.z < 24.0
    {
        return Err(fail("live pawn collision hull is malformed"));
    }
    let mins = Vec3 {
        x: entity_mins.x + INSET,
        y: entity_mins.y + INSET,
        z: entity_mins.z + INSET,
    };
    let maxs = Vec3 {
        x: entity_maxs.x - INSET,
        y: entity_maxs.y - INSET,
        z: entity_maxs.z - INSET,
    };
    if maxs.x <= mins.x || maxs.y <= mins.y || maxs.z <= mins.z {
        return Err(fail("live pawn collision hull is too small for the movement trace"));
    }
    let origin = s2sdk::GetClientAbsOrigin(player.slot);
    if ![origin.x, origin.y, origin.z].iter().all(|value| value.is_finite()) {
        return Err(fail("live player origin is not finite"));
    }
    let mut best_gap = f32::INFINITY;
    for (x, y) in DIRECTIONS {
        let start = origin;
        let end = Vec3 {
            x: origin.x + x * SWEEP_DISTANCE,
            y: origin.y + y * SWEEP_DISTANCE,
            z: origin.z,
        };
        let mut position = Vec3::default();
        let mut fraction = f32::NAN;
        let mut hit = false;
        let mut hit_handle = -1;
        let mut start_solid = false;
        let mut normal = Vec3::default();
        if !crate::imomoe_native_base::TracePlayerMovementHull(
            player.pawn_handle,
            &start,
            &end,
            &mins,
            &maxs,
            &mut position,
            &mut fraction,
            &mut hit,
            &mut hit_handle,
            &mut start_solid,
            &mut normal,
        ) {
            return Err(fail("native player movement-hull query failed"));
        }
        if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
            return Err(fail("native movement-hull query returned a malformed fraction"));
        }
        if !hit || start_solid || !s2sdk::IsValidEntHandle(hit_handle) {
            continue;
        }
        if hit_handle != s2sdk::EntIndexToEntHandle(0) || s2sdk::GetEntityClassname(hit_handle).as_str() != "worldent" {
            continue;
        }
        let normal_length = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
        if !normal_length.is_finite() || !(0.8..=1.2).contains(&normal_length) {
            return Err(fail("native movement-hull query returned a malformed world normal"));
        }
        let gap = fraction * SWEEP_DISTANCE;
        if funrounds_core::wall_hang_contact_eligible(true, true, true, true, start_solid, gap, normal.z) {
            best_gap = best_gap.min(gap);
        }
    }
    Ok(best_gap.is_finite())
}

fn stop_temporary_player_velocity(player: LivePlayer, mechanism: Mechanism) -> Result<(), Fault> {
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed before temporary movement velocity clamp"));
    }
    let zero = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    s2sdk::SetEntityAbsVelocity(player.pawn_handle, &zero);
    let actual = s2sdk::GetEntityAbsVelocity(player.pawn_handle);
    if ![actual.x, actual.y, actual.z].iter().all(|value| value.is_finite()) || actual.x.abs() > 0.1 || actual.y.abs() > 0.1 || actual.z.abs() > 0.1 {
        return Err(Fault::mechanism(mechanism, "temporary movement velocity clamp failed readback"));
    }
    Ok(())
}

fn write_max_health(player: LivePlayer, max_health: i32) -> Result<(), String> {
    let pawn = max_health_pawn(player)?;
    s2sdk::SetEntSchema2(
        pawn,
        &Str::from_str(MAX_HEALTH_CLASS),
        &Str::from_str(MAX_HEALTH_FIELD),
        i64::from(max_health),
        true,
        0,
    );
    Ok(())
}

fn owned_value_to_restore<T>(value: Option<T>, expected: LivePlayer, current: Option<LivePlayer>) -> Option<T> {
    if current == Some(expected) { value } else { None }
}
fn finish_rollback(steps: impl Iterator<Item = Result<(), String>>) -> Result<(), String> {
    let errors = steps.filter_map(Result::err).collect::<Vec<_>>();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}
#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};

    static OWNED_TEST_MAX_HEALTH: AtomicI64 = AtomicI64::new(100);
    static OWNED_TEST_PAWN: AtomicI32 = AtomicI32::new(20);
    static OWNED_TEST_CONTROLLER: AtomicI32 = AtomicI32::new(10);
    static OWNED_TEST_BUTTONS: AtomicU64 = AtomicU64::new(0);
    static OWNED_TEST_MOVE_TYPE: AtomicI64 = AtomicI64::new(2);
    static OWNED_TEST_JUMP_DOWN: AtomicI64 = AtomicI64::new(0);
    static OWNED_TEST_QUEUED_BUTTON_DOWN: AtomicI64 = AtomicI64::new(0);
    static OWNED_TEST_QUEUED_BUTTON_CHANGE: AtomicI64 = AtomicI64::new(0);
    static OWNED_TEST_SPEED: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
    static OWNED_TEST_SPEED_WRITES: AtomicUsize = AtomicUsize::new(0);
    static OWNED_TEST_GRAVITY: AtomicU32 = AtomicU32::new(0.8_f32.to_bits());
    static OWNED_TEST_GRAVITY_WRITES: AtomicUsize = AtomicUsize::new(0);
    static OWNED_TEST_COLOR: [AtomicU32; 4] = [
        AtomicU32::new(10.0_f32.to_bits()),
        AtomicU32::new(20.0_f32.to_bits()),
        AtomicU32::new(30.0_f32.to_bits()),
        AtomicU32::new(0.6_f32.to_bits()),
    ];

    fn owned_test_color() -> [f32; 4] {
        [
            f32::from_bits(OWNED_TEST_COLOR[0].load(Ordering::Relaxed)),
            f32::from_bits(OWNED_TEST_COLOR[1].load(Ordering::Relaxed)),
            f32::from_bits(OWNED_TEST_COLOR[2].load(Ordering::Relaxed)),
            f32::from_bits(OWNED_TEST_COLOR[3].load(Ordering::Relaxed)),
        ]
    }

    unsafe extern "C" fn owned_test_max_clients() -> i32 {
        1
    }

    unsafe extern "C" fn owned_test_in_game(slot: i32) -> bool {
        slot == 0
    }

    unsafe extern "C" fn owned_test_controller(slot: i32) -> i32 {
        if slot == 0 { OWNED_TEST_CONTROLLER.load(Ordering::Relaxed) } else { -1 }
    }

    unsafe extern "C" fn owned_test_pawn(slot: i32) -> usize {
        if slot == 0 {
            OWNED_TEST_PAWN.load(Ordering::Relaxed) as usize
        } else {
            0
        }
    }

    unsafe extern "C" fn owned_test_valid(handle: i32) -> bool {
        matches!(handle, 10 | 11 | 20 | 21)
    }

    unsafe extern "C" fn owned_test_alive(slot: i32) -> bool {
        slot == 0
    }

    unsafe extern "C" fn owned_test_dead(_: i32) -> bool {
        false
    }

    unsafe extern "C" fn owned_test_dead_health(_: i32) -> i32 {
        0
    }

    unsafe extern "C" fn owned_test_health(slot: i32) -> i32 {
        if slot == 0 { 100 } else { 0 }
    }

    unsafe extern "C" fn owned_test_get_speed(_: i32) -> f32 {
        f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed))
    }

    unsafe extern "C" fn owned_test_set_speed(_: i32, speed: f32) {
        OWNED_TEST_SPEED_WRITES.fetch_add(1, Ordering::Relaxed);
        OWNED_TEST_SPEED.store(speed.to_bits(), Ordering::Relaxed);
    }

    unsafe extern "C" fn owned_test_pointer_to_handle(pointer: usize) -> i32 {
        pointer as i32
    }

    unsafe extern "C" fn owned_test_handle_to_pointer(handle: i32) -> usize {
        handle as usize
    }

    unsafe extern "C" fn owned_test_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
        0
    }

    unsafe extern "C" fn owned_test_get_schema(_: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i64 {
        match (class.as_str(), field.as_str(), index) {
            ("CBaseEntity", "m_iMaxHealth", _) => OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed),
            ("CBaseEntity", "m_MoveType", _) => OWNED_TEST_MOVE_TYPE.load(Ordering::Relaxed),
            ("CBasePlayerPawn", "m_pMovementServices", _) => 30,
            ("CPlayer_MovementServices", "m_nButtons", _) => 40,
            ("CPlayer_MovementServices", "m_nQueuedButtonDownMask", _) => OWNED_TEST_QUEUED_BUTTON_DOWN.load(Ordering::Relaxed),
            ("CPlayer_MovementServices", "m_nQueuedButtonChangeMask", _) => OWNED_TEST_QUEUED_BUTTON_CHANGE.load(Ordering::Relaxed),
            ("CInButtonState", "m_pButtonStates", 0) => OWNED_TEST_JUMP_DOWN.load(Ordering::Relaxed),
            _ => -1,
        }
    }

    unsafe extern "C" fn owned_test_set_max_health(_: usize, _: &plugify::Str, _: &plugify::Str, value: i64, _: bool, _: i32) {
        OWNED_TEST_MAX_HEALTH.store(value, Ordering::Relaxed);
    }

    unsafe extern "C" fn owned_test_get_gravity(_: i32) -> f32 {
        f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed))
    }

    unsafe extern "C" fn owned_test_get_buttons(_: i32, _: i32) -> u64 {
        OWNED_TEST_BUTTONS.load(Ordering::Relaxed)
    }

    unsafe extern "C" fn owned_test_set_gravity(_: i32, value: f32) {
        OWNED_TEST_GRAVITY_WRITES.fetch_add(1, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(value.to_bits(), Ordering::Relaxed);
    }

    unsafe extern "C" fn owned_test_get_color(_: i32) -> plugify::Vec4 {
        let values = owned_test_color();
        plugify::Vec4 {
            x: values[0],
            y: values[1],
            z: values[2],
            w: values[3],
        }
    }

    unsafe extern "C" fn owned_test_set_color(_: i32, value: &plugify::Vec4) {
        for (stored, next) in OWNED_TEST_COLOR.iter().zip([value.x, value.y, value.z, value.w]) {
            stored.store(next.to_bits(), Ordering::Relaxed);
        }
    }

    unsafe extern "C" fn owned_test_print(_: &plugify::Str) {}

    struct ResetOwnedTestImports;

    impl Drop for ResetOwnedTestImports {
        fn drop(&mut self) {
            OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
            OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
            unsafe {
                crate::s2sdk::__s2sdk_GetMaxClients = None;
                crate::s2sdk::__s2sdk_IsClientInGame = None;
                crate::s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
                crate::s2sdk::__s2sdk_GetClientPawn = None;
                crate::s2sdk::__s2sdk_IsClientAlive = None;
                crate::s2sdk::__s2sdk_GetClientHealth = None;
                crate::s2sdk::__s2sdk_SetClientHealth = None;
                crate::s2sdk::__s2sdk_GetClientSpeed = None;
                crate::s2sdk::__s2sdk_GetClientTeam = None;
                crate::s2sdk::__s2sdk_GetGameTime = None;
                crate::s2sdk::__s2sdk_SetClientSpeed = None;
                crate::s2sdk::__s2sdk_IsValidEntHandle = None;
                crate::s2sdk::__s2sdk_EntPointerToEntHandle = None;
                crate::s2sdk::__s2sdk_EntHandleToEntPointer = None;
                crate::s2sdk::__s2sdk_GetSchemaOffset = None;
                crate::s2sdk::__s2sdk_GetEntSchema2 = None;
                crate::s2sdk::__s2sdk_SetEntSchema2 = None;
                crate::s2sdk::__s2sdk_GetClientGravity = None;
                crate::s2sdk::__s2sdk_SetClientGravity = None;
                crate::s2sdk::__s2sdk_GetClientButtons = None;
                crate::s2sdk::__s2sdk_GetClientRenderColor = None;
                crate::s2sdk::__s2sdk_SetClientRenderColor = None;
                crate::s2sdk::__s2sdk_PrintToServer = None;
            }
        }
    }

    #[test]
    fn reentrant_equipment_action_is_checked_before_and_after_the_native_call() {
        use std::cell::Cell;

        let current = Cell::new(true);
        let called = Cell::new(false);
        let result = super::run_equipment_action(&|| current.get(), || {
            called.set(true);
            current.set(false);
        });
        assert!(called.get());
        assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));

        let called = Cell::new(false);
        let result = super::run_equipment_action(&|| false, || called.set(true));
        assert!(!called.get());
        assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));
    }

    #[test]
    fn stale_equipment_action_cannot_commit_its_rollback_receipt() {
        let mut receipt = Some("rollback".to_owned());
        let result = super::commit_equipment_receipt(&mut receipt, &|| false);
        assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));
        assert_eq!(receipt.as_deref(), Some("rollback"));

        super::commit_equipment_receipt(&mut receipt, &|| true).unwrap();
        assert!(receipt.is_none());
    }

    #[test]
    fn speed_comparison_skips_equal_values_but_detects_external_changes_and_nan() {
        assert!(super::speed_matches(1.0, 1.0));
        assert!(super::speed_matches(1.00001, 1.0));
        for actual in [0.8, 1.2, f32::NAN, f32::INFINITY] {
            assert!(!super::speed_matches(actual, 1.0));
        }
    }

    #[test]
    fn owned_speed_restores_only_unchanged_plugin_values() {
        assert_eq!(super::owned_float_to_restore(0.8, Some(1.0), 1.0), Some(0.8));
        assert_eq!(super::owned_float_to_restore(0.8, Some(1.0), 1.5), None);
    }

    #[test]
    fn rgb_ownership_restores_channels_independently_and_never_tracks_alpha() {
        let original = [10.0, 20.0, 30.0];
        let last_written = [Some(80.0), Some(90.0), Some(100.0)];
        let externally_changed = [80.0, 12.0, 100.0];
        assert_eq!(
            super::owned_rgb_to_restore(original, last_written, externally_changed),
            [Some(10.0), None, Some(30.0)],
        );
        assert_eq!(super::owned_rgb_to_restore(original, [None; 3], original), [None; 3]);
    }

    #[test]
    fn restores_owned_attributes_without_overwriting_external_values() {
        use crate::s2sdk;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        OWNED_TEST_MAX_HEALTH.store(100, Ordering::Relaxed);
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
        OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
        for (stored, value) in OWNED_TEST_COLOR.iter().zip([10.0_f32, 20.0, 30.0, 161.0]) {
            stored.store(value.to_bits(), Ordering::Relaxed);
        }
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
            s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
            s2sdk::__s2sdk_SetEntSchema2 = Some(owned_test_set_max_health);
            s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
            s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
            s2sdk::__s2sdk_GetClientRenderColor = Some(owned_test_get_color);
            s2sdk::__s2sdk_SetClientRenderColor = Some(owned_test_set_color);
            s2sdk::__s2sdk_PrintToServer = Some(owned_test_print);
        }
        let _reset_imports = ResetOwnedTestImports;

        let mode = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "attribute-ownership",
            "enabled": true,
            "name": "Attribute ownership",
            "description": "Restore the player's owned attributes"
        }
    ]
}"#,
        )
        .unwrap()
        .modes
        .remove(0);
        let mut tracker = funrounds_core::PlayerTracker::default();
        assert!(tracker.connect(0));
        let identity = tracker.spawn(0, 1, 20).unwrap();
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let round = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        let view = super::view::ViewEffects::capture(player, identity, round, &mode).unwrap();
        let mut effect = super::Effect {
            attributes: funrounds_core::LifeAttributes {
                health: 100,
                armor: 0,
                helmet: false,
            },
            identity,
            round,
            overlay: Default::default(),
            player,

            health: 100,
            armor: 0,
            max_health: Some(100),
            max_health_restore: None,
            helmet: false,
            gravity: 0.8,
            gravity_written: None,
            gravity_relinquished: false,
            temporary_movement: None,
            movement_hold: None,
            ice_view: None,
            attack_hold_until: None,
            movement_wait_for_release: 0,
            was_on_ladder: false,
            speed: 1.0,
            base_speed: 1.0,
            speed_written: None,
            overlay_speed_sync: false,
            speed_relinquished: false,
            movement_scale: None,
            round_movement: Default::default(),
            blocks_move_input: false,
            next_decay: 0.0,
            color: Some(super::OwnedRgb {
                original: [10.0, 20.0, 30.0],
                written: [None; 3],
            }),
            replacement: None,
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: None,
            ghost: None,
            view,
            third_person: super::third_person::ThirdPerson::default(),
            leases: Default::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: super::weapon_rules::WeaponRules::default(),
        };

        effect.write_owned_max_health(250).unwrap();
        assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 250);
        effect.restore_owned_max_health().unwrap();
        assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 100);
        effect.write_owned_max_health(250).unwrap();
        OWNED_TEST_MAX_HEALTH.store(175, Ordering::Relaxed);
        effect.restore_owned_max_health().unwrap();
        assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 175);

        effect.write_owned_rgb([80.0, 90.0, 100.0]);
        OWNED_TEST_COLOR[1].store(45.0_f32.to_bits(), Ordering::Relaxed);
        effect.restore_owned_color();
        assert_eq!(owned_test_color(), [10.0, 45.0, 30.0, 161.0]);
    }

    #[test]
    fn wall_hang_jump_state_respects_queued_release_and_press_edges() {
        use crate::s2sdk;

        const IN_JUMP: i64 = 1 << 1;
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        OWNED_TEST_JUMP_DOWN.store(IN_JUMP, Ordering::Relaxed);
        OWNED_TEST_QUEUED_BUTTON_DOWN.store(0, Ordering::Relaxed);
        OWNED_TEST_QUEUED_BUTTON_CHANGE.store(0, Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
            s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
        }
        let _reset_imports = ResetOwnedTestImports;
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };

        assert!(super::wall_hang_jump_held(player).unwrap());
        OWNED_TEST_QUEUED_BUTTON_CHANGE.store(IN_JUMP, Ordering::Relaxed);
        assert!(
            !super::wall_hang_jump_held(player).unwrap(),
            "queued jump release takes effect immediately"
        );
        OWNED_TEST_QUEUED_BUTTON_DOWN.store(IN_JUMP, Ordering::Relaxed);
        assert!(super::wall_hang_jump_held(player).unwrap(), "queued jump press takes effect immediately");
        OWNED_TEST_QUEUED_BUTTON_CHANGE.store(0, Ordering::Relaxed);
        OWNED_TEST_JUMP_DOWN.store(0, Ordering::Relaxed);
        assert!(!super::wall_hang_jump_held(player).unwrap());
    }

    #[test]
    fn fixed_gravity_is_reapplied_once_after_ladder_exit_without_overriding_external_changes() {
        use crate::s2sdk;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
        OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
            s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
            s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
            s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
            s2sdk::__s2sdk_GetClientButtons = Some(owned_test_get_buttons);
        }
        let _reset_imports = ResetOwnedTestImports;

        let mode = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "fixed-gravity",
            "enabled": true,
            "name": "Fixed gravity",
            "description": "Synthetic ladder-reset case",
            "movement": {
                "gravity": 0.375
            }
        }
    ]
}"#,
        )
        .unwrap()
        .modes
        .remove(0);
        let mut tracker = funrounds_core::PlayerTracker::default();
        assert!(tracker.connect(0));
        let identity = tracker.spawn(0, 1, 20).unwrap();
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let mut rounds = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default()).unwrap();
        let round = rounds.generation();
        let view = super::view::ViewEffects::capture(player, identity, round, &mode).unwrap();
        let mut effect = super::Effect {
            attributes: funrounds_core::LifeAttributes {
                health: 100,
                armor: 0,
                helmet: false,
            },
            identity,
            round,
            overlay: Default::default(),
            player,

            health: 100,
            armor: 0,
            max_health: None,
            max_health_restore: None,
            helmet: false,
            gravity: 0.8,
            gravity_written: None,
            gravity_relinquished: false,
            temporary_movement: None,
            movement_hold: None,
            ice_view: None,
            attack_hold_until: None,
            movement_wait_for_release: 0,
            was_on_ladder: false,
            speed: 1.0,
            base_speed: mode.speed,
            speed_written: None,
            overlay_speed_sync: false,
            speed_relinquished: false,
            round_movement: Default::default(),
            blocks_move_input: false,
            movement_scale: None,
            next_decay: 0.0,
            color: None,
            replacement: None,
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: None,
            ghost: None,
            view,
            third_person: super::third_person::ThirdPerson::default(),
            leases: Default::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: super::weapon_rules::WeaponRules::default(),
        };

        effect.write_owned_gravity(mode.gravity);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);
        OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
        effect.update_view(&mode, 0.1, round).unwrap();
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

        // The engine may reset gravity while the pawn is still on the ladder.
        // Keep the owned mode value so the normal exit transition can restore it.
        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 0.15, round).unwrap();
        assert_eq!(effect.gravity_written, Some(mode.gravity));
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);
        effect.update_view(&mode, 0.16, round).unwrap();
        assert_eq!(effect.gravity_written, Some(mode.gravity));
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        rounds.reset();
        let stale_round = rounds.generation();
        assert_ne!(stale_round, round);
        assert_eq!(
            effect.update_view(&mode, 0.2, stale_round).unwrap_err().scope,
            crate::fault::Scope::Cancelled
        );
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

        OWNED_TEST_PAWN.store(21, Ordering::Relaxed);
        assert_eq!(effect.update_view(&mode, 0.3, round).unwrap_err().scope, crate::fault::Scope::Cancelled);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        effect.update_view(&mode, 0.4, round).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
        effect.update_view(&mode, 0.5, round).unwrap();
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);

        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 0.6, round).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
        effect.restore_owned_gravity();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
        assert_eq!(effect.gravity_written, None);

        // Start a fresh synthetic ownership epoch for the separate ladder-reset case.
        effect.gravity_relinquished = false;
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.write_owned_gravity(mode.gravity);
        OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
        effect.update_view(&mode, 0.7, round).unwrap();
        OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 0.8, round).unwrap();
        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        effect.update_view(&mode, 0.9, round).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 3);
        assert!(effect.gravity_relinquished);
        effect.restore_owned_gravity();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

        // The following direct-write checks represent a new life, not a reclaim of
        // the gravity value relinquished above.
        effect.gravity_relinquished = false;
        effect.gravity_written = None;
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        let mut mode = mode;
        mode.gravity = 0.0;
        effect.write_owned_gravity(mode.gravity);
        OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
        effect.update_view(&mode, 1.0, round).unwrap();
        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 1.1, round).unwrap();
        effect.update_view(&mode, 1.2, round).unwrap();
        assert_eq!(effect.gravity_written, Some(0.0));
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 4);
        effect.restore_owned_gravity();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
        assert_eq!(effect.gravity_written, None);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);

        mode.gravity = 0.375;
        effect.write_owned_gravity(mode.gravity);
        effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
        effect.update_view(&mode, 1.3, round).unwrap();
        effect.write_owned_gravity(0.5);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
        assert_eq!(effect.gravity_written, Some(0.375));

        effect.release_temporary_movement().unwrap();
        assert_eq!(effect.temporary_movement_owner(), None);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.375);
        effect.restore_owned_gravity();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);

        effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.0).unwrap();
        OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 1.4, round).unwrap();
        assert_eq!(effect.temporary_movement_owner(), None);
        assert!(effect.gravity_relinquished);
        effect.write_owned_gravity(mode.gravity);
        effect.restore_owned_gravity();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

        // A foreign baseline write before a new wall contact relinquishes the whole life.
        effect.gravity_relinquished = false;
        effect.gravity_written = None;
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.write_owned_gravity(mode.gravity);
        OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 1.5, round).unwrap();
        assert!(effect.gravity_relinquished);
        assert!(effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).is_err());
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

        // If the slot moves to another pawn, retain the original lease snapshot; it is not permission to write the new pawn.
        effect.gravity_relinquished = false;
        effect.gravity_written = None;
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.write_owned_gravity(mode.gravity);
        effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
        OWNED_TEST_PAWN.store(21, Ordering::Relaxed);
        assert_eq!(effect.release_temporary_movement().unwrap_err().scope, crate::fault::Scope::Cancelled);
        assert_eq!(effect.temporary_movement_owner(), Some(super::TemporaryMovementOwner::WallHang));
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        effect.release_temporary_movement().unwrap();
        assert_eq!(effect.temporary_movement_owner(), None);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);

        // A changed controller can still own the same full pawn. Transfer the lease first,
        // then restore through the new current slot identity and require both inputs to lift.
        effect.gravity_relinquished = false;
        effect.gravity_written = None;
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.write_owned_gravity(mode.gravity);
        effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
        OWNED_TEST_BUTTONS.store((1 << 1) | (1 << 5), Ordering::Relaxed);
        OWNED_TEST_CONTROLLER.store(11, Ordering::Relaxed);
        let new_player = crate::game::LivePlayer {
            controller_handle: 11,
            ..player
        };
        effect.takeover(new_player, identity, round, &mode).unwrap();
        assert_eq!(effect.player, new_player);
        assert_eq!(effect.temporary_movement_owner(), None);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);
        assert!(effect.movement_waits_for_release((1 << 1) | (1 << 5)));
        effect.observe_movement_buttons((1 << 1) | (1 << 5));
        assert!(effect.movement_waits_for_release((1 << 1) | (1 << 5)));
        effect.observe_movement_buttons(0);
        assert!(!effect.movement_waits_for_release((1 << 1) | (1 << 5)));

        // Releasing a normal grapple waits for E to lift but does not block a
        // jump-held wall contact from taking over on the next movement refresh.
        OWNED_TEST_BUTTONS.store((1 << 1) | (1 << 5), Ordering::Relaxed);
        effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.001).unwrap();
        effect.stop_temporary_movement(1 << 5).unwrap();
        assert_eq!(effect.temporary_movement_owner(), None);
        assert!(effect.movement_waits_for_release(1 << 5));
        assert!(!effect.movement_waits_for_release(1 << 1));
        effect.observe_movement_buttons(1 << 1);
        assert!(!effect.movement_waits_for_release(1 << 5), "E released while jump remains held");
        effect.observe_movement_buttons(0);
        assert!(!effect.movement_waits_for_release(1 << 5));

        // Temporary movement and ladder resets compose with both gravity paths.
        // Exercise frame refresh and direct release, including a reset first seen
        // on exit after an earlier ladder sample.
        for periodic in [false, true] {
            mode.periodic_gravity = periodic.then_some(funrounds_core::PeriodicSetting {
                interval_seconds: 10.0,
                distribution: funrounds_core::PeriodicDistribution::Legacy,
            });
            for (owner, installed, button) in [
                (super::TemporaryMovementOwner::WallHang, 0.0, 1 << 1),
                (super::TemporaryMovementOwner::Grapple, 0.001, 1 << 5),
            ] {
                for release_first in [false, true] {
                    for reset_on_exit in [false, true] {
                        effect.gravity_relinquished = false;
                        effect.gravity_written = None;
                        effect.was_on_ladder = false;
                        effect.movement_wait_for_release = 0;
                        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
                        OWNED_TEST_BUTTONS.store(button, Ordering::Relaxed);
                        effect.write_owned_gravity(mode.gravity);
                        effect.acquire_temporary_movement(owner, installed).unwrap();
                        OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
                        if reset_on_exit {
                            effect.update_view(&mode, 2.0, round).unwrap();
                            OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                        }
                        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
                        if release_first {
                            effect.release_temporary_movement().unwrap();
                        }
                        effect.update_view(&mode, 2.1, round).unwrap();
                        assert_eq!(effect.temporary_movement_owner(), None);
                        assert!(!effect.gravity_relinquished);
                        assert_eq!(effect.gravity_written, Some(mode.gravity));
                        assert!(effect.movement_waits_for_release(button));
                        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                        effect.update_view(&mode, 2.2, round).unwrap();
                        if periodic {
                            let scale = funrounds_core::MovementScale {
                                speed: Some(1.0),
                                gravity: Some(2.0),
                            };
                            effect.update_periodic_movement(scale, &mode, false).unwrap();
                        }
                        let expected = mode.gravity * if periodic { 2.0 } else { 1.0 };
                        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), expected);
                        OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
                        effect.observe_movement_buttons(0);
                        assert!(!effect.movement_waits_for_release(button));
                        effect.acquire_temporary_movement(owner, installed).unwrap();
                        effect.release_temporary_movement().unwrap();
                        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), expected);
                        effect.restore_owned_gravity();
                        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);

                        // The same 1.0 write away from a ladder is external ownership.
                        effect.acquire_temporary_movement(owner, installed).unwrap();
                        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
                        if release_first {
                            effect.release_temporary_movement().unwrap();
                        } else {
                            effect.update_view(&mode, 2.3, round).unwrap();
                        }
                        assert!(effect.gravity_relinquished);
                        assert!(effect.acquire_temporary_movement(owner, installed).is_err());
                        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 1.0);
                    }
                }
            }
        }

        // A death can precede the first frame that observes the reset. Cleanup
        // still owns the present pawn, both on a ladder and after an external write.
        for on_ladder in [false, true] {
            effect.gravity_relinquished = false;
            effect.was_on_ladder = false;
            OWNED_TEST_MOVE_TYPE.store(if on_ladder { 9 } else { 2 }, Ordering::Relaxed);
            OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
            effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.001).unwrap();
            OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
            unsafe {
                s2sdk::__s2sdk_IsClientAlive = Some(owned_test_dead);
                s2sdk::__s2sdk_GetClientHealth = Some(owned_test_dead_health);
            }
            assert_eq!(crate::game::LivePlayer::resolve(effect.player.slot), None);
            effect.release_temporary_movement().unwrap();
            assert_eq!(effect.temporary_movement_owner(), None);
            assert_eq!(effect.gravity_relinquished, !on_ladder);
            assert_eq!(
                f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)),
                if on_ladder { 0.8 } else { 1.0 }
            );
            unsafe {
                s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
                s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
            }
        }

        unsafe {
            s2sdk::__s2sdk_GetClientButtons = None;
            s2sdk::__s2sdk_GetSchemaOffset = None;
        }
        effect.update_wall_hang(false).unwrap();
    }

    #[test]
    fn periodic_movement_reapplies_current_snapshot_and_guards_gravity() {
        use crate::s2sdk;
        use rand::SeedableRng;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
        OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
        OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
        OWNED_TEST_SPEED_WRITES.store(0, Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_GetGameTime = Some(speed_test_clock);
            s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
            s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
            s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
            s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
            s2sdk::__s2sdk_GetClientSpeed = Some(owned_test_get_speed);
            s2sdk::__s2sdk_SetClientSpeed = Some(owned_test_set_speed);
        }
        let _reset_imports = ResetOwnedTestImports;

        let mode = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "periodic-gravity",
            "enabled": true,
            "name": "Periodic gravity",
            "description": "Synthetic periodic ladder-reset case",
            "movement": {
                "gravity": 2.0,
                "periodic_speed": {
                    "interval_seconds": 5.0,
                    "values": [
                        1.5
                    ]
                },
                "periodic_gravity": {
                    "interval_seconds": 10.0,
                    "values": [
                        2.0
                    ]
                }
            }
        }
    ]
}"#,
        )
        .unwrap()
        .modes
        .remove(0);
        let mut tracker = funrounds_core::PlayerTracker::default();
        assert!(tracker.connect(0));
        let identity = tracker.spawn(0, 1, 20).unwrap();
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let round = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        let view = super::view::ViewEffects::capture(player, identity, round, &mode).unwrap();
        let mut effect = super::Effect {
            attributes: funrounds_core::LifeAttributes {
                health: 100,
                armor: 0,
                helmet: false,
            },
            identity,
            round,
            overlay: Default::default(),
            player,

            health: 100,
            armor: 0,
            max_health: None,
            max_health_restore: None,
            helmet: false,
            gravity: 0.8,
            gravity_written: None,
            gravity_relinquished: false,
            temporary_movement: None,
            movement_hold: None,
            ice_view: None,
            attack_hold_until: None,
            movement_wait_for_release: 0,
            was_on_ladder: false,
            speed: 1.0,
            base_speed: mode.speed,
            speed_written: None,
            overlay_speed_sync: false,
            speed_relinquished: false,
            round_movement: Default::default(),
            blocks_move_input: false,
            movement_scale: None,
            next_decay: 0.0,
            color: None,
            replacement: None,
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: None,
            ghost: None,
            view,
            third_person: super::third_person::ThirdPerson::default(),
            leases: Default::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: super::weapon_rules::WeaponRules::default(),
        };

        effect.write_owned_gravity(mode.gravity);
        OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
        effect.update_view(&mode, 0.1, round).unwrap();
        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
        effect.update_view(&mode, 0.2, round).unwrap();
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

        let movement = funrounds_core::MovementScale {
            speed: Some(1.0),
            gravity: Some(1.0),
        };
        effect.update_periodic_movement(movement, &mode, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
        effect.update_periodic_movement(movement, &mode, false).unwrap();
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);

        effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
        let changed_scale = funrounds_core::MovementScale {
            speed: None,
            gravity: Some(2.0),
        };
        effect.update_periodic_movement(changed_scale, &mode, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 3);
        effect.release_temporary_movement().unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);
        effect.update_periodic_movement(changed_scale, &mode, false).unwrap();
        assert_eq!(
            f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)),
            mode.gravity * changed_scale.gravity.unwrap()
        );
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);
        OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
        effect.update_periodic_movement(changed_scale, &mode, false).unwrap();
        assert!(effect.gravity_relinquished);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);

        // A newly eligible life gets the latest channel sample even between draws;
        // the normal refresh path continues reconciling that sample each frame.
        effect.gravity_relinquished = false;
        effect.gravity_written = Some(mode.gravity);
        effect.movement_scale = None;
        effect.speed_written = None;
        OWNED_TEST_GRAVITY.store(mode.gravity.to_bits(), Ordering::Relaxed);
        OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
        let mut periodic = funrounds_core::PeriodicMovement::start(0.0, mode.periodic_speed.clone(), mode.periodic_gravity.clone()).unwrap();
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        assert_eq!(periodic.update(5.0, &mut rng).unwrap().speed, Some(1.5));
        let first_snapshot = periodic.current().unwrap();
        assert_eq!(first_snapshot.gravity, None);
        effect.update_periodic_movement(first_snapshot, &mode, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);

        assert_eq!(periodic.update(5.1, &mut rng), None);
        let between_draws = periodic.current().unwrap();
        assert_eq!(between_draws.speed, Some(1.5));
        assert_eq!(between_draws.gravity, None);
        OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
        effect.update_periodic_movement(between_draws, &mode, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);

        let newly_due = periodic.update(10.0, &mut rng).unwrap();
        assert_eq!(newly_due.speed, Some(1.5));
        assert_eq!(newly_due.gravity, Some(2.0));
        effect.update_periodic_movement(periodic.current().unwrap(), &mode, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity * 2.0);

        effect.gravity_relinquished = false;
        effect.gravity_written = Some(mode.gravity);
        OWNED_TEST_GRAVITY.store(mode.gravity.to_bits(), Ordering::Relaxed);
        let writes_before_invalid = OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed);
        let invalid = funrounds_core::MovementScale {
            speed: None,
            gravity: Some(f32::MAX),
        };
        assert_eq!(
            effect.update_periodic_movement(invalid, &mode, false).unwrap_err().scope,
            crate::fault::Scope::Mechanism(crate::fault::Mechanism::PeriodicGravity)
        );
        assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), writes_before_invalid);
        assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), mode.gravity);
    }

    #[test]
    fn speed_composition_multiplies_base_health_and_periodic_scales() {
        assert!((super::composed_speed(1.5, 0.68, 1.4).unwrap() - 1.428).abs() < 0.0001);
        assert_eq!(super::composed_speed(1.5, 1.0, 1.0), Ok(1.5));
    }

    #[test]
    fn gravity_composition_rejects_overflow_and_underflow() {
        assert_eq!(super::composed_gravity(0.375, 2.0), Ok(0.75));
        assert!(super::composed_gravity(2.0, f32::MAX).is_err());
        assert!(super::composed_gravity(f32::MIN_POSITIVE, f32::MIN_POSITIVE).is_err());
    }

    static SPEED_TEST_CT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    unsafe extern "C" fn speed_test_clock() -> f32 {
        0.0
    }
    unsafe extern "C" fn speed_test_team(_: i32) -> crate::s2sdk::CSTeam {
        if SPEED_TEST_CT.load(Ordering::Relaxed) {
            crate::s2sdk::CSTeam::CT
        } else {
            crate::s2sdk::CSTeam::T
        }
    }

    #[test]
    fn update_classic_maintains_static_slow_speed_without_claiming_neutral_or_owned_speed() {
        use crate::s2sdk;
        use std::sync::atomic::{AtomicI32, AtomicUsize};

        static HEALTH: AtomicI32 = AtomicI32::new(100);
        static HEALTH_READS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn get_health(_: i32) -> i32 {
            HEALTH_READS.fetch_add(1, Ordering::Relaxed);
            HEALTH.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn set_health(_: i32, health: i32) {
            HEALTH.store(health, Ordering::Relaxed);
        }
        let take_reads = || HEALTH_READS.swap(0, Ordering::Relaxed);

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
        OWNED_TEST_SPEED.store(0.1198_f32.to_bits(), Ordering::Relaxed);
        OWNED_TEST_SPEED_WRITES.store(0, Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_GetGameTime = Some(speed_test_clock);
            s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(get_health);
            s2sdk::__s2sdk_SetClientHealth = Some(set_health);
            s2sdk::__s2sdk_GetClientSpeed = Some(owned_test_get_speed);
            s2sdk::__s2sdk_SetClientSpeed = Some(owned_test_set_speed);
            s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
        }
        let _reset_imports = ResetOwnedTestImports;

        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "static-slow",
            "enabled": true,
            "name": "Static slow",
            "description": "Static speed remains active independently from life scaling",
            "movement": {
                "speed": 0.7,
                "periodic_speed": false
            },
            "stats": {
                "health_speed": false
            }
        },
        {
            "id": "neutral",
            "enabled": true,
            "name": "Neutral",
            "description": "Neutral base speed does not take ownership",
            "movement": {
                "speed": 1.0,
                "periodic_speed": false
            },
            "stats": {
                "health_speed": false
            }
        },
        {
            "id": "combined-speed",
            "enabled": true,
            "name": "Combined speed",
            "description": "Life and periodic scaling remain composed",
            "movement": {
                "speed": 1.5,
                "periodic_speed": true
            },
            "stats": {
                "health_speed": true,
                "health_curve": {
                    "bands": [
                        {
                            "below_percent": 200,
                            "damage": 1.0,
                            "speed": 0.68
                        }
                    ]
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let static_slow = config.modes.iter().find(|mode| mode.id == "static-slow").unwrap();
        let neutral = config.modes.iter().find(|mode| mode.id == "neutral").unwrap();
        let combined = config.modes.iter().find(|mode| mode.id == "combined-speed").unwrap();
        let mut tracker = funrounds_core::PlayerTracker::default();
        assert!(tracker.connect(0));
        let identity = tracker.spawn(0, 1, 20).unwrap();
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let round = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        let make_effect = |mode: &funrounds_core::Mode, speed_written: Option<f32>, movement_scale| {
            let view = super::view::ViewEffects::capture(player, identity, round, mode).unwrap();
            super::Effect {
                attributes: funrounds_core::LifeAttributes {
                    health: 100,
                    armor: 0,
                    helmet: false,
                },
                identity,
                round,
                overlay: Default::default(),
                player,

                health: 100,
                armor: 0,
                max_health: None,
                max_health_restore: None,
                helmet: false,
                gravity: 1.0,
                gravity_written: None,
                gravity_relinquished: false,
                temporary_movement: None,
                movement_hold: None,
                ice_view: None,
                attack_hold_until: None,
                movement_wait_for_release: 0,
                was_on_ladder: false,
                speed: 1.0,
                base_speed: mode.speed,
                speed_written: speed_written.map(|value| crate::game::VelocityWrite { value, at: 0.0 }),
                overlay_speed_sync: false,
                speed_relinquished: false,
                movement_scale,
                round_movement: Default::default(),
                blocks_move_input: false,
                next_decay: 0.0,
                color: None,
                replacement: None,
                vital_restores: None,
                retirement: Default::default(),
                pending_loadout: None,
                ground_knife_origin: None,
                upgraded_weapon: None,
                translucent: None,
                ghost: None,
                view,
                third_person: super::third_person::ThirdPerson::default(),
                leases: Default::default(),
                chicken_body: Default::default(),
                timed_chicken: None,
                potato_mine: None,
                mine_inspect: Default::default(),
                mine_disguise: None,
                mine_movement: Default::default(),
                mine_scale: None,
                launcher: Default::default(),
                weapon_rules: super::weapon_rules::WeaponRules::default(),
            }
        };

        let mut static_with_decay = static_slow.clone();
        static_with_decay.health_decay = true;
        let mut static_effect = make_effect(&static_with_decay, Some(0.7), None);
        static_effect.next_decay = 2.0;
        HEALTH.store(100, Ordering::Relaxed);
        take_reads();
        static_effect.update_classic(player, &static_with_decay, 0.0, false).unwrap();
        assert_eq!(take_reads(), 0, "fixed speed before decay is due");
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.7).abs() < 0.0001);
        assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);
        assert_eq!(static_effect.speed_written.map(|w| w.value), Some(0.7));

        let mut overlay_effect = make_effect(static_slow, Some(0.7), None);
        let overlay = funrounds_core::PlayerCapabilities {
            speed: Some(2.0),
            ..Default::default()
        };
        overlay_effect.set_overlay(static_slow, overlay, 0.0, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 2.0);
        assert_eq!(take_reads(), 0, "fixed role speed override");
        overlay_effect.set_overlay(static_slow, Default::default(), 0.0, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 0.7);
        overlay_effect.set_overlay(static_slow, overlay, 0.0, false).unwrap();
        OWNED_TEST_SPEED.store(1.6_f32.to_bits(), Ordering::Relaxed);
        overlay_effect.set_overlay(static_slow, Default::default(), 0.0, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.6);
        OWNED_TEST_SPEED_WRITES.store(1, Ordering::Relaxed);

        OWNED_TEST_SPEED.store(0.1198_f32.to_bits(), Ordering::Relaxed);
        let mut neutral_effect = make_effect(neutral, None, None);
        take_reads();
        neutral_effect.update_classic(player, neutral, 0.0, false).unwrap();
        assert_eq!(take_reads(), 0, "neutral speed without decay");
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.1198).abs() < 0.0001);
        assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);

        let mut legacy_ghost = neutral.clone();
        legacy_ghost.ghost = Some(funrounds_core::GhostSettings::default());
        let mut legacy_effect = make_effect(&legacy_ghost, None, None);
        legacy_effect.update_classic(player, &legacy_ghost, 0.0, false).unwrap();
        assert_eq!(
            OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed),
            1,
            "default 1.0 preserves legacy neutral speed ownership"
        );

        let mut owned_effect = make_effect(static_slow, Some(0.7), None);
        owned_effect.update_classic(player, static_slow, 0.0, true).unwrap();
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.1198).abs() < 0.0001);
        assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);

        let mut combined_effect = make_effect(
            combined,
            None,
            Some(funrounds_core::MovementScale {
                speed: Some(1.4),
                gravity: Some(1.0),
            }),
        );
        take_reads();
        combined_effect.update_classic(player, combined, 0.0, false).unwrap();
        assert_eq!(take_reads(), 1, "health-based speed");
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.428).abs() < 0.0001);
        assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 2);

        let mut ghost_mode = combined.clone();
        ghost_mode.ghost = Some(funrounds_core::GhostSettings {
            speed_multiplier: 1.2,
            ..Default::default()
        });
        unsafe {
            s2sdk::__s2sdk_GetClientTeam = Some(speed_test_team);
        }
        SPEED_TEST_CT.store(false, Ordering::Relaxed);
        let mut ghost_effect = make_effect(
            &ghost_mode,
            None,
            Some(funrounds_core::MovementScale {
                speed: Some(1.4),
                gravity: Some(1.0),
            }),
        );
        for time in [1.0, 2.0] {
            ghost_effect.update_classic(player, &ghost_mode, time, false).unwrap();
            assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.7136).abs() < 0.0001);
        }
        let ghost_speed = OWNED_TEST_SPEED.load(Ordering::Relaxed);
        ghost_effect.update_classic(player, &ghost_mode, 3.0, true).unwrap();
        assert_eq!(
            OWNED_TEST_SPEED.load(Ordering::Relaxed),
            ghost_speed,
            "suicide retains exclusive speed ownership"
        );
        SPEED_TEST_CT.store(true, Ordering::Relaxed);
        ghost_effect.update_classic(player, &ghost_mode, 4.0, false).unwrap();
        assert!(
            (f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.428).abs() < 0.0001,
            "non-ghost team loses only the ghost multiplier"
        );
        ghost_effect.restore_owned_speed();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);

        let mut round_ghost = neutral.clone();
        round_ghost.ghost = Some(funrounds_core::GhostSettings {
            speed_multiplier: 1.5,
            ..Default::default()
        });
        SPEED_TEST_CT.store(false, Ordering::Relaxed);
        let mut ghost_effect = make_effect(&round_ghost, None, None);
        ghost_effect.update_classic(player, &round_ghost, 0.0, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);
        ghost_effect
            .replace_overlay(
                &round_ghost,
                funrounds_core::PlayerCapabilities {
                    ghost: Some(funrounds_core::GhostSettings::default()),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);
        ghost_effect.replace_overlay(&round_ghost, Default::default(), false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);

        OWNED_TEST_SPEED.store(0.9_f32.to_bits(), Ordering::Relaxed);
        ghost_effect.restore_owned_speed();
        assert_eq!(
            f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)),
            0.9,
            "external takeover is not restored over"
        );

        let mut decay_mode = neutral.clone();
        decay_mode.health_decay = true;
        decay_mode.health_speed = true;
        let mut decaying = make_effect(&decay_mode, None, None);
        // 56 HP is in the neutral speed band, but this decay tick crosses into the slow band.
        decay_mode.health_decay_settings.floor_percent = 50;
        HEALTH.store(56, Ordering::Relaxed);
        take_reads();
        decaying.update_classic(player, &decay_mode, 2.0, false).unwrap();
        assert_eq!(take_reads(), 1, "decay and speed use the same read");
        assert_eq!(HEALTH.load(Ordering::Relaxed), 54);
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 0.68);

        HEALTH.store(80, Ordering::Relaxed);
        decaying.update_classic(player, &decay_mode, 3.0, false).unwrap();
        assert_eq!(take_reads(), 1, "next update reads the changed health");
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);
        decaying.update_classic(player, &decay_mode, 3.0, true).unwrap();
        assert_eq!(take_reads(), 0, "another effect owns speed and decay is not due");

        HEALTH.store(120, Ordering::Relaxed);
        static_effect.update_classic(player, &static_with_decay, 2.0, false).unwrap();
        assert_eq!(take_reads(), 1, "fixed speed with decay due");
        assert_eq!(HEALTH.load(Ordering::Relaxed), 114);
        static_effect
            .set_movement_mutators(
                static_slow,
                funrounds_core::MovementScale {
                    speed: Some(0.8),
                    gravity: None,
                },
                false,
            )
            .unwrap();
        assert_eq!(take_reads(), 0, "round speed mutator without health-based speed");
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.5).abs() < 0.0001);

        // A BOT takeover can keep the pawn while changing its controller.
        let takeover = crate::game::LivePlayer {
            controller_handle: 11,
            ..player
        };
        assert!(decaying.update_classic(takeover, &decay_mode, 4.0, false).is_err());
        assert_eq!(take_reads(), 0);
        assert_eq!(HEALTH.load(Ordering::Relaxed), 114);
    }

    #[test]
    fn health_speed_overflow_is_rejected_before_the_engine_write() {
        for (base, scale, periodic) in [(2.0, "3e38", 1.0), (10.0, "3e37", 10.0)] {
            let source = format!(
                r#"{{
    "modes": [
        {{
            "id": "large-speed",
            "enabled": true,
            "name": "Large speed",
            "description": "Finite inputs with an overflowing effective speed",
            "movement": {{
                "speed": {base}
            }},
            "stats": {{
                "health_speed": true,
                "health_curve": {{
                    "bands": [
                        {{
                            "below_percent": 200,
                            "damage": 1.0,
                            "speed": {scale}
                        }}
                    ]
                }}
            }}
        }}
    ]
}}"#
            );
            let config = funrounds_core::Config::parse(&source).unwrap();
            let mode = &config.modes[0];
            let health_scale = mode.health_curve.scaling(100, 100).1;
            assert!(super::composed_speed(mode.speed, health_scale, periodic).is_err());
        }
    }

    #[test]
    fn self_push_preserves_the_legacy_velocity_and_input_rules() {
        use plugify::Vec3;
        assert!(!super::self_push_suppressed(1, 1));
        for (buttons, flags) in [(4, 0), (0x10000, 0), (0, 2), (5, 3)] {
            assert!(super::self_push_suppressed(buttons, flags));
        }
        let before = Vec3 {
            x: 100.0,
            y: 200.0,
            z: 300.0,
        };
        let forward = super::self_push_velocity(before, Vec3 { x: 0.0, y: 0.0, z: 90.0 }, 700.0);
        assert!((forward.x + 670.0).abs() < 0.001 && (forward.y - 60.0).abs() < 0.001 && (forward.z - 90.0).abs() < 0.001);
        let up = super::self_push_velocity(before, Vec3 { x: 90.0, y: 90.0, z: 0.0 }, 700.0);
        assert!((up.x - 30.0).abs() < 0.001 && (up.y - 60.0).abs() < 0.001 && (up.z - 790.0).abs() < 0.001);
    }
    #[test]
    fn max_health_override_uses_lifesteal_or_high_health_miss_penalty() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "lifesteal",
            "enabled": true,
            "name": "Lifesteal",
            "description": "Synthetic lifesteal mode",
            "combat": {
                "lifesteal": true
            }
        },
        {
            "id": "miss-penalty",
            "enabled": true,
            "name": "Miss penalty",
            "description": "Synthetic high-health mode",
            "stats": {
                "health": 450
            },
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let lifesteal = config.modes.iter().find(|mode| mode.id == "lifesteal").unwrap();
        assert_eq!(super::mode_max_health(lifesteal, 100), Some(funrounds_core::LIFESTEAL_MAX_HEALTH));
        let sudden_death = config.modes.iter().find(|mode| mode.id == "miss-penalty").unwrap();
        assert_eq!(super::mode_max_health(sudden_death, 450), Some(450));

        let mut legacy_high_health = sudden_death.clone();
        legacy_high_health.self_damage = None;
        assert_eq!(super::mode_max_health(&legacy_high_health, 450), None);
    }

    #[test]
    fn random_heal_writes_the_capped_health_and_rejects_invalid_players() {
        use crate::s2sdk;
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        static HEALTH: AtomicI32 = AtomicI32::new(0);
        static ALIVE: AtomicBool = AtomicBool::new(true);
        unsafe extern "C" fn max_clients() -> i32 {
            1
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            slot == 0
        }
        unsafe extern "C" fn alive(_: i32) -> bool {
            ALIVE.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn controller(_: i32) -> i32 {
            10
        }
        unsafe extern "C" fn pawn(_: i32) -> usize {
            20
        }
        unsafe extern "C" fn valid(handle: i32) -> bool {
            handle == 10 || handle == 20
        }
        unsafe extern "C" fn to_handle(pointer: usize) -> i32 {
            pointer as i32
        }
        unsafe extern "C" fn to_pointer(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn health(_: i32) -> i32 {
            HEALTH.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn set_health(_: i32, value: i32) {
            HEALTH.store(value, Ordering::Relaxed);
        }
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(alive);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
            s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_pointer);
            s2sdk::__s2sdk_GetClientHealth = Some(health);
            s2sdk::__s2sdk_SetClientHealth = Some(set_health);
        }
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let cap = funrounds_core::MAX_SETTLED_HEALTH;
        for (before, amount, expected) in [(50, 17, 67), (cap - 2, 10, cap), (cap + 10, 10, cap + 10), (100, i32::MAX, cap)] {
            HEALTH.store(before, Ordering::Relaxed);
            super::Effect::random_damage_heal(player, amount).unwrap();
            assert_eq!(HEALTH.load(Ordering::Relaxed), expected);
        }
        HEALTH.store(100, Ordering::Relaxed);
        assert!(super::Effect::random_damage_heal(crate::game::LivePlayer { pawn_handle: 21, ..player }, 17).is_err());
        assert_eq!(HEALTH.load(Ordering::Relaxed), 100);
        ALIVE.store(false, Ordering::Relaxed);
        HEALTH.store(0, Ordering::Relaxed);
        assert!(super::Effect::random_damage_heal(player, 17).is_err());
        assert_eq!(HEALTH.load(Ordering::Relaxed), 0);
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsClientAlive = None;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            s2sdk::__s2sdk_GetClientPawn = None;
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_EntPointerToEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_GetClientHealth = None;
            s2sdk::__s2sdk_SetClientHealth = None;
        }
    }

    #[test]
    fn owned_properties_restore_only_to_the_original_present_player() {
        let original = crate::game::LivePlayer {
            slot: 2,
            controller_handle: 10,
            pawn_handle: 20,
        };
        assert_eq!(super::owned_value_to_restore(Some(100), original, Some(original)), Some(100));
        assert_eq!(super::owned_value_to_restore::<i32>(None, original, Some(original)), None);
        for current in [
            None,
            Some(crate::game::LivePlayer { slot: 3, ..original }),
            Some(crate::game::LivePlayer { pawn_handle: 21, ..original }),
            Some(crate::game::LivePlayer {
                controller_handle: 11,
                ..original
            }),
        ] {
            assert_eq!(super::owned_value_to_restore(Some(100), original, current), None);
        }
    }
}
