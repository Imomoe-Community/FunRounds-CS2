// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    Runtime,
    map_geometry::{Bounds, GROUND_MASK},
};
use crate::{
    RUNTIME,
    capability::{Probe, imports},
    effects::{
        equipment::active_knife,
        weapon_rules::{AttackDeadline, PRIMARY, SECONDARY},
    },
    game::{LivePlayer, engine_removal_acknowledged, live_entity_pointer as pointer},
    imomoe_native_base as native, s2sdk, sounds,
};
use funrounds_core::v2::WoodBuildSettings;
use funrounds_core::{BUILD_CELL, BUILD_RISE, BuildPose, PlayerTask, RoundGeneration, WoodPiece};
use plugify::{Any, Arr, Str, Vec3, Vec4};
use std::collections::HashMap;

const FLOOR_RELIEF: f32 = 16.0;
const PRIMARY_BUTTON: u64 = 1;
const SECONDARY_BUTTON: u64 = 1 << 11;
// Source 2 interaction layers PLAYER (18), NPC (19), PHYSICS_PROP (21).
const SOLID_MASK: i32 = GROUND_MASK | (1 << 18) | (1 << 19) | (1 << 21);
const WEAPON: &str = "CBasePlayerWeapon";
const BASE: &str = "CBaseEntity";
const PROP: &str = "CBaseModelEntity";
const HEALTH: &str = "m_iHealth";
const MAX_HEALTH: &str = "m_iMaxHealth";
const DAMAGEABLE: &str = "m_bTakesDamage";
const MODELS: [[&str; 4]; 2] = [
    [
        "models/imoutomoe/wood_build/wall_stage1.vmdl",
        "models/imoutomoe/wood_build/wall_stage2.vmdl",
        "models/imoutomoe/wood_build/wall.vmdl",
        "models/imoutomoe/wood_build/wall_preview.vmdl",
    ],
    [
        "models/imoutomoe/wood_build/ramp_stage1.vmdl",
        "models/imoutomoe/wood_build/ramp_stage2.vmdl",
        "models/imoutomoe/wood_build/ramp.vmdl",
        "models/imoutomoe/wood_build/ramp_preview.vmdl",
    ],
];
const MATERIALS: [&str; 2] = ["materials/imoutomoe/wood_build/wood.vmat", "materials/imoutomoe/wood_build/forming.vmat"];

fn model(kind: WoodPiece, phase: usize) -> &'static str {
    MODELS[usize::from(kind == WoodPiece::Ramp)][phase]
}

fn resources() -> impl Iterator<Item = &'static str> {
    MODELS.iter().flatten().copied().chain(MATERIALS)
}

pub(crate) fn assets_mounted() -> bool {
    let Some(read) = (unsafe { s2sdk::__s2sdk_ReadFileVPK }) else {
        return false;
    };
    let game = Str::from_str("GAME");
    resources().all(|name| !unsafe { read(&Str::from_str(&format!("{name}_c")), &game) }.is_empty())
}

pub(crate) fn precache() -> bool {
    if !assets_mounted() {
        return false;
    }
    for name in resources() {
        s2sdk::Precache(&Str::from_str(name));
    }
    true
}

pub(super) fn probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe; __s2sdk_ReadFileVPK, __s2sdk_Precache, __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn2,
        __s2sdk_GetEntityModel, __s2sdk_SetEntityModel, __s2sdk_RemoveEntity, __s2sdk_AcceptEntityInput,
        __s2sdk_TeleportEntity, __s2sdk_TraceLine, __s2sdk_TraceHull, __s2sdk_GetEntityAbsOrigin, __s2sdk_GetClientEyePosition,
        __s2sdk_GetClientEyeAngles, __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon,
        __s2sdk_HideTransmitEntity, __s2sdk_ShowTransmitEntity, __s2sdk_GetHiddenTransmitEntities, __s2sdk_SetEntSchemaColor,
        __s2sdk_GetMaxClients, __s2sdk_GetEntSchemaVector3D2);
    probe.require(
        unsafe {
            std::ptr::addr_of!(native::__imomoe_native_base_GetLookAtWeaponButtonState)
                .read()
                .is_some()
        },
        "native:knife inspect",
    );
    for (class, fields) in [
        (WEAPON, &[PRIMARY, SECONDARY][..]),
        (BASE, &[HEALTH, MAX_HEALTH, DAMAGEABLE, "m_pCollision"][..]),
        ("CCollisionProperty", &["m_nSolidType", "m_vecMins", "m_vecMaxs"][..]),
        (PROP, &["m_clrRender", "m_nRenderMode"][..]),
    ] {
        for field in fields {
            probe.schema(class, field);
        }
    }
    probe
}

#[derive(Default)]
struct Gate {
    knife: i32,
    primary: AttackDeadline,
    secondary: AttackDeadline,
}

impl Gate {
    fn block(&mut self) -> Result<(), String> {
        let Some(pointer) = pointer(self.knife) else {
            return Err("knife expired".into());
        };
        self.primary.block(pointer, PRIMARY, read(pointer, WEAPON, PRIMARY));
        self.secondary.block(pointer, SECONDARY, read(pointer, WEAPON, SECONDARY));
        Ok(())
    }

    fn restore(&mut self) {
        let ptr = pointer(self.knife);
        self.primary.restore(ptr, PRIMARY);
        self.secondary.restore(ptr, SECONDARY);
    }
}

struct Preview {
    handle: i32,
    pose: BuildPose,
    valid: bool,
    transmit: crate::effects::transmit::TransmitLease,
}

struct Blueprint {
    gate: Gate,
    piece: WoodPiece,
    preview: Option<Preview>,
    secondary: bool,
    closing: bool,
    last_placed: Option<BuildPose>,
}

