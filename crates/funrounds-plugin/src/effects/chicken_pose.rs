// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    disguise::{self, Bounds, Disguise, HULL_CLASS, HULL_FIELDS, WorldPose, collision, create_prop, read_bounds, remove_prop, spawn_visual},
    equipment::is_knife_classname,
    render::BodyRender,
};
use crate::{
    chicken_entities::{C4_BACK_OFFSET, C4_MODEL},
    fault::{Fault, Mechanism},
    game::{LivePlayer, live_entity_pointer as pointer},
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::{PlayerIdentity, RoundGeneration};
use plugify::{Str, Vec3};

pub(crate) const MODEL: &str = disguise::SPAWN_MODEL;
pub(crate) const FEATHERS: &str = "particles/critters/chicken/chicken_gone_feathers.vpcf";
const IDLE_SOUND: &str = "funrounds.tactical.chicken_idle";
const PANIC_SOUND: &str = "funrounds.tactical.chicken_panic";
const CALL_COOLDOWN: f32 = 1.0;
const MOVE_LEFT: u64 = 1 << 9;
const MOVE_RIGHT: u64 = 1 << 10;
const WEAPON_SCALE: f32 = 0.55;
const WEAPON_OFFSET: Vec3 = Vec3 { x: -5.0, y: 5.0, z: 6.0 };
const C4_CLASS: &str = "weapon_c4";

pub(crate) fn precache() {
    for resource in [MODEL, FEATHERS] {
        s2sdk::Precache(&Str::from_str(resource));
    }
}

pub(crate) fn probe() -> crate::capability::Probe {
    let mut probe = super::third_person::probe_camera();
    probe.include(disguise::probe());
    probe.include(super::death_presentation::probe());
    probe.include(crate::suicide::resource_probe());
    crate::capability::imports!(probe;
        __s2sdk_GetEntityClassname,
        __s2sdk_GetClientFlags, __s2sdk_GetClientAbsVelocity, __s2sdk_GetClientButtons,
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetClientWeapons, __s2sdk_GetGameTime,
        __s2sdk_GetEntityAngRotation, __s2sdk_GetEntityParent,
        __s2sdk_SetEntityParent, __s2sdk_SetEntityLocalOrigin, __s2sdk_GetEntityLocalOrigin,
        __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale,
    );
    probe.schema("CBaseEntity", "m_pCollision");
    for bounds in HULL_FIELDS {
        probe.schema(HULL_CLASS, bounds);
    }
    unsafe {
        probe.require(
            native::__imomoe_native_base_HasPoseGraphSupport.is_some_and(|query| query()),
            "native:PoseGraph",
        );
        probe.require(
            std::ptr::addr_of!(native::__imomoe_native_base_SetPoseGraphAction).read().is_some(),
            "import:SetPoseGraphAction",
        );
        probe.require(
            native::__imomoe_native_base_HasPoseMoveSupport.is_some_and(|query| query()),
            "native:PoseMove",
        );
        probe.require(
            std::ptr::addr_of!(native::__imomoe_native_base_SetPoseMoveAssist).read().is_some(),
            "import:SetPoseMoveAssist",
        );
        probe.require(
            native::__imomoe_native_base_HasGhostPassiveSoundMessageSupport.is_some_and(|query| query()),
            "native:passive movement sound messages",
        );
        probe.require(
            std::ptr::addr_of!(native::__imomoe_native_base_SetPlayerFootstepsSuppressed)
                .read()
                .is_some(),
            "import:SetPlayerFootstepsSuppressed",
        );
    }
    probe
}

struct HullEdit {
    desired: Bounds,
    observed: Bounds,
}

impl HullEdit {
    fn restore_target(&self, current: Bounds) -> Bounds {
        std::array::from_fn(|i| if current[i] == self.observed[i] { self.desired[i] } else { current[i] })
    }
}

struct ModelLease {
    pawn: i32,
    original: String,
    incomplete_hull: Option<HullEdit>,
}

struct Accessory {
    weapon: i32,
    prop: i32,
    side_scale: Option<f32>,
}

#[derive(Clone, Copy)]
enum Mount {
    Side = 0,
    C4Back = 1,
}

impl Mount {
    const ALL: [Self; 2] = [Self::Side, Self::C4Back];

    fn weapon(self, player: LivePlayer) -> Option<i32> {
        match self {
            Self::Side => displayed_weapon(player),
            Self::C4Back => s2sdk::GetClientWeapons(player.slot).iter().copied().find(|&weapon| {
                s2sdk::IsValidEntHandle(weapon)
                    && s2sdk::GetEntityClassname(weapon).as_str() == C4_CLASS
                    && s2sdk::GetEntityOwner(weapon) == player.pawn_handle
            }),
        }
    }
}

pub(super) struct Body {
    model: Option<ModelLease>,
    disguise: Disguise,
    gait: Option<Gait>,
    muted_pawn: Option<i32>,
    accessories: [Option<Accessory>; 2],
    next_call: f32,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            model: None,
            disguise: Disguise::new(Mechanism::ChickenPose),
            gait: None,
            muted_pawn: None,
            accessories: Default::default(),
            next_call: 0.0,
        }
    }
}

