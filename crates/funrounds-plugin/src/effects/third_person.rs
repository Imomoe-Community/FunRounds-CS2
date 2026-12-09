// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    fault::{Fault, Mechanism},
    game::LivePlayer,
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::ThirdPersonSettings;
use plugify::{Str, Vec3};

const CAMERA: &str = "CCSCustomPlayerCamera";
const SERVICES: &str = "CPlayer_CameraServices";

fn camera_fault(message: impl Into<String>) -> Fault {
    Fault::operation("third_person.camera", message)
}

#[derive(Clone, Copy)]
pub(crate) enum Placement {
    ThirdPerson(ThirdPersonSettings),
    ChickenEyes,
    PotatoEyes,
    FollowTarget { target_pawn: i32, distance: f32, height: f32 },
}

impl Placement {
    fn bypass_camera_eye(self) -> bool {
        matches!(self, Self::ThirdPerson(_))
    }

    pub(crate) fn owner(self) -> Mechanism {
        match self {
            Self::ThirdPerson(_) => Mechanism::ThirdPerson,
            Self::ChickenEyes => Mechanism::ChickenPose,
            Self::PotatoEyes => Mechanism::PotatoMine,
            Self::FollowTarget { .. } => Mechanism::Devour,
        }
    }

    fn follow_entity(self, pawn: i32) -> i32 {
        match self {
            Self::FollowTarget { target_pawn, .. } => target_pawn,
            Self::ThirdPerson(_) | Self::ChickenEyes | Self::PotatoEyes => pawn,
        }
    }

    // Follow offset is in world axes; camera offset is in view axes.
    fn geometry(self) -> (ThirdPersonSettings, f32) {
        match self {
            Self::ThirdPerson(settings) => (settings, 0.0),
            Self::ChickenEyes | Self::PotatoEyes => (
                ThirdPersonSettings {
                    distance: 0.0,
                    follow_eyes: false,
                    clip_camera_offset: true,
                    ..ThirdPersonSettings::default()
                },
                16.0,
            ),
            Self::FollowTarget { distance, height, .. } => (
                ThirdPersonSettings {
                    distance,
                    follow_eyes: false,
                    clip_camera_offset: true,
                    ..ThirdPersonSettings::default()
                },
                height,
            ),
        }
    }
}

pub(crate) fn probe_camera() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn, __s2sdk_RemoveEntity,
        __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle, __s2sdk_IsValidEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_GetEntSchemaEnt2, __s2sdk_SetEntSchemaEnt2,
        __s2sdk_GetEntSchemaVector3D2, __s2sdk_SetEntSchemaVector3D2,
        __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2,
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_GetClientPawn,
    );
    for field in [
        "m_hPawn",
        "m_nCameraMode",
        "m_hFollowEntity",
        "m_bFollowEyes",
        "m_vecFollowOffset",
        "m_vecCameraOffset",
        "m_bClipCameraOffset",
        "m_flCameraOffsetReturnStrength",
    ] {
        probe.schema(CAMERA, field);
    }
    probe.schema("CBasePlayerPawn", "m_pCameraServices");
    probe.schema(SERVICES, "m_hViewEntity");
    probe
}

pub(crate) fn probe() -> Probe {
    let mut probe = probe_camera();
    probe.require(
        unsafe { native::__imomoe_native_base_RegisterThirdPersonEyeTarget }.is_some(),
        "native:RegisterThirdPersonEyeTarget",
    );
    probe.require(
        unsafe { native::__imomoe_native_base_UnregisterThirdPersonEyeTarget }.is_some(),
        "native:UnregisterThirdPersonEyeTarget",
    );
    probe.require(
        unsafe { native::__imomoe_native_base_ResetThirdPersonEyeTargets }.is_some(),
        "native:ResetThirdPersonEyeTargets",
    );
    probe.require(
        unsafe { native::__imomoe_native_base_HasThirdPersonEyeSupport }.is_some_and(|query| unsafe { query() }),
        "native:ThirdPersonEyeCameraBranch",
    );
    probe
}

pub(crate) fn discard_map_targets() -> Result<(), String> {
    if unsafe { native::__imomoe_native_base_ResetThirdPersonEyeTargets }.is_none_or(|reset| unsafe { reset() }) {
        Ok(())
    } else {
        Err("third-person old-map Hook detach unconfirmed".into())
    }
}

