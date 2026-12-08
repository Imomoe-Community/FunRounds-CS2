// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    render::{BodyRender, Translucent},
    transmit::{TransmitLease, TransmitPair},
};
use crate::{
    fault::{Fault, Mechanism, Scope},
    game::{LivePlayer, engine_removal_acknowledged, live_entity_pointer as pointer},
    s2sdk,
};
use funrounds_core::{PlayerIdentity, RoundGeneration};
use plugify::{Any, Arr, Str, Vec3};
use std::collections::HashMap;

// Known spawn-safe carrier. Some displayed models (notably weapons) cannot
// pass prop_dynamic's initial propdata check and must be installed afterward.
pub(super) const SPAWN_MODEL: &str = "models/chicken/chicken.vmdl";
pub(super) const HULL_CLASS: &str = "CCollisionProperty";
pub(super) const HULL_FIELDS: [&str; 2] = ["m_vecMins", "m_vecMaxs"];
pub(crate) type Bounds = [[f32; 3]; 2];

pub(crate) fn probe() -> crate::capability::Probe {
    let mut probe = crate::capability::Probe::default();
    probe.include(super::render::probe());
    crate::capability::imports!(probe;
        __s2sdk_CreateEntityByName, __s2sdk_RemoveEntity, __s2sdk_DispatchSpawn2, __s2sdk_AcceptEntityInput,
        __s2sdk_GetMaxClients, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntityModel, __s2sdk_SetEntityModel, __s2sdk_TeleportEntity,
        __s2sdk_GetEntityAbsOrigin, __s2sdk_GetEntityAbsAngles,
        __s2sdk_SetEntityAbsOrigin, __s2sdk_SetEntityAbsAngles,
        __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale,
        __s2sdk_GetHiddenTransmitEntities, __s2sdk_HideTransmitEntity, __s2sdk_ShowTransmitEntity,
    );
    probe.schema("CEntityInstance", "m_pEntity");
    probe.schema("CEntityIdentity", "m_flags");
    probe
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WorldPose {
    pub(super) origin: Vec3,
    pub(super) angles: Vec3,
}

impl WorldPose {
    pub(super) fn read(handle: i32) -> Self {
        Self {
            origin: s2sdk::GetEntityAbsOrigin(handle),
            angles: s2sdk::GetEntityAbsAngles(handle),
        }
    }

    fn upright_above(mut self, height: f32) -> Self {
        self.origin.z += height;
        self.angles.x = 0.0;
        self.angles.z = 0.0;
        self
    }

    fn sync(self, prop: i32, previous: Self) {
        if self.origin != previous.origin {
            s2sdk::SetEntityAbsOrigin(prop, &self.origin);
        }
        if self.angles != previous.angles {
            s2sdk::SetEntityAbsAngles(prop, &self.angles);
        }
    }
}

#[derive(PartialEq, Eq)]
struct Audience {
    owner: i32,
    pawn: i32,
    body: i32,
    accessories: Vec<i32>,
}

impl Audience {
    fn pairs(&self, slots: std::ops::Range<i32>) -> impl Iterator<Item = TransmitPair> + '_ {
        slots
            .filter(move |&slot| slot != self.owner)
            .map(move |slot| TransmitPair::new(slot, self.pawn))
            .chain(std::iter::once(TransmitPair::new(self.owner, self.body)))
            .chain(self.accessories.iter().copied().map(move |prop| TransmitPair::new(self.owner, prop)))
    }
}

pub(super) struct Disguise {
    owner: Mechanism,
    hidden_render: Option<Translucent>,
    transmit: TransmitLease,
    audience: Option<Audience>,
    prop: Option<i32>,
    pose: Option<WorldPose>,
    visual_hidden: bool,
    proxy_render: HashMap<i32, BodyRender>,
}

impl Disguise {
    pub(super) fn new(owner: Mechanism) -> Self {
        Self {
            owner,
            hidden_render: None,
            transmit: TransmitLease::default(),
            audience: None,
            prop: None,
            pose: None,
            visual_hidden: false,
            proxy_render: HashMap::new(),
        }
    }

    fn fault(&self, reason: impl Into<String>) -> Fault {
        Fault::mechanism(self.owner, reason)
    }

    pub(super) fn proxy(&self) -> Option<i32> {
        self.prop.filter(|&prop| pointer(prop).is_some())
    }

    #[cfg(test)]
    pub(super) fn set_proxy_for_test(&mut self, prop: i32, pose: WorldPose) {
        self.prop = Some(prop);
        self.pose = Some(pose);
    }

    pub(super) fn needs_pose(&self, pose: WorldPose) -> bool {
        self.proxy().is_none() || self.pose != Some(pose)
    }

