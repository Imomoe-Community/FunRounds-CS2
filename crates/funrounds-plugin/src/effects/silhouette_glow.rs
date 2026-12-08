// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::disguise::{SPAWN_MODEL, remove_prop};
use crate::{
    capability::{Probe, imports},
    fault::{Fault, Mechanism},
    game::live_entity_pointer,
    imomoe_native_base as native, parameters, s2sdk,
};
use funrounds_core::{
    PlayerIdentity,
    v2::{SilhouetteGlowAudience, SilhouetteGlowHiddenTargets, SilhouetteGlowSettings, SilhouetteGlowSpectators},
};
use plugify::{Any, Arr, Str, Vec3};
use std::collections::{BTreeMap, HashMap};

const GLOW_TYPE_OUTLINE: i32 = 3;
const GLOW_TEAM_ALL: i32 = -1;
const RENDER_MODE_NONE: &str = "2";

pub(crate) fn probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn2, __s2sdk_RemoveEntity, __s2sdk_AcceptEntityInput,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntityModel, __s2sdk_SetEntityModel, __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale,
        __s2sdk_GetEntityAbsOrigin, __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_GetClientTeam,
        __s2sdk_GetClientPawn, __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2,
        __s2sdk_GetSchemaOffset,
    );
    probe.include(parameters::convar_probe(["mp_teammates_are_enemies"]));
    probe.schema("CEntityInstance", "m_pEntity");
    probe.schema("CEntityIdentity", "m_flags");
    probe.schema("CCSPlayerController", "m_hObserverPawn");
    probe.schema("CBasePlayerPawn", "m_pObserverServices");
    probe.schema("CPlayer_ObserverServices", "m_hObserverTarget");

    let glow_support = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HasEntityGlowSupport).read() };
    let set_glow = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetEntityGlow).read() };
    let transmit_support = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HasEntityViewerTransmitSupport).read() };
    let set_table = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetEntityViewerTransmitTable).read() };
    let retire = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_RetireEntityViewerTransmit).read() };

    probe.require(glow_support.is_some(), "import:HasEntityGlowSupport");
    probe.require(set_glow.is_some(), "import:SetEntityGlow");
    probe.require(transmit_support.is_some(), "import:HasEntityViewerTransmitSupport");
    probe.require(set_table.is_some(), "import:SetEntityViewerTransmitTable");
    probe.require(retire.is_some(), "import:RetireEntityViewerTransmit");
    if let Some(check) = glow_support {
        probe.require(unsafe { check() }, "native:EntityGlowSchema");
    }
    if let Some(check) = transmit_support {
        probe.require(unsafe { check() }, "native:EntityViewerTransmit");
    }
    probe
}