impl Body {
    pub(super) fn take_death_render(&mut self) -> Option<BodyRender> {
        self.disguise.take_death_render()
    }

    pub(super) fn set_chicken(&mut self, player: LivePlayer) -> Result<(), String> {
        let pawn = player.pawn_handle;
        let actual = s2sdk::GetEntityModel(pawn);
        if let Some(owned) = &self.model {
            return if owned.pawn == pawn && actual.as_str() == MODEL {
                Ok(())
            } else {
                Err("chicken pawn model ownership changed".into())
            };
        }
        if actual.as_str().is_empty() || actual.as_str() == MODEL {
            return Err("chicken pose requires a restorable pawn model".into());
        }
        let owned = self.model.insert(ModelLease {
            pawn,
            original: actual.to_string(),
            incomplete_hull: None,
        });
        change_model(pawn, MODEL, &mut owned.incomplete_hull)
    }

    fn accessory_handles(&self) -> Vec<i32> {
        self.accessories.iter().flatten().map(|item| item.prop).collect()
    }

    pub(super) fn takeover(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        let accessories = self.accessory_handles();
        self.disguise.takeover(player, identity, round, &accessories)
    }

    pub(super) fn sync_audience(&mut self, player: LivePlayer) -> Result<(), Fault> {
        let accessories = self.accessory_handles();
        self.disguise.sync_audience(player, &accessories)
    }

    pub(super) fn update_hidden_render(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        self.disguise.update_hidden_render(player, identity, round)
    }

    pub(super) fn set_visual_hidden(&mut self, hidden: bool) -> Result<(), Fault> {
        let accessories = self.accessory_handles();
        self.disguise.set_visual_hidden(hidden, &accessories)
    }

    pub(super) fn needs_update(&self, player: LivePlayer, now: f32) -> bool {
        self.disguise.needs_pose(WorldPose::read(player.pawn_handle))
            || self.gait != Some(Gait::for_player(player))
            || self.accessory_dirty(player)
            || self.call(player, now).is_some()
    }

    pub(super) fn update_visual(&mut self, player: LivePlayer, current: impl Fn() -> bool) -> Result<(), Fault> {
        if self.disguise.proxy().is_none() {
            self.remove_accessories().map_err(pose_fault)?;
            self.gait = None;
        }
        let prop = self
            .disguise
            .sync_proxy(MODEL, WorldPose::read(player.pawn_handle), true, None, &current)?;
        let gait = Gait::for_player(player);
        if self.gait != Some(gait) {
            if !native::SetPoseGraphAction(prop, gait as u8) {
                return Err(pose_fault("chicken visual graph action was rejected"));
            }
            self.gait = Some(gait);
        }
        Ok(())
    }

    pub(super) fn mute_footsteps(&mut self, player: LivePlayer) -> Result<(), Fault> {
        if self.muted_pawn != Some(player.pawn_handle) {
            if !native::SetPlayerFootstepsSuppressed(player.pawn_handle, true) {
                return Err(pose_fault("could not suppress human footsteps for the chicken pawn"));
            }
            self.muted_pawn = Some(player.pawn_handle);
        }
        Ok(())
    }