impl Blueprint {
    fn toggle_piece(&mut self, pawn: i32) {
        self.piece = self.piece.next();
        sounds::tactical(sounds::WOOD_BUILD_TOGGLE, pawn, 0.0);
    }

    fn record_placement(&mut self, pose: BuildPose, handle: i32) {
        self.last_placed = Some(pose);
        sounds::tactical(sounds::WOOD_BUILD_PLACE, handle, 0.0);
    }
}

struct Builder {
    task: PlayerTask,
    used: u16,
    inspect: bool,
    blueprint: Option<Blueprint>,
    failed_prop: Option<i32>,
}

impl Builder {
    fn bind_life(&mut self, task: PlayerTask) -> bool {
        if self.task != task {
            if self.blueprint.is_some() {
                return false; // Wait for the retiring knife/preview to be released.
            }
            if self.task.round != task.round || !self.task.player.same_connection(task.player) {
                self.used = 0;
            }
            self.task = task;
            self.inspect = false;
        }
        true
    }

    fn retry_failed_prop(&mut self, delete: &impl Fn(i32) -> bool) -> Result<(), String> {
        if let Some(handle) = self.failed_prop {
            if !delete(handle) {
                return Err(format!("failed prop handle={handle} still alive"));
            }
            self.failed_prop = None;
        }
        Ok(())
    }

    fn close(&mut self, delete: &impl Fn(i32) -> bool) -> Result<(), String> {
        let failed_prop = self.retry_failed_prop(delete);
        if let Some(blueprint) = self.blueprint.as_mut() {
            blueprint.closing = true;
            blueprint.gate.restore();
            remove_preview(&mut blueprint.preview, delete)?;
            self.blueprint = None;
        }
        failed_prop
    }
}

struct PublicPiece {
    handle: i32,
    pose: BuildPose,
    placed: f32,
    phase: usize,
    stage_health: [u32; 3],
    stage_interval: f32,
    retiring: bool,
}