pub(crate) fn spectated_target_pawn(slot: i32) -> Option<i32> {
    let controller = s2sdk::PlayerSlotToEntHandle(slot);
    if !s2sdk::IsValidEntHandle(controller) {
        return None;
    }
    let controller_ptr = live_entity_pointer(controller)?;
    let observer_pawn = s2sdk::GetEntSchemaEnt2(
        controller_ptr,
        &Str::from_str("CCSPlayerController"),
        &Str::from_str("m_hObserverPawn"),
        0,
    );
    let obs_pawn_ptr = if observer_pawn != -1 {
        live_entity_pointer(observer_pawn)?
    } else {
        let pawn = s2sdk::GetClientPawn(slot);
        (pawn != 0).then_some(pawn)?
    };
    let services_ptr = s2sdk::GetEntSchema2(obs_pawn_ptr, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_pObserverServices"), 0);
    if services_ptr == 0 {
        return None;
    }
    let target_pawn = s2sdk::GetEntSchemaEnt2(
        services_ptr as usize,
        &Str::from_str("CPlayer_ObserverServices"),
        &Str::from_str("m_hObserverTarget"),
        0,
    );
    (target_pawn != -1).then_some(target_pawn)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TargetSnapshot {
    pub slot: i32,
    pub identity: PlayerIdentity,
    pub team: i32,
    pub follow_handle: i32,
    pub model: String,
    pub scale: f32,
    pub origin: Vec3,
    pub is_fully_invisible_ghost: bool,
    pub is_devoured: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewerSnapshot {
    pub slot: i32,
    pub alive: bool,
    pub team: i32,
    pub origin: Vec3,
    pub settings: Option<SilhouetteGlowSettings>,
    pub spectated_slot: Option<i32>,
    pub spectated_team: Option<i32>,
    pub spectated_origin: Option<Vec3>,
    pub spectated_settings: Option<SilhouetteGlowSettings>,
}

#[derive(Clone, Debug, PartialEq)]
struct TargetPlan {
    slot: i32,
    identity: PlayerIdentity,
    follow_handle: i32,
    origin: Vec3,
    model: String,
    scale_bits: u32,
    rgba: [u8; 4],
    glow_range: i32,
    glow_range_min: i32,
    viewer_mask: u64,
    force_pvs_mask: u64,
}

fn distance_squared(a: Vec3, b: Vec3) -> Option<f64> {
    let dx = f64::from(a.x) - f64::from(b.x);
    let dy = f64::from(a.y) - f64::from(b.y);
    let dz = f64::from(a.z) - f64::from(b.z);
    let sq = dx * dx + dy * dy + dz * dz;
    sq.is_finite().then_some(sq)
}

fn audience_matches(audience: SilhouetteGlowAudience, viewer_team: i32, target_team: i32, ffa: bool) -> bool {
    match audience {
        SilhouetteGlowAudience::All => true,
        SilhouetteGlowAudience::Enemies => ffa || viewer_team != target_team,
        SilhouetteGlowAudience::Allies => !ffa && viewer_team == target_team,
    }
}

fn effective_viewer_context(viewer: ViewerSnapshot) -> Option<(i32, i32, Vec3, SilhouetteGlowSettings)> {
    if viewer.alive {
        let settings = viewer.settings?;
        Some((viewer.slot, viewer.team, viewer.origin, settings))
    } else {
        let settings = viewer
            .spectated_settings
            .filter(|s| s.spectators == SilhouetteGlowSpectators::FollowTarget)?;
        let spec_slot = viewer.spectated_slot?;
        let spec_team = viewer.spectated_team?;
        let origin = viewer.spectated_origin.unwrap_or(viewer.origin);
        Some((spec_slot, spec_team, origin, settings))
    }
}

fn plan_targets(targets: &[TargetSnapshot], viewers: &[ViewerSnapshot], ffa: bool) -> Vec<TargetPlan> {
    let mut plans = Vec::new();
    for target in targets {
        if target.is_devoured
            || target.follow_handle == -1
            || target.model.is_empty()
            || !matches!(target.team, 2 | 3)
            || !target.scale.is_finite()
            || target.scale <= 0.0
        {
            continue;
        }
        let mut viewer_mask = 0u64;
        let mut force_pvs_mask = 0u64;
        let mut chosen_color: Option<(i32, [u8; 4])> = None;
        let mut glow_range = 0i32;
        let mut glow_range_min: Option<i32> = None;

        for &viewer in viewers {
            if !(0..64).contains(&viewer.slot) {
                continue;
            }
            let Some((exclude_slot, effective_team, effective_origin, settings)) = effective_viewer_context(viewer) else {
                continue;
            };
            if target.slot == exclude_slot {
                continue;
            }
            if target.is_fully_invisible_ghost && settings.hidden_targets == SilhouetteGlowHiddenTargets::RespectVisibility {
                continue;
            }
            if !audience_matches(settings.audience, effective_team, target.team, ffa) {
                continue;
            }
            let Some(dist_sq) = distance_squared(effective_origin, target.origin) else {
                continue;
            };
            let min_sq = f64::from(settings.min_distance_u) * f64::from(settings.min_distance_u);
            let max_sq = f64::from(settings.max_distance_u) * f64::from(settings.max_distance_u);
            if dist_sq < min_sq || dist_sq > max_sq {
                continue;
            }

            let bit = 1u64 << (viewer.slot as u32);
            viewer_mask |= bit;
            force_pvs_mask |= bit;
            let color = settings.color.resolve(target.team);
            if chosen_color.is_none_or(|(best_slot, _)| viewer.slot < best_slot) {
                chosen_color = Some((viewer.slot, color));
            }
            let max_i = (settings.max_distance_u.ceil() as i32).max(0);
            let min_i = (settings.min_distance_u.floor() as i32).max(0);
            glow_range = glow_range.max(max_i);
            glow_range_min = Some(glow_range_min.map_or(min_i, |cur| cur.min(min_i)));
        }

        if let Some((_, rgba)) = chosen_color
            && viewer_mask != 0
        {
            plans.push(TargetPlan {
                slot: target.slot,
                identity: target.identity,
                follow_handle: target.follow_handle,
                origin: target.origin,
                model: target.model.clone(),
                scale_bits: target.scale.to_bits(),
                rgba,
                glow_range,
                glow_range_min: glow_range_min.unwrap_or(0).min(glow_range),
                viewer_mask,
                force_pvs_mask,
            });
        }
    }
    plans
}

struct ActiveGlow {
    identity: PlayerIdentity,
    follow_handle: i32,
    model: String,
    scale_bits: u32,
    rgba: [u8; 4],
    glow_range: i32,
    glow_range_min: i32,
    relay: i32,
    glow: i32,
    viewer_mask: u64,
    force_pvs_mask: u64,
}

impl ActiveGlow {
    fn identity_and_geometry_match(&self, plan: &TargetPlan) -> bool {
        self.identity == plan.identity
            && self.follow_handle == plan.follow_handle
            && self.model == plan.model
            && self.scale_bits == plan.scale_bits
            && live_entity_pointer(self.relay).is_some()
            && live_entity_pointer(self.glow).is_some()
    }

    fn glow_appearance_matches(&self, plan: &TargetPlan) -> bool {
        self.rgba == plan.rgba && self.glow_range == plan.glow_range && self.glow_range_min == plan.glow_range_min
    }
}

#[derive(Default)]
pub(crate) struct SilhouetteGlowRuntime {
    active: BTreeMap<i32, ActiveGlow>,
    last_published: Vec<(i32, u64, u64)>,
    publish_dirty: bool,
}

fn glow_fault(reason: impl Into<String>) -> Fault {
    Fault::mechanism(Mechanism::SilhouetteGlow, reason)
}

fn call_disable_collision(entity: i32) {
    s2sdk::AcceptEntityInput(
        entity,
        &Str::from_str("DisableCollision"),
        -1,
        -1,
        &plugify::Var::default(),
        s2sdk::FieldType::Auto,
        0,
    );
}

fn call_follow_entity(entity: i32, target: i32) {
    let value = plugify::Var::new(&Any::from("!activator"));
    s2sdk::AcceptEntityInput(
        entity,
        &Str::from_str("FollowEntity"),
        target,
        entity,
        &value,
        s2sdk::FieldType::String,
        0,
    );
}

fn apply_entity_glow(entity: i32, enabled: bool, rgba: [u8; 4], range: i32, range_min: i32) -> Result<(), Fault> {
    let Some(set_glow) = (unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetEntityGlow).read() }) else {
        return Err(glow_fault("native SetEntityGlow import is unavailable"));
    };
    let packed = u32::from_le_bytes(rgba);
    if unsafe { set_glow(entity, enabled, packed, GLOW_TYPE_OUTLINE, range, range_min, GLOW_TEAM_ALL) } {
        Ok(())
    } else {
        Err(glow_fault(format!("SetEntityGlow failed for entity={entity}")))
    }
}

fn retire_entity_transmit(entity: i32) -> Result<(), Fault> {
    if entity == -1 {
        return Ok(());
    }
    let Some(retire) = (unsafe { std::ptr::addr_of!(native::__imomoe_native_base_RetireEntityViewerTransmit).read() }) else {
        return Err(glow_fault("native RetireEntityViewerTransmit import is unavailable"));
    };
    if unsafe { retire(entity) } {
        Ok(())
    } else {
        Err(glow_fault(format!("RetireEntityViewerTransmit failed for entity={entity}")))
    }
}

fn configure_prop(prop: i32, model: &str, origin: Vec3, scale: f32, invisible_relay: bool) -> Result<(), Fault> {
    let keys = Arr::from(vec![
        "model".to_owned(),
        "origin".to_owned(),
        "spawnflags".to_owned(),
        if invisible_relay {
            "rendermode".to_owned()
        } else {
            "renderamt".to_owned()
        },
    ]);
    let values = Arr::from(vec![
        Any::from(SPAWN_MODEL),
        Any::from(origin),
        Any::from("256"),
        Any::from(if invisible_relay { RENDER_MODE_NONE } else { "1" }),
    ]);
    s2sdk::DispatchSpawn2(prop, &keys, &values);
    if live_entity_pointer(prop).is_none() {
        return Err(glow_fault(format!(
            "silhouette glow prop did not become active after DispatchSpawn2 (handle={prop})"
        )));
    }
    if model != SPAWN_MODEL {
        s2sdk::SetEntityModel(prop, &Str::from_str(model));
        if s2sdk::GetEntityModel(prop).as_str() != model {
            return Err(glow_fault("silhouette glow prop model write was rejected"));
        }
    }
    call_disable_collision(prop);
    if (scale - 1.0).abs() > 1e-4 {
        s2sdk::SetEntityModelScale(prop, scale);
    }
    Ok(())
}

fn destroy_pair(glow: i32, relay: i32) -> Result<(), Fault> {
    let mut first_error = None;
    for entity in [glow, relay] {
        if let Err(error) = retire_entity_transmit(entity)
            && first_error.is_none()
        {
            first_error = Some(error);
        }
    }
    if live_entity_pointer(glow).is_some() {
        let _ = apply_entity_glow(glow, false, [0; 4], 0, 0);
    }
    // Destroy modelGlow before modelRelay because glow follows relay.
    for entity in [glow, relay] {
        if entity != -1
            && let Err(reason) = remove_prop(entity)
            && first_error.is_none()
        {
            first_error = Some(glow_fault(reason));
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

impl SilhouetteGlowRuntime {
    pub(crate) fn is_clean(&self) -> bool {
        self.active.is_empty() && self.last_published.is_empty() && !self.publish_dirty
    }

    pub(crate) fn sync(&mut self, targets: &[TargetSnapshot], viewers: &[ViewerSnapshot], ffa: bool) -> Result<(), Fault> {
        let plans = plan_targets(targets, viewers, ffa);
        if plans.is_empty() && self.is_clean() {
            return Ok(());
        }

        let planned_by_slot: HashMap<i32, &TargetPlan> = plans.iter().map(|plan| (plan.slot, plan)).collect();
        let stale_slots: Vec<i32> = self
            .active
            .iter()
            .filter_map(|(&slot, current)| {
                let keep = planned_by_slot.get(&slot).is_some_and(|plan| current.identity_and_geometry_match(plan));
                (!keep).then_some(slot)
            })
            .collect();

        for slot in stale_slots {
            if let Some(old) = self.active.remove(&slot) {
                self.publish_dirty = true;
                if let Err(error) = destroy_pair(old.glow, old.relay) {
                    let _ = self.publish_table(&[]);
                    return Err(error);
                }
            }
        }

        for plan in plans {
            if let Some(existing) = self.active.get_mut(&plan.slot) {
                if !existing.glow_appearance_matches(&plan) {
                    apply_entity_glow(existing.glow, true, plan.rgba, plan.glow_range, plan.glow_range_min)?;
                    existing.rgba = plan.rgba;
                    existing.glow_range = plan.glow_range;
                    existing.glow_range_min = plan.glow_range_min;
                }
                if existing.viewer_mask != plan.viewer_mask || existing.force_pvs_mask != plan.force_pvs_mask {
                    existing.viewer_mask = plan.viewer_mask;
                    existing.force_pvs_mask = plan.force_pvs_mask;
                    self.publish_dirty = true;
                }
                continue;
            }

            let created = self.spawn_pair(&plan)?;
            self.active.insert(plan.slot, created);
            self.publish_dirty = true;
        }

        self.publish_table(&[])
    }

    fn spawn_pair(&mut self, plan: &TargetPlan) -> Result<ActiveGlow, Fault> {
        let prop_name = Str::from_str("prop_dynamic");
        let relay = s2sdk::CreateEntityByName(&prop_name);
        if !s2sdk::IsValidEntHandle(relay) {
            return Err(glow_fault(format!("failed to create silhouette glow relay prop (handle={relay})")));
        }
        let glow = s2sdk::CreateEntityByName(&prop_name);
        if !s2sdk::IsValidEntHandle(glow) {
            let _ = destroy_pair(-1, relay);
            return Err(glow_fault(format!("failed to create silhouette glow outline prop (handle={glow})")));
        }

        // Deny both props in CheckTransmit before DispatchSpawn2 so the first snapshot cannot leak.
        if let Err(error) = self.publish_table(&[(relay, 0, 0), (glow, 0, 0)]) {
            let _ = destroy_pair(glow, relay);
            return Err(error);
        }

        let scale = f32::from_bits(plan.scale_bits);
        if let Err(error) =
            configure_prop(relay, &plan.model, plan.origin, scale, true).and_then(|()| configure_prop(glow, &plan.model, plan.origin, scale, false))
        {
            let _ = destroy_pair(glow, relay);
            let _ = self.publish_table(&[]);
            return Err(error);
        }

        call_follow_entity(relay, plan.follow_handle);
        call_follow_entity(glow, relay);

        if let Err(error) = apply_entity_glow(glow, true, plan.rgba, plan.glow_range, plan.glow_range_min) {
            let _ = destroy_pair(glow, relay);
            let _ = self.publish_table(&[]);
            return Err(error);
        }

        Ok(ActiveGlow {
            identity: plan.identity,
            follow_handle: plan.follow_handle,
            model: plan.model.clone(),
            scale_bits: plan.scale_bits,
            rgba: plan.rgba,
            glow_range: plan.glow_range,
            glow_range_min: plan.glow_range_min,
            relay,
            glow,
            viewer_mask: plan.viewer_mask,
            force_pvs_mask: plan.force_pvs_mask,
        })
    }

    fn publish_table(&mut self, extra: &[(i32, u64, u64)]) -> Result<(), Fault> {
        let mut entries: Vec<(i32, u64, u64)> = Vec::with_capacity(self.active.len() * 2 + extra.len());
        for item in self.active.values() {
            entries.push((item.relay, item.viewer_mask, item.force_pvs_mask));
            entries.push((item.glow, item.viewer_mask, item.force_pvs_mask));
        }
        entries.extend_from_slice(extra);
        entries.sort_unstable_by_key(|&(handle, _, _)| handle);

        if !self.publish_dirty && entries == self.last_published {
            return Ok(());
        }

        let Some(set_table) = (unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetEntityViewerTransmitTable).read() }) else {
            self.publish_dirty = true;
            return Err(glow_fault("native SetEntityViewerTransmitTable import is unavailable"));
        };
        let handles = Arr::from(entries.iter().map(|&(handle, _, _)| handle).collect::<Vec<_>>());
        let viewers = Arr::from(entries.iter().map(|&(_, mask, _)| mask).collect::<Vec<_>>());
        let force_pvs = Arr::from(entries.iter().map(|&(_, _, force)| force).collect::<Vec<_>>());
        if unsafe { set_table(&handles, &viewers, &force_pvs) } {
            self.last_published = entries;
            self.publish_dirty = false;
            Ok(())
        } else {
            self.publish_dirty = true;
            Err(glow_fault("native SetEntityViewerTransmitTable publication failed"))
        }
    }

    pub(crate) fn remove_player(&mut self, slot: i32) -> Result<(), Fault> {
        let Some(old) = self.active.remove(&slot) else {
            return Ok(());
        };
        self.publish_dirty = true;
        let destroy = destroy_pair(old.glow, old.relay);
        let publish = self.publish_table(&[]);
        destroy.and(publish)
    }

    pub(crate) fn clear(&mut self) -> Result<(), Fault> {
        if self.is_clean() {
            return Ok(());
        }
        let pairs: Vec<(i32, i32)> = self.active.values().map(|item| (item.glow, item.relay)).collect();
        self.active.clear();
        self.publish_dirty = true;
        let mut first_error = None;
        for (glow, relay) in pairs {
            if let Err(error) = destroy_pair(glow, relay)
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        let publish = self.publish_table(&[]);
        match first_error {
            Some(error) => Err(error),
            None => publish,
        }
    }

    pub(crate) fn discard_map_state(&mut self) {
        let had_entries = !self.active.is_empty() || !self.last_published.is_empty() || self.publish_dirty;
        self.active.clear();
        self.last_published.clear();
        self.publish_dirty = false;
        if had_entries && let Some(set_table) = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetEntityViewerTransmitTable).read() } {
            let empty_i = Arr::new();
            let empty_u = Arr::new();
            let _ = unsafe { set_table(&empty_i, &empty_u, &empty_u) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{PlayerTracker, v2::SilhouetteGlowColor};
    use std::sync::{LazyLock, Mutex};

    fn test_identity(slot: i32, pawn: u32) -> PlayerIdentity {
        let mut tracker = PlayerTracker::default();
        tracker.connect(slot);
        tracker.spawn(slot, 1, pawn).unwrap()
    }

    fn target(slot: i32, team: i32, x: f32) -> TargetSnapshot {
        TargetSnapshot {
            slot,
            identity: test_identity(slot, (0x1000 + slot) as u32),
            team,
            follow_handle: 0x1000 + slot,
            model: "models/characters/custom_player.vmdl".into(),
            scale: 1.0,
            origin: Vec3 { x, y: 0.0, z: 0.0 },
            is_fully_invisible_ghost: false,
            is_devoured: false,
        }
    }

    fn viewer(slot: i32, team: i32, x: f32, settings: SilhouetteGlowSettings) -> ViewerSnapshot {
        ViewerSnapshot {
            slot,
            alive: true,
            team,
            origin: Vec3 { x, y: 0.0, z: 0.0 },
            settings: Some(settings),
            spectated_slot: None,
            spectated_team: None,
            spectated_origin: None,
            spectated_settings: None,
        }
    }

    #[test]
    fn planner_enforces_audience_ffa_distance_and_self_exclusion() {
        let t_target = target(0, 2, 100.0);
        let ct_target = target(1, 3, 200.0);
        let far_t = target(2, 2, 3000.0);

        let enemy_glow = SilhouetteGlowSettings {
            max_distance_u: 1000.0,
            min_distance_u: 50.0,
            ..Default::default()
        };
        let ally_glow = SilhouetteGlowSettings {
            audience: SilhouetteGlowAudience::Allies,
            ..Default::default()
        };
        let viewers = [viewer(0, 2, 0.0, ally_glow), viewer(1, 3, 0.0, enemy_glow), viewer(2, 2, 0.0, enemy_glow)];

        // Normal team rules:
        // - viewer 0 (T, allies): sees target 2 (T), excludes self (target 0)
        // - viewer 1 (CT, enemies [50,1000]): sees target 0 (dist 100), misses far_t (dist 3000), excludes self
        // - viewer 2 (T, enemies [50,1000]): sees target 1 (dist 200)
        let plans = plan_targets(&[t_target.clone(), ct_target.clone(), far_t.clone()], &viewers, false);
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0].slot, 0);
        assert_eq!(plans[0].viewer_mask, 1 << 1);
        assert_eq!(plans[0].rgba, SilhouetteGlowColor::default().resolve(2));
        assert_eq!(plans[1].slot, 1);
        assert_eq!(plans[1].viewer_mask, 1 << 2);
        assert_eq!(plans[2].slot, 2);
        assert_eq!(plans[2].viewer_mask, 1 << 0);

        // Under FFA, Enemies includes same-team players (except self) and Allies matches nobody.
        let ffa_plans = plan_targets(&[t_target, ct_target], &viewers, true);
        assert_eq!(ffa_plans[0].viewer_mask, (1 << 1) | (1 << 2));
        assert_eq!(ffa_plans[1].viewer_mask, 1 << 2);
    }

    #[test]
    fn planner_handles_spectator_modes_ghost_devour_and_disguise_proxy() {
        let mut ghost_target = target(0, 2, 200.0);
        ghost_target.is_fully_invisible_ghost = true;
        let mut devoured_target = target(1, 2, 300.0);
        devoured_target.is_devoured = true;
        let mut disguised_target = target(2, 2, 400.0);
        disguised_target.follow_handle = 0x9002;
        disguised_target.model = SPAWN_MODEL.into();

        let respect = SilhouetteGlowSettings {
            spectators: SilhouetteGlowSpectators::FollowTarget,
            hidden_targets: SilhouetteGlowHiddenTargets::RespectVisibility,
            ..Default::default()
        };
        let reveal = SilhouetteGlowSettings {
            hidden_targets: SilhouetteGlowHiddenTargets::Reveal,
            ..respect
        };

        let dead_follow = ViewerSnapshot {
            slot: 4,
            alive: false,
            team: 1,
            origin: Vec3::default(),
            settings: None,
            spectated_slot: Some(3),
            spectated_team: Some(3),
            spectated_origin: Some(Vec3 { x: 0.0, y: 0.0, z: 0.0 }),
            spectated_settings: Some(respect),
        };
        let dead_off = ViewerSnapshot {
            slot: 5,
            spectated_settings: Some(SilhouetteGlowSettings::default()),
            ..dead_follow
        };
        // Spectating target 2 directly must still exclude target 2's own glow.
        let dead_self_spec = ViewerSnapshot {
            slot: 6,
            alive: false,
            team: 3,
            origin: Vec3::default(),
            settings: None,
            spectated_slot: Some(2),
            spectated_team: Some(3),
            spectated_origin: Some(Vec3 { x: 0.0, y: 0.0, z: 0.0 }),
            spectated_settings: Some(respect),
        };
        let reveal_viewer = viewer(7, 3, 0.0, reveal);

        let plans = plan_targets(
            &[ghost_target, devoured_target, disguised_target],
            &[dead_follow, dead_off, dead_self_spec, reveal_viewer],
            false,
        );
        // target 0 (ghost): hidden from dead_follow (4), visible to reveal_viewer (7)
        // target 1 (devoured): never glowed
        // target 2 (disguised chicken proxy 0x9002): visible to dead_follow (4) and reveal_viewer (7), NOT dead_off (5) or dead_self_spec (6)
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].slot, 0);
        assert_eq!(plans[0].viewer_mask, 1 << 7);
        assert_eq!(plans[1].slot, 2);
        assert_eq!(plans[1].follow_handle, 0x9002);
        assert_eq!(plans[1].viewer_mask, (1 << 4) | (1 << 7));
    }

    static TEST_STATE: LazyLock<Mutex<Option<MockWorld>>> = LazyLock::new(|| Mutex::new(None));

    #[derive(Default)]
    struct MockWorld {
        next_handle: i32,
        live_handles: std::collections::HashSet<i32>,
        spawned_handles: std::collections::HashSet<i32>,
        models: HashMap<i32, String>,
        events: Vec<String>,
        tables: Vec<Vec<(i32, u64, u64)>>,
        fail_set_glow: bool,
    }

    unsafe extern "C" fn mock_create(class: &Str) -> i32 {
        assert_eq!(class.as_str(), "prop_dynamic");
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.next_handle += 1;
        let handle = world.next_handle;
        world.live_handles.insert(handle);
        world.events.push(format!("create:{handle}"));
        handle
    }

    unsafe extern "C" fn mock_valid(handle: i32) -> bool {
        TEST_STATE.lock().unwrap().as_ref().is_some_and(|w| w.live_handles.contains(&handle))
    }

    unsafe extern "C" fn mock_to_ptr(handle: i32) -> usize {
        if unsafe { mock_valid(handle) } { handle as usize * 16 } else { 0 }
    }

    unsafe extern "C" fn mock_to_handle(ptr: usize) -> i32 {
        if ptr == 0 {
            return -1;
        }
        let handle = (ptr / 16) as i32;
        if TEST_STATE.lock().unwrap().as_ref().is_some_and(|w| w.spawned_handles.contains(&handle)) {
            handle
        } else {
            -1
        }
    }

    unsafe extern "C" fn mock_dispatch_spawn2(handle: i32, _keys: &Arr<Str>, _values: &Arr<plugify::Var>) {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.spawned_handles.insert(handle);
        world.models.insert(handle, SPAWN_MODEL.into());
        world.events.push(format!("spawn:{handle}"));
    }

    unsafe extern "C" fn mock_get_model(handle: i32) -> Str {
        let guard = TEST_STATE.lock().unwrap();
        Str::from_str(guard.as_ref().unwrap().models.get(&handle).map_or("", String::as_str))
    }

    unsafe extern "C" fn mock_set_model(handle: i32, model: &Str) {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.models.insert(handle, model.as_str().to_owned());
        world.events.push(format!("set_model:{handle}:{}", model.as_str()));
    }

    unsafe extern "C" fn mock_set_scale(_handle: i32, _scale: f32) {}

    unsafe extern "C" fn mock_accept_input(
        handle: i32,
        input: &Str,
        activator: i32,
        _caller: i32,
        _val: &plugify::Var,
        _ft: s2sdk::FieldType,
        _out: i32,
    ) {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.events.push(format!("input:{handle}:{}:{activator}", input.as_str()));
    }

    unsafe extern "C" fn mock_remove_entity(handle: i32) {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.live_handles.remove(&handle);
        world.spawned_handles.remove(&handle);
        world.events.push(format!("remove:{handle}"));
    }

    unsafe extern "C" fn mock_get_schema(ptr: usize, _class: &Str, field: &Str, _elem: i32) -> i64 {
        if field.as_str() == "m_pEntity" { ptr as i64 } else { 0 }
    }

    unsafe extern "C" fn mock_set_glow(handle: i32, enabled: bool, _rgba: u32, _glow_type: i32, _range: i32, _range_min: i32, _team: i32) -> bool {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        world.events.push(format!("glow:{handle}:{enabled}"));
        !enabled || !world.fail_set_glow
    }

    unsafe extern "C" fn mock_set_table(handles: &Arr<i32>, viewers: &Arr<u64>, force_pvs: &Arr<u64>) -> bool {
        let mut guard = TEST_STATE.lock().unwrap();
        let world = guard.as_mut().unwrap();
        let snapshot: Vec<(i32, u64, u64)> = handles
            .iter()
            .copied()
            .zip(viewers.iter().copied())
            .zip(force_pvs.iter().copied())
            .map(|((h, v), f)| (h, v, f))
            .collect();
        world.tables.push(snapshot.clone());
        world.events.push(format!("table:{}", snapshot.len()));
        true
    }

    unsafe extern "C" fn mock_retire(handle: i32) -> bool {
        let mut guard = TEST_STATE.lock().unwrap();
        guard.as_mut().unwrap().events.push(format!("retire:{handle}"));
        true
    }

    struct ResetMocks;
    impl Drop for ResetMocks {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_CreateEntityByName = None;
                s2sdk::__s2sdk_IsValidEntHandle = None;
                s2sdk::__s2sdk_EntHandleToEntPointer = None;
                s2sdk::__s2sdk_EntPointerToEntHandle = None;
                s2sdk::__s2sdk_DispatchSpawn2 = None;
                s2sdk::__s2sdk_GetEntityModel = None;
                s2sdk::__s2sdk_SetEntityModel = None;
                s2sdk::__s2sdk_SetEntityModelScale = None;
                s2sdk::__s2sdk_AcceptEntityInput = None;
                s2sdk::__s2sdk_RemoveEntity = None;
                s2sdk::__s2sdk_GetEntSchema2 = None;
                native::__imomoe_native_base_SetEntityGlow = None;
                native::__imomoe_native_base_SetEntityViewerTransmitTable = None;
                native::__imomoe_native_base_RetireEntityViewerTransmit = None;
            }
            *TEST_STATE.lock().unwrap() = None;
        }
    }

    #[test]
    fn runtime_spawns_denies_before_spawn_and_destroys_glow_before_relay() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();
        crate::test_support::init_plugify_string_vectors();
        crate::test_support::init_plugify_uint64_vectors();
        crate::test_support::init_plugify_variants();
        *TEST_STATE.lock().unwrap() = Some(MockWorld {
            next_handle: 500,
            ..Default::default()
        });
        unsafe {
            s2sdk::__s2sdk_CreateEntityByName = Some(mock_create);
            s2sdk::__s2sdk_IsValidEntHandle = Some(mock_valid);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(mock_to_ptr);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(mock_to_handle);
            s2sdk::__s2sdk_DispatchSpawn2 = Some(mock_dispatch_spawn2);
            s2sdk::__s2sdk_GetEntityModel = Some(mock_get_model);
            s2sdk::__s2sdk_SetEntityModel = Some(mock_set_model);
            s2sdk::__s2sdk_SetEntityModelScale = Some(mock_set_scale);
            s2sdk::__s2sdk_AcceptEntityInput = Some(mock_accept_input);
            s2sdk::__s2sdk_RemoveEntity = Some(mock_remove_entity);
            s2sdk::__s2sdk_GetEntSchema2 = Some(mock_get_schema);
            native::__imomoe_native_base_SetEntityGlow = Some(mock_set_glow);
            native::__imomoe_native_base_SetEntityViewerTransmitTable = Some(mock_set_table);
            native::__imomoe_native_base_RetireEntityViewerTransmit = Some(mock_retire);
        }
        let _reset = ResetMocks;

        let mut rt = SilhouetteGlowRuntime::default();
        let t0 = target(0, 2, 100.0);
        let v1 = viewer(1, 3, 0.0, SilhouetteGlowSettings::default());
        rt.sync(&[t0], &[v1], false).unwrap();

        {
            let world = TEST_STATE.lock().unwrap();
            let w = world.as_ref().unwrap();
            // First published table must deny relay(501) and glow(502) BEFORE DispatchSpawn2.
            assert_eq!(w.tables[0], vec![(501, 0, 0), (502, 0, 0)]);
            // Second published table opens visibility exclusively to viewer 1.
            assert_eq!(w.tables[1], vec![(501, 1 << 1, 1 << 1), (502, 1 << 1, 1 << 1)]);
            let spawn_501 = w.events.iter().position(|e| e == "spawn:501").unwrap();
            let first_table = w.events.iter().position(|e| e == "table:2").unwrap();
            assert!(first_table < spawn_501);
            assert!(w.events.contains(&format!("input:501:FollowEntity:{}", 0x1000)));
            assert!(w.events.contains(&"input:502:FollowEntity:501".to_owned()));
            assert!(w.events.contains(&"glow:502:true".to_owned()));
        }

        rt.clear().unwrap();
        assert!(rt.is_clean());
        {
            let world = TEST_STATE.lock().unwrap();
            let w = world.as_ref().unwrap();
            let retire_502 = w.events.iter().position(|e| e == "retire:502").unwrap();
            let retire_501 = w.events.iter().position(|e| e == "retire:501").unwrap();
            let remove_502 = w.events.iter().position(|e| e == "remove:502").unwrap();
            let remove_501 = w.events.iter().position(|e| e == "remove:501").unwrap();
            assert!(retire_502 < remove_502);
            assert!(retire_501 < remove_501);
            assert!(remove_502 < remove_501, "glow (502) must be removed strictly before relay (501)");
            assert_eq!(w.tables.last().unwrap(), &Vec::<(i32, u64, u64)>::new());
        }
    }
}