    fn call(&self, player: LivePlayer, now: f32) -> Option<&'static str> {
        (now >= self.next_call)
            .then(|| call_sound(s2sdk::GetClientButtons(player.slot, 0)))
            .flatten()
    }

    pub(super) fn play_call(&mut self, player: LivePlayer, now: f32) {
        if let Some(sound) = self.call(player, now) {
            self.next_call = now + CALL_COOLDOWN;
            crate::sounds::tactical(sound, player.pawn_handle, 0.0);
        }
    }

    fn accessory_dirty(&self, player: LivePlayer) -> bool {
        Mount::ALL.into_iter().any(|mount| {
            let accessory = self.accessories[mount as usize].as_ref();
            mount.weapon(player) != accessory.map(|item| item.weapon)
                || accessory.is_some_and(|item| {
                    pointer(item.prop).is_none()
                        || item.side_scale.is_some_and(|old| {
                            self.disguise
                                .proxy()
                                .and_then(model_scale)
                                .is_none_or(|scale| (scale - old).abs() > 0.0001)
                        })
                })
        })
    }

    pub(super) fn update_accessory(&mut self, player: LivePlayer, current: impl Fn() -> bool) -> Result<(), Fault> {
        let chicken = self.disguise.proxy().ok_or_else(|| pose_fault("chicken body proxy is unavailable"))?;
        for mount in Mount::ALL {
            let weapon = mount.weapon(player);
            let slot = &mut self.accessories[mount as usize];
            let side_scale = if matches!(mount, Mount::Side) && weapon.is_some() {
                Some(model_scale(chicken).ok_or_else(|| pose_fault("chicken body model scale is unavailable"))?)
            } else {
                None
            };
            if let Some(item) = slot.as_mut().filter(|item| weapon == Some(item.weapon) && pointer(item.prop).is_some()) {
                if let (Some(old), Some(scale)) = (item.side_scale, side_scale)
                    && (scale - old).abs() > 0.0001
                {
                    apply_weapon_mount(item.prop, scale)?;
                    item.side_scale = side_scale;
                }
                continue;
            }
            remove_accessory(slot, &mut self.disguise).map_err(pose_fault)?;
            let Some(weapon) = weapon else { continue };
            let current = || current() && mount.weapon(player) == Some(weapon);
            if !current() {
                return Err(Fault::cancelled("chicken accessory context changed"));
            }
            let prop = create_prop().map_err(chicken_render_fault)?;
            *slot = Some(Accessory { weapon, prop, side_scale });
            if let Some(scale) = side_scale {
                let model = s2sdk::GetEntityModel(weapon);
                if model.as_str().is_empty() {
                    return Err(pose_fault("active weapon has no model"));
                }
                setup_prop(prop, chicken, model.as_str(), scaled_offset(scale), current)?;
                apply_weapon_mount(prop, scale)?;
            } else {
                setup_c4_back_prop(prop, chicken, current)?;
            }
        }
        let accessories = self.accessory_handles();
        self.disguise.sync_proxy_render(&accessories)
    }

    fn remove_accessories(&mut self) -> Result<(), String> {
        super::finish_rollback(self.accessories.iter_mut().map(|slot| remove_accessory(slot, &mut self.disguise)))
    }

    fn restore_footsteps(&mut self) -> Result<(), String> {
        if let Some(pawn) = self.muted_pawn {
            if !native::SetPlayerFootstepsSuppressed(pawn, false) {
                return Err("chicken footstep release was not acknowledged".into());
            }
            self.muted_pawn = None;
        }
        Ok(())
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        let accessory = self.remove_accessories();
        let disguise = self.disguise.restore();
        self.gait = None;
        super::finish_rollback([accessory, disguise, self.restore_model(), self.restore_footsteps()].into_iter())
    }

    fn restore_model(&mut self) -> Result<(), String> {
        let Some(owned) = &mut self.model else { return Ok(()) };
        if pointer(owned.pawn).is_some() {
            if s2sdk::GetEntityModel(owned.pawn).as_str() == MODEL {
                change_model(owned.pawn, &owned.original, &mut owned.incomplete_hull)?;
            } else if let Some(edit) = &owned.incomplete_hull {
                let prop = collision(owned.pawn).ok_or("chicken pawn collision property unavailable during recovery")?;
                let desired = edit.restore_target(read_bounds(prop));
                restore_bounds(prop, desired, &mut owned.incomplete_hull)?;
            }
        }
        self.model = None;
        Ok(())
    }

    pub(super) fn applied_to(&self, pawn: i32) -> bool {
        self.model.as_ref().is_some_and(|model| model.pawn == pawn)
    }

    pub(super) fn is_clean(&self) -> bool {
        self.model.is_none() && self.disguise.is_clean() && self.accessories.iter().all(Option::is_none) && self.muted_pawn.is_none()
    }
}