impl PublicPiece {
    fn advance(&mut self, phase: usize) {
        self.phase = phase;
        if phase == self.stage_health.len() - 1 {
            sounds::tactical(sounds::WOOD_BUILD_COMPLETE, self.handle, 0.0);
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    players: HashMap<i32, Builder>,
    pieces: Vec<PublicPiece>,
    in_flight: bool,
}

impl State {
    pub(super) fn deadlines(&mut self, slot: i32, weapon: i32) -> [Option<&mut AttackDeadline>; 2] {
        let gate = self
            .players
            .get_mut(&slot)
            .and_then(|builder| builder.blueprint.as_mut())
            .map(|blueprint| &mut blueprint.gate);
        match gate.filter(|gate| gate.knife == weapon) {
            Some(gate) => [Some(&mut gate.primary), Some(&mut gate.secondary)],
            None => [None, None],
        }
    }

    pub(super) fn is_clean(&self) -> bool {
        !self.in_flight && self.pieces.is_empty() && self.players.values().all(|b| b.blueprint.is_none() && b.failed_prop.is_none())
    }

    pub(super) fn clear(&mut self) {
        self.clear_with(&remove);
    }

    fn clear_with(&mut self, delete: &impl Fn(i32) -> bool) {
        self.players.retain(|slot, builder| match builder.close(delete) {
            Ok(()) => false,
            Err(err) => {
                crate::logging::player_warning(
                    "wood_build.cleanup",
                    builder.task.player,
                    &err,
                    &format!("wood_build cleanup slot={slot}: {err}"),
                );
                true
            }
        });
        self.pieces.retain_mut(|piece| {
            piece.retiring = true;
            !delete(piece.handle)
        });
    }

    fn update(&mut self, now: f32, live: &[(PlayerTask, LivePlayer, WoodBuildSettings)], diagnostics: bool, delete: &impl Fn(i32) -> bool) {
        self.pieces.retain_mut(|p| update_piece(p, now, delete));
        for (slot, builder) in &mut self.players {
            if !live.iter().any(|(task, ..)| *task == builder.task)
                && let Err(err) = builder.close(delete)
            {
                crate::logging::player_warning(
                    "wood_build.retire",
                    builder.task.player,
                    &err,
                    &format!("wood_build retire slot={slot}: {err}"),
                );
            }
        }
        let mut occupants: Option<Vec<Bounds>> = None;
        for &(task, player, settings) in live {
            let slot = player.slot;
            let builder = self.players.entry(slot).or_insert(Builder {
                task,
                used: 0,
                inspect: false,
                blueprint: None,
                failed_prop: None,
            });
            if !builder.bind_life(task) {
                continue;
            }
            let value = native::GetLookAtWeaponButtonState(player.pawn_handle);
            let toggle = value == 1 && !builder.inspect;
            if value == 0 || value == 1 {
                builder.inspect = value == 1;
            }
            let knife = active_knife(player);
            if diagnostics && toggle {
                crate::logging::emit!(
                    Debug,
                    "building",
                    "wood_build=inspect slot={slot} active={} knife={knife:?}",
                    s2sdk::GetClientActiveWeapon(slot)
                );
            }
            let buttons = s2sdk::GetClientButtons(slot, 0);
            if let Some(blueprint) = &builder.blueprint
                && (blueprint.closing || toggle || knife != Some(blueprint.gate.knife))
            {
                if let Err(err) = builder.close(delete) {
                    crate::logging::player_warning("wood_build.close", task.player, &err, &format!("wood_build close slot={slot}: {err}"));
                }
                continue;
            }
            if toggle && let Some(knife) = knife {
                builder.blueprint = Some(Blueprint {
                    gate: Gate { knife, ..Gate::default() },
                    piece: WoodPiece::Wall,
                    preview: None,
                    secondary: buttons & SECONDARY_BUTTON != 0,
                    closing: false,
                    last_placed: None,
                });
            }
            let can_spawn = builder.retry_failed_prop(delete).is_ok();
            let Some(blueprint) = builder.blueprint.as_mut() else { continue };
            if let Err(err) = blueprint.gate.block() {
                crate::logging::player_warning(
                    "wood_build.gate",
                    task.player,
                    &err,
                    &format!("wood_build gate slot={slot} knife={knife:?}: {err}"),
                );
                let _ = builder.close(delete);
                continue;
            }

            let primary = buttons & PRIMARY_BUTTON != 0;
            if !primary {
                blueprint.last_placed = None;
            }
            let secondary = buttons & SECONDARY_BUTTON != 0;
            if secondary && !blueprint.secondary {
                blueprint.toggle_piece(player.pawn_handle);
            }
            blueprint.secondary = secondary;
            if !can_spawn {
                // Do not create another prop for this builder while the failed one is still owned.
                continue;
            }

            let (pose, site) = locate(player, blueprint.piece, &self.pieces, settings.reach);
            let valid = builder.used < settings.placements_per_round.get()
                && !self.pieces.iter().any(|p| !p.retiring && p.pose.same_piece(pose))
                && site.allows(|| {
                    occupants_clear(
                        pose,
                        occupants.get_or_insert_with(|| {
                            (0..s2sdk::GetMaxClients())
                                .filter_map(LivePlayer::resolve)
                                .filter_map(pawn_bounds)
                                .collect()
                        }),
                    )
                });
            if let Err(err) = update_preview(&mut blueprint.preview, pose, valid, slot, &mut builder.failed_prop, delete) {
                crate::logging::player_warning("wood_build.preview", task.player, &err, &format!("wood_build preview slot={slot}: {err}"));
                continue;
            }
            if !valid || !primary || toggle || blueprint.last_placed.is_some_and(|previous| previous.same_piece(pose)) {
                continue;
            }

            match spawn(pose, false, settings.stage_health[0], &mut builder.failed_prop, delete) {
                Ok(handle) => {
                    let committed = placement_current(task, player, blueprint.gate.knife);
                    if !committed && delete(handle) {
                        continue;
                    }
                    self.pieces.push(PublicPiece {
                        handle,
                        pose,
                        placed: now,
                        phase: 0,
                        stage_health: settings.stage_health,
                        stage_interval: settings.stage_interval_seconds,
                        retiring: !committed,
                    });
                    if !committed {
                        continue;
                    }
                    builder.used += 1;
                    blueprint.record_placement(pose, handle);
                    if diagnostics {
                        crate::logging::emit!(
                            Debug,
                            "building",
                            "wood_build=placed slot={slot} handle={handle} pose={pose:?} site={site:?} remaining={}",
                            settings.placements_per_round.get() - builder.used
                        );
                    }
                }
                Err(err) => crate::logging::player_warning(
                    "wood_build.placement",
                    task.player,
                    &err,
                    &format!("wood_build placement slot={slot} pose={pose:?}: {err}"),
                ),
            }
        }
        self.players.retain(|slot, b| {
            b.blueprint.is_some() || b.failed_prop.is_some() || live.iter().any(|(task, ..)| task.player.slot == *slot) || b.used > 0
        }); // Keep the same connection's round quota across its deaths.
    }
}

impl Runtime {
    pub(super) fn wood_active(&self) -> bool {
        self.classic_round()
            && super::active_combat_phase(self.controller.phase())
            && self.faults.capabilities().wood_build
            && self.demands("wood_build")
    }

    fn wood_settings(&self, player: LivePlayer) -> Option<WoodBuildSettings> {
        self.player_state(player)?.mechanisms.wood_build
    }
}

pub(crate) fn execute(round: RoundGeneration, now: f32) {
    let (mut state, live, diagnostics, map) = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(runtime) = guard.as_mut() else { return };
        if !runtime.wood_active() || runtime.controller.generation() != round || runtime.wood_build.in_flight {
            return;
        }
        let live = runtime
            .effects
            .keys()
            .filter_map(|&slot| {
                let player = LivePlayer::resolve(slot)?;
                let task = runtime.combat_task(player)?;
                runtime
                    .combat_life_current(task, player)
                    .then_some((task, player, runtime.wood_settings(player)?))
            })
            .collect::<Vec<_>>();
        let state = std::mem::take(&mut runtime.wood_build);
        runtime.wood_build.in_flight = true;
        (state, live, runtime.diagnostics(), runtime.controller.round_key(0))
    };
    let on_map = || {
        RUNTIME
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|runtime| runtime.controller.round_key(0) == map)
    };
    let delete = |handle| !on_map() || remove(handle);
    state.update(now, &live, diagnostics, &delete);
    {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(runtime) = guard.as_mut().filter(|r| r.controller.round_key(0) == map) else {
            return;
        };
        if runtime.controller.generation() == round && runtime.wood_active() {
            runtime.wood_build = state;
            return;
        }
    }
    state.clear_with(&delete);
    if let Some(runtime) = RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
        .filter(|r| r.controller.round_key(0) == map)
    {
        // The old round can still own rejected removals and closing preview leases on this map.
        runtime.wood_build = state;
    }
}

fn placement_current(task: PlayerTask, player: LivePlayer, knife: i32) -> bool {
    crate::callbacks_active()
        && RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|runtime| {
            runtime.wood_settings(player).is_some() && runtime.combat_life_current(task, player) && active_knife(player) == Some(knife)
        })
}

fn read(ptr: usize, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(ptr, &Str::from_str(class), &Str::from_str(field), 0)
}

fn write(ptr: usize, class: &str, field: &str, value: i64) {
    s2sdk::SetEntSchema2(ptr, &Str::from_str(class), &Str::from_str(field), value, true, 0);
}

fn pose_entity(handle: i32, pose: BuildPose) {
    s2sdk::TeleportEntity(handle, &pose.base.into(), &[0.0, pose.yaw(), 0.0].into(), &Vec3::default());
}