    pub(super) fn sync_proxy(
        &mut self,
        model: &str,
        pose: WorldPose,
        animated: bool,
        scale: Option<f32>,
        current: impl Fn() -> bool,
    ) -> Result<i32, Fault> {
        let prop = if let (Some(prop), Some(previous)) = (self.proxy(), self.pose) {
            pose.sync(prop, previous);
            if let Some(target_scale) = scale
                && (s2sdk::GetEntityModelScale(prop) - target_scale).abs() > 0.0001
            {
                s2sdk::SetEntityModelScale(prop, target_scale);
            }
            prop
        } else {
            if let Some(prop) = self.prop {
                remove_prop(prop).map_err(prop_fault)?;
                self.prop = None;
                self.proxy_render.remove(&prop);
            }
            let prop = create_prop()?;
            self.prop = Some(prop);
            self.pose = None;
            spawn_visual(prop, model, pose, animated, scale, current)?;
            prop
        };
        self.pose = Some(pose);
        Ok(prop)
    }

    pub(super) fn static_needs_update(&self, player: LivePlayer, height: f32) -> bool {
        self.needs_pose(WorldPose::read(player.pawn_handle).upright_above(height))
    }

    pub(super) fn present_static(
        &mut self,
        player: LivePlayer,
        task: funrounds_core::PlayerTask,
        model: &str,
        height: f32,
        scale: f32,
        current: impl Fn() -> bool,
    ) -> Result<(), Fault> {
        let pose = WorldPose::read(player.pawn_handle).upright_above(height);
        self.sync_proxy(model, pose, false, Some(scale), &current)?;
        if !current() {
            return Err(Fault::cancelled("disguise life changed during proxy setup"));
        }
        self.update_hidden_render(player, task.player, task.round)?;
        self.sync_audience(player, &[])
    }

    pub(super) fn forget_proxy_render(&mut self, prop: i32) {
        self.proxy_render.remove(&prop);
    }

    pub(super) fn take_death_render(&mut self) -> Option<BodyRender> {
        self.hidden_render.as_mut().and_then(Translucent::detach_body)
    }

    pub(super) fn takeover(
        &mut self,
        player: LivePlayer,
        identity: PlayerIdentity,
        round: RoundGeneration,
        accessories: &[i32],
    ) -> Result<(), Fault> {
        if let Some(render) = &mut self.hidden_render {
            render.takeover(player, identity, round)?;
        }
        self.sync_audience(player, accessories)
    }

    pub(super) fn sync_audience(&mut self, player: LivePlayer, accessories: &[i32]) -> Result<(), Fault> {
        let Some(body) = self.prop else { return Ok(()) };
        let audience = Audience {
            owner: player.slot,
            pawn: player.pawn_handle,
            body,
            accessories: accessories.to_vec(),
        };
        if self.audience.as_ref() != Some(&audience) {
            // Include vacant slots too, so a newly connected observer receives
            // the independent visual but never sees a frame of the hidden pawn.
            self.transmit
                .sync(audience.pairs(0..s2sdk::GetMaxClients()))
                .map_err(|error| self.fault(error))?;
            self.audience = Some(audience);
        }
        Ok(())
    }

    pub(super) fn update_hidden_render(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        let owner = self.owner;
        let render = self.hidden_render.get_or_insert_with(|| Translucent::new(player, identity, round));
        render.release_unowned_renderables(round).map_err(|error| scoped_fault(owner, error))?;
        render.update_alpha(identity, round, Some(0)).map_err(|error| scoped_fault(owner, error))
    }

    pub(super) fn set_visual_hidden(&mut self, hidden: bool, accessories: &[i32]) -> Result<(), Fault> {
        self.visual_hidden = hidden;
        self.sync_proxy_render(accessories)
    }

    pub(super) fn sync_proxy_render(&mut self, accessories: &[i32]) -> Result<(), Fault> {
        let props = self.prop.into_iter().chain(accessories.iter().copied());
        let owner = self.owner;
        self.proxy_render
            .retain(|handle, _| self.prop == Some(*handle) || accessories.contains(handle));
        for handle in props {
            if self.visual_hidden {
                match self.proxy_render.entry(handle) {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(BodyRender::capture_hidden(handle).map_err(|error| Fault::mechanism(owner, error))?);
                    }
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        entry.get_mut().hide().map_err(|error| Fault::mechanism(owner, error))?;
                    }
                }
            } else if let Some(render) = self.proxy_render.get(&handle) {
                render.restore().map_err(|error| Fault::mechanism(owner, error))?;
                self.proxy_render.remove(&handle);
            }
        }
        Ok(())
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        self.visual_hidden = false;
        let transmit = self.transmit.clear();
        self.audience = None;
        let proxy = self.prop.map_or(Ok(()), remove_prop);
        if proxy.is_ok() {
            self.prop = None;
            self.pose = None;
            self.proxy_render.clear();
        }
        let render = self.hidden_render.as_mut().map_or(Ok(()), Translucent::restore);
        if render.is_ok() {
            self.hidden_render = None;
        }
        super::finish_rollback([transmit, proxy, render].into_iter())
    }

    pub(super) fn is_clean(&self) -> bool {
        self.hidden_render.is_none() && self.transmit.is_empty() && self.prop.is_none()
    }
}