fn remove_accessory(slot: &mut Option<Accessory>, disguise: &mut Disguise) -> Result<(), String> {
    if let Some(item) = slot {
        remove_prop(item.prop)?;
        disguise.forget_proxy_render(item.prop);
        *slot = None;
    }
    Ok(())
}

fn model_scale(handle: i32) -> Option<f32> {
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let scale = s2sdk::GetEntityModelScale(handle);
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

fn scaled_offset(body_scale: f32) -> Vec3 {
    Vec3 {
        x: WEAPON_OFFSET.x * body_scale,
        y: WEAPON_OFFSET.y * body_scale,
        z: WEAPON_OFFSET.z * body_scale,
    }
}

fn apply_weapon_mount(prop: i32, body_scale: f32) -> Result<(), Fault> {
    if !body_scale.is_finite() || body_scale <= 0.0 || !s2sdk::IsValidEntHandle(prop) {
        return Err(pose_fault("chicken weapon mount has an invalid scale or prop"));
    }
    let offset = scaled_offset(body_scale);
    s2sdk::SetEntityLocalOrigin(prop, &offset);
    let actual_offset = s2sdk::GetEntityLocalOrigin(prop);
    if !close_vec3(actual_offset, offset, 0.05) {
        return Err(pose_fault("chicken weapon mount position readback failed"));
    }
    let scale = body_scale * WEAPON_SCALE;
    s2sdk::SetEntityModelScale(prop, scale);
    if (s2sdk::GetEntityModelScale(prop) - scale).abs() > 0.0001 {
        return Err(pose_fault("chicken weapon mount scale readback failed"));
    }
    Ok(())
}

fn close_vec3(actual: Vec3, expected: Vec3, tolerance: f32) -> bool {
    (actual.x - expected.x).abs() <= tolerance && (actual.y - expected.y).abs() <= tolerance && (actual.z - expected.z).abs() <= tolerance
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Gait {
    Idle = 0,
    Walk = 1,
    Run = 2,
    Glide = 3,
    Tucked = 4,
}

impl Gait {
    fn for_player(player: LivePlayer) -> Self {
        let grounded = s2sdk::GetClientFlags(player.slot) & 1 != 0;
        let velocity = s2sdk::GetClientAbsVelocity(player.slot);
        let glide = !grounded && velocity.z < 0.0 && s2sdk::GetClientButtons(player.slot, 0) & crate::chicken_motion::JUMP != 0;
        Self::from_movement(grounded, velocity.x.hypot(velocity.y), glide)
    }

    fn from_movement(grounded: bool, speed: f32, glide: bool) -> Self {
        if !grounded {
            // The retail graph has no action_jump. Tuck the legs in ordinary
            // airborne motion; use its wing-flap clip only during the glide.
            if glide { Self::Glide } else { Self::Tucked }
        } else if speed <= 1.0 {
            Self::Idle
        } else if speed <= crate::chicken_motion::WALK_SPEED + 1.0 {
            Self::Walk
        } else {
            Self::Run
        }
    }
}

fn setup_prop(prop: i32, pawn: i32, model: &str, offset: Vec3, current: impl Fn() -> bool) -> Result<(), Fault> {
    let pose = WorldPose {
        origin: s2sdk::GetEntityAbsOrigin(pawn),
        angles: s2sdk::GetEntityAngRotation(pawn),
    };
    spawn_visual(prop, model, pose, false, None, current).map_err(chicken_render_fault)?;
    s2sdk::SetEntityParent(prop, pawn);
    s2sdk::SetEntityLocalOrigin(prop, &offset);
    if s2sdk::GetEntityParent(prop) != pawn {
        return Err(pose_fault("chicken visual prop parent did not match its anchor"));
    }
    Ok(())
}

pub(crate) fn setup_c4_back_prop(prop: i32, chicken: i32, current: impl Fn() -> bool) -> Result<(), Fault> {
    setup_prop(prop, chicken, C4_MODEL, C4_BACK_OFFSET, current)
}

fn call_sound(buttons: u64) -> Option<&'static str> {
    if buttons & MOVE_LEFT != 0 {
        Some(IDLE_SOUND)
    } else if buttons & MOVE_RIGHT != 0 {
        Some(PANIC_SOUND)
    } else {
        None
    }
}

fn pose_fault(message: impl Into<String>) -> Fault {
    Fault::mechanism(Mechanism::ChickenPose, message)
}

fn chicken_render_fault(error: Fault) -> Fault {
    if error.scope == crate::fault::Scope::Cancelled {
        error
    } else {
        pose_fault(error.to_string())
    }
}

fn displayed_weapon(player: LivePlayer) -> Option<i32> {
    let weapon = s2sdk::GetClientActiveWeapon(player.slot);
    (pointer(weapon).is_some() && s2sdk::GetEntityOwner(weapon) == player.pawn_handle && side_weapon(s2sdk::GetEntityClassname(weapon).as_str()))
        .then_some(weapon)
}

fn side_weapon(classname: &str) -> bool {
    classname != C4_CLASS && !is_knife_classname(classname)
}

fn restore_bounds(prop: usize, desired: Bounds, incomplete: &mut Option<HullEdit>) -> Result<(), String> {
    let class = Str::from_str(HULL_CLASS);
    for (field, value) in HULL_FIELDS.into_iter().zip(desired) {
        s2sdk::SetEntSchemaVector3D2(prop, &class, &Str::from_str(field), &Vec3::from(value), false, 0);
    }
    let observed = read_bounds(prop);
    if observed != desired {
        *incomplete = Some(HullEdit { desired, observed });
        Err("chicken pawn hull write readback failed".into())
    } else {
        *incomplete = None;
        Ok(())
    }
}

fn change_model(pawn: i32, model: &str, incomplete: &mut Option<HullEdit>) -> Result<(), String> {
    let prop = collision(pawn).ok_or("chicken pawn collision property unavailable")?;
    let current = read_bounds(prop);
    let desired = incomplete.as_ref().map_or(current, |edit| edit.restore_target(current));
    s2sdk::SetEntityModel(pawn, &Str::from_str(model));

    // SetModel installs model bounds. Reapply the current movement hull in
    // the same action; retain a partial write for exact-handle recovery.
    let prop = collision(pawn).ok_or("chicken pawn disappeared during model change")?;
    restore_bounds(prop, desired, incomplete)?;
    if s2sdk::GetEntityModel(pawn).as_str() != model {
        return Err("chicken pawn model write readback failed".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selected_c4_is_not_also_drawn_on_the_side() {
        assert!(side_weapon("weapon_ak47"));
        assert!(!side_weapon(C4_CLASS));
        assert!(!side_weapon("weapon_knife"));
    }

    #[test]
    fn a_partial_hull_write_remains_recoverable_without_overwriting_changed_bounds() {
        let human = [[-16.0, -16.0, 0.0], [16.0, 16.0, 72.0]];
        let half_written = [human[0], [7.0, 8.0, 18.0]];
        let edit = HullEdit {
            desired: human,
            observed: half_written,
        };
        assert_eq!(edit.restore_target(half_written), human);
        let external = [[-10.0, -16.0, 0.0], half_written[1]];
        assert_eq!(edit.restore_target(external), [external[0], human[1]]);
    }

    #[test]
    fn graph_gait_distinguishes_ordinary_airborne_motion_from_a_glide() {
        assert_eq!(Gait::from_movement(true, 0.0, false), Gait::Idle);
        assert_eq!(Gait::from_movement(true, crate::chicken_motion::WALK_SPEED, false), Gait::Walk);
        assert_eq!(Gait::from_movement(true, 102.0, false), Gait::Run);
        assert_eq!(Gait::from_movement(false, 0.0, false), Gait::Tucked);
        assert_eq!(Gait::from_movement(false, 0.0, true), Gait::Glide);
    }

    #[test]
    fn weapon_mount_tracks_body_scale_and_sits_below_the_old_high_mount() {
        assert_eq!(scaled_offset(1.0), Vec3::from([-5.0, 5.0, 6.0]));
        assert_eq!(scaled_offset(0.5).z, 3.0);
        assert_eq!(WEAPON_SCALE * 0.5, 0.275);
        assert!(close_vec3(Vec3 { x: -5.02, y: 5.0, z: 6.03 }, WEAPON_OFFSET, 0.05));
        assert!(!close_vec3(Vec3 { x: -5.06, y: 5.0, z: 6.0 }, WEAPON_OFFSET, 0.05));
    }
}