fn spawn(pose: BuildPose, preview: bool, initial_health: u32, failed_prop: &mut Option<i32>, delete: &impl Fn(i32) -> bool) -> Result<i32, String> {
    // Both use the same authored geometry; only the public piece needs the
    // engine path that receives and settles damage from native bullets.
    let classname = if preview { "prop_dynamic" } else { "prop_physics_override" };
    allocate_prop(classname, failed_prop, delete, |handle| {
        initialize_prop(handle, pose, preview, i64::from(initial_health))
    })
}

fn allocate_prop(
    classname: &str,
    failed_prop: &mut Option<i32>,
    delete: &impl Fn(i32) -> bool,
    initialize: impl FnOnce(i32) -> Result<(), String>,
) -> Result<i32, String> {
    let handle = s2sdk::CreateEntityByName(&Str::from_str(classname));
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("{classname} allocation failed"));
    }
    let result = initialize(handle);
    if result.is_err() && !delete(handle) {
        *failed_prop = Some(handle);
    }
    result.map(|()| handle)
}

fn initialize_prop(handle: i32, pose: BuildPose, preview: bool, initial_health: i64) -> Result<(), String> {
    let phase = if preview { 3 } else { 0 };
    let name = model(pose.piece, phase);
    let keys = ["model", "solid", "origin", "angles", "health", "disableshadows", "spawnflags"];
    let kv = Arr::from(keys.map(str::to_owned).to_vec());
    let values = Arr::from(vec![
        Any::from(name),
        Any::from(if preview { 0i32 } else { 6i32 }),
        Any::from(Vec3::from(pose.base)),
        Any::from(Vec3::from([0.0, pose.yaw(), 0.0])),
        Any::from(if preview { 0 } else { initial_health as i32 }),
        Any::from(if preview { "1" } else { "0" }),
        // BasePropPhysics: start with motion disabled; never wake on player bump.
        Any::from(if preview { 256i32 } else { 8 | 1024 }),
    ]);
    s2sdk::DispatchSpawn2(handle, &kv, &values);
    let Some(ptr) = pointer(handle) else {
        return Err("spawn did not register the prop".into());
    };
    if s2sdk::GetEntityModel(handle).as_str() != name {
        return Err(format!("model not available: {name}"));
    }
    pose_entity(handle, pose);
    if preview {
        entity_input(handle, "DisableCollision");
        write(ptr, PROP, "m_nRenderMode", 4);
    } else {
        entity_input(handle, "DisableMotion");
        write(ptr, BASE, MAX_HEALTH, initial_health);
        write(ptr, BASE, HEALTH, initial_health);
        write(ptr, BASE, DAMAGEABLE, 1);
        let coll = read(ptr, BASE, "m_pCollision") as usize;
        if coll == 0
            || read(coll, "CCollisionProperty", "m_nSolidType") != 6
            || read(ptr, BASE, HEALTH) != initial_health
            || read(ptr, BASE, DAMAGEABLE) != 1
        {
            return Err(format!("solid damageable wood prop not initialized: {name}"));
        }
    }
    Ok(())
}

fn entity_input(handle: i32, input: &str) {
    s2sdk::AcceptEntityInput(handle, &Str::from_str(input), -1, -1, &plugify::Var::default(), s2sdk::FieldType::Auto, 0);
}

fn update_preview(
    current: &mut Option<Preview>,
    pose: BuildPose,
    valid: bool,
    owner: i32,
    failed_prop: &mut Option<i32>,
    delete: &impl Fn(i32) -> bool,
) -> Result<(), String> {
    if current
        .as_ref()
        .is_some_and(|p| p.pose.piece != pose.piece || !s2sdk::IsValidEntHandle(p.handle))
    {
        remove_preview(current, delete)?;
    }
    if let Some(preview) = current.as_mut() {
        if preview.pose != pose {
            pose_entity(preview.handle, pose);
            preview.pose = pose;
        }
        if preview.valid != valid {
            color(preview.handle, valid);
            preview.valid = valid;
        }
    } else {
        let handle = spawn(pose, true, 0, failed_prop, delete)?;
        *current = Some(Preview {
            handle,
            pose,
            valid,
            transmit: Default::default(),
        });
        current.as_mut().expect("preview inserted").transmit.sync(
            (0..s2sdk::GetMaxClients())
                .filter(|&slot| slot != owner)
                .map(|slot| crate::effects::transmit::TransmitPair::new(slot, handle)),
        )?;
        color(handle, valid);
    }
    Ok(())
}

fn color(handle: i32, valid: bool) {
    let rgba = if valid {
        [62.0, 221.0, 221.0, 140.0]
    } else {
        [244.0, 86.0, 65.0, 150.0]
    };
    s2sdk::SetEntSchemaColor(handle, &Str::from_str(PROP), &Str::from_str("m_clrRender"), &Vec4::from(rgba), true, 0);
}

fn remove_preview(preview: &mut Option<Preview>, delete: &impl Fn(i32) -> bool) -> Result<(), String> {
    if let Some(view) = preview.as_mut() {
        view.transmit.clear()?;
        if !delete(view.handle) {
            return Err(format!("preview handle={} still alive", view.handle));
        }
        *preview = None;
    }
    Ok(())
}

fn remove(handle: i32) -> bool {
    if !engine_removal_acknowledged(handle) {
        s2sdk::RemoveEntity(handle);
    }
    engine_removal_acknowledged(handle)
}