fn pointer(handle: i32) -> Option<usize> {
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    (pointer != 0 && s2sdk::EntPointerToEntHandle(pointer) == handle).then_some(pointer)
}

fn services(pawn: usize) -> Result<usize, String> {
    let service = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_pCameraServices"), 0) as usize;
    if service == 0 {
        Err("third-person camera services unavailable".into())
    } else {
        Ok(service)
    }
}

fn view(pawn: usize) -> Result<i32, String> {
    Ok(s2sdk::GetEntSchemaEnt2(
        services(pawn)?,
        &Str::from_str(SERVICES),
        &Str::from_str("m_hViewEntity"),
        0,
    ))
}

fn set_view(pawn: usize, handle: i32) -> Result<(), String> {
    s2sdk::SetEntSchemaEnt2(
        services(pawn)?,
        &Str::from_str(SERVICES),
        &Str::from_str("m_hViewEntity"),
        handle,
        true,
        0,
    );
    if view(pawn)? == handle {
        Ok(())
    } else {
        Err("third-person view write readback failed".into())
    }
}

fn referenced(camera: i32) -> Result<bool, String> {
    for slot in 0..s2sdk::GetMaxClients() {
        if !s2sdk::IsClientInGame(slot) {
            continue;
        }
        let pawn = s2sdk::GetClientPawn(slot);
        if pawn != 0 && view(pawn)? == camera {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug)]
struct Camera {
    pawn: i32,
    follow_entity: i32,
    handle: i32,
    previous_view: i32,
    registration_pending: bool,
}

#[derive(Default, Debug)]
pub(crate) struct ThirdPerson {
    camera: Option<Camera>,
    // The Effect owns one life and round. An explicit request or takeover can reopen acquisition.
    refused_creation: Option<Mechanism>,
}

impl ThirdPerson {
    pub(super) fn creation_refused(&self, owner: Mechanism) -> bool {
        self.refused_creation == Some(owner)
    }

    pub(super) fn retry_creation(&mut self, owner: Mechanism) {
        if self.creation_refused(owner) {
            self.refused_creation = None;
        }
    }

    pub(super) fn reset_creation_refusal(&mut self) {
        self.refused_creation = None;
    }

    pub(crate) fn needs_update(&self, player: LivePlayer) -> bool {
        let Some(pawn) = pointer(player.pawn_handle) else { return true };
        let Ok(current_view) = view(pawn) else { return true };
        match &self.camera {
            Some(camera) => current_view != camera.handle || pointer(camera.handle).is_none(),
            None => !s2sdk::IsValidEntHandle(current_view),
        }
    }

    pub(crate) fn needs_target_update(&self, player: LivePlayer, follow_entity: i32) -> bool {
        self.needs_update(player) || self.camera.as_ref().is_some_and(|camera| camera.follow_entity != follow_entity)
    }

    pub(super) fn owns_view(&self, player: LivePlayer) -> bool {
        self.camera.as_ref().is_some_and(|camera| {
            camera.pawn == player.pawn_handle
                && pointer(camera.handle).is_some()
                && pointer(camera.pawn).is_some_and(|pawn| view(pawn) == Ok(camera.handle))
        })
    }

    pub(crate) fn update(&mut self, player: LivePlayer, placement: Placement, current: &impl Fn() -> bool) -> Result<(), Fault> {
        let check = || {
            if current() && LivePlayer::resolve(player.slot) == Some(player) {
                Ok(())
            } else {
                Err(Fault::cancelled("third-person action identity changed"))
            }
        };
        check()?;
        let pawn = pointer(player.pawn_handle).ok_or_else(|| Fault::cancelled("third-person pawn expired"))?;
        let current_view = view(pawn).map_err(camera_fault)?;
        let follow_entity = placement.follow_entity(player.pawn_handle);
        if let Some(camera) = &self.camera {
            if camera.pawn != player.pawn_handle {
                return Err(Fault::cancelled("third-person captured pawn changed"));
            }
            if current_view == camera.handle && camera.follow_entity == follow_entity && pointer(camera.handle).is_some() {
                return Ok(());
            }
            // An external view takes priority. Restore never writes over it.
            if !self.release()? {
                return Ok(());
            }
            check()?;
        }
        if self.creation_refused(placement.owner()) || s2sdk::IsValidEntHandle(view(pawn).map_err(camera_fault)?) {
            return Ok(());
        }
        let previous_view = view(pawn).map_err(camera_fault)?;
        let handle = s2sdk::CreateEntityByName(&Str::from_str("custom_player_camera"));
        if !s2sdk::IsValidEntHandle(handle) {
            self.refused_creation = Some(placement.owner());
            return Err(camera_fault("camera creation failed"));
        }
        self.camera = Some(Camera {
            pawn: player.pawn_handle,
            follow_entity,
            handle,
            previous_view,
            registration_pending: false,
        });
        check()?;
        s2sdk::DispatchSpawn(handle);
        check()?;
        let camera = pointer(handle).ok_or_else(|| camera_fault("camera disappeared during spawn"))?;
        // Spawn initializes m_nCameraMode back to its default; configure the live entity afterward.
        configure(camera, player.pawn_handle, placement)?;
        // Recheck external ownership after spawn before registering and assigning.
        if view(pawn).map_err(camera_fault)? != previous_view {
            return self.release().map(|_| ());
        }
        if placement.bypass_camera_eye() {
            self.camera.as_mut().expect("captured camera").registration_pending = true;
            let registered = unsafe { native::__imomoe_native_base_RegisterThirdPersonEyeTarget }
                .is_some_and(|register| unsafe { register(player.pawn_handle, handle) });
            if !registered {
                return Err(Fault::mechanism(placement.owner(), "third-person eye Hook registration failed"));
            }
        }
        check()?;
        set_view(pawn, handle).map_err(camera_fault)
    }

    pub(crate) fn restore(&mut self) -> Result<(), Fault> {
        self.release().map(|_| ())
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.camera.is_none()
    }

    fn release(&mut self) -> Result<bool, Fault> {
        let Some(camera) = &mut self.camera else { return Ok(true) };
        let fault = |error| camera_fault(error).context(format!("pawn={} camera={}", camera.pawn, camera.handle));
        if let Some(pawn) = pointer(camera.pawn)
            && view(pawn).map_err(fault)? == camera.handle
        {
            // Keep the Hook target if the view write fails: correction is still needed.
            set_view(pawn, camera.previous_view).map_err(fault)?;
        }
        if referenced(camera.handle).map_err(fault)? {
            return Ok(false);
        }
        if camera.registration_pending {
            let removed = unsafe { native::__imomoe_native_base_UnregisterThirdPersonEyeTarget }
                .is_some_and(|unregister| unsafe { unregister(camera.pawn, camera.handle) });
            if !removed {
                // Unregistering the final target removes the process-wide eye-angle detour.
                return Err(Fault::global(format!(
                    "pawn={} camera={}: third-person eye target/detour removal unconfirmed",
                    camera.pawn, camera.handle
                )));
            }
            camera.registration_pending = false;
        }
        if pointer(camera.handle).is_some() {
            s2sdk::RemoveEntity(camera.handle);
            // Reuse the engine deletion acknowledgement used by bombs and night vision.
            // A queued, detached camera may retain its full handle through round_prestart.
            if !crate::game::engine_removal_acknowledged(camera.handle) {
                return Ok(false);
            }
        }
        self.camera = None;
        Ok(true)
    }
}

fn configure(camera: usize, pawn: i32, placement: Placement) -> Result<(), Fault> {
    let (settings, height) = placement.geometry();
    let follow_entity = placement.follow_entity(pawn);
    let class = Str::from_str(CAMERA);
    for (field, value) in [("m_hPawn", pawn), ("m_hFollowEntity", follow_entity)] {
        s2sdk::SetEntSchemaEnt2(camera, &class, &Str::from_str(field), value, true, 0);
    }
    for (field, value) in [
        ("m_nCameraMode", 3),
        ("m_bFollowEyes", i64::from(settings.follow_eyes)),
        ("m_bClipCameraOffset", i64::from(settings.clip_camera_offset)),
    ] {
        s2sdk::SetEntSchema2(camera, &class, &Str::from_str(field), value, true, 0);
    }
    s2sdk::SetEntSchemaVector3D2(
        camera,
        &class,
        &Str::from_str("m_vecFollowOffset"),
        &Vec3 { x: 0.0, y: 0.0, z: height },
        true,
        0,
    );
    s2sdk::SetEntSchemaVector3D2(
        camera,
        &class,
        &Str::from_str("m_vecCameraOffset"),
        &Vec3 {
            x: -settings.distance,
            y: 0.0,
            z: 0.0,
        },
        true,
        0,
    );
    s2sdk::SetEntSchemaFloat2(
        camera,
        &class,
        &Str::from_str("m_flCameraOffsetReturnStrength"),
        f64::from(settings.return_strength),
        true,
        0,
    );
    verify(camera, pawn, placement)
}

fn verify(camera: usize, pawn: i32, placement: Placement) -> Result<(), Fault> {
    let (settings, height) = placement.geometry();
    let follow_entity = placement.follow_entity(pawn);
    let class = Str::from_str(CAMERA);
    let follow = s2sdk::GetEntSchemaVector3D2(camera, &class, &Str::from_str("m_vecFollowOffset"), 0);
    let offset = s2sdk::GetEntSchemaVector3D2(camera, &class, &Str::from_str("m_vecCameraOffset"), 0);
    let valid = s2sdk::GetEntSchemaEnt2(camera, &class, &Str::from_str("m_hPawn"), 0) == pawn
        && s2sdk::GetEntSchemaEnt2(camera, &class, &Str::from_str("m_hFollowEntity"), 0) == follow_entity
        && s2sdk::GetEntSchema2(camera, &class, &Str::from_str("m_nCameraMode"), 0) == 3
        && (s2sdk::GetEntSchema2(camera, &class, &Str::from_str("m_bFollowEyes"), 0) != 0) == settings.follow_eyes
        && (s2sdk::GetEntSchema2(camera, &class, &Str::from_str("m_bClipCameraOffset"), 0) != 0) == settings.clip_camera_offset
        && follow.x == 0.0
        && follow.y == 0.0
        && follow.z == height
        && offset.x == -settings.distance
        && offset.y == 0.0
        && offset.z == 0.0
        && (s2sdk::GetEntSchemaFloat2(camera, &class, &Str::from_str("m_flCameraOffsetReturnStrength"), 0) - f64::from(settings.return_strength))
            .abs()
            < 0.0001;
    if valid {
        Ok(())
    } else {
        Err(camera_fault("camera schema readback failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct World {
        old_pawn_valid: bool,
        camera_valid: bool,
        old_view: i32,
        replacement_view: i32,
        refuse_view: bool,
        refuse_unregister: bool,
        deferred_delete: bool,
        deletion_marked: bool,
        refuse_register: bool,
        refuse_create: bool,
        integers: HashMap<String, i64>,
        vectors: HashMap<String, Vec3>,
        strength: f64,
        events: Vec<String>,
    }
    impl Default for World {
        fn default() -> Self {
            Self {
                old_pawn_valid: true,
                camera_valid: true,
                old_view: 30,
                replacement_view: -1,
                refuse_view: false,
                refuse_unregister: false,
                deferred_delete: false,
                deletion_marked: false,
                refuse_register: false,
                refuse_create: false,
                integers: HashMap::new(),
                vectors: HashMap::new(),
                strength: 0.0,
                events: Vec::new(),
            }
        }
    }
    static WORLD: Mutex<Option<World>> = Mutex::new(None);
    fn world<T>(run: impl FnOnce(&mut World) -> T) -> T {
        run(WORLD.lock().unwrap().as_mut().unwrap())
    }

    unsafe extern "C" fn valid(handle: i32) -> bool {
        world(|w| match handle {
            20 => w.old_pawn_valid,
            30 => w.camera_valid,
            10 | 21 | 99 => true,
            _ => false,
        })
    }
    unsafe extern "C" fn to_pointer(handle: i32) -> usize {
        handle as usize
    }
    unsafe extern "C" fn to_handle(entity: usize) -> i32 {
        entity as i32
    }
    unsafe extern "C" fn offset(_: &Str, _: &Str) -> i32 {
        0
    }
    unsafe extern "C" fn get_schema(entity: usize, _: &Str, field: &Str, _: i32) -> i64 {
        if entity == 300 && field.as_str() == "m_flags" {
            world(|w| if w.deletion_marked { 1 << 9 } else { 0 })
        } else if entity == 30 && field.as_str() == "m_pEntity" {
            300
        } else if entity == 30 {
            world(|w| w.integers.get(field.as_str()).copied().unwrap_or(0))
        } else {
            (entity * 10) as i64
        }
    }
    unsafe extern "C" fn get_view(entity: usize, _: &Str, field: &Str, _: i32) -> i32 {
        world(|w| match entity {
            200 => w.old_view,
            30 => w.integers.get(field.as_str()).copied().unwrap_or(-1) as i32,
            _ => w.replacement_view,
        })
    }
    unsafe extern "C" fn set_view_mock(entity: usize, _: &Str, field: &Str, value: i32, _: bool, _: i32) {
        world(|w| {
            if entity == 30 {
                w.integers.insert(field.to_string(), i64::from(value));
                return;
            }
            w.events.push(format!("view:{entity}:{value}"));
            if !w.refuse_view {
                if entity == 200 {
                    w.old_view = value;
                } else {
                    w.replacement_view = value;
                }
            }
        });
    }
    unsafe extern "C" fn max_clients() -> i32 {
        1
    }
    unsafe extern "C" fn in_game(_: i32) -> bool {
        true
    }
    unsafe extern "C" fn controller(_: i32) -> i32 {
        10
    }
    unsafe extern "C" fn current_pawn(_: i32) -> usize {
        world(|w| if w.old_pawn_valid { 20 } else { 21 })
    }
    unsafe extern "C" fn unregister(pawn: i32, camera: i32) -> bool {
        world(|w| {
            w.events.push(format!("unregister:{pawn}:{camera}"));
            !w.refuse_unregister
        })
    }
    unsafe extern "C" fn remove(camera: i32) {
        world(|w| {
            w.events.push(format!("remove:{camera}"));
            if !w.deferred_delete {
                w.camera_valid = false;
            }
        });
    }
    unsafe extern "C" fn reset() -> bool {
        world(|w| {
            w.events.push("reset".into());
            true
        })
    }
    unsafe extern "C" fn register(pawn: i32, camera: i32) -> bool {
        world(|w| {
            w.events.push(format!("register:{pawn}:{camera}"));
            !w.refuse_register
        })
    }
    unsafe extern "C" fn create(_: &Str) -> i32 {
        world(|w| {
            w.events.push("create".into());
            if w.refuse_create {
                -1
            } else {
                w.camera_valid = true;
                30
            }
        })
    }
    unsafe extern "C" fn spawn(_: i32) {
        world(|w| {
            w.events.push("spawn".into());
            // Real CCSCustomPlayerCamera spawn resets this field (Windows minimal r2).
            w.integers.insert("m_nCameraMode".into(), 0);
        });
    }
    unsafe extern "C" fn set_integer(_: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
        world(|w| {
            w.integers.insert(field.to_string(), value);
        });
    }
    unsafe extern "C" fn set_vector(_: usize, _: &Str, field: &Str, value: &Vec3, _: bool, _: i32) {
        world(|w| {
            w.vectors.insert(field.to_string(), *value);
        });
    }
    unsafe extern "C" fn get_vector(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        world(|w| w.vectors.get(field.as_str()).copied().unwrap_or_default())
    }
    unsafe extern "C" fn set_float(_: usize, _: &Str, _: &Str, value: f64, _: bool, _: i32) {
        world(|w| w.strength = value);
    }
    unsafe extern "C" fn get_float(_: usize, _: &Str, _: &Str, _: i32) -> f64 {
        world(|w| w.strength)
    }

    struct Imports;
    impl Imports {
        fn install() -> Self {
            crate::test_support::init_plugify_strings();
            *WORLD.lock().unwrap() = Some(World::default());
            unsafe {
                s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
                s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_pointer);
                s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
                s2sdk::__s2sdk_GetEntSchema2 = Some(get_schema);
                s2sdk::__s2sdk_GetSchemaOffset = Some(offset);
                s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(get_view);
                s2sdk::__s2sdk_SetEntSchemaEnt2 = Some(set_view_mock);
                s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
                s2sdk::__s2sdk_IsClientInGame = Some(in_game);
                s2sdk::__s2sdk_GetClientPawn = Some(current_pawn);
                s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
                s2sdk::__s2sdk_IsClientAlive = Some(in_game);
                s2sdk::__s2sdk_RemoveEntity = Some(remove);
                s2sdk::__s2sdk_CreateEntityByName = Some(create);
                s2sdk::__s2sdk_DispatchSpawn = Some(spawn);
                s2sdk::__s2sdk_SetEntSchema2 = Some(set_integer);
                s2sdk::__s2sdk_SetEntSchemaVector3D2 = Some(set_vector);
                s2sdk::__s2sdk_GetEntSchemaVector3D2 = Some(get_vector);
                s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(set_float);
                s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(get_float);
                native::__imomoe_native_base_RegisterThirdPersonEyeTarget = Some(register);
                native::__imomoe_native_base_UnregisterThirdPersonEyeTarget = Some(unregister);
                native::__imomoe_native_base_ResetThirdPersonEyeTargets = Some(reset);
            }
            Self
        }
    }
    impl Drop for Imports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_IsValidEntHandle = None;
                s2sdk::__s2sdk_EntHandleToEntPointer = None;
                s2sdk::__s2sdk_EntPointerToEntHandle = None;
                s2sdk::__s2sdk_GetEntSchema2 = None;
                s2sdk::__s2sdk_GetSchemaOffset = None;
                s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
                s2sdk::__s2sdk_SetEntSchemaEnt2 = None;
                s2sdk::__s2sdk_GetMaxClients = None;
                s2sdk::__s2sdk_IsClientInGame = None;
                s2sdk::__s2sdk_GetClientPawn = None;
                s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
                s2sdk::__s2sdk_IsClientAlive = None;
                s2sdk::__s2sdk_RemoveEntity = None;
                s2sdk::__s2sdk_CreateEntityByName = None;
                s2sdk::__s2sdk_DispatchSpawn = None;
                s2sdk::__s2sdk_SetEntSchema2 = None;
                s2sdk::__s2sdk_SetEntSchemaVector3D2 = None;
                s2sdk::__s2sdk_GetEntSchemaVector3D2 = None;
                s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
                s2sdk::__s2sdk_GetEntSchemaFloat2 = None;
                native::__imomoe_native_base_RegisterThirdPersonEyeTarget = None;
                native::__imomoe_native_base_UnregisterThirdPersonEyeTarget = None;
                native::__imomoe_native_base_ResetThirdPersonEyeTargets = None;
            }
        }
    }
    fn captured() -> ThirdPerson {
        ThirdPerson {
            camera: Some(Camera {
                pawn: 20,
                follow_entity: 20,
                handle: 30,
                previous_view: -1,
                registration_pending: true,
            }),
            ..ThirdPerson::default()
        }
    }

    #[test]
    fn acquisition_registers_before_view_and_waits_for_external_owner_to_release() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        let mut state = ThirdPerson::default();
        world(|w| {
            w.camera_valid = false;
            w.old_view = 99;
        });
        state
            .update(player, Placement::ThirdPerson(ThirdPersonSettings::default()), &|| true)
            .unwrap();
        assert!(!state.needs_update(player));
        assert!(world(|w| w.events.is_empty()));
        world(|w| w.old_view = -1);
        assert!(state.needs_update(player));
        state
            .update(player, Placement::ThirdPerson(ThirdPersonSettings::default()), &|| true)
            .unwrap();
        assert_eq!(world(|w| w.events.clone()), ["create", "spawn", "register:20:30", "view:200:30"]);
        assert!(!state.needs_update(player));
        world(|w| {
            w.old_view = -1;
            w.camera_valid = false;
            w.events.clear();
        });
        assert!(state.needs_update(player));
        state
            .update(player, Placement::ThirdPerson(ThirdPersonSettings::default()), &|| true)
            .unwrap();
        assert!(state.owns_view(player));
        assert_eq!(
            world(|w| w.events.clone()),
            ["unregister:20:30", "create", "spawn", "register:20:30", "view:200:30"]
        );
        state.restore().unwrap();
    }

    #[test]
    fn all_placements_refuse_one_entity_creation_without_quarantining_a_mechanism() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        for placement in [
            Placement::ThirdPerson(ThirdPersonSettings::default()),
            Placement::ChickenEyes,
            Placement::PotatoEyes,
        ] {
            let _imports = Imports::install();
            let mut state = ThirdPerson::default();
            world(|w| {
                w.camera_valid = false;
                w.old_view = -1;
                w.refuse_create = true;
            });
            let fault = state.update(player, placement, &|| true).unwrap_err();
            assert_eq!(fault.scope, Scope::Operation("third_person.camera"));
            assert!(state.is_clean(), "the SDK returned no camera or binding");
            assert!(state.creation_refused(placement.owner()));
            state.update(player, placement, &|| true).unwrap();
            assert_eq!(world(|w| w.events.clone()), ["create"]);
            assert_eq!(world(|w| w.old_view), -1);

            // An admitted new request or new controlling life can try again.
            state.retry_creation(placement.owner());
            world(|w| {
                w.events.clear();
                w.refuse_create = false;
            });
            state.update(player, placement, &|| true).unwrap();
            assert!(state.owns_view(player));
            let expected = if placement.bypass_camera_eye() {
                vec!["create", "spawn", "register:20:30", "view:200:30"]
            } else {
                vec!["create", "spawn", "view:200:30"]
            };
            assert_eq!(world(|w| w.events.clone()), expected);
        }
    }

    #[test]
    fn low_camera_uses_the_view_lease_without_bypassing_camera() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        let mut state = ThirdPerson::default();
        world(|w| {
            w.old_view = -1;
            w.camera_valid = false;
        });
        state.update(player, Placement::ChickenEyes, &|| true).unwrap();
        assert!(state.owns_view(player));
        assert!(!state.needs_update(player));
        world(|w| {
            assert_eq!(w.vectors["m_vecFollowOffset"].z, 16.0);
            assert_eq!(w.integers["m_bFollowEyes"], 0);
            assert_eq!(w.events, ["create", "spawn", "view:200:30"]);
            w.old_view = 99;
        });
        state.restore().unwrap();
        assert!(state.is_clean());
        assert_eq!(world(|w| w.old_view), 99);
        assert_eq!(world(|w| w.events.clone()), ["create", "spawn", "view:200:30", "remove:30"]);
    }

    #[test]
    fn registration_failure_never_assigns_view_and_keeps_partial_hook_cleanup() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        let mut state = ThirdPerson::default();
        world(|w| {
            w.old_view = -1;
            w.camera_valid = false;
            w.refuse_register = true;
        });
        let fault = state
            .update(player, Placement::ThirdPerson(ThirdPersonSettings::default()), &|| true)
            .unwrap_err();
        assert_eq!(fault.scope, Scope::Mechanism(Mechanism::ThirdPerson));
        assert_eq!(world(|w| w.old_view), -1);
        assert!(state.camera.as_ref().unwrap().registration_pending);
        state.restore().unwrap();
        assert_eq!(
            world(|w| w.events.clone()),
            ["create", "spawn", "register:20:30", "unregister:20:30", "remove:30"]
        );
    }

    #[test]
    fn failed_view_restore_keeps_correction_and_retries_in_view_target_camera_order() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let mut state = captured();
        world(|w| w.refuse_view = true);
        assert!(state.restore().is_err());
        assert!(state.camera.as_ref().unwrap().registration_pending);
        assert_eq!(world(|w| w.events.clone()), ["view:200:-1"]);
        world(|w| {
            w.refuse_view = false;
            w.events.clear();
        });
        state.restore().unwrap();
        assert_eq!(world(|w| w.events.clone()), ["view:200:-1", "unregister:20:30", "remove:30"]);
        assert!(state.camera.is_none());
    }

    #[test]
    fn stale_pawn_does_not_restore_replacement_or_delete_its_referenced_camera() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let mut state = captured();
        world(|w| {
            w.old_pawn_valid = false;
            w.replacement_view = 30;
        });
        state.restore().unwrap();
        assert!(!state.is_clean());
        assert!(world(|w| w.events.is_empty()));
        world(|w| w.replacement_view = 99);
        state.restore().unwrap();
        assert_eq!(world(|w| w.replacement_view), 99);
        assert_eq!(world(|w| w.events.clone()), ["unregister:20:30", "remove:30"]);
    }

    #[test]
    fn detached_camera_queued_for_engine_deletion_does_not_block_round_prestart() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let mut state = captured();
        world(|w| {
            w.deferred_delete = true;
            w.deletion_marked = true;
        });
        assert!(state.release().unwrap());
        assert!(state.is_clean());
        assert!(world(|w| w.camera_valid));
        assert_eq!(world(|w| w.old_view), -1);
        assert_eq!(world(|w| w.events.clone()), ["view:200:-1", "unregister:20:30", "remove:30"]);
    }

    #[test]
    fn external_owner_is_preserved_and_deferred_camera_deletion_keeps_recovery() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let mut state = captured();
        world(|w| {
            w.old_view = 99;
            w.deferred_delete = true;
        });
        assert!(!state.release().unwrap());
        assert!(!state.camera.as_ref().unwrap().registration_pending);
        assert_eq!(world(|w| w.old_view), 99);
        world(|w| {
            w.deferred_delete = false;
            w.events.clear();
        });
        state.restore().unwrap();
        assert_eq!(world(|w| w.events.clone()), ["remove:30"]);
    }

    #[test]
    fn failed_native_detach_keeps_camera_for_retry_and_map_discard_never_resolves_handles() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let mut state = captured();
        world(|w| {
            w.old_view = -1;
            w.refuse_unregister = true;
        });
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        let fault = state
            .update(player, Placement::ThirdPerson(ThirdPersonSettings::default()), &|| true)
            .unwrap_err();
        let mut faults = crate::fault::Faults::new(funrounds_core::Capabilities::default());
        assert_eq!(fault.scope, Scope::Global);
        assert!(faults.record(&fault));
        assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
        assert_eq!(world(|w| w.events.clone()), ["unregister:20:30"]);
        world(|w| {
            w.refuse_unregister = false;
            w.events.clear();
        });
        state.restore().unwrap();
        world(|w| w.events.clear());
        discard_map_targets().unwrap();
        assert_eq!(world(|w| w.events.clone()), ["reset"]);
    }

    #[test]
    fn follow_target_camera_tracks_other_pawn_without_eye_hook_and_rebuilds_on_target_change() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        world(|w| {
            w.old_view = -1;
        });
        let player = LivePlayer {
            slot: 0,
            pawn_handle: 20,
            controller_handle: 10,
        };
        let mut state = ThirdPerson::default();
        assert!(state.needs_target_update(player, 99));
        state
            .update(
                player,
                Placement::FollowTarget {
                    target_pawn: 99,
                    distance: 120.0,
                    height: 64.0,
                },
                &|| true,
            )
            .unwrap();
        assert!(!state.needs_target_update(player, 99));
        assert!(state.needs_target_update(player, 21));
        assert_eq!(world(|w| w.integers.get("m_hPawn").copied()), Some(20));
        assert_eq!(world(|w| w.integers.get("m_hFollowEntity").copied()), Some(99));
        assert_eq!(
            world(|w| w.vectors.get("m_vecFollowOffset").copied()),
            Some(Vec3 { x: 0.0, y: 0.0, z: 64.0 })
        );
        assert_eq!(
            world(|w| w.vectors.get("m_vecCameraOffset").copied()),
            Some(Vec3 { x: -120.0, y: 0.0, z: 0.0 })
        );
        let events = world(|w| w.events.clone());
        assert!(events.iter().all(|event| !event.starts_with("register:")));
        assert_eq!(events, ["create", "spawn", "view:200:30"]);

        // Changing target pawn releases and recreates cleanly.
        world(|w| w.events.clear());
        state
            .update(
                player,
                Placement::FollowTarget {
                    target_pawn: 21,
                    distance: 120.0,
                    height: 64.0,
                },
                &|| true,
            )
            .unwrap();
        assert_eq!(world(|w| w.integers.get("m_hPawn").copied()), Some(20));
        assert_eq!(world(|w| w.integers.get("m_hFollowEntity").copied()), Some(21));
        assert_eq!(
            world(|w| w.events.clone()),
            ["view:200:-1", "remove:30", "create", "spawn", "view:200:30"]
        );

        world(|w| w.events.clear());
        state.restore().unwrap();
        assert!(state.is_clean());
        assert_eq!(world(|w| w.events.clone()), ["view:200:-1", "remove:30"]);
    }
}