fn prop_fault(message: impl Into<String>) -> Fault {
    Fault::operation("disguise.prop", message)
}

pub(super) fn scoped_fault(owner: Mechanism, error: Fault) -> Fault {
    if matches!(error.scope, Scope::Cancelled | Scope::Operation(_)) {
        error
    } else {
        Fault::mechanism(owner, error.to_string())
    }
}

pub(super) fn collision(pawn: i32) -> Option<usize> {
    let entity = pointer(pawn)?;
    let collision = s2sdk::GetEntSchema2(entity, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    (collision != 0).then_some(collision)
}

pub(crate) fn pawn_bounds(pawn: i32) -> Option<Bounds> {
    collision(pawn).map(read_bounds)
}

pub(super) fn read_bounds(prop: usize) -> Bounds {
    let class = Str::from_str(HULL_CLASS);
    HULL_FIELDS.map(|field| s2sdk::GetEntSchemaVector3D2(prop, &class, &Str::from_str(field), 0).into())
}

pub(crate) fn create_prop() -> Result<i32, Fault> {
    let prop = s2sdk::CreateEntityByName(&Str::from_str("prop_dynamic"));
    // A newly allocated handle resolves before DispatchSpawn; the SDK
    // reverse pointer lookup can start working only after registration.
    s2sdk::IsValidEntHandle(prop)
        .then_some(prop)
        .ok_or_else(|| prop_fault(format!("disguise prop creation failed (handle={prop})")))
}

pub(super) fn spawn_visual(
    prop: i32,
    model: &str,
    pose: WorldPose,
    animated: bool,
    scale: Option<f32>,
    current: impl Fn() -> bool,
) -> Result<(), Fault> {
    if !current() {
        return Err(Fault::cancelled("disguise prop context changed during creation"));
    }
    let keys = Arr::from(vec![
        "model".to_owned(),
        "solid".to_owned(),
        "origin".to_owned(),
        "use_animgraph".to_owned(),
    ]);
    let values = Arr::from(vec![
        Any::from(SPAWN_MODEL),
        Any::from("0"),
        Any::from(pose.origin),
        Any::from(if animated { "1" } else { "0" }),
    ]);
    s2sdk::DispatchSpawn2(prop, &keys, &values);
    if !current() {
        return Err(Fault::cancelled("disguise prop context changed during spawn"));
    }
    // Propdata on weapon models is rejected by the prop spawn path. Install
    // the carried model on the already spawned visual, not on its weapon.
    if model != SPAWN_MODEL {
        s2sdk::SetEntityModel(prop, &Str::from_str(model));
        if s2sdk::GetEntityModel(prop).as_str() != model {
            return Err(prop_fault("disguise model write was rejected"));
        }
    }
    if let Some(scale) = scale {
        s2sdk::SetEntityModelScale(prop, scale);
    }
    s2sdk::TeleportEntity(prop, &pose.origin, &pose.angles, &Vec3::default());
    // A schema write alone leaves the registered physics shape in movement sweeps.
    s2sdk::AcceptEntityInput(
        prop,
        &Str::from_str("DisableCollision"),
        -1,
        -1,
        &plugify::Var::default(),
        s2sdk::FieldType::Auto,
        0,
    );
    Ok(())
}

pub(super) fn remove_prop(prop: i32) -> Result<(), String> {
    if engine_removal_acknowledged(prop) {
        return Ok(());
    }
    s2sdk::RemoveEntity(prop);
    if engine_removal_acknowledged(prop) {
        Ok(())
    } else {
        Err("disguise prop removal was not acknowledged".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_disguise_follows_feet_and_yaw_without_pawn_pitch_or_roll() {
        let old = WorldPose {
            origin: Vec3::from([100.0, 200.0, 10.0]),
            angles: Vec3::from([20.0, 90.0, -15.0]),
        }
        .upright_above(5.0);
        let new = WorldPose {
            origin: Vec3::from([130.0, 200.0, 26.0]),
            angles: Vec3::from([-25.0, 180.0, 0.0]),
        }
        .upright_above(5.0);
        assert_eq!(old.origin, Vec3::from([100.0, 200.0, 15.0]));
        assert_eq!(old.angles, Vec3::from([0.0, 90.0, 0.0]));
        assert_eq!(new.origin, Vec3::from([130.0, 200.0, 31.0]));
        assert_eq!(new.angles, Vec3::from([0.0, 180.0, 0.0]));
    }

    #[test]
    fn disguise_audience_keeps_owner_pawn_and_publishes_visuals_to_all_other_slots() {
        let audience = Audience {
            owner: 1,
            pawn: 101,
            body: 201,
            accessories: vec![202, 203],
        };
        assert_eq!(
            audience.pairs(0..4).collect::<Vec<_>>(),
            [
                TransmitPair::new(0, 101),
                TransmitPair::new(2, 101),
                TransmitPair::new(3, 101),
                TransmitPair::new(1, 201),
                TransmitPair::new(1, 202),
                TransmitPair::new(1, 203),
            ],
        );
    }
}