fn update_piece(piece: &mut PublicPiece, now: f32, delete: &impl Fn(i32) -> bool) -> bool {
    if piece.retiring {
        return !delete(piece.handle);
    }
    let Some(ptr) = pointer(piece.handle) else { return false };
    let hp = read(ptr, BASE, HEALTH);
    if hp <= 0 {
        return !delete(piece.handle);
    }
    let next = (((now - piece.placed) / piece.stage_interval) as usize).min(2);
    if next > piece.phase {
        let name = model(piece.pose.piece, next);
        s2sdk::SetEntityModel(piece.handle, &Str::from_str(name));
        if s2sdk::GetEntityModel(piece.handle).as_str() == name {
            entity_input(piece.handle, "DisableMotion");
            write(ptr, BASE, MAX_HEALTH, i64::from(piece.stage_health[next]));
            write(
                ptr,
                BASE,
                HEALTH,
                hp + i64::from(piece.stage_health[next]) - i64::from(piece.stage_health[piece.phase]),
            );
            piece.advance(next);
        }
    }
    true
}

#[derive(Clone, Copy)]
struct Hit {
    at: Vec3,
    entity: i32,
    fraction: f64,
}

fn line(start: Vec3, end: Vec3, mask: i32, ignore: i32) -> Option<Hit> {
    let (mut at, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    let _ = s2sdk::TraceLine(&start, &end, mask, ignore, &mut at, &mut fraction, &mut hit, &mut entity, &mut solid);
    (hit && !solid && (0.0..=1.0).contains(&fraction)).then_some(Hit { at, entity, fraction })
}

#[derive(Clone, Copy, Debug)]
enum Site {
    Attached,
    Grounded,
    Unsupported,
}

impl Site {
    fn allows(self, clearance: impl FnOnce() -> bool) -> bool {
        match self {
            Self::Attached => true,
            Self::Grounded => clearance(),
            Self::Unsupported => false,
        }
    }
}

fn locate(player: LivePlayer, kind: WoodPiece, existing: &[PublicPiece], reach: f32) -> (BuildPose, Site) {
    let eye = s2sdk::GetClientEyePosition(player.slot);
    let aim = s2sdk::GetClientEyeAngles(player.slot);
    let (sp, cp) = aim.x.to_radians().sin_cos();
    let (sy, cy) = aim.y.to_radians().sin_cos();
    let point = Vec3 {
        x: eye.x + reach * cp * cy,
        y: eye.y + reach * cp * sy,
        z: eye.z - reach * sp,
    };
    let sight = line(eye, point, GROUND_MASK, player.pawn_handle);
    let rim = existing
        .iter()
        .filter(|piece| !piece.retiring)
        .flat_map(|piece| [false, true].map(|high| (piece, high)))
        .filter_map(|(support, high)| {
            let pose = support.pose.on_rim(kind, high, aim.y)?;
            let (t, miss) = pose.aim_near_edge(eye.into(), point.into())?;
            // A ray can hit the support's front before reaching its edge plane.
            // A different solid in front of that plane still occludes the edge.
            sight
                .is_none_or(|hit| hit.entity == support.handle || f64::from(t) <= hit.fraction)
                .then_some((pose, t, miss, high))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.total_cmp(&b.1)));
    if let Some((pose, _, _, true)) = rim {
        return (pose, Site::Attached);
    }

    // Near-horizontal aim in open space need not hit anything. Use the same
    // forward target, with the builder's feet as the floor probe's reference.
    let target = sight.map_or_else(
        || [point.x, point.y, s2sdk::GetEntityAbsOrigin(player.pawn_handle).z],
        |hit| hit.at.into(),
    );
    let pose = BuildPose::snap(kind, target, aim.y);
    let side = existing
        .iter()
        .filter(|p| !p.retiring)
        .filter_map(|p| {
            let candidate = p.pose.on_side(kind, target, aim.y)?;
            // The aimed footprint must share an actual side or endpoint, and
            // the aim height selects which level of that seam to use.
            let delta = (candidate.base[2] - target[2]).abs();
            let distance = (candidate.base[0] - target[0]).hypot(candidate.base[1] - target[1]);
            (delta <= BUILD_RISE / 2.0).then_some((candidate, delta, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
    if let Some((attached, _, _)) = side {
        return (attached, Site::Attached);
    }
    if let Some((pose, _, _, _)) = rim {
        return (pose, Site::Attached);
    }
    let (grid, valid) = ground_candidate(pose, player);
    if valid {
        return (grid, Site::Grounded);
    }
    let near = pose.near_contact(target);
    if near != pose {
        let (contact, valid) = ground_candidate(near, player);
        if valid {
            return (contact, Site::Grounded);
        }
    }
    (grid, Site::Unsupported)
}

fn ground_candidate(mut pose: BuildPose, player: LivePlayer) -> (BuildPose, bool) {
    let trace = |along: f32, across: f32, rise: f32, above: f32, below: f32| {
        line(
            pose.world(along, across, rise + above).into(),
            pose.world(along, across, rise - below).into(),
            GROUND_MASK,
            player.pawn_handle,
        )
        .map(|hit| hit.at.z - rise)
    };
    let surface = if let Some(center) = trace(0.0, 0.0, 0.0, 18.0, 64.0) {
        // Preserve the ordinary flat-ground seat. The sweep may raise the piece
        // onto a small rise, but contact at the perimeter cannot reject it.
        Some(floor_contact(pose, center, player.controller_handle))
    } else {
        let toe = [(0.0, 0.0), (0.0, -56.0), (0.0, 56.0), (0.0, -32.0), (0.0, 32.0)];
        let ramp = [(72.0, 0.0), (72.0, -56.0), (72.0, 56.0)];
        toe.into_iter()
            .chain(ramp.into_iter().filter(|_| pose.piece == WoodPiece::Ramp))
            .filter_map(|(along, across)| trace(along, across, BUILD_RISE * along / BUILD_CELL, 32.0, 72.0))
            .min_by(|a, b| (a - pose.base[2]).abs().total_cmp(&(b - pose.base[2]).abs()))
    };
    let Some(height) = surface else { return (pose, false) };
    pose.base[2] = height;
    (pose, exposes_body(pose, player.controller_handle))
}

fn floor_contact(pose: BuildPose, center: f32, controller: i32) -> f32 {
    let [x, y, _] = pose.base;
    let [dx, dy] = edge_half_widths(pose);
    // The centre trace establishes support. Seat the whole bottom edge on
    // small rises across that same floor, without raising attached pieces.
    let (at, _, hit, solid) = sweep(
        [x, y, center + FLOOR_RELIEF],
        [x, y, center - 0.5],
        [-dx, -dy, -0.24],
        [dx, dy, 0.24],
        GROUND_MASK,
        controller,
    );
    if hit && !solid { center.max(at.z) } else { center }
}

fn edge_half_widths(pose: BuildPose) -> [f32; 2] {
    let along = if pose.piece == WoodPiece::Wall { 5.5 } else { 0.45 };
    let across = BUILD_CELL / 2.0 - 0.75;
    if pose.yaw() == 0.0 || pose.yaw() == 180.0 {
        [along, across]
    } else {
        [across, along]
    }
}

fn occupants_clear(pose: BuildPose, occupants: &[Bounds]) -> bool {
    let (start, end, below) = match pose.piece {
        WoodPiece::Wall => (pose.world(0.0, 0.0, 0.75), pose.world(0.0, 0.0, BUILD_RISE - 0.75), 0.24),
        WoodPiece::Ramp => (
            pose.world(9.5, 0.0, BUILD_RISE * 9.5 / BUILD_CELL),
            pose.world(BUILD_CELL - 1.0, 0.0, BUILD_RISE * (BUILD_CELL - 1.0) / BUILD_CELL),
            5.5,
        ),
    };
    let [x, y] = edge_half_widths(pose);
    let (min, max) = ([-x, -y, -below], [x, y, 0.24]);
    // The VScript hull trace skips player pawns even with their layer in the
    // mask. Check the same swept shape against live movement bounds directly.
    !occupants.iter().any(|body| overlaps_sweep(start, end, min, max, body))
}

fn exposes_body(pose: BuildPose, controller: i32) -> bool {
    // Two usable strips out of three must be exposed. A contact at the foot,
    // outside edge or in just one strip doesn't bury the usable wall or slope.
    let (start, end, low, high, thick, below) = match pose.piece {
        WoodPiece::Wall => (0.0, 0.0, 32.0, 110.0, 3.0, 0.24),
        WoodPiece::Ramp => (40.0, 136.0, 30.0, 102.0, 0.45, 5.5),
    };
    let [dx, dy] = if pose.yaw() == 0.0 || pose.yaw() == 180.0 {
        [thick, 12.0]
    } else {
        [12.0, thick]
    };
    let mut clear = 0;
    for across in [0.0, -40.0, 40.0] {
        let (_, fraction, hit, solid) = sweep(
            pose.world(start, across, low),
            pose.world(end, across, high),
            [-dx, -dy, -below],
            [dx, dy, 0.24],
            SOLID_MASK,
            controller,
        );
        if !solid && !hit && fraction == 1.0 {
            clear += 1;
            if clear == 2 {
                return true;
            }
        }
    }
    false
}

fn pawn_bounds(player: LivePlayer) -> Option<Bounds> {
    let collision = read(pointer(player.pawn_handle)?, BASE, "m_pCollision") as usize;
    if collision == 0 {
        return None;
    }
    let origin: [f32; 3] = s2sdk::GetEntityAbsOrigin(player.pawn_handle).into();
    let class = Str::from_str("CCollisionProperty");
    let point = |field: &str| {
        let offset: [f32; 3] = s2sdk::GetEntSchemaVector3D2(collision, &class, &Str::from_str(field), 0).into();
        std::array::from_fn(|axis| origin[axis] + offset[axis])
    };
    let min = point("m_vecMins");
    let max = point("m_vecMaxs");
    (0..3).all(|axis| min[axis] < max[axis]).then_some(Bounds { min, max })
}

fn overlaps_sweep(start: [f32; 3], end: [f32; 3], min: [f32; 3], max: [f32; 3], body: &Bounds) -> bool {
    // Expand the body's box by the swept box, then clip the segment to it.
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..3 {
        let lo = body.min[axis] - max[axis];
        let hi = body.max[axis] - min[axis];
        let s = start[axis];
        let direction = end[axis] - s;
        if direction == 0.0 {
            if s <= lo || s >= hi {
                return false;
            }
        } else {
            let a = (lo - s) / direction;
            let b = (hi - s) / direction;
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
            if enter >= leave {
                return false;
            }
        }
    }
    true
}

fn sweep(start: [f32; 3], end: [f32; 3], min: [f32; 3], max: [f32; 3], mask: i32, ignore: i32) -> (Vec3, f64, bool, bool) {
    let (mut at, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    let _ = s2sdk::TraceHull(
        &start.into(),
        &end.into(),
        &min.into(),
        &max.into(),
        mask,
        ignore,
        &mut at,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    (at, fraction, hit, solid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wood_quota_survives_respawn_and_phase_cleanup_removes_placed_entities() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        static ALIVE: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn valid(handle: i32) -> bool {
            handle == 200 && ALIVE.load(Relaxed)
        }
        unsafe extern "C" fn remove(handle: i32) {
            assert_eq!(handle, 200);
            ALIVE.store(false, Relaxed);
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let previous = unsafe {
            (
                std::ptr::replace(&raw mut s2sdk::__s2sdk_IsValidEntHandle, Some(valid)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_GetSchemaOffset, None),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_RemoveEntity, Some(remove)),
            )
        };
        let rounds = funrounds_core::v2::RoundController::new(None, Default::default()).unwrap();
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(2);
        let task = PlayerTask {
            round: rounds.generation(),
            player: players.spawn(2, 1, 100).unwrap(),
        };
        let mut builder = Builder {
            task,
            used: 2,
            inspect: true,
            blueprint: None,
            failed_prop: None,
        };
        players.death(2);
        let respawn = PlayerTask {
            player: players.spawn(2, 2, 101).unwrap(),
            ..task
        };
        let rebound = builder.bind_life(respawn);
        let used = builder.used;
        let mut state = State {
            players: HashMap::from([(2, builder)]),
            pieces: vec![PublicPiece {
                handle: 200,
                pose: BuildPose::snap(WoodPiece::Wall, [0.0; 3], 0.0),
                placed: 10.0,
                phase: 0,
                stage_health: [42, 90, 150],
                stage_interval: 0.40,
                retiring: false,
            }],
            ..State::default()
        };
        ALIVE.store(true, Relaxed);
        state.clear();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = previous.0;
            s2sdk::__s2sdk_GetSchemaOffset = previous.1;
            s2sdk::__s2sdk_RemoveEntity = previous.2;
        }
        assert!(rebound && used == 2);
        assert!(!ALIVE.load(Relaxed) && state.is_clean() && state.players.is_empty());
    }

    #[test]
    fn wood_reconciles_refused_removals_only_on_the_original_map() {
        use funrounds_core::Capabilities;
        use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::Relaxed};
        const PIECE: i32 = 0x1234_0567;
        const OTHER_PIECE: i32 = 0x1234_0568;
        static ADVANCE: AtomicI32 = AtomicI32::new(0);
        static REQUESTS: AtomicUsize = AtomicUsize::new(0);
        static ACCEPT: AtomicBool = AtomicBool::new(false);
        static ACK: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn exists(handle: i32) -> bool {
            matches!(handle, PIECE | OTHER_PIECE)
        }
        unsafe extern "C" fn pointer(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn offset(_: &Str, _: &Str) -> i32 {
            0
        }
        unsafe extern "C" fn schema(_: usize, class: &Str, _: &Str, _: i32) -> i64 {
            match class.as_str() {
                "CEntityInstance" => 10,
                "CEntityIdentity" if ACK.load(Relaxed) => 1 << 9,
                _ => 0,
            }
        }
        unsafe extern "C" fn remove_entity(_: i32) {
            REQUESTS.fetch_add(1, Relaxed);
            if let Some(runtime) = RUNTIME.lock().unwrap().as_mut() {
                match ADVANCE.swap(0, Relaxed) {
                    1 => {
                        assert!(
                            !runtime.wood_build.is_clean(),
                            "in-flight ownership must remain visible to reentrant cleanup"
                        );
                        runtime.controller.clear_active_round();
                    }
                    2 => {
                        runtime.controller.reset();
                        runtime.wood_build = State::default();
                    }
                    _ => (),
                }
            }
            ACK.store(ACCEPT.load(Relaxed), Relaxed);
        }
        unsafe extern "C" fn create(_: &Str) -> i32 {
            PIECE
        }
        let _callback = crate::CALLBACK_TEST.lock().unwrap();
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let prior = unsafe {
            (
                std::ptr::replace(&raw mut s2sdk::__s2sdk_IsValidEntHandle, Some(exists)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_EntHandleToEntPointer, Some(pointer)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_GetSchemaOffset, Some(offset)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_GetEntSchema2, Some(schema)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_RemoveEntity, Some(remove_entity)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_CreateEntityByName, Some(create)),
            )
        };
        for (advance, expected) in [(0, 1), (1, 2), (2, 1)] {
            REQUESTS.store(0, Relaxed);
            ADVANCE.store(advance, Relaxed);
            ACCEPT.store(false, Relaxed);
            ACK.store(false, Relaxed);
            let mut runtime = crate::runtime::tests::running_chicken_runtime_with_capabilities(
                r#"{"modes":[{"id":"wood","enabled":true,"name":"Wood","description":"Fixture","abilities":{"wood_build":{"placements_per_round":5}}}]}"#,
                "wood",
                Capabilities {
                    wood_build: true,
                    armor: true,
                    helmet: true,
                    health: true,
                    speed: true,
                    gravity: true,
                    bomb_tracking: true,
                    ..Default::default()
                },
            );
            runtime.effects.clear();
            let round = runtime.controller.generation();
            runtime.wood_build.pieces.push(PublicPiece {
                handle: PIECE,
                pose: BuildPose::snap(WoodPiece::Wall, [0.0; 3], 0.0),
                placed: 0.0,
                phase: 0,
                stage_health: [42, 90, 150],
                stage_interval: 0.40,
                retiring: true,
            });
            if advance == 2 {
                runtime.wood_build.pieces.push(PublicPiece {
                    handle: OTHER_PIECE,
                    pose: BuildPose::snap(WoodPiece::Wall, [0.0; 3], 0.0),
                    placed: 0.0,
                    phase: 0,
                    stage_health: [42, 90, 150],
                    stage_interval: 0.40,
                    retiring: true,
                });
            }
            *RUNTIME.lock().unwrap() = Some(runtime);
            execute(round, 1.0);
            let mut runtime = RUNTIME.lock().unwrap().take().unwrap();
            assert_eq!(REQUESTS.load(Relaxed), expected);
            assert_eq!(runtime.wood_build.is_clean(), advance == 2);
            if advance != 2 {
                assert_eq!(runtime.wood_build.pieces[0].handle, PIECE);
                ACCEPT.store(true, Relaxed);
                runtime.wood_build.clear();
                assert!(runtime.wood_build.is_clean(), "accepted deletion needs no next frame");
            }
        }
        let mut state = State::default();
        let rounds = funrounds_core::v2::RoundController::new(None, Default::default()).unwrap();
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(2);
        let task = PlayerTask {
            round: rounds.generation(),
            player: players.spawn(2, 1, 200).unwrap(),
        };
        ACCEPT.store(false, Relaxed);
        ACK.store(false, Relaxed);
        for classname in ["prop_dynamic", "prop_physics_override"] {
            let mut builder = Builder {
                task,
                used: 0,
                inspect: false,
                blueprint: None,
                failed_prop: None,
            };
            assert!(allocate_prop(classname, &mut builder.failed_prop, &remove, |_| Err("initialization failed".into())).is_err());
            assert_eq!(builder.failed_prop, Some(PIECE));
            state.players.insert(2, builder);
            assert!(!state.is_clean());
            ACCEPT.store(true, Relaxed);
            state.clear();
            assert!(state.is_clean());
            ACCEPT.store(false, Relaxed);
            ACK.store(false, Relaxed);
        }
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = prior.0;
            s2sdk::__s2sdk_EntHandleToEntPointer = prior.1;
            s2sdk::__s2sdk_GetSchemaOffset = prior.2;
            s2sdk::__s2sdk_GetEntSchema2 = prior.3;
            s2sdk::__s2sdk_RemoveEntity = prior.4;
            s2sdk::__s2sdk_CreateEntityByName = prior.5;
        }
    }

    fn check_vpk_assets(read: s2sdk::_ReadFileVPK, expected_mounted: bool) {
        static PRECACHED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn record_precache(resource: &Str) {
            PRECACHED.lock().unwrap().push(resource.to_string());
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let (previous_read, previous_precache) = unsafe {
            (
                std::ptr::replace(&raw mut s2sdk::__s2sdk_ReadFileVPK, Some(read)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_Precache, Some(record_precache)),
            )
        };
        let mounted = assets_mounted();
        let precached = precache();
        unsafe {
            s2sdk::__s2sdk_ReadFileVPK = previous_read;
            s2sdk::__s2sdk_Precache = previous_precache;
        }

        assert_eq!(mounted, expected_mounted);
        assert_eq!(precached, expected_mounted);
        let calls = std::mem::take(&mut *PRECACHED.lock().unwrap());
        if expected_mounted {
            assert_eq!(calls.len(), 10);
            assert_eq!(calls, resources().collect::<Vec<_>>());
        } else {
            assert!(calls.is_empty());
        }
    }

    fn vpk_resource(path: &Str, path_id: &Str) -> Str {
        if path_id.as_str() == "GAME" && resources().any(|name| path.as_str().strip_suffix("_c") == Some(name)) {
            Str::from_str("\0asset")
        } else {
            Str::from_str("")
        }
    }

    #[test]
    fn workshop_vpk_precaches_all_resources_without_loose_files() {
        unsafe extern "C" fn read(path: &Str, path_id: &Str) -> Str {
            vpk_resource(path, path_id)
        }
        check_vpk_assets(read, true);
    }

    #[test]
    fn partial_workshop_vpk_precaches_nothing() {
        unsafe extern "C" fn read(path: &Str, path_id: &Str) -> Str {
            if path.as_str() == "materials/imoutomoe/wood_build/forming.vmat_c" {
                Str::from_str("")
            } else {
                vpk_resource(path, path_id)
            }
        }
        check_vpk_assets(read, false);
    }

    #[test]
    fn wooden_cues_follow_the_builder_and_the_committed_piece() {
        static CALLS: std::sync::Mutex<Vec<(String, i32, bool)>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn cue(name: &Str, handle: i32, _: f32, tactical: bool) -> bool {
            CALLS.lock().unwrap().push((name.to_string(), handle, tactical));
            true
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let previous = unsafe { std::ptr::replace(&raw mut sounds::__imomoe_sounds_PlaySpatialCue, Some(cue)) };
        let mut blueprint = Blueprint {
            gate: Gate::default(),
            piece: WoodPiece::Wall,
            preview: None,
            secondary: false,
            closing: false,
            last_placed: None,
        };
        let pose = BuildPose::snap(WoodPiece::Ramp, [0.0; 3], 0.0);
        blueprint.toggle_piece(120);
        blueprint.record_placement(pose, 240);
        let mut piece = PublicPiece {
            handle: 240,
            pose,
            placed: 0.0,
            phase: 0,
            stage_health: [42, 90, 150],
            stage_interval: 0.40,
            retiring: false,
        };
        piece.advance(1);
        piece.advance(2);
        unsafe { sounds::__imomoe_sounds_PlaySpatialCue = previous };

        assert_eq!(blueprint.piece, WoodPiece::Ramp);
        assert_eq!(
            std::mem::take(&mut *CALLS.lock().unwrap()),
            [
                ("funrounds.tactical.wood_build_toggle".into(), 120, true),
                ("funrounds.tactical.wood_build_place".into(), 240, true),
                ("funrounds.tactical.wood_build_complete".into(), 240, true),
            ]
        );
    }

    #[test]
    fn only_grounded_sites_invoke_clearance() {
        assert!(Site::Attached.allows(|| panic!("selected seam needs no clearance")));
        assert!(!Site::Unsupported.allows(|| panic!("unsupported sites are already invalid")));
        assert!(!Site::Grounded.allows(|| false));
        assert!(Site::Grounded.allows(|| true));
    }

    #[test]
    fn pawn_clearance_checks_the_slope_not_its_enclosing_box() {
        let (start, end) = ([9.5, 0.0, 7.125], [159.0, 0.0, 119.25]);
        let (min, max) = ([-0.45, -79.25, -5.5], [0.45, 79.25, 0.24]);
        let underneath = Bounds {
            min: [122.0, -16.0, 0.0],
            max: [154.0, 16.0, 72.0],
        };
        let in_way = Bounds {
            min: [44.0, -16.0, 0.0],
            max: [76.0, 16.0, 72.0],
        };
        assert!(!overlaps_sweep(start, end, min, max, &underneath));
        assert!(overlaps_sweep(start, end, min, max, &in_way));
    }
}
