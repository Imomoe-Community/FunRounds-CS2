// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

struct RestoreImports<F: FnMut()>(F);

impl<F: FnMut()> Drop for RestoreImports<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

// The caller holds NATIVE_IMPORT_TEST until the returned guard is dropped.
macro_rules! mock_imports {
    ($( $module:ident::$name:ident = $stub:ident; )+) => {{
        $(
            #[allow(non_snake_case)]
            let $name = crate::$module::$name;
            crate::$module::$name = Some($stub);
        )+
        RestoreImports(move || { $(crate::$module::$name = $name;)+ })
    }};
}

mod boss_battle_readiness;
mod c4_lifecycle;
mod chicken_lifecycle;
mod combat_lifecycle;
mod football_readiness;
mod gameplay_isolation;
mod healthshot_lifecycle;
mod logging_lifecycle;
mod movement_mutators;
mod properties;
mod quick_defuse;
mod round_lifecycle;
mod v2_review;

include!("../../runtime_i18n_tests.rs");
use super::{LivePlayer, ModeListenerDemand, Runtime, chickens, combat, healthshot, public_properties, respawn, suicide};
use std::collections::HashMap;

use funrounds_core::v2;

pub(crate) fn parse_test_config(source: &str) -> Result<v2::Config, String> {
    use funrounds_core::migrate::{MAIN_PATH, MigrateInput, MigrateOptions, migrate_v1_set};
    // Retain the existing gameplay regression inputs through the same migration
    // operators use. New v2 runtime coverage uses v2 fixtures directly.
    let source_has_v2_header = source.contains("schema_version");
    if source_has_v2_header {
        return v2::Config::parse(source);
    }
    let input = MigrateInput {
        main_path: MAIN_PATH,
        main_source: source,
        modes: Vec::new(),
        i18n: None,
    };
    let mut config = migrate_v1_set(
        &input,
        &MigrateOptions {
            allow_v2_numeric_stacking: true,
            ..MigrateOptions::default()
        },
    )?
    .parse()?;
    // The lifecycle fixtures predate explicit v2 world scaling and recipient HUD leases.
    // Keep those channels unconfigured unless the fixture asks for them.
    for mode in config.modes.iter_mut().chain(config.warmup.iter_mut().map(|warmup| &mut warmup.mode)) {
        if !source.contains(r#""world_scale""#) {
            mode.world.world_scale = Default::default();
        }
        if !source.contains(r#""radar""#) {
            mode.defaults_base.visual.hud.hide_radar = None;
            mode.base.visual.hud.hide_radar = None;
        }
    }
    Ok(config)
}

fn test_layers(mode: &v2::Mode, rng: &mut impl rand::Rng) -> (super::player_overlay::LifeLayers, v2::ResolvedPlayerState) {
    let mut layers = super::player_overlay::LifeLayers::sample(mode, false, rng);
    let state = layers.resolve(&[], rng);
    (layers, state)
}

fn test_combat_life(mode: &v2::Mode, now: f32, rng: &mut impl rand::Rng) -> v2::CombatLife {
    v2::CombatLife::from_v2(&test_layers(mode, rng).1, now)
}

fn test_attributes(mode: &v2::Mode, rng: &mut impl rand::Rng) -> funrounds_core::LifeAttributes {
    test_combat_life(mode, 0.0, rng).attributes()
}

fn test_mode_state(mode: &v2::Mode) -> v2::ResolvedPlayerState {
    v2::OverlayStack::team_base(mode, false).resolve(&mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(0))
}

fn test_upgrade_plan(mode: &v2::Mode) -> v2::WeaponsPlan {
    test_mode_state(mode)
        .rules
        .iter()
        .filter_map(|rule| match &rule.action_plan {
            v2::RuleActionPlan::Steps(actions) => Some(actions.as_slice()),
            _ => None,
        })
        .flatten()
        .find_map(|action| match action {
            v2::RuleAction::GrantLoadout {
                mode: v2::rules::GrantLoadoutMode::UpgradeOne,
                weapons,
            } => weapons.clone(),
            _ => None,
        })
        .expect("fixture has an on-kill weapon upgrade plan")
}

fn test_effect(
    player: LivePlayer,
    identity: funrounds_core::PlayerIdentity,
    round: funrounds_core::RoundGeneration,
    mode: &v2::Mode,
    attributes: funrounds_core::LifeAttributes,
) -> crate::fault::PlayerResult<crate::effects::Effect> {
    let (layers, state) = test_layers(mode, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(0));
    crate::effects::Effect::capture(player, identity, round, mode, attributes, state, layers)
}

static FORMAL53_PLAYER_ID_CALLS: std::sync::Mutex<Vec<(i32, String)>> = std::sync::Mutex::new(Vec::new());
static FORMAL53_RADAR_CALLS: std::sync::Mutex<Vec<(Vec<i32>, Vec<u64>)>> = std::sync::Mutex::new(Vec::new());
static FORMAL53_GLOBAL_CVAR_CALLS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
static FORMAL53_CVAR_VALUES: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(Vec::new());
static FORMAL53_RENDER_MODE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static FORMAL53_RENDER_COLOR: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0xff12_3456_u32 as i32 as i64);
static FORMAL53_RENDER_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LIFECYCLE_REMOVED_HANDLES: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
static C4_ASSIGNMENT_TEST_T_PRESENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DEFERRED_TEST_TICK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);
static DEFERRED_TEST_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2.0f32.to_bits());
static DEFERRED_TEST_ALIVE_A: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static DEFERRED_TEST_INVENTORY_A: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DEFERRED_TEST_INVENTORY_B: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DEFERRED_TEST_HEALTH_A: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(150);
static DEFERRED_TEST_HEALTH_B: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);
static DEFERRED_TEST_HEALTH_WRITES_A: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DEFERRED_TEST_HEALTH_WRITES_B: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DEFERRED_TEST_B_IS_CT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DEFERRED_TEST_GIVE_NAMES: std::sync::Mutex<Vec<(i32, String)>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn c4_assignment_test_max_clients() -> i32 {
    2
}

unsafe extern "C" fn c4_assignment_test_in_game(slot: i32) -> bool {
    slot == 1 && C4_ASSIGNMENT_TEST_T_PRESENT.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn c4_assignment_test_alive(slot: i32) -> bool {
    unsafe { c4_assignment_test_in_game(slot) }
}

unsafe extern "C" fn c4_assignment_test_team(_: i32) -> crate::s2sdk::CSTeam {
    crate::s2sdk::CSTeam::T
}

unsafe extern "C" fn c4_assignment_test_controller(slot: i32) -> i32 {
    100 + slot
}

unsafe extern "C" fn c4_assignment_test_pawn(slot: i32) -> usize {
    if slot == 1 && C4_ASSIGNMENT_TEST_T_PRESENT.load(std::sync::atomic::Ordering::Relaxed) {
        201
    } else {
        0
    }
}

unsafe extern "C" fn c4_assignment_test_valid(handle: i32) -> bool {
    matches!(handle, 101 | 201)
}

unsafe extern "C" fn c4_assignment_test_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn c4_assignment_test_to_pointer(handle: i32) -> usize {
    if unsafe { c4_assignment_test_valid(handle) } {
        handle as usize
    } else {
        0
    }
}

unsafe extern "C" fn c4_assignment_test_weapons(_: i32) -> plugify::Arr<i32> {
    plugify::Arr::from(Vec::new())
}

unsafe extern "C" fn deferred_test_max_clients() -> i32 {
    4
}

unsafe extern "C" fn deferred_test_in_game(slot: i32) -> bool {
    matches!(slot, 2 | 3)
}

unsafe extern "C" fn deferred_test_alive(slot: i32) -> bool {
    slot == 2 && DEFERRED_TEST_ALIVE_A.load(std::sync::atomic::Ordering::Relaxed) || slot == 3
}

unsafe extern "C" fn deferred_test_health(slot: i32) -> i32 {
    match slot {
        2 => DEFERRED_TEST_HEALTH_A.load(std::sync::atomic::Ordering::Relaxed),
        3 => DEFERRED_TEST_HEALTH_B.load(std::sync::atomic::Ordering::Relaxed),
        _ => 100,
    }
}

unsafe extern "C" fn deferred_test_set_health(slot: i32, health: i32) {
    match slot {
        2 => {
            DEFERRED_TEST_HEALTH_A.store(health, std::sync::atomic::Ordering::Relaxed);
            DEFERRED_TEST_HEALTH_WRITES_A.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        3 => {
            DEFERRED_TEST_HEALTH_B.store(health, std::sync::atomic::Ordering::Relaxed);
            DEFERRED_TEST_HEALTH_WRITES_B.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        _ => {}
    }
}

unsafe extern "C" fn deferred_test_armor(_: i32) -> i32 {
    100
}

unsafe extern "C" fn deferred_test_set_armor(_: i32, _: i32) {}

unsafe extern "C" fn deferred_test_gravity(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn deferred_test_set_gravity(_: i32, _: f32) {}

unsafe extern "C" fn deferred_test_speed(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn deferred_test_set_speed(_: i32, _: f32) {}

unsafe extern "C" fn deferred_test_time() -> f32 {
    f32::from_bits(DEFERRED_TEST_TIME.load(std::sync::atomic::Ordering::Relaxed))
}

unsafe extern "C" fn deferred_test_tick() -> i32 {
    DEFERRED_TEST_TICK.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn deferred_test_game_rules() -> usize {
    1
}

unsafe extern "C" fn deferred_test_controller(slot: i32) -> i32 {
    100 + slot
}

unsafe extern "C" fn deferred_test_pawn(slot: i32) -> usize {
    if matches!(slot, 2 | 3) { (200 + slot) as usize } else { 0 }
}

unsafe extern "C" fn deferred_test_team(slot: i32) -> crate::s2sdk::CSTeam {
    if slot == 3 && DEFERRED_TEST_B_IS_CT.load(std::sync::atomic::Ordering::Relaxed) {
        crate::s2sdk::CSTeam::CT
    } else if matches!(slot, 2 | 3) {
        crate::s2sdk::CSTeam::T
    } else {
        crate::s2sdk::CSTeam::None
    }
}

unsafe extern "C" fn deferred_test_valid(handle: i32) -> bool {
    matches!(handle, 1 | 102 | 103 | 202 | 203 | 302 | 303)
}

unsafe extern "C" fn deferred_test_owner(handle: i32) -> i32 {
    match handle {
        302 => 202,
        303 => 203,
        _ => -1,
    }
}

unsafe extern "C" fn deferred_test_to_pointer(handle: i32) -> usize {
    if unsafe { deferred_test_valid(handle) } { handle as usize } else { 0 }
}

unsafe extern "C" fn deferred_test_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn deferred_test_class(handle: i32) -> plugify::Str {
    match handle {
        202 | 203 => plugify::Str::from_str("player"),
        302 | 303 => plugify::Str::from_str("weapon_mp7"),
        _ => plugify::Str::from_str("entity"),
    }
}

unsafe extern "C" fn deferred_test_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
    0
}

unsafe extern "C" fn deferred_test_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
    match (entity, class.as_str(), field.as_str()) {
        (1, "CCSGameRules", "m_bWarmupPeriod") => 1,
        (202 | 203, "CBasePlayerPawn", "m_pItemServices") => entity as i64 + 200,
        (402 | 403, "CCSPlayer_ItemServices", "m_bHasHelmet") => 1,
        _ => 0,
    }
}

unsafe extern "C" fn deferred_test_schema_entity(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i32 {
    if class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" {
        entity as i32 - 100
    } else {
        -1
    }
}

unsafe extern "C" fn deferred_test_set_schema(_: usize, _: &plugify::Str, _: &plugify::Str, _: i64, _: bool, _: i32) {}

unsafe extern "C" fn deferred_test_weapons(slot: i32) -> plugify::Arr<i32> {
    match slot {
        2 if DEFERRED_TEST_INVENTORY_A.load(std::sync::atomic::Ordering::Relaxed) => plugify::Arr::from(vec![302]),
        3 if DEFERRED_TEST_INVENTORY_B.load(std::sync::atomic::Ordering::Relaxed) => plugify::Arr::from(vec![303]),
        _ => plugify::Arr::from(Vec::new()),
    }
}

unsafe extern "C" fn deferred_test_active_weapon(_: i32) -> i32 {
    -1
}

unsafe extern "C" fn deferred_test_give(slot: i32, name: &plugify::Str) -> i32 {
    DEFERRED_TEST_GIVE_NAMES.lock().unwrap().push((slot, name.to_string()));
    match slot {
        2 => 302,
        3 => {
            DEFERRED_TEST_INVENTORY_B.store(true, std::sync::atomic::Ordering::Relaxed);
            303
        }
        _ => -1,
    }
}

unsafe extern "C" fn deferred_test_item_definition(handle: i32) -> u16 {
    if matches!(handle, 302 | 303) { 23 } else { 0 }
}

unsafe extern "C" fn deferred_test_event_player(_: usize, field: &plugify::Str) -> i32 {
    if field.as_str() == "userid" { 2 } else { 3 }
}

unsafe extern "C" fn deferred_test_event_string(_: usize, _: &plugify::Str) -> plugify::Str {
    plugify::Str::from_str("")
}

unsafe extern "C" fn deferred_test_print(_: &plugify::Str) {}

fn install_deferred_equipment_imports() -> impl Drop {
    use std::sync::atomic::Ordering;

    DEFERRED_TEST_TICK.store(101, Ordering::Relaxed);
    DEFERRED_TEST_TIME.store(2.0f32.to_bits(), Ordering::Relaxed);
    DEFERRED_TEST_ALIVE_A.store(true, Ordering::Relaxed);
    DEFERRED_TEST_INVENTORY_A.store(false, Ordering::Relaxed);
    DEFERRED_TEST_INVENTORY_B.store(false, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_A.store(150, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_B.store(100, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_WRITES_A.store(0, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_WRITES_B.store(0, Ordering::Relaxed);
    DEFERRED_TEST_B_IS_CT.store(false, Ordering::Relaxed);
    DEFERRED_TEST_GIVE_NAMES.lock().unwrap().clear();
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = deferred_test_max_clients;
            s2sdk::__s2sdk_SendConVarValue = discard_client_convar;
            s2sdk::__s2sdk_IsClientInGame = deferred_test_in_game;
            s2sdk::__s2sdk_IsClientAlive = deferred_test_alive;
            s2sdk::__s2sdk_GetClientHealth = deferred_test_health;
            s2sdk::__s2sdk_SetClientHealth = deferred_test_set_health;
            s2sdk::__s2sdk_GetClientArmor = deferred_test_armor;
            s2sdk::__s2sdk_SetClientArmor = deferred_test_set_armor;
            s2sdk::__s2sdk_GetClientGravity = deferred_test_gravity;
            s2sdk::__s2sdk_SetClientGravity = deferred_test_set_gravity;
            s2sdk::__s2sdk_GetClientSpeed = deferred_test_speed;
            s2sdk::__s2sdk_SetClientSpeed = deferred_test_set_speed;
            s2sdk::__s2sdk_GetGameTime = deferred_test_time;
            s2sdk::__s2sdk_GetGameTickCount = deferred_test_tick;
            s2sdk::__s2sdk_GetGameRules = deferred_test_game_rules;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = deferred_test_controller;
            s2sdk::__s2sdk_GetClientPawn = deferred_test_pawn;
            s2sdk::__s2sdk_GetClientTeam = deferred_test_team;
            s2sdk::__s2sdk_IsValidEntHandle = deferred_test_valid;
            s2sdk::__s2sdk_GetEntityOwner = deferred_test_owner;
            s2sdk::__s2sdk_EntPointerToEntHandle = deferred_test_to_handle;
            s2sdk::__s2sdk_EntHandleToEntPointer = deferred_test_to_pointer;
            s2sdk::__s2sdk_GetEntityClassname = deferred_test_class;
            s2sdk::__s2sdk_GetSchemaOffset = deferred_test_schema_offset;
            s2sdk::__s2sdk_GetEntSchema2 = deferred_test_schema;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = deferred_test_schema_entity;
            s2sdk::__s2sdk_SetEntSchema2 = deferred_test_set_schema;
            s2sdk::__s2sdk_GetClientWeapons = deferred_test_weapons;
            s2sdk::__s2sdk_GetClientActiveWeapon = deferred_test_active_weapon;
            s2sdk::__s2sdk_GiveNamedItem = deferred_test_give;
            s2sdk::__s2sdk_GetEventPlayerSlot = deferred_test_event_player;
            s2sdk::__s2sdk_GetEventString = deferred_test_event_string;
            s2sdk::__s2sdk_PrintToServer = deferred_test_print;
            effects::__s2sdk_GetWeaponItemDefinition = deferred_test_item_definition;
        }
    }
}

fn install_c4_assignment_imports() -> impl Drop {
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = c4_assignment_test_max_clients;
            s2sdk::__s2sdk_IsClientInGame = c4_assignment_test_in_game;
            s2sdk::__s2sdk_IsClientAlive = c4_assignment_test_alive;
            s2sdk::__s2sdk_GetClientTeam = c4_assignment_test_team;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = c4_assignment_test_controller;
            s2sdk::__s2sdk_GetClientPawn = c4_assignment_test_pawn;
            s2sdk::__s2sdk_IsValidEntHandle = c4_assignment_test_valid;
            s2sdk::__s2sdk_EntPointerToEntHandle = c4_assignment_test_to_handle;
            s2sdk::__s2sdk_EntHandleToEntPointer = c4_assignment_test_to_pointer;
            s2sdk::__s2sdk_GetSchemaOffset = formal53_schema_offset;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = formal53_schema_handle;
            s2sdk::__s2sdk_GetClientWeapons = c4_assignment_test_weapons;
        }
    }
}

unsafe extern "C" fn formal53_max_clients() -> i32 {
    5
}

unsafe extern "C" fn formal53_is_in_game(slot: i32) -> bool {
    (1..=4).contains(&slot)
}

unsafe extern "C" fn formal53_is_alive(slot: i32) -> bool {
    matches!(slot, 1 | 2 | 4)
}

unsafe extern "C" fn formal53_health(slot: i32) -> i32 {
    if slot == 3 { 0 } else { 100 }
}

unsafe extern "C" fn formal53_set_health(_: i32, _: i32) {}

unsafe extern "C" fn formal53_armor(_: i32) -> i32 {
    100
}

unsafe extern "C" fn formal53_set_armor(_: i32, _: i32) {}

unsafe extern "C" fn formal53_gravity(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn formal53_speed(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn formal53_set_speed(_: i32, _: f32) {}

unsafe extern "C" fn formal53_set_gravity(_: i32, _: f32) {}

unsafe extern "C" fn formal53_game_time() -> f32 {
    2.0
}

unsafe extern "C" fn formal53_team(slot: i32) -> crate::s2sdk::CSTeam {
    match slot {
        1 => crate::s2sdk::CSTeam::T,
        2 | 3 => crate::s2sdk::CSTeam::CT,
        4 => crate::s2sdk::CSTeam::Spectator,
        _ => crate::s2sdk::CSTeam::None,
    }
}

unsafe extern "C" fn formal53_buttons(_: i32, _: i32) -> u64 {
    0
}

unsafe extern "C" fn formal53_flags(_: i32) -> i32 {
    1
}

unsafe extern "C" fn formal53_velocity(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn formal53_active_weapon(_: i32) -> i32 {
    -1
}

unsafe extern "C" fn formal53_fake_client(_: i32) -> bool {
    false
}

unsafe extern "C" fn formal53_steam_id(slot: i32) -> u64 {
    10_000 + slot as u64
}

unsafe extern "C" fn formal53_controller(slot: i32) -> i32 {
    100 + slot
}

unsafe extern "C" fn formal53_pawn(slot: i32) -> usize {
    (200 + slot) as usize
}

unsafe extern "C" fn formal53_valid(handle: i32) -> bool {
    (101..=104).contains(&handle) || (201..=204).contains(&handle)
}

unsafe extern "C" fn formal53_to_pointer(handle: i32) -> usize {
    if unsafe { formal53_valid(handle) } { handle as usize } else { 0 }
}

unsafe extern "C" fn formal53_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn formal53_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
    0
}

unsafe extern "C" fn formal53_schema_handle(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i32 {
    if (201..=204).contains(&entity) && class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" {
        entity as i32 - 100
    } else {
        -1
    }
}

unsafe extern "C" fn formal53_get_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
    match (class.as_str(), field.as_str()) {
        ("CBasePlayerPawn", "m_pItemServices") => 500,
        ("CCSPlayer_ItemServices", "m_bHasHelmet") => 1,
        ("CBaseModelEntity", field @ ("m_nRenderMode" | "m_clrRender")) if entity == 201 => {
            use std::sync::atomic::Ordering::Relaxed;
            FORMAL53_RENDER_READS.fetch_add(1, Relaxed);
            if field == "m_nRenderMode" {
                FORMAL53_RENDER_MODE.load(Relaxed)
            } else {
                FORMAL53_RENDER_COLOR.load(Relaxed)
            }
        }
        _ => 0,
    }
}

unsafe extern "C" fn formal53_set_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, value: i64, _: bool, _: i32) {
    if entity != 201 || class.as_str() != "CBaseModelEntity" {
        return;
    }
    match field.as_str() {
        "m_nRenderMode" => FORMAL53_RENDER_MODE.store(value, std::sync::atomic::Ordering::Relaxed),
        "m_clrRender" => FORMAL53_RENDER_COLOR.store(value as i32 as i64, std::sync::atomic::Ordering::Relaxed),
        "m_bHasHelmet" => {}
        _ => {}
    }
}

unsafe extern "C" fn formal53_weapons(_: i32) -> plugify::Arr<i32> {
    plugify::Arr::from(Vec::new())
}

unsafe extern "C" fn formal53_owner(_: i32) -> i32 {
    -1
}

unsafe extern "C" fn formal53_origin(slot: i32) -> plugify::Vec3 {
    plugify::Vec3 {
        x: slot as f32 * 5000.0,
        y: 0.0,
        z: 0.0,
    }
}

unsafe extern "C" fn formal53_emit_sound(_: i32, _: &plugify::Arr<i32>, _: &plugify::Str, _: f32, _: f32) {}

unsafe extern "C" fn formal53_stop_sound(_: i32, _: &plugify::Str) {}
unsafe extern "C" fn spatial_cue(_: &plugify::Str, _: i32, _: f32, _: bool) -> bool {
    true
}

unsafe extern "C" fn stop_cue(_: &plugify::Str, _: i32) -> bool {
    true
}

unsafe extern "C" fn formal53_find_convar(name: &plugify::Str) -> u64 {
    match name.as_str() {
        "mp_playerid" => 73,
        "mp_death_drop_gun" => 74,
        "mp_death_drop_grenade" => 75,
        "mp_give_player_c4" => 76,
        "mp_teammates_are_enemies" => 77,
        "mp_teamname_1" => 78,
        "mp_teamname_2" => 79,
        _ => 99,
    }
}

fn formal53_convar_name(handle: u64) -> &'static str {
    match handle {
        73 => "mp_playerid",
        74 => "mp_death_drop_gun",
        75 => "mp_death_drop_grenade",
        76 => "mp_give_player_c4",
        77 => "mp_teammates_are_enemies",
        78 => "mp_teamname_1",
        79 => "mp_teamname_2",
        _ => "unknown",
    }
}

unsafe extern "C" fn formal53_get_convar(handle: u64) -> plugify::Str {
    let value = FORMAL53_CVAR_VALUES
        .lock()
        .unwrap()
        .iter()
        .find_map(|(current, value)| (*current == handle).then_some(value.clone()))
        .unwrap_or_else(|| if matches!(handle, 73 | 77) { "0".into() } else { "1".into() });
    plugify::Str::from_str(&value)
}

unsafe extern "C" fn formal53_set_convar(handle: u64, value: &plugify::Str, _: bool, _: bool) {
    let name = formal53_convar_name(handle).to_owned();
    FORMAL53_GLOBAL_CVAR_CALLS.lock().unwrap().push((name, value.to_string()));
    let mut values = FORMAL53_CVAR_VALUES.lock().unwrap();
    if let Some((_, current)) = values.iter_mut().find(|(current, _)| *current == handle) {
        *current = value.to_string();
    } else {
        values.push((handle, value.to_string()));
    }
}

unsafe extern "C" fn formal53_send_convar(slot: i32, _: u64, value: &plugify::Str) {
    FORMAL53_PLAYER_ID_CALLS.lock().unwrap().push((slot, value.to_string()));
}

unsafe extern "C" fn formal53_set_ghost_targets(_: &plugify::Arr<i32>) -> bool {
    true
}

unsafe extern "C" fn formal53_set_radar_targets(handles: &plugify::Arr<i32>, masks: &plugify::Arr<u64>) -> bool {
    FORMAL53_RADAR_CALLS.lock().unwrap().push((handles.to_vec(), masks.to_vec()));
    true
}

unsafe extern "C" fn formal53_get_hidden(_: i32) -> plugify::Arr<i32> {
    plugify::Arr::from(Vec::new())
}

unsafe extern "C" fn formal53_hide_transmit(_: i32, _: i32) {}

unsafe extern "C" fn formal53_show_transmit(_: i32, _: i32) {}

unsafe extern "C" fn formal53_print(_: &plugify::Str) {}

fn install_formal53_imports() -> impl Drop {
    FORMAL53_PLAYER_ID_CALLS.lock().unwrap().clear();
    FORMAL53_RADAR_CALLS.lock().unwrap().clear();
    FORMAL53_GLOBAL_CVAR_CALLS.lock().unwrap().clear();
    FORMAL53_CVAR_VALUES.lock().unwrap().clear();
    FORMAL53_RENDER_MODE.store(0, std::sync::atomic::Ordering::Relaxed);
    FORMAL53_RENDER_COLOR.store(0xff12_3456_u32 as i32 as i64, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = formal53_max_clients;
            s2sdk::__s2sdk_IsClientInGame = formal53_is_in_game;
            s2sdk::__s2sdk_IsClientAlive = formal53_is_alive;
            s2sdk::__s2sdk_GetClientHealth = formal53_health;
            s2sdk::__s2sdk_SetClientHealth = formal53_set_health;
            s2sdk::__s2sdk_GetClientArmor = formal53_armor;
            s2sdk::__s2sdk_SetClientArmor = formal53_set_armor;
            s2sdk::__s2sdk_GetClientGravity = formal53_gravity;
            s2sdk::__s2sdk_SetClientGravity = formal53_set_gravity;
            s2sdk::__s2sdk_GetClientSpeed = formal53_speed;
            s2sdk::__s2sdk_SetClientSpeed = formal53_set_speed;
            s2sdk::__s2sdk_GetGameTime = formal53_game_time;
            s2sdk::__s2sdk_GetClientTeam = formal53_team;
            s2sdk::__s2sdk_GetClientButtons = formal53_buttons;
            s2sdk::__s2sdk_GetClientFlags = formal53_flags;
            s2sdk::__s2sdk_GetClientAbsVelocity = formal53_velocity;
            s2sdk::__s2sdk_GetClientActiveWeapon = formal53_active_weapon;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientSteamID64 = formal53_steam_id;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = formal53_controller;
            s2sdk::__s2sdk_GetClientPawn = formal53_pawn;
            s2sdk::__s2sdk_IsValidEntHandle = formal53_valid;
            s2sdk::__s2sdk_EntHandleToEntPointer = formal53_to_pointer;
            s2sdk::__s2sdk_EntPointerToEntHandle = formal53_to_handle;
            s2sdk::__s2sdk_GetSchemaOffset = formal53_schema_offset;
            s2sdk::__s2sdk_GetEntSchema2 = formal53_get_schema;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = formal53_schema_handle;
            s2sdk::__s2sdk_SetEntSchema2 = formal53_set_schema;
            s2sdk::__s2sdk_GetClientWeapons = formal53_weapons;
            s2sdk::__s2sdk_GetEntityOwner = formal53_owner;
            s2sdk::__s2sdk_GetClientAbsOrigin = formal53_origin;
            s2sdk::__s2sdk_EmitSoundToClient = formal53_emit_sound;
            s2sdk::__s2sdk_StopSound = formal53_stop_sound;
            sounds::__imomoe_sounds_PlaySpatialCue = spatial_cue;
            sounds::__imomoe_sounds_StopCue = stop_cue;
            s2sdk::__s2sdk_FindConVar = formal53_find_convar;
            s2sdk::__s2sdk_GetConVarValue = formal53_get_convar;
            s2sdk::__s2sdk_SetConVarValue = formal53_set_convar;
            s2sdk::__s2sdk_SendConVarValue = formal53_send_convar;
            s2sdk::__s2sdk_GetHiddenTransmitEntities = formal53_get_hidden;
            s2sdk::__s2sdk_HideTransmitEntity = formal53_hide_transmit;
            s2sdk::__s2sdk_ShowTransmitEntity = formal53_show_transmit;
            s2sdk::__s2sdk_PrintToServer = formal53_print;
            imomoe_native_base::__imomoe_native_base_SetGhostVisibilityTargets = formal53_set_ghost_targets;
            imomoe_native_base::__imomoe_native_base_SetGhostRadarTargets = formal53_set_radar_targets;
        }
    }
}

#[test]
fn stopped_status_puts_recovery_and_fault_before_a_large_excluded_list() {
    let mut faults = crate::fault::Faults::new(funrounds_core::Capabilities::default());
    faults.record(&crate::fault::Fault::global("created action failed after cancellation"));
    let details = format!(
        "capabilities={:?}\nexcluded={}\ncapability_reasons=",
        faults.capabilities(),
        "85:[equipment,health,armor,gravity,classic];".repeat(40)
    );
    assert!(details.len() > 2047);
    let status = super::format_status(
        "[FunRounds] enabled=false phase=Idle current=ordinary effects_ready=false",
        &faults,
        false,
        &details,
    );
    let parts = crate::commands::line_reply_parts(&status).collect::<Vec<_>>();
    assert!(parts[0].ends_with("recovery=Stopped cleanup_pending=false"));
    assert_eq!(parts[1], "faults=Global:[created action failed after cancellation]");
    assert!(parts[2].starts_with("capabilities="));
    assert_eq!(parts[3..parts.len() - 1].concat().matches("85:[").count(), 40);
    assert_eq!(parts.last(), Some(&"capability_reasons="));
}

#[test]
fn warmup_reactivation_requires_a_confirmed_active_supported_idle_phase() {
    use funrounds_core::{Capabilities, Phase};

    assert!(super::warmup_reactivation_needed(Some(true), true, Phase::Idle, false, true));
    for (state, active, phase, pending, available) in [
        (None, true, Phase::Idle, false, true),
        (Some(false), true, Phase::Idle, false, true),
        (Some(true), false, Phase::Idle, false, true),
        (Some(true), true, Phase::Warmup, false, true),
        (Some(true), true, Phase::Idle, true, true),
        (Some(true), true, Phase::Idle, false, false),
    ] {
        assert!(
            !super::warmup_reactivation_needed(state, active, phase, pending, available),
            "unexpected reactivation for state={state:?}, active={active}, phase={phase:?}, pending={pending}, available={available}"
        );
    }

    let config = parse_test_config(
        r#"{
    "chicken": {},
    "modes": [
        {
            "id": "ordinary",
            "enabled": true,
            "name": "Ordinary",
            "description": "Requires ordinary chickens"
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }
    }
}"#,
    )
    .unwrap();
    let warmup = &config.warmup.as_ref().unwrap().mode;
    let missing_chicken = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        ..Capabilities::default()
    };
    let mut disabled_chicken_config = config.clone();
    disabled_chicken_config.chicken = None;
    assert!(v2::supports_warmup(missing_chicken, warmup, &disabled_chicken_config));
    assert!(!v2::supports_warmup(missing_chicken, warmup, &config));
    assert!(!super::warmup_reactivation_needed(Some(true), true, Phase::Idle, false, false));
    assert!(v2::supports_warmup(missing_chicken, warmup, &disabled_chicken_config));
    let mut ordinary_off = warmup.clone();
    ordinary_off.world.ordinary_chickens = false;
    assert!(v2::supports_warmup(missing_chicken, &ordinary_off, &config));
}

#[test]
fn sync_warmup_does_not_retry_a_chicken_ineligible_mode_and_recovers_when_requirement_changes() {
    use funrounds_core::{Capabilities, Phase};

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    unsafe {
        crate::s2sdk::__s2sdk_FindConVar = Some(takeover_find_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(takeover_get_convar);
        crate::s2sdk::__s2sdk_SetConVarValue = Some(takeover_set_convar);
    }
    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        ..Capabilities::default()
    };
    let source = r#"{
    "chicken": {},
    "modes": [
        {
            "id": "ordinary-off",
            "enabled": true,
            "name": "Ordinary off",
            "description": "The formal mode remains eligible without chicken support",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }
    }
}"#;
    let mut runtime = running_chicken_runtime_with_capabilities(source, "ordinary-off", capabilities);
    let before = runtime.controller.generation();
    runtime.sync_warmup(Some(true), 12, None);
    assert_eq!(
        runtime.controller.phase(),
        Phase::Idle,
        "the first warmup attempt is rejected by core capability rules"
    );
    let after_first_attempt = runtime.controller.generation();
    assert_ne!(after_first_attempt, before);
    assert!(!runtime.warmup_activation_available());
    for _ in 0..8 {
        runtime.sync_warmup(Some(true), 12, None);
    }
    assert_eq!(runtime.controller.generation(), after_first_attempt);

    let no_chicken = r#"{
    "modes": [
        {
            "id": "ordinary-off",
            "enabled": true,
            "name": "Ordinary off",
            "description": "No chicken configuration",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }
    }
}"#;
    let mut compatible = running_chicken_runtime_with_capabilities(no_chicken, "ordinary-off", capabilities);
    compatible.controller.clear_active_round();
    compatible.round = None;
    compatible.prestarted_round = None;
    compatible.effects_ready = true;
    assert!(compatible.warmup_activation_available());
    assert!(compatible.controller.start_warmup());
    assert_eq!(compatible.controller.phase(), Phase::Warmup);
    assert!(compatible.warmup_activation_available());
    unsafe { clear_takeover_imports() };
}

#[test]
fn confirmed_warmup_reenters_after_controller_phase_clears_without_consuming_forced_mode() {
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, NextMode, Phase};
    use rand::{SeedableRng, rngs::StdRng};

    let config = parse_test_config(
        r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "The next formal round is forced"
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }
    }
}"#,
    )
    .unwrap();
    let capabilities = Capabilities {
        bomb_tracking: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        equipment: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        ..Capabilities::default()
    };
    let mut controller = RoundController::new(Some(config), capabilities).unwrap();
    controller.force_next(NextMode::Id("alpha".into())).unwrap();
    let first_key = controller.round_key(1);
    let mut rng = StdRng::seed_from_u64(19);

    assert!(controller.start_round(first_key, true, &mut rng));
    assert!(controller.start_warmup());
    assert_eq!(controller.phase(), Phase::Warmup);

    // A repeated warmup round_start clears the phase; confirmed engine warmup re-enters it.
    assert!(controller.start_round(first_key, true, &mut rng));
    assert_eq!(controller.phase(), Phase::Idle);
    assert!(super::warmup_reactivation_needed(Some(true), true, controller.phase(), false, true));
    assert!(controller.start_warmup());

    // A round_end while warmup remains active has the same recovery path.
    assert!(controller.end_round(first_key));
    assert_eq!(controller.phase(), Phase::Idle);
    assert!(super::warmup_reactivation_needed(Some(true), true, controller.phase(), false, true));
    assert!(controller.start_warmup());

    // Other recovery paths, including the BOT-kick phase clear, preserve warmup's phase intent.
    controller.clear_active_round();
    assert_eq!(controller.phase(), Phase::Idle);
    assert!(super::warmup_reactivation_needed(Some(true), true, controller.phase(), false, true));
    assert!(controller.start_warmup());
    assert_eq!(controller.forced_next(), Some("alpha"));

    let formal_key = controller.round_key(2);
    assert!(controller.start_round(formal_key, false, &mut rng));
    assert_eq!(controller.phase(), Phase::Preparing);
    assert_eq!(controller.current_mode().map(|mode| mode.id.as_str()), Some("alpha"));
    assert_eq!(controller.forced_next(), None);
}

#[test]
fn warmup_capabilities_reach_the_runtime_settings_and_combat_gates() {
    use funrounds_core::{Capabilities, Phase};

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let source = r#"{
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Formal pool remains separate from warmup"
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": {"pick":[{"from":[
                "ak47",
                "glock",
                "hegrenade"
            ],"per_slot":true}],"per_spawn":true},
            "kill_loadout": {}
        },
        "abilities": {
            "suicide": true,
            "grenade_guidance": {}
        },
        "economy": {
            "c4_buy": true
        },
        "combat": {
            "damage": {"random": {"tiers":[{"weight":1,"kind":"multiplier","min":1,"max":1}]}}
        },
        "rules": {
            "random_spawn": "all",
            "respawn": false
        },
        "movement": {
            "bunnyhop": true,
            "wall_hang": true,
            "grapple": {}
        }
    }
}"#;
    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        speed: true,
        helmet: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        bunnyhop: true,
        fast_switch: true,
        suicide: true,
        random_damage: true,
        kill_loadout: true,
        self_push: true,
        c4_purchase: true,
        random_spawn_convar: true,
        random_spawn: true,
        respawn: true,
        wall_hang: true,
        grapple: true,
        grenade_guidance: true,
        ..Capabilities::default()
    };
    let config = parse_test_config(source).unwrap();
    let warmup = &config.warmup.as_ref().unwrap().mode;
    assert!(
        v2::supports_warmup(capabilities, warmup, &config),
        "fixture is missing warmup capabilities: {:?}",
        v2::missing_for_warmup(capabilities, warmup, &config)
    );

    let mut runtime = running_chicken_runtime_with_capabilities(
        source,
        "base",
        Capabilities {
            grenade_guidance: false,
            ..capabilities
        },
    );
    assert!(!runtime.wall_hang_active());
    assert!(!runtime.grapple_mode_active());
    assert!(!runtime.grenade_guidance_active());
    assert!(runtime.wants_use_target_hook());
    runtime.controller.reset();
    assert!(!runtime.warmup_activation_available());
    runtime.grenade_guidance_spawn_listener_available = true;
    runtime.grenade_guidance_probe_ready = true;
    assert!(runtime.take_grenade_guidance_spawn_listener_request());
    assert!(!runtime.take_grenade_guidance_spawn_listener_request());
    unsafe { crate::s2sdk::__s2sdk_PrintToServer = Some(takeover_print) };
    runtime.grenade_guidance_spawn_listener_ready();
    unsafe { crate::s2sdk::__s2sdk_PrintToServer = None };
    assert!(runtime.warmup_activation_available());
    assert!(runtime.controller.start_warmup());
    runtime.refresh_round_demands();
    assert_eq!(runtime.controller.phase(), Phase::Warmup);
    let mode = runtime.controller.current_mode().expect("warmup mode is active");
    assert_eq!(mode.id, "warmup");
    assert_eq!(test_mode_state(mode).mechanisms.respawn, None);
    let state = test_mode_state(mode);
    assert!(state.modifiers.random_damage.is_some());
    assert!(state.rules.iter().any(|rule| rule.id.as_deref() == Some("kill_loadout")));
    assert_eq!(state.loadout.weapons.draw, v2::WeaponDrawScope::PerSpawn);
    assert!(super::active_combat_phase(runtime.controller.phase()));
    assert!(runtime.wall_hang_active());
    assert!(runtime.grapple_mode_active());
    assert!(runtime.grenade_guidance_active());
    assert!(runtime.suicide_enabled());
    assert!(runtime.c4_purchase_enabled(false));
    assert!(runtime.c4_purchase_enabled(true), "starting C4 self-destruct is available without Sounds");

    let settings = crate::parameters::settings(mode);
    assert!(settings.iter().any(|(name, value)| *name == "sv_enablebunnyhopping" && value == "1"));
    assert!(settings.iter().any(|(name, value)| *name == "mp_randomspawn" && value == "1"));
    assert_eq!(v2::sample_weapons_plan(&state.loadout.weapons, &mut runtime.rng).len(), 3);
    runtime.controller.clear_active_round();
    assert!(!runtime.wall_hang_active());
    assert!(!runtime.grapple_mode_active());
    assert!(!runtime.grenade_guidance_active());
}

#[test]
fn classic_console_output_starts_on_a_separate_line() {
    assert_eq!(super::separate_console_output("[FunRounds] mode".into()), "\n[FunRounds] mode");
}

#[test]
fn dodgeball_decoy_tracking_does_not_require_replenishment() {
    use funrounds_core::GrenadeKind;

    let modes = v2::Config::parse(
        r#"{"schema_version":2,"modes":[
            {"id":"unconfigured-replenish","enabled":true,"name":"Dodgeball","description":"No refill",
             "base":{"loadout":{"weapons":{"give":["decoy"]}},"mechanisms":{"dodgeball":true}}},
            {"id":"empty-replenish","enabled":true,"name":"Dodgeball","description":"Empty refill",
             "base":{"loadout":{"weapons":{"give":["decoy"]},"replenish":[]},"mechanisms":{"dodgeball":true}}},
            {"id":"refill-only","enabled":true,"name":"Decoy refill","description":"Independent refill",
             "base":{"loadout":{"weapons":{"give":["decoy"]},"replenish":["decoy"]}}}
        ]}"#,
    )
    .unwrap()
    .modes;

    for mode in &modes[..2] {
        let state = test_mode_state(mode);
        assert!(state.loadout.replenish.is_empty());
        assert_eq!(
            super::grenade_thrown_route(Some(&state), Some(GrenadeKind::Decoy)),
            super::GrenadeThrownRoute {
                track_dodgeball_decoy: true,
                replenish: false,
            }
        );
    }

    assert_eq!(
        super::grenade_thrown_route(Some(&test_mode_state(&modes[2])), Some(GrenadeKind::Decoy)),
        super::GrenadeThrownRoute {
            track_dodgeball_decoy: false,
            replenish: true,
        }
    );
    assert_eq!(
        super::grenade_thrown_route(None, Some(GrenadeKind::Decoy)),
        super::GrenadeThrownRoute::default()
    );
    assert_eq!(
        super::grenade_thrown_route(Some(&test_mode_state(&modes[0])), None),
        super::GrenadeThrownRoute::default()
    );
}

use super::{EngineAction, PendingAction, PendingTakeover, discard_map_effects};

#[test]
fn event_tick_rewinds_do_not_discard_map_state_but_frame_rewinds_do() {
    let mut last = None;
    assert!(!super::observe_lifecycle_tick(&mut last, 1294, None));
    assert!(!super::observe_lifecycle_tick(&mut last, 1293, Some("player_hurt")));
    assert!(!super::observe_lifecycle_tick(&mut last, 1295, Some("weapon_fire")));
    assert_eq!(last, Some(1294));
    assert!(!super::observe_lifecycle_tick(&mut last, 1294, None));
    assert!(!super::observe_lifecycle_tick(&mut last, 1295, None));
    assert!(super::observe_lifecycle_tick(&mut last, 0, None));
    assert_eq!(last, Some(0));
}

#[test]
fn ghost_breath_does_not_require_the_sounds_provider() {
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _reset_imports = install_formal53_imports();
    let source = r#"{
    "modes": [
        {
            "id": "ordinary-test",
            "enabled": true,
            "name": "Ordinary",
            "description": "Can run without Sounds"
        },
        {
            "id": "ghost-test",
            "enabled": true,
            "name": "Ghost",
            "description": "Breath is optional presentation",
            "visual": {
                "ghost": {
                    "breath_interval": 4.0
                }
            }
        }
    ]
}"#;
    let capabilities = funrounds_core::Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        translucent: true,
        ghost_visibility: true,
        ghost_breath: true,
        hide_player_identification: true,
        team_names: true,
        grapple: true,
        ..Default::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "ordinary-test", capabilities);
    let generation = runtime.controller.generation();
    runtime.publish_capabilities();
    runtime.grapple_use_hook_failure("test hook failed");
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
    assert_eq!(runtime.controller.generation(), generation);
    assert!(runtime.effects_ready);
    assert!(runtime.controller.force_next(funrounds_core::NextMode::Id("ghost-test".into())).is_ok());
    assert_eq!(runtime.controller.generation(), generation);
}

#[test]
fn delayed_readiness_preserves_prestart_and_active_capability_loss_restores_owned_settings() {
    use funrounds_core::{Capabilities, Phase};
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _reset_imports = install_formal53_imports();
    let source = r#"{
    "modes": [
        {
            "id": "grapple-test",
            "enabled": true,
            "name": "Grapple",
            "description": "Grapple-dependent test",
            "movement": {
                "grapple": {}
            }
        }
    ]
}"#;
    let caps = Capabilities {
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        bomb_tracking: true,
        grapple: true,
        ..Default::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "grapple-test", caps);
    let key = runtime.controller.round_key(2);
    assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
    runtime.round = None; // Prestart selected the mode, but no round_start yet.
    runtime.prestarted_round = Some(key);
    let generation = runtime.controller.generation();
    runtime.parameters.set_number("mp_give_player_c4", 0.0).unwrap();
    runtime.team_names.set_string("mp_teamname_1", "Special").unwrap();
    runtime.grenade_guidance_probe_ready = true;
    runtime.grenade_guidance_spawn_listener_ready();
    assert!(runtime.controller.capabilities().grenade_guidance);
    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert_eq!(runtime.controller.generation(), generation);
    assert_eq!(runtime.prestarted_round, Some(key));
    assert!(!runtime.parameters.is_restored());
    assert!(runtime.effects_ready);

    runtime.grapple_use_hook_failure("use target hook lost");
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert_ne!(runtime.controller.generation(), generation);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Recovering);
    assert!(!runtime.controller.capabilities().grapple);
    assert!(runtime.controller.capabilities().grenade_guidance);
    assert_eq!(crate::s2sdk::GetConVarValue(76).as_str(), "1");
    assert_eq!(crate::s2sdk::GetConVarValue(99).as_str(), "1");
    assert!(runtime.parameters.is_restored());
    assert!(runtime.team_names.is_restored());
}

#[test]
fn round_selection_uses_readiness_after_cleanup_in_both_directions() {
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, Phase};
    use rand::{SeedableRng, rngs::StdRng};

    let config = parse_test_config(
        r#"{
    "modes": [
        {
            "id": "cleanup-readiness",
            "enabled": true,
            "name": "Cleanup readiness",
            "description": "Selection follows the recovery result"
        }
    ]
}"#,
    )
    .unwrap();
    let capabilities = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        healthshot: true,
        ordinary_chickens: true,
        ..Capabilities::default()
    };
    let mut rng = StdRng::seed_from_u64(19);

    // Cleanup can recover a previously unready runtime; the current round should proceed.
    let ready_after_cleanup = true;
    assert!(!super::round_selection_waits(false, ready_after_cleanup));
    assert!(super::round_selection_waits(true, ready_after_cleanup));
    let mut recovered = RoundController::new(Some(config.clone()), capabilities).unwrap();
    let recovered_key = recovered.round_key(200);
    assert!(recovered.start_round(recovered_key, super::round_selection_waits(false, ready_after_cleanup), &mut rng,));
    assert_eq!(recovered.current_mode().unwrap().id, "cleanup-readiness");

    // Conversely, a failed cleanup must still defer selection even if it was ready beforehand.
    let ready_after_cleanup = false;
    assert!(super::round_selection_waits(false, ready_after_cleanup));
    let mut failed_cleanup = RoundController::new(Some(config), capabilities).unwrap();
    let failed_key = failed_cleanup.round_key(300);
    assert!(failed_cleanup.start_round(failed_key, super::round_selection_waits(false, ready_after_cleanup), &mut rng,));
    assert!(failed_cleanup.current_mode().is_none());
    assert_eq!(failed_cleanup.phase(), Phase::Idle);
}

#[test]
fn new_map_round_boundaries_before_frame_discard_old_state_and_reach_running() {
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, Phase};
    use rand::{SeedableRng, rngs::StdRng};

    let config = parse_test_config(
        r#"{
    "modes": [
        {
            "id": "map-boundary",
            "enabled": true,
            "name": "Map boundary",
            "description": "Synthetic single-mode lifecycle case"
        }
    ]
}"#,
    )
    .unwrap();
    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        helmet: true,
        speed: true,
        ..Capabilities::default()
    };
    for first_event in ["round_prestart", "round_start"] {
        let mut controller = RoundController::new(Some(config.clone()), capabilities).unwrap();
        let mut rng = StdRng::seed_from_u64(1);
        let mut last = Some(10000);
        let old_key = controller.round_key(10000);
        assert!(controller.start_round(old_key, false, &mut rng));
        assert!(controller.freeze_end(old_key));

        assert!(super::observe_lifecycle_tick(&mut last, 1, Some(first_event)));
        controller.reset();
        let new_key = controller.round_key(1);
        assert_ne!(new_key, old_key);
        assert!(!super::observe_lifecycle_tick(&mut last, 1, Some("round_start")));
        assert!(controller.start_round(new_key, false, &mut rng));
        assert_eq!(controller.phase(), Phase::Preparing);
        assert!(!super::observe_lifecycle_tick(&mut last, 1, None));
        assert!(controller.freeze_end(new_key));
        assert_eq!(controller.phase(), Phase::Running);
    }
}

#[test]
fn warmup_reconciliation_registers_late_pawns_after_connection_without_a_live_spawn() {
    let mut players = funrounds_core::PlayerTracker::default();
    assert!(players.connect(4));

    let late_joiner = crate::game::LivePlayer {
        slot: 4,
        controller_handle: 0x4001,
        pawn_handle: 0x4002,
    };
    let identity = players.identity(4);
    assert!(super::warmup_spawn_needed(identity, late_joiner, false, false));

    let identity = players.spawn(4, 120, late_joiner.pawn_handle as u32).unwrap();
    assert!(super::warmup_spawn_needed(Some(identity), late_joiner, false, false));
    assert!(!super::warmup_spawn_needed(Some(identity), late_joiner, true, false));
    assert!(!super::warmup_spawn_needed(Some(identity), late_joiner, false, true));

    let respawned = crate::game::LivePlayer {
        pawn_handle: 0x5002,
        ..late_joiner
    };
    assert!(super::warmup_spawn_needed(Some(identity), respawned, true, true));
}

#[test]
fn mode_listener_demand_uses_only_enabled_resolved_modes() {
    let empty = ModeListenerDemand::from_config(None);
    assert!(!empty.grenade_guidance && !empty.grapple);

    let abilities = r#""movement":{"grapple":{}},"abilities":{"grenade_guidance":{}}"#;
    let plain = r#"{"id":"plain","enabled":true,"name":"Plain","description":"Ordinary mode",
        "movement":{"grapple":false},"abilities":{"grenade_guidance":false}}"#;
    for enabled in [false, true] {
        for (kind, source) in [
            (
                "formal mode inheriting defaults",
                format!(
                    r#"{{"defaults":{{{abilities}}},"modes":[{plain},{{"id":"formal","enabled":{enabled},"name":"Formal","description":"Listener demand"}}]}}"#,
                ),
            ),
            ("warmup", format!(r#"{{"modes":[{plain}],"warmup":{{"enabled":{enabled},{abilities}}}}}"#)),
        ] {
            let config = parse_test_config(&source).unwrap();
            let demand = ModeListenerDemand::from_config(Some(&config));
            assert_eq!((demand.grenade_guidance, demand.grapple), (enabled, enabled), "{kind}");
        }
    }
}

#[test]
fn idle_warmup_grapple_binds_the_observed_spawn_before_requesting_its_hook() {
    use funrounds_core::{Capabilities, Phase, PlayerTracker};
    use std::sync::atomic::Ordering;

    struct ResetImports;
    impl Drop for ResetImports {
        fn drop(&mut self) {
            TAKEOVER_PAWN.store(0, Ordering::Relaxed);
            TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
            TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
            WARMUP_TEST_CVAR_VALUE.lock().unwrap().clear();
            unsafe {
                clear_takeover_imports();
                crate::s2sdk::__s2sdk_IsFakeClient = None;
                crate::s2sdk::__s2sdk_GetClientTeam = None;
            }
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetImports;
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    unsafe {
        crate::s2sdk::__s2sdk_FindConVar = Some(warmup_test_find_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(warmup_test_get_convar);
        crate::s2sdk::__s2sdk_SetConVarValue = Some(warmup_test_set_convar);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        crate::s2sdk::__s2sdk_IsFakeClient = Some(formal53_fake_client);
    }
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);

    let source = r#"{
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Warmup-only grapple"
        }
    ],
    "warmup": {
        "movement": {
            "grapple": {}
        }
    }
}"#;
    let capabilities = Capabilities {
        bomb_tracking: true,
        headshots: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        ammo: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        equipment: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        healthshot: true,
        ordinary_chickens: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "base", capabilities);
    runtime.controller.reset();
    runtime.use_target_hook_ready = false;
    runtime.healthshot = healthshot::State::default();
    runtime.use_target_hook_requested = false;
    runtime.players = PlayerTracker::default();
    runtime.players.connect(2);
    runtime.controllers = HashMap::from([(2, 102)]);

    // The spawn event is observed while the first pawn is not yet resolvable.
    runtime.spawn(2, 22_280, true);
    assert!(runtime.players.pending_identity(2).is_some());
    runtime.sync_warmup(Some(true), 22_280, None);
    assert!(runtime.warmup_active);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.controller.capabilities().grapple);
    assert_eq!(runtime.take_interaction_hook_requests(), (false, false));
    assert!(runtime.players.identity(2).is_none());

    // One frame later the complete pawn/controller chain is live. Binding the
    // pending spawn before the hook probe breaks the Idle -> Warmup dependency loop.
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    assert!(runtime.wants_use_target_hook());
    let live_player = LivePlayer::resolve(2).expect("late pawn became resolvable");
    assert_eq!(runtime.controllers.get(&2), Some(&live_player.controller_handle));
    assert_eq!(live_player.pawn_controller(), Some(live_player.controller_handle));
    let requests = runtime.take_interaction_hook_requests();
    assert!(
        runtime.players.identity(2).is_some(),
        "pending spawn should bind before hook readiness is checked"
    );
    assert_eq!(requests, (false, true));
    let identity = runtime.players.identity(2).expect("observed spawn was bound");
    assert_eq!(identity.pawn_handle, 200);
    assert!(runtime.use_target_probe_ready());

    // Model the successful native registration callback. The hook is now ready,
    // so normal warmup selection must proceed without another player_spawn event.
    runtime.use_target_hook_ready = true;
    assert_eq!(runtime.take_interaction_hook_requests(), (false, false));
    assert!(runtime.faults.enable_grapple());
    runtime.controller.set_capabilities(runtime.faults.capabilities());
    assert!(
        runtime.warmup_activation_available(),
        "missing warmup capabilities: {:?}",
        runtime.controller.config().map(|config| v2::missing_for_warmup(
            runtime.controller.capabilities(),
            &config.warmup.as_ref().unwrap().mode,
            config
        ))
    );
    runtime.sync_warmup(Some(true), 22_281, None);
    assert_eq!(runtime.controller.phase(), Phase::Warmup);
    assert!(test_mode_state(runtime.controller.current_mode().unwrap()).mechanisms.grapple.is_some());
}

#[test]
fn map_change_discards_active_and_retired_entity_snapshots() {
    let mut effects = HashMap::from([(1, "active")]);
    let mut retired_effects = vec!["retired"];
    discard_map_effects(&mut effects, &mut retired_effects);
    assert!(effects.is_empty());
    assert!(retired_effects.is_empty());
}

#[test]
fn failed_retired_restoration_keeps_its_snapshot_for_retry() {
    let mut retained = vec!["mode 37 color"];
    let failed_hold = crate::fault::Fault::mechanism(crate::fault::Mechanism::TargetMovementHold, "could not release pawn movement");
    let result = super::restore_or_retain(&mut retained, 0, |_| Err(failed_hold.clone()));
    assert_eq!(result, Err(failed_hold));
    assert_eq!(retained, ["mode 37 color"]);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::restore_or_retain(&mut retained, 0, |_| panic!("restoration panic"))
        }))
        .is_err()
    );
    assert_eq!(retained, ["mode 37 color"]);
    super::restore_or_retain(&mut retained, 0, |_| Ok(false)).unwrap();
    assert_eq!(retained, ["mode 37 color"]);
    super::restore_or_retain(&mut retained, 0, |_| Ok(true)).unwrap();
    assert!(retained.is_empty());
}

#[test]
fn event_weapon_fallback_matches_supported_inventory_weapons() {
    assert!(super::upgrade_event_weapon("ak47"));
    assert!(super::upgrade_event_weapon("weapon_m4a1_silencer"));
    assert!(super::upgrade_event_weapon("knife"));
    assert!(super::upgrade_event_weapon("knife_t"));
    for protected in ["c4", "healthshot", "unknown", "world"] {
        assert!(!super::upgrade_event_weapon(protected));
    }
    for legal_extra in ["taser", "hegrenade", "flashbang", "smokegrenade", "decoy", "molotov", "incgrenade"] {
        assert!(super::upgrade_event_weapon(legal_extra));
    }
    assert!(super::event_weapon_matches("ak47", "weapon_ak47", 0));
    assert!(super::event_weapon_matches("weapon_ak47", "weapon_ak47", 0));
    assert!(!super::event_weapon_matches("ak47", "weapon_m4a1", 16));
    assert!(!super::event_weapon_matches("ak47", "weapon_knife", 0));
    assert!(super::event_weapon_matches("knife", "weapon_knife", 0));
    assert!(super::event_weapon_matches("knife", "weapon_knife_t", 0));
    assert!(super::event_weapon_matches("knife_t", "weapon_knife", 0));

    for (variant, stock, classname, variant_definition, stock_definition) in [
        ("m4a1_silencer", "m4a1", "weapon_m4a1", 60, 16),
        ("revolver", "deagle", "weapon_deagle", 64, 1),
        ("usp_silencer", "hkp2000", "weapon_hkp2000", 61, 32),
        ("mp5sd", "mp7", "weapon_mp7", 23, 33),
    ] {
        assert!(super::event_weapon_matches(variant, classname, variant_definition));
        assert!(!super::event_weapon_matches(variant, classname, stock_definition));
        assert!(super::event_weapon_matches(stock, classname, stock_definition));
        assert!(!super::event_weapon_matches(stock, classname, variant_definition));
        assert!(!super::event_weapon_matches(variant, classname, u16::MAX));
    }
    assert!(super::event_weapon_matches("weapon_m4a1_silencer", "weapon_m4a1", 60));
    assert!(super::event_weapon_matches("weapon_revolver", "weapon_deagle", 64));
    assert!(!super::event_weapon_matches("weapon_revolver", "weapon_deagle", 1));

    let inventory = [(101, "weapon_ak47".to_owned(), 0), (102, "weapon_glock".to_owned(), 0)];
    assert_eq!(super::unique_event_weapon("ak47", inventory.clone()), Some(101));
    assert_eq!(super::unique_event_weapon("awp", inventory.clone()), None);
    assert_eq!(
        super::unique_event_weapon("ak47", [inventory[0].clone(), (103, "weapon_ak47".to_owned(), 0)]),
        None
    );

    let shared_class_inventory = [(201, "weapon_m4a1".to_owned(), 60), (202, "weapon_m4a1".to_owned(), 16)];
    assert_eq!(super::unique_event_weapon("m4a1_silencer", shared_class_inventory.clone()), Some(201));
    assert_eq!(super::unique_event_weapon("m4a1", shared_class_inventory.clone()), Some(202));
    assert_eq!(
        super::unique_event_weapon("m4a1_silencer", [shared_class_inventory[0].clone(), (203, "weapon_m4a1".to_owned(), 60)],),
        None
    );
    let shared_deagle_inventory = [(211, "weapon_deagle".to_owned(), 1), (212, "weapon_deagle".to_owned(), 64)];
    assert_eq!(super::unique_event_weapon("deagle", shared_deagle_inventory.clone()), Some(211));
    assert_eq!(super::unique_event_weapon("revolver", shared_deagle_inventory), Some(212));
    assert_eq!(super::unique_event_weapon("knife", [(204, "weapon_knife".to_owned(), 0)]), Some(204));
    assert_eq!(super::unique_event_weapon("knife", [(205, "weapon_knife_t".to_owned(), 0)]), Some(205));
    assert_eq!(super::unique_event_weapon("c4", [(206, "weapon_c4".to_owned(), 0)]), None);
    assert_eq!(
        super::unique_event_weapon("hegrenade", [(207, "weapon_hegrenade".to_owned(), 0)]),
        Some(207)
    );
    assert_eq!(super::unique_event_weapon("taser", [(208, "weapon_taser".to_owned(), 0)]), Some(208));
    assert_eq!(
        super::unique_event_weapon("hegrenade", [(209, "weapon_hegrenade".to_owned(), 0)]),
        Some(209)
    );
    assert_eq!(
        super::unique_event_weapon("hegrenade", []),
        None,
        "a consumed grenade is not recreated as a fallback source"
    );
}

#[test]
fn two_queued_upgrade_actions_draw_again_after_the_first_changes_the_tracked_target() {
    use super::{EngineAction, KillWeaponTarget, PreparedEquipmentEffect};
    use funrounds_core::{Capabilities, PlayerTask};
    use rand::SeedableRng;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering},
    };

    static INVENTORY: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    static REMOVED: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    static GRANTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static ACTIVE_WEAPON: AtomicI32 = AtomicI32::new(-1);
    static HEALTHSHOT_REWARD: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn weapons(slot: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(if slot == 2 { INVENTORY.lock().unwrap().clone() } else { Vec::new() })
    }

    unsafe extern "C" fn remove_weapon(slot: i32, handle: i32) {
        if slot == 2 {
            INVENTORY.lock().unwrap().retain(|current| *current != handle);
            REMOVED.lock().unwrap().push(handle);
        }
    }

    unsafe extern "C" fn give_weapon(slot: i32, name: &plugify::Str) -> i32 {
        if slot != 2 {
            return -1;
        }
        let (handle, classname) = match name.as_str() {
            "weapon_taser" => (301, "weapon_taser"),
            "weapon_healthshot" => (301, "weapon_healthshot"),
            "weapon_glock" => (302, "weapon_glock"),
            _ => return -1,
        };
        INVENTORY.lock().unwrap().push(handle);
        GRANTED.lock().unwrap().push(classname.to_owned());
        handle
    }

    unsafe extern "C" fn entity_class(handle: i32) -> plugify::Str {
        plugify::Str::from_str(match handle {
            200 => "player",
            300 | 302 => "weapon_glock",
            301 if HEALTHSHOT_REWARD.load(Ordering::Relaxed) => "weapon_healthshot",
            301 => "weapon_taser",
            303 => "weapon_healthshot",
            _ => "unknown",
        })
    }

    unsafe extern "C" fn entity_valid(handle: i32) -> bool {
        matches!(handle, 102 | 200 | 300 | 301 | 302 | 303)
    }

    unsafe extern "C" fn entity_owner(handle: i32) -> i32 {
        if INVENTORY.lock().unwrap().contains(&handle) { 200 } else { -1 }
    }

    unsafe extern "C" fn item_definition(_: i32) -> u16 {
        0
    }

    unsafe extern "C" fn team(_: i32) -> crate::s2sdk::CSTeam {
        crate::s2sdk::CSTeam::T
    }

    unsafe extern "C" fn select_weapon(slot: i32, handle: i32) {
        if slot == 2 {
            ACTIVE_WEAPON.store(handle, Ordering::Relaxed);
        }
    }

    unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
        if slot == 2 { ACTIVE_WEAPON.load(Ordering::Relaxed) } else { -1 }
    }

    unsafe extern "C" fn schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
        match (entity, class.as_str(), field.as_str()) {
            (_, "CBasePlayerPawn", "m_pItemServices") => 500,
            (500, "CCSPlayer_ItemServices", "m_bHasHelmet") => 1,
            _ => 0,
        }
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(weapons);
        crate::s2sdk::__s2sdk_RemoveWeapon = Some(remove_weapon);
        crate::s2sdk::__s2sdk_GiveNamedItem = Some(give_weapon);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(entity_class);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(entity_valid);
        crate::s2sdk::__s2sdk_GetEntityOwner = Some(entity_owner);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(team);
        crate::s2sdk::__s2sdk_SelectWeapon = Some(select_weapon);
        crate::s2sdk::__s2sdk_GetClientActiveWeapon = Some(active_weapon);
        crate::s2sdk::__s2sdk_GetEntSchema2 = Some(schema);
        crate::effects::__s2sdk_GetWeaponItemDefinition = Some(item_definition);
    }

    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        speed: true,
        helmet: true,
        clear_weapons: true,
        give_weapons: true,
        kill_loadout: true,
        ..Capabilities::default()
    };
    for (reward, classname, has_healthshot) in [
        ("taser", "weapon_taser", false),
        ("healthshot", "weapon_healthshot", false),
        ("healthshot", "weapon_healthshot", true),
    ] {
        HEALTHSHOT_REWARD.store(reward == "healthshot", Ordering::Relaxed);
        *INVENTORY.lock().unwrap() = if has_healthshot { vec![300, 303] } else { vec![300] };
        REMOVED.lock().unwrap().clear();
        GRANTED.lock().unwrap().clear();
        ACTIVE_WEAPON.store(300, Ordering::Relaxed);
        let source = format!(
            r#"{{
    "modes": [
        {{
            "id": "queued-upgrade",
            "enabled": true,
            "name": "Queued upgrade",
            "description": "Dispatch regression",
            "loadout": {{
                "weapons": [
                    "glock",
                    "{reward}"
                ],
                "kill_loadout": {{}}
            }}
        }}
    ]
}}"#
        );
        let mut runtime = running_chicken_runtime_with_capabilities(&source, "queued-upgrade", capabilities);
        let attacker = runtime.players.identity(2).unwrap();
        let live = crate::game::LivePlayer::resolve(2).unwrap();
        let mode = runtime.controller.current_mode().unwrap().clone();
        let identity = attacker;
        let round = runtime.controller.generation();
        let mut attribute_rng = rand::rngs::StdRng::seed_from_u64(1);
        let effect = test_effect(live, identity, round, &mode, test_attributes(&mode, &mut attribute_rng)).unwrap();
        runtime.effects.insert(live.slot, effect);

        let task = PlayerTask { round, player: attacker };
        let fallback = KillWeaponTarget {
            attacker,
            handle: 300,
            classname: "weapon_glock".into(),
            item_definition: 0,
        };
        let queue = [
            EngineAction::Upgrade(task, live, Some(fallback.clone()), test_upgrade_plan(&mode)),
            EngineAction::Upgrade(task, live, Some(fallback.clone()), test_upgrade_plan(&mode)),
        ];
        let mut completed = Vec::new();
        for action in queue {
            let PreparedEquipmentEffect {
                map_epoch,
                mut effect,
                upgrade,
                ..
            } = runtime
                .take_equipment_effect(&action)
                .unwrap()
                .expect("queued kill action prepares an equipment transaction");
            let upgrade = upgrade.expect("kill action carries its selected target");
            completed.push((upgrade.target, upgrade.weapon.clone()));
            let result = effect.replace_upgrade_weapon(upgrade.target, std::slice::from_ref(&upgrade.weapon), || runtime.action_valid(&action));
            assert!(result.is_ok(), "Glock/{reward} replacement transaction failed: {:?}", result.err());
            let _ = runtime.finish_equipment_effect(map_epoch, &action, effect, Ok(result.map(|_| ())));
        }

        assert_eq!(completed, [(300, reward.into()), (301, "glock".into())]);
        assert_eq!(
            *REMOVED.lock().unwrap(),
            if has_healthshot { vec![300, 303, 301] } else { vec![300, 301] }
        );
        assert_eq!(*GRANTED.lock().unwrap(), [classname, "weapon_glock"]);
        assert_eq!(*INVENTORY.lock().unwrap(), [302]);
        assert_eq!(runtime.effects[&2].upgraded_weapon(), Some((302, "weapon_glock".into(), 0)));
    }

    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_RemoveWeapon = None;
        crate::s2sdk::__s2sdk_SelectWeapon = None;
        crate::s2sdk::__s2sdk_GetClientTeam = None;
        crate::s2sdk::__s2sdk_GetEntityOwner = None;
        crate::s2sdk::__s2sdk_GetClientActiveWeapon = None;
        crate::effects::__s2sdk_GetWeaponItemDefinition = None;
    }
    reset_takeover_state();
}

#[test]
fn queued_upgrade_uses_still_owned_deagle_or_knife_after_tracked_gun_disappears() {
    use super::{EngineAction, KillWeaponTarget, prepare_kill_loadout_upgrade};
    use funrounds_core::PlayerTracker;
    use rand::SeedableRng;

    let mut players = PlayerTracker::default();
    assert!(players.connect(2));
    let attacker = players.spawn(2, 1, 0x8000_1100).unwrap();
    let live = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 0x7000_1000,
        pawn_handle: attacker.pawn_handle as i32,
    };
    let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
        .unwrap()
        .generation();
    let task = funrounds_core::PlayerTask { round, player: attacker };
    let mode = parse_test_config(
        r#"{
    "weapon_groups": {"upgrades":["ak47","m4a1"]},
    "modes": [
        {
            "id": "fallback",
            "enabled": true,
            "name": "Saved fallback",
            "description": "Dispatch fallback regression",
            "loadout": {
                "weapons": [
                    "glock",
                    "ak47",
                    "m4a1"
                ],
                "kill_loadout": {"weapons":"@upgrades"}
            }
        }
    ]
}"#,
    )
    .unwrap()
    .modes
    .remove(0);

    let lost_m4 = KillWeaponTarget {
        attacker,
        handle: 0x8100_2200_u32 as i32,
        classname: "weapon_m4a1".into(),
        item_definition: 16,
    };
    let deagle = KillWeaponTarget {
        attacker,
        handle: 0x8100_3300_u32 as i32,
        classname: "weapon_deagle".into(),
        item_definition: 1,
    };
    let deagle_action = EngineAction::Upgrade(task, live, Some(deagle.clone()), test_upgrade_plan(&mode));
    let EngineAction::Upgrade(_, _, fallback, _) = deagle_action else {
        panic!("upgrade action queued")
    };
    let inventory = [deagle.handle];
    let tracked = super::kill_weapon_target_readback_matches(&lost_m4, attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_m4a1", 16)
        .then_some(lost_m4);
    assert!(tracked.is_none(), "dropped tracked gun must not win dispatch priority");
    let fallback = fallback.filter(|target| {
        super::kill_weapon_target_readback_matches(target, attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_deagle", 1)
    });
    let target = tracked.or(fallback).unwrap();
    let upgrade = prepare_kill_loadout_upgrade(&test_upgrade_plan(&mode), &mut rand::rngs::StdRng::seed_from_u64(4), &target).unwrap();
    assert_eq!(upgrade.target, deagle.handle);
    assert_ne!(upgrade.weapon, deagle.classname);

    let knife = KillWeaponTarget {
        attacker,
        handle: 0x8100_5500_u32 as i32,
        classname: "weapon_knife_t".into(),
        item_definition: 0,
    };
    let knife_action = EngineAction::Upgrade(task, live, Some(knife.clone()), test_upgrade_plan(&mode));
    let EngineAction::Upgrade(_, _, fallback, _) = knife_action else {
        panic!("upgrade action queued")
    };
    let knife_owned =
        super::kill_weapon_target_readback_matches(&knife, attacker, true, attacker.pawn_handle as i32, &[knife.handle], "weapon_knife_t", 0);
    let target = fallback.filter(|_| knife_owned).unwrap();
    let upgrade = prepare_kill_loadout_upgrade(&test_upgrade_plan(&mode), &mut rand::rngs::StdRng::seed_from_u64(5), &target).unwrap();
    assert_eq!(upgrade.target, knife.handle);
    assert!(matches!(upgrade.weapon.as_str(), "ak47" | "m4a1"));
}

#[test]
fn saved_kill_weapon_requires_exact_life_handle_owner_inventory_and_variant() {
    use super::{KillWeaponTarget, kill_weapon_target_readback_matches};
    use funrounds_core::PlayerTracker;

    let mut players = PlayerTracker::default();
    assert!(players.connect(2));
    let attacker = players.spawn(2, 1, 0x8000_1100).unwrap();
    let target = KillWeaponTarget {
        attacker,
        handle: 0x8100_2200_u32 as i32,
        classname: "weapon_deagle".into(),
        item_definition: 1,
    };
    let inventory = [target.handle];
    let matches = |attacker, valid, owner, inventory: &[i32], class, definition| {
        kill_weapon_target_readback_matches(&target, attacker, valid, owner, inventory, class, definition)
    };
    assert!(matches(attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_deagle", 1));
    let new_life = players.spawn(2, 2, attacker.pawn_handle).unwrap();
    assert!(!matches(new_life, true, attacker.pawn_handle as i32, &inventory, "weapon_deagle", 1));
    assert!(!matches(attacker, false, attacker.pawn_handle as i32, &inventory, "weapon_deagle", 1));
    assert!(!matches(attacker, true, 0x8000_9900_u32 as i32, &inventory, "weapon_deagle", 1));
    assert!(!matches(attacker, true, attacker.pawn_handle as i32, &[], "weapon_deagle", 1));
    assert!(!matches(attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_revolver", 1));
    assert!(!matches(attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_deagle", 64));
    assert!(!matches(attacker, true, attacker.pawn_handle as i32, &inventory, "weapon_c4", 0));
}

static TAKEOVER_PAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TAKEOVER_OBSERVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TAKEOVER_LIFE_STATE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static TAKEOVER_PLAYER_ALIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TAKEOVER_CONTROLLER_HANDLE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(102);
pub(super) static TAKEOVER_PAWN_CONTROLLER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(102);
static TAKEOVER_TICK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(22280);
static TAKEOVER_HELPER_VALID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TAKEOVER_BUY_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(15.0f32.to_bits());
static TAKEOVER_GAME_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0.0f32.to_bits());
static WARMUP_TEST_CVAR_VALUE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static USE_TARGET_SUPPORT_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static TAKEOVER_HEALTHSHOT_HEALTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100.0f32.to_bits());
static TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static TAKEOVER_HEALTHSHOT_WEAPON: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static TAKEOVER_SECOND_PAWN: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TAKEOVER_CASH: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1_000);
static TAKEOVER_CHICKEN_TARGET: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static TAKEOVER_HEALTH: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);
static TAKEOVER_HEALTH_WRITES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TAKEOVER_WEAPON_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TAKEOVER_WEAPON_SERVICES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TAKEOVER_LAST_WEAPON_SLOT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static TAKEOVER_WEAPON_GRANTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn reset_takeover_state() {
    use std::sync::atomic::Ordering::Relaxed;
    TAKEOVER_PAWN.store(0, Relaxed);
    TAKEOVER_OBSERVER.store(false, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
    TAKEOVER_TICK.store(22280, Relaxed);
    TAKEOVER_HELPER_VALID.store(false, Relaxed);
    TAKEOVER_BUY_TIME.store(15.0f32.to_bits(), Relaxed);
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
    TAKEOVER_HEALTHSHOT_HEALTH.store(100.0f32.to_bits(), Relaxed);
    TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(0, Relaxed);
    TAKEOVER_HEALTHSHOT_WEAPON.store(-1, Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Relaxed);
    TAKEOVER_CASH.store(1_000, Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(-1, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);
    TAKEOVER_HEALTH_WRITES.store(0, Relaxed);
    TAKEOVER_WEAPON_READS.store(0, Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(0, Relaxed);
    TAKEOVER_LAST_WEAPON_SLOT.store(-1, Relaxed);
    TAKEOVER_WEAPON_GRANTS.store(0, Relaxed);
}
static DROP_IN_INVENTORY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DROP_OWNER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static DROP_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0f32.to_bits());
static DROP_WEAPON_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DROP_CLASSNAME_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe extern "C" fn drop_test_classname(handle: i32) -> plugify::Str {
    if handle == 123 {
        DROP_CLASSNAME_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    unsafe { takeover_class(handle) }
}
static USE_BUTTONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "C" fn drop_test_weapons(slot: i32) -> plugify::Arr<i32> {
    DROP_WEAPON_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    plugify::Arr::from(if slot == 2 && DROP_IN_INVENTORY.load(std::sync::atomic::Ordering::Relaxed) {
        vec![123]
    } else {
        Vec::new()
    })
}

unsafe extern "C" fn drop_test_event_string(_: usize, key: &plugify::Str) -> plugify::Str {
    if matches!(key.as_str(), "item" | "weapon") {
        plugify::Str::from_str("weapon_deagle")
    } else {
        plugify::Str::default()
    }
}

unsafe extern "C" fn drop_test_owner(_: i32) -> i32 {
    DROP_OWNER.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn drop_test_scale(_: i32) -> f32 {
    f32::from_bits(DROP_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

unsafe extern "C" fn drop_test_set_scale(_: i32, value: f32) {
    DROP_SCALE.store(value.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

unsafe extern "C" fn use_test_buttons(_: i32, index: i32) -> u64 {
    if index == 0 {
        USE_BUTTONS.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        1 << 5
    }
}

unsafe extern "C" fn takeover_max_clients() -> i32 {
    8
}

unsafe extern "C" fn takeover_in_game(slot: i32) -> bool {
    matches!(slot, 2 | 5 | 7)
}

unsafe extern "C" fn takeover_alive(slot: i32) -> bool {
    if slot == 2 {
        TAKEOVER_PLAYER_ALIVE.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        true
    }
}

unsafe extern "C" fn takeover_health(_: i32) -> i32 {
    TAKEOVER_HEALTH.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn takeover_set_health(_: i32, health: i32) {
    TAKEOVER_HEALTH.store(health, std::sync::atomic::Ordering::Relaxed);
    TAKEOVER_HEALTH_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

unsafe extern "C" fn takeover_armor(_: i32) -> i32 {
    50
}

unsafe extern "C" fn takeover_set_armor(_: i32, _: i32) {}

unsafe extern "C" fn takeover_print(_: &plugify::Str) {}

unsafe extern "C" fn takeover_gravity(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn takeover_speed(_: i32) -> f32 {
    1.0
}

unsafe extern "C" fn takeover_time() -> f32 {
    f32::from_bits(TAKEOVER_GAME_TIME.load(std::sync::atomic::Ordering::Relaxed))
}

unsafe extern "C" fn takeover_team(_: i32) -> crate::s2sdk::CSTeam {
    crate::s2sdk::CSTeam::T
}

unsafe extern "C" fn takeover_entity_origin(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 }
}

unsafe extern "C" fn takeover_entity_velocity(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 400.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn chat_test_time() -> f32 {
    0.0
}

unsafe extern "C" fn takeover_tick() -> i32 {
    TAKEOVER_TICK.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn takeover_game_rules() -> usize {
    1
}

unsafe extern "C" fn takeover_active_weapon(slot: i32) -> i32 {
    if slot == 2 { 123 } else { -1 }
}

unsafe extern "C" fn takeover_entity_owner(handle: i32) -> i32 {
    if handle == 123 || handle == TAKEOVER_HEALTHSHOT_WEAPON.load(std::sync::atomic::Ordering::Relaxed) {
        200
    } else {
        -1
    }
}

unsafe extern "C" fn takeover_weapon_item_definition(handle: i32) -> u16 {
    if handle == 123 { 64 } else { 0 }
}

unsafe extern "C" fn takeover_controller(slot: i32) -> i32 {
    if slot == 2 {
        TAKEOVER_CONTROLLER_HANDLE.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        100 + slot
    }
}

unsafe extern "C" fn takeover_current_pawn(slot: i32) -> usize {
    match slot {
        // These bot slots already own the live pawn; the takeover target's
        // m_hPawn binds later, after the bot_takeover event.
        5 => {
            let second = TAKEOVER_SECOND_PAWN.load(std::sync::atomic::Ordering::Relaxed);
            if second != 0 { second as usize } else { 200 }
        }
        7 => 200,
        2 => TAKEOVER_PAWN.load(std::sync::atomic::Ordering::Relaxed),
        _ => 0,
    }
}

unsafe extern "C" fn takeover_valid(handle: i32) -> bool {
    let chicken = TAKEOVER_CHICKEN_TARGET.load(std::sync::atomic::Ordering::Relaxed);
    let healthshot = TAKEOVER_HEALTHSHOT_WEAPON.load(std::sync::atomic::Ordering::Relaxed);
    handle == TAKEOVER_CONTROLLER_HANDLE.load(std::sync::atomic::Ordering::Relaxed)
        || matches!(handle, 105 | 107 | 123 | 200 | 500)
        || (healthshot != -1 && handle == healthshot)
        || (chicken != -1 && handle == chicken)
        || (handle == 2048 && TAKEOVER_HELPER_VALID.load(std::sync::atomic::Ordering::Relaxed))
}

unsafe extern "C" fn takeover_find_convar(name: &plugify::Str) -> u64 {
    match name.to_string().as_str() {
        "mp_buytime" => 1,
        "healthshot_health" => 2,
        "healthshot_allow_use_at_full" => 3,
        _ => 0,
    }
}

unsafe extern "C" fn takeover_get_convar(handle: u64) -> plugify::Str {
    match handle {
        1 => plugify::Str::from_str(&f32::from_bits(TAKEOVER_BUY_TIME.load(std::sync::atomic::Ordering::Relaxed)).to_string()),
        2 => plugify::Str::from_str(&f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(std::sync::atomic::Ordering::Relaxed)).to_string()),
        3 => plugify::Str::from_str(&TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(std::sync::atomic::Ordering::Relaxed).to_string()),
        _ => plugify::Str::default(),
    }
}

unsafe extern "C" fn takeover_set_convar(handle: u64, value: &plugify::Str, _replicate: bool, _notify: bool) {
    let value = value.to_string();
    match handle {
        1 => {
            let parsed = value.parse::<f32>().expect("test buy-time value is numeric");
            TAKEOVER_BUY_TIME.store(parsed.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
        2 => {
            let parsed = value.parse::<f32>().expect("test healthshot health value is numeric");
            if parsed == 100.0 && TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            TAKEOVER_HEALTHSHOT_HEALTH.store(parsed.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
        3 => {
            let parsed = value.parse::<i32>().expect("test healthshot full-health value is integral");
            TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(parsed, std::sync::atomic::Ordering::Relaxed);
        }
        _ => {}
    }
}

unsafe extern "C" fn warmup_test_find_convar(_: &plugify::Str) -> u64 {
    1
}

unsafe extern "C" fn warmup_test_get_convar(_: u64) -> plugify::Str {
    plugify::Str::from_str(&WARMUP_TEST_CVAR_VALUE.lock().unwrap())
}

unsafe extern "C" fn warmup_test_set_convar(_: u64, value: &plugify::Str, _: bool, _: bool) {
    *WARMUP_TEST_CVAR_VALUE.lock().unwrap() = value.to_string();
}

unsafe extern "C" fn takeover_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn takeover_to_pointer(handle: i32) -> usize {
    handle as usize
}

unsafe extern "C" fn takeover_class(handle: i32) -> plugify::Str {
    let chicken = TAKEOVER_CHICKEN_TARGET.load(std::sync::atomic::Ordering::Relaxed);
    let healthshot = TAKEOVER_HEALTHSHOT_WEAPON.load(std::sync::atomic::Ordering::Relaxed);
    if handle == 123 {
        plugify::Str::from_str("weapon_deagle")
    } else if healthshot != -1 && handle == healthshot {
        plugify::Str::from_str("weapon_healthshot")
    } else if chicken != -1 && handle == chicken {
        plugify::Str::from_str("chicken")
    } else if handle == 200 && TAKEOVER_OBSERVER.load(std::sync::atomic::Ordering::Relaxed) {
        plugify::Str::from_str("CObserverPawn")
    } else {
        plugify::Str::from_str("player")
    }
}

unsafe extern "C" fn takeover_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
    0
}

unsafe extern "C" fn takeover_get_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
    match (entity, class.as_str(), field.as_str()) {
        (_, "CBaseEntity", "m_iMaxHealth") => 100,
        (200, "CBaseEntity", "m_lifeState") => TAKEOVER_LIFE_STATE.load(std::sync::atomic::Ordering::Relaxed),
        (500, "CBaseEntity", "m_iHealth") => 100,
        (500, "CBaseEntity", "m_lifeState") => 0,
        (_, "CBasePlayerPawn", "m_pWeaponServices") => TAKEOVER_WEAPON_SERVICES.load(std::sync::atomic::Ordering::Relaxed) as i64,
        (_, "CBasePlayerPawn", "m_pItemServices") => 500,
        (_, "CCSPlayer_ItemServices", "m_bHasHelmet") => 1,
        (102, "CCSPlayerController", "m_pInGameMoneyServices") => 300,
        (300, "CCSPlayerController_InGameMoneyServices", "m_iAccount") => TAKEOVER_CASH.load(std::sync::atomic::Ordering::Relaxed),
        _ => 0,
    }
}

unsafe extern "C" fn takeover_get_schema_entity_handle(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i32 {
    if class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" {
        let second = TAKEOVER_SECOND_PAWN.load(std::sync::atomic::Ordering::Relaxed);
        if second != 0 && entity as i32 == second {
            105
        } else {
            TAKEOVER_PAWN_CONTROLLER.load(std::sync::atomic::Ordering::Relaxed)
        }
    } else {
        -1
    }
}

unsafe extern "C" fn takeover_set_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, value: i64, _: bool, _: i32) {
    if (entity, class.as_str(), field.as_str()) == (300, "CCSPlayerController_InGameMoneyServices", "m_iAccount") {
        TAKEOVER_CASH.store(value, std::sync::atomic::Ordering::Relaxed);
    }
}

unsafe extern "C" fn takeover_weapons(slot: i32) -> plugify::Arr<i32> {
    TAKEOVER_WEAPON_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    TAKEOVER_LAST_WEAPON_SLOT.store(slot, std::sync::atomic::Ordering::Relaxed);
    let healthshot = TAKEOVER_HEALTHSHOT_WEAPON.load(std::sync::atomic::Ordering::Relaxed);
    plugify::Arr::from(if slot == 2 && healthshot != -1 { vec![healthshot] } else { Vec::new() })
}

unsafe extern "C" fn takeover_grant(_: i32, _: &plugify::Str) -> i32 {
    TAKEOVER_WEAPON_GRANTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    -1
}

unsafe extern "C" fn one_external_chicken(previous: i32, class: &plugify::Str) -> i32 {
    if previous == -1 && class.as_str() == "chicken" { 500 } else { -1 }
}

unsafe extern "C" fn no_external_chickens(_: i32, _: &plugify::Str) -> i32 {
    -1
}

unsafe extern "C" fn discard_client_convar(_: i32, _: u64, _: &plugify::Str) {}

unsafe fn install_takeover_imports() {
    use crate::s2sdk;
    unsafe {
        s2sdk::__s2sdk_FindEntityByClassname = Some(no_external_chickens);
        s2sdk::__s2sdk_SendConVarValue = Some(discard_client_convar);
        s2sdk::__s2sdk_GetMaxClients = Some(takeover_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(takeover_in_game);
        s2sdk::__s2sdk_IsClientAlive = Some(takeover_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(takeover_health);
        s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        s2sdk::__s2sdk_SetClientHealth = Some(takeover_set_health);
        s2sdk::__s2sdk_GetClientArmor = Some(takeover_armor);
        s2sdk::__s2sdk_SetClientArmor = Some(takeover_set_armor);
        s2sdk::__s2sdk_GetClientGravity = Some(takeover_gravity);
        s2sdk::__s2sdk_GetClientSpeed = Some(takeover_speed);
        s2sdk::__s2sdk_GetGameTime = Some(takeover_time);
        s2sdk::__s2sdk_GetGameTickCount = Some(takeover_tick);
        s2sdk::__s2sdk_GetGameRules = Some(takeover_game_rules);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(takeover_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(takeover_current_pawn);
        s2sdk::__s2sdk_GetClientActiveWeapon = Some(takeover_active_weapon);
        s2sdk::__s2sdk_IsValidEntHandle = Some(takeover_valid);
        s2sdk::__s2sdk_GetEntityOwner = Some(takeover_entity_owner);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(takeover_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(takeover_to_pointer);
        s2sdk::__s2sdk_GetEntityClassname = Some(takeover_class);
        s2sdk::__s2sdk_PrintToServer = Some(takeover_print);
        s2sdk::__s2sdk_GetSchemaOffset = Some(takeover_schema_offset);
        s2sdk::__s2sdk_GetEntSchema2 = Some(takeover_get_schema);
        s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(takeover_get_schema_entity_handle);
        s2sdk::__s2sdk_SetEntSchema2 = Some(takeover_set_schema);
        s2sdk::__s2sdk_GetClientWeapons = Some(takeover_weapons);
        s2sdk::__s2sdk_GiveNamedItem = Some(takeover_grant);
        crate::effects::__s2sdk_GetWeaponItemDefinition = Some(takeover_weapon_item_definition);
    }
}

unsafe fn clear_takeover_imports() {
    use crate::s2sdk;
    unsafe {
        s2sdk::__s2sdk_FindEntityByClassname = None;
        s2sdk::__s2sdk_SendConVarValue = None;
        s2sdk::__s2sdk_GetMaxClients = None;
        s2sdk::__s2sdk_IsClientInGame = None;
        s2sdk::__s2sdk_IsClientAlive = None;
        s2sdk::__s2sdk_GetClientHealth = None;
        s2sdk::__s2sdk_SetClientHealth = None;
        s2sdk::__s2sdk_GetClientArmor = None;
        s2sdk::__s2sdk_SetClientArmor = None;
        s2sdk::__s2sdk_GetClientGravity = None;
        s2sdk::__s2sdk_GetClientSpeed = None;
        s2sdk::__s2sdk_GetGameTime = None;
        s2sdk::__s2sdk_GetGameTickCount = None;
        s2sdk::__s2sdk_GetGameRules = None;
        s2sdk::__s2sdk_FindConVar = None;
        s2sdk::__s2sdk_GetConVarValue = None;
        s2sdk::__s2sdk_SetConVarValue = None;
        s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
        s2sdk::__s2sdk_GetClientPawn = None;
        s2sdk::__s2sdk_GetClientActiveWeapon = None;
        s2sdk::__s2sdk_IsValidEntHandle = None;
        s2sdk::__s2sdk_GetEntityOwner = None;
        s2sdk::__s2sdk_EntPointerToEntHandle = None;
        s2sdk::__s2sdk_EntHandleToEntPointer = None;
        s2sdk::__s2sdk_GetEntityClassname = None;
        s2sdk::__s2sdk_PrintToServer = None;
        s2sdk::__s2sdk_GetSchemaOffset = None;
        s2sdk::__s2sdk_GetEntSchema2 = None;
        s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
        s2sdk::__s2sdk_SetEntSchema2 = None;
        s2sdk::__s2sdk_GetClientWeapons = None;
        s2sdk::__s2sdk_GiveNamedItem = None;
        s2sdk::__s2sdk_GetClientTeam = None;
        s2sdk::__s2sdk_GetEntityAbsOrigin = None;
        crate::effects::__s2sdk_GetWeaponItemDefinition = None;
    }
    reset_takeover_state();
}

unsafe extern "C" fn chicken_test_team(slot: i32) -> crate::s2sdk::CSTeam {
    if slot == 2 {
        crate::s2sdk::CSTeam::T
    } else {
        crate::s2sdk::CSTeam::None
    }
}

unsafe extern "C" fn chicken_test_origin(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 }
}

#[test]
fn wood_build_capability_tracks_asset_mounts() {
    use crate::runtime::WOOD_BUILD_ASSETS_PENDING;

    let mut runtime = running_chicken_runtime(include_str!("../../../../../tests/fixtures/configs/minimal.jsonc"), "synthetic");
    runtime.wood_build_runtime_ready = true;
    runtime.capability_reasons.push(WOOD_BUILD_ASSETS_PENDING.into());
    assert!(!runtime.controller.capabilities().wood_build);

    runtime.refresh_wood_build_assets(true);
    assert!(runtime.controller.capabilities().wood_build);
    assert!(!runtime.capability_reasons.iter().any(|reason| reason == WOOD_BUILD_ASSETS_PENDING));

    runtime.refresh_wood_build_assets(false);
    runtime.refresh_wood_build_assets(false);
    assert!(!runtime.controller.capabilities().wood_build);
    assert_eq!(
        runtime
            .capability_reasons
            .iter()
            .filter(|reason| *reason == WOOD_BUILD_ASSETS_PENDING)
            .count(),
        1
    );
}

fn running_chicken_runtime(source: &str, mode: &str) -> Runtime {
    let capabilities = funrounds_core::Capabilities {
        bomb_tracking: true,
        headshots: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        healthshot: true,
        ordinary_chickens: true,
        ..funrounds_core::Capabilities::default()
    };
    running_chicken_runtime_with_capabilities(source, mode, capabilities)
}

#[test]
fn temporary_chicken_routes_enable_the_same_movement_callback_as_chicken_mode() {
    use funrounds_core::Capabilities;

    let capabilities = Capabilities {
        bomb_tracking: true,
        ammo: true,
        clear_weapons: true,
        equipment: true,
        give_weapons: true,
        give_knife: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        chicken_pose: true,
        recipe_on_hurt: true,
        recipe_inspect: true,
        recipe_inspect_target: true,
        target_attack_hold: true,
        ..Capabilities::default()
    };
    let chicken = r#""abilities":{"temporary_chicken":{"duration_seconds":3}},"recipes":{"turn":[{"id":"turn","weight":1,"steps":[{"ability":"temporary_chicken","target":"enemy"}]}]}"#;
    for (recipe, expected) in [
        (r#""abilities":{}"#.into(), false),
        (r#""abilities":{"chicken_pose":true}"#.into(), true),
        (
            format!(
                r#"{chicken},"triggers":{{"on_hurt":{{"source":"enemy_damage","recipe":"turn","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null}}}}"#
            ),
            true,
        ),
        (
            format!(r#"{chicken},"triggers":{{"inspect":{{"with":"knife","recipe":"turn","cooldown_seconds":0,"uses_per_life":null}}}}"#),
            true,
        ),
    ] {
        let source = format!(r#"{{"modes":[{{"id":"test","enabled":true,"name":"Test","description":"Test",{recipe}}}]}}"#);
        let config = parse_test_config(&source).unwrap();
        let missing = v2::missing_for_mode(capabilities, &config.modes[0], &config);
        assert!(missing.is_empty(), "{recipe} mock is missing {missing:?}");
        let mut runtime = running_chicken_runtime_with_capabilities(&source, "test", capabilities);
        assert_eq!(runtime.chicken_motion_active(), expected, "{recipe}");
        runtime.controller.set_enabled(false);
        assert!(!runtime.chicken_motion_active(), "{recipe}");
    }
}

pub(crate) fn test_runtime_on_current_thread() -> Runtime {
    running_chicken_runtime(
        r#"{"schema_version":2,"modes":[{"id":"m","enabled":true,"name":"M","description":"M"}]}"#,
        "m",
    )
}

pub(super) fn running_chicken_runtime_with_capabilities(source: &str, mode: &str, capabilities: funrounds_core::Capabilities) -> Runtime {
    use funrounds_core::v2::RoundController;
    use funrounds_core::{NextMode, PlayerTracker};
    use rand::{SeedableRng, rngs::StdRng};
    use std::{collections::HashMap, path::PathBuf, thread::current};

    let mut controller = RoundController::new(Some(parse_test_config(source).unwrap()), capabilities).unwrap();
    controller.force_next(NextMode::Id(mode.into())).unwrap();
    let mut rng = StdRng::seed_from_u64(1307);
    let round = controller.round_key(1);
    assert!(controller.start_round(round, false, &mut rng));
    assert!(controller.freeze_end(round));
    let mut players = PlayerTracker::default();
    assert!(players.connect(2));
    assert!(players.spawn(2, 1, 200).is_some());

    Runtime {
        listener_demand: ModeListenerDemand::from_config(controller.config()),
        round_demands: controller
            .current_mode()
            .zip(controller.config())
            .map_or_else(Vec::new, |(mode, config)| {
                v2::missing_capabilities_for_mode(v2::Capabilities::default(), mode, config, false)
            }),
        controller,
        config_path: PathBuf::new(),
        i18n_path: PathBuf::new(),
        texts: funrounds_core::TextBundle::embedded("zh-CN").unwrap(),
        pending_texts: None,
        game_thread: current().id(),
        rng,
        last_tick: Some(1),
        round: Some(round),
        round_log: super::RoundLog::default(),
        prestarted_round: Some(round),
        players,
        controllers: HashMap::from([(2, 102)]),
        pending_takeovers: Vec::new(),
        pending: Vec::new(),
        equipment_lifecycle: crate::effects::equipment::EquipmentLifecycle::default(),
        grenade_rain: super::grenade_rain::Rain::default(),
        wood_build: Default::default(),
        wood_build_runtime_ready: false,
        reload_sync: crate::runtime::reload_sync::Reload::default(),
        hud: Default::default(),
        effects: HashMap::new(),
        retired_effects: Vec::new(),
        death_presentation: Default::default(),
        third_person_map_detach_pending: false,
        birth_layers: Default::default(),
        shared_weapon_draws: Default::default(),
        player_weapon_draws: Default::default(),
        parameters: crate::parameters::Parameters::default(),
        mutators: None,
        personal_grants: Default::default(),
        healthshot: healthshot::State::default(),
        ground_reverse: crate::ground_reverse::GroundReverse::default(),
        air_strafe: Default::default(),
        pose_motion: Default::default(),
        player_ground_support: Default::default(),
        player_bunnyhop: Default::default(),
        night_vision: crate::night_vision::NightVision::default(),
        ghost: crate::effects::GhostRuntime::default(),
        silhouette_glow: crate::effects::SilhouetteGlowRuntime::default(),
        identification: crate::identification::Identification::default(),
        team_names: crate::parameters::Parameters::default(),
        last_name: None,
        welcomes: Vec::new(),
        preferences: None,
        effects_ready: true,
        capability_reasons: Vec::new(),
        faults: crate::fault::Faults::new(capabilities),
        team_match: None,
        football: crate::runtime::football::State::default(),
        chrono: Default::default(),
        devour: Default::default(),
        assist: Default::default(),
        weapon_charge: Default::default(),
        fire_rate_cycle_offset: None,
        rewind: Default::default(),
        recipe_hurt: Default::default(),
        rules: Default::default(),
        knife_strikes: Default::default(),
        team_conversions: Default::default(),
        target_attack_callback_attempted: false,
        recoil_impulse: Default::default(),
        team_flash: Default::default(),
        leave_chicken: Default::default(),
        c4_access: crate::runtime::c4_access::State::default(),
        periodic_movement: None,
        money_income: Default::default(),
        respawning: respawn::State::default(),
        bombs: crate::bombs::Bombs::default(),
        carrier_chicken: Default::default(),
        projectiles: crate::projectiles::Projectiles::default(),
        launcher_flights: Default::default(),
        boss: Default::default(),
        hostage_rescue: crate::compat::hostage_rescue::State::default(),
        chickens: crate::chicken_adapter::ChickenAdapter::default(),
        ordinary_chickens: chickens::State::new(true, true),
        use_target_hook_ready: true,
        grapple_bomb_use_ready: true,
        use_target_hook_requested: true,
        use_target_probe_retry_at: 0.0,
        grapple: super::grapple::State::default(),
        grenade_guidance_spawn_listener_available: false,
        grenade_guidance_spawn_listener_requested: false,
        grenade_guidance_spawn_listener_ready: false,
        grenade_guidance_probe_ready: false,
        composed: crate::runtime::composed::State::default(),
        regions: crate::runtime::regions::State::default(),
        shooting: crate::runtime::shooting::State::default(),
        proximity: crate::runtime::proximity::State::default(),
        teamkills: crate::runtime::teamkill::State::default(),
        afterburns: crate::afterburn::Afterburns::default(),
        impacts: Vec::new(),
        chicken_impacts: Vec::new(),
        combat: combat::State::default(),
        suicides: crate::suicide::Suicides::default(),
        death_explosives: suicide::DeathExplosions::default(),
        potato_mines: Default::default(),
        engine_actions: Vec::new(),
        equipment_in_flight: 0,
        settling_loadouts: Vec::new(),
        pending_round_bgm: None,
        prestart_context: None,
        warmup_active: false,
        warmup_activation_pending: false,
        warmup_round_faulted: false,
        round_transition_waiting: false,
        public_properties: public_properties::State::default(),
    }
}

#[test]
fn player_ground_support_attaches_once_only_while_the_mode_is_active() {
    use funrounds_core::Capabilities;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ATTACHED: AtomicUsize = AtomicUsize::new(0);
    static DETACHED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn set(active: bool) -> bool {
        if active { &ATTACHED } else { &DETACHED }.fetch_add(1, Ordering::Relaxed);
        true
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    ATTACHED.store(0, Ordering::Relaxed);
    DETACHED.store(0, Ordering::Relaxed);
    let _imports = unsafe { mock_imports!(imomoe_native_base::__imomoe_native_base_SetPlayerGroundSupport = set;) };
    let source = r#"{
    "modes": [
        {
            "id": "support",
            "enabled": true,
            "name": "Player support",
            "description": "Treat player ground as world",
            "combat": {
                "spawn_protection": false
            },
            "movement": {
                "player_ground_as_world": true
            }
        }
    ]
}"#;
    let caps = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        player_ground_as_world: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "support", caps);
    runtime.sync_player_ground_support(-1);
    assert!(runtime.player_ground_support.is_clean());
    runtime.sync_player_ground_support(1);
    runtime.sync_player_ground_support(2);
    assert!(!runtime.player_ground_support.is_clean());
    assert!(runtime.controller.set_enabled(false));
    runtime.sync_player_ground_support(3);
    runtime.sync_player_ground_support(4);
    assert!(runtime.player_ground_support.is_clean());
    assert_eq!(ATTACHED.load(Ordering::Relaxed), 1);
    assert_eq!(DETACHED.load(Ordering::Relaxed), 1);
}

static GRENADE_GUIDANCE_RUNTIME_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(4.0f32.to_bits());
static GRENADE_GUIDANCE_RUNTIME_X: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static GUIDANCE_VISIBILITY_TRACES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static GRENADE_GUIDANCE_RUNTIME_VELOCITY: std::sync::Mutex<plugify::Vec3> = std::sync::Mutex::new(plugify::Vec3 { x: 0.0, y: 200.0, z: 0.0 });
static GRENADE_GUIDANCE_RUNTIME_FUSE: std::sync::Mutex<f64> = std::sync::Mutex::new(5.0);
static GRENADE_GUIDANCE_RUNTIME_THROWER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);

unsafe extern "C" fn grenade_guidance_runtime_max_clients() -> i32 {
    3
}

unsafe extern "C" fn grenade_guidance_runtime_in_game(slot: i32) -> bool {
    matches!(slot, 1 | 2)
}

unsafe extern "C" fn grenade_guidance_runtime_alive(slot: i32) -> bool {
    matches!(slot, 1 | 2)
}

unsafe extern "C" fn grenade_guidance_runtime_team(slot: i32) -> crate::s2sdk::CSTeam {
    match slot {
        1 => crate::s2sdk::CSTeam::T,
        2 => crate::s2sdk::CSTeam::CT,
        _ => crate::s2sdk::CSTeam::None,
    }
}

unsafe extern "C" fn grenade_guidance_runtime_controller(slot: i32) -> i32 {
    100 + slot
}

unsafe extern "C" fn grenade_guidance_runtime_pawn(slot: i32) -> usize {
    1100 + slot as usize
}

unsafe extern "C" fn grenade_guidance_runtime_pointer_to_handle(pointer: usize) -> i32 {
    match pointer {
        1101 => 100,
        1102 => 200,
        900 => -800,
        _ => -1,
    }
}

unsafe extern "C" fn grenade_guidance_runtime_handle_to_pointer(handle: i32) -> usize {
    match handle {
        100 => 1101,
        200 => 1102,
        -800 => 900,
        _ => 0,
    }
}

unsafe extern "C" fn grenade_guidance_runtime_valid(handle: i32) -> bool {
    matches!(handle, 101 | 102 | 100 | 200 | -800)
}

unsafe extern "C" fn grenade_guidance_runtime_class(handle: i32) -> plugify::Str {
    plugify::Str::from_str(match handle {
        -800 => "hegrenade_projectile",
        100 | 200 => "player",
        _ => "",
    })
}

unsafe extern "C" fn grenade_guidance_runtime_get_entity(pointer: usize, class: &plugify::Str, member: &plugify::Str, _: i32) -> i32 {
    match (class.as_str(), member.as_str(), pointer) {
        ("CBaseGrenade", "m_hThrower", 900) => GRENADE_GUIDANCE_RUNTIME_THROWER.load(std::sync::atomic::Ordering::Relaxed),
        ("CBasePlayerPawn", "m_hController", 1101) => 101,
        ("CBasePlayerPawn", "m_hController", 1102) => 102,
        _ => -1,
    }
}

unsafe extern "C" fn grenade_guidance_runtime_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
    0
}

unsafe extern "C" fn grenade_guidance_runtime_get_fuse(pointer: usize, class: &plugify::Str, member: &plugify::Str, _: i32) -> f64 {
    assert_eq!(pointer, 900);
    assert_eq!(class.as_str(), "CBaseCSGrenadeProjectile");
    assert_eq!(member.as_str(), "m_flDetonateTime");
    *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap()
}

unsafe extern "C" fn grenade_guidance_runtime_set_fuse(pointer: usize, class: &plugify::Str, member: &plugify::Str, value: f64, _: bool, _: i32) {
    assert_eq!(pointer, 900);
    assert_eq!(class.as_str(), "CBaseCSGrenadeProjectile");
    assert_eq!(member.as_str(), "m_flDetonateTime");
    *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = f64::from(value as f32);
}

unsafe extern "C" fn grenade_guidance_runtime_origin(handle: i32) -> plugify::Vec3 {
    assert_eq!(handle, -800);
    plugify::Vec3 {
        x: GRENADE_GUIDANCE_RUNTIME_X.load(std::sync::atomic::Ordering::Relaxed) as f32,
        y: 0.0,
        z: 0.0,
    }
}

unsafe extern "C" fn grenade_guidance_runtime_velocity(handle: i32) -> plugify::Vec3 {
    assert_eq!(handle, -800);
    *GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap()
}

unsafe extern "C" fn grenade_guidance_runtime_set_velocity(handle: i32, value: &plugify::Vec3) {
    assert_eq!(handle, -800);
    *GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap() = *value;
}

unsafe extern "C" fn grenade_guidance_runtime_feet(slot: i32) -> plugify::Vec3 {
    assert_eq!(slot, 2);
    plugify::Vec3 { x: 100.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn grenade_guidance_runtime_eyes(slot: i32) -> plugify::Vec3 {
    assert_eq!(slot, 2);
    plugify::Vec3 { x: 100.0, y: 0.0, z: 64.0 }
}

unsafe extern "C" fn grenade_guidance_runtime_first_entity() -> i32 {
    -800
}

unsafe extern "C" fn grenade_guidance_runtime_next_entity(_: i32) -> i32 {
    -1
}

unsafe extern "C" fn grenade_guidance_runtime_trace(
    start: &plugify::Vec3,
    end: &plugify::Vec3,
    _: i32,
    _: i32,
    position: &mut plugify::Vec3,
    fraction: &mut f64,
    hit: &mut bool,
    entity: &mut i32,
    start_solid: &mut bool,
) -> bool {
    GUIDANCE_VISIBILITY_TRACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *position = *end;
    *hit = start.x < 0.0;
    *fraction = if *hit { 0.5 } else { 1.0 };
    *entity = -1;
    *start_solid = false;
    *hit
}

unsafe extern "C" fn grenade_guidance_runtime_time() -> f32 {
    f32::from_bits(GRENADE_GUIDANCE_RUNTIME_TIME.load(std::sync::atomic::Ordering::Relaxed))
}

unsafe extern "C" fn grenade_guidance_runtime_tick() -> i32 {
    10
}

struct ResetGrenadeGuidanceRuntimeImports;

impl Drop for ResetGrenadeGuidanceRuntimeImports {
    fn drop(&mut self) {
        GRENADE_GUIDANCE_RUNTIME_TIME.store(4.0f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
        GRENADE_GUIDANCE_RUNTIME_THROWER.store(100, std::sync::atomic::Ordering::Relaxed);
        *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 5.0;
        GRENADE_GUIDANCE_RUNTIME_X.store(0, std::sync::atomic::Ordering::Relaxed);
        *GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap() = plugify::Vec3 { x: 0.0, y: 200.0, z: 0.0 };
        unsafe {
            crate::s2sdk::__s2sdk_GetMaxClients = None;
            crate::s2sdk::__s2sdk_IsClientInGame = None;
            crate::s2sdk::__s2sdk_IsClientAlive = None;
            crate::s2sdk::__s2sdk_GetClientTeam = None;
            crate::s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            crate::s2sdk::__s2sdk_GetClientPawn = None;
            crate::s2sdk::__s2sdk_IsValidEntHandle = None;
            crate::s2sdk::__s2sdk_EntPointerToEntHandle = None;
            crate::s2sdk::__s2sdk_EntHandleToEntPointer = None;
            crate::s2sdk::__s2sdk_GetEntityClassname = None;
            crate::s2sdk::__s2sdk_GetSchemaOffset = None;
            crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
            crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = None;
            crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
            crate::s2sdk::__s2sdk_GetEntityAbsOrigin = None;
            crate::s2sdk::__s2sdk_GetEntityAbsVelocity = None;
            crate::s2sdk::__s2sdk_SetEntityAbsVelocity = None;
            crate::s2sdk::__s2sdk_GetClientAbsOrigin = None;
            crate::s2sdk::__s2sdk_GetClientEyePosition = None;
            crate::s2sdk::__s2sdk_GetFirstActiveEntity = None;
            crate::s2sdk::__s2sdk_GetNextActiveEntity = None;
            crate::s2sdk::__s2sdk_TraceLine = None;
            crate::s2sdk::__s2sdk_GetGameTime = None;
            crate::s2sdk::__s2sdk_GetGameTickCount = None;
        }
    }
}

fn associated_grenade_guidance_runtime() -> Runtime {
    associated_grenade_guidance_runtime_with_fuse("")
}

fn associated_grenade_guidance_runtime_with_fuse(fuse: &str) -> Runtime {
    use crate::runtime::proximity::SpawnObservation;
    use funrounds_core::{Capabilities, GrenadeKind};

    install_grenade_guidance_runtime_imports();
    let config = format!(
        r#"{{"modes":[{{
            "id":"he-guidance-zero-delta",
            "enabled":true,"name":"HE guidance zero delta",
            "description":"The first associated update may share spawn game time",
            "abilities": {{
                {fuse}
                "grenade_guidance":{{}},
                "proximity_fuse":{{"radius":10.0,"grenades":["hegrenade"]}}
            }}
        }}]}}"#
    );
    let capabilities = Capabilities {
        grenade_guidance: true,
        random_grenade_fuse: true,
        he_dud_conversion: true,
        proximity_he: true,
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        ..Capabilities::default()
    };
    let parsed = parse_test_config(&config).unwrap();
    assert_eq!(parsed.modes[0].id, "he-guidance-zero-delta");
    assert!(
        v2::supports_mode(capabilities, &parsed.modes[0], &parsed),
        "missing {:?}",
        v2::missing_for_mode(capabilities, &parsed.modes[0], &parsed)
    );
    let mut runtime = running_chicken_runtime_with_capabilities(&config, "he-guidance-zero-delta", capabilities);
    runtime.grenade_guidance_spawn_listener_ready = true;
    assert!(runtime.players.connect(1));
    runtime.players.spawn(1, 1, 100).unwrap();
    runtime.controllers.insert(1, 101);
    runtime.sync_grenade_guidance_spawn_epoch();
    runtime.observe_proximity_throw(1, Some(GrenadeKind::He));
    let epoch = crate::GRENADE_GUIDANCE_SPAWN_EPOCH.load(std::sync::atomic::Ordering::Acquire);

    runtime.update_proximity_with_spawned_entities(
        12,
        &[SpawnObservation {
            handle: -800,
            tick: 10,
            epoch,
            game_time: 4.0,
        }],
    );
    runtime
}

fn install_grenade_guidance_runtime_imports() {
    crate::test_support::init_plugify_strings();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.0f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 5.0;
    unsafe {
        crate::s2sdk::__s2sdk_GetMaxClients = Some(grenade_guidance_runtime_max_clients);
        crate::s2sdk::__s2sdk_IsClientInGame = Some(grenade_guidance_runtime_in_game);
        crate::s2sdk::__s2sdk_IsClientAlive = Some(grenade_guidance_runtime_alive);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(grenade_guidance_runtime_team);
        crate::s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(grenade_guidance_runtime_controller);
        crate::s2sdk::__s2sdk_GetClientPawn = Some(grenade_guidance_runtime_pawn);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(grenade_guidance_runtime_valid);
        crate::s2sdk::__s2sdk_EntPointerToEntHandle = Some(grenade_guidance_runtime_pointer_to_handle);
        crate::s2sdk::__s2sdk_EntHandleToEntPointer = Some(grenade_guidance_runtime_handle_to_pointer);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(grenade_guidance_runtime_class);
        crate::s2sdk::__s2sdk_GetSchemaOffset = Some(grenade_guidance_runtime_schema_offset);
        crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(grenade_guidance_runtime_get_entity);
        crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(grenade_guidance_runtime_get_fuse);
        crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(grenade_guidance_runtime_set_fuse);
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(grenade_guidance_runtime_origin);
        crate::s2sdk::__s2sdk_GetEntityAbsVelocity = Some(grenade_guidance_runtime_velocity);
        crate::s2sdk::__s2sdk_SetEntityAbsVelocity = Some(grenade_guidance_runtime_set_velocity);
        crate::s2sdk::__s2sdk_GetClientAbsOrigin = Some(grenade_guidance_runtime_feet);
        crate::s2sdk::__s2sdk_GetClientEyePosition = Some(grenade_guidance_runtime_eyes);
        crate::s2sdk::__s2sdk_GetFirstActiveEntity = Some(grenade_guidance_runtime_first_entity);
        crate::s2sdk::__s2sdk_GetNextActiveEntity = Some(grenade_guidance_runtime_next_entity);
        crate::s2sdk::__s2sdk_TraceLine = Some(grenade_guidance_runtime_trace);
        crate::s2sdk::__s2sdk_GetGameTime = Some(grenade_guidance_runtime_time);
        crate::s2sdk::__s2sdk_GetGameTickCount = Some(grenade_guidance_runtime_tick);
    }
}

#[test]
fn associated_random_he_keeps_its_deadline_after_the_thrower_disconnects() {
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let mut runtime = associated_grenade_guidance_runtime_with_fuse(r#""random_grenade_fuse":{"short_seconds":[0.6],"guidance_first":false},"#);
    runtime.engine_actions.clear();
    assert!(runtime.players.disconnect(1));
    GRENADE_GUIDANCE_RUNTIME_THROWER.store(-1, Relaxed);
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.7f32.to_bits(), Relaxed);
    runtime.update_proximity_with_spawned_entities(13, &[]);
    let action = runtime
        .engine_actions
        .iter()
        .find_map(|action| match action {
            super::EngineAction::RandomGrenadeFuse(action) => Some(*action),
            _ => None,
        })
        .expect("the exact native HE is still due");
    assert!(runtime.random_grenade_fuse_action_valid(action));
    assert!(
        !runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, super::EngineAction::GrenadeGuidance(_)))
    );
}

#[test]
fn late_he_acquisition_does_not_retroactively_pause_a_due_random_fuse() {
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    GRENADE_GUIDANCE_RUNTIME_X.store(-40, Relaxed);
    let mut runtime = associated_grenade_guidance_runtime_with_fuse(r#""random_grenade_fuse":{"short_seconds":[0.25],"guidance_first":true},"#);
    assert!(runtime.engine_actions.is_empty());

    GRENADE_GUIDANCE_RUNTIME_X.store(40, Relaxed);
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.25f32.to_bits(), Relaxed);
    runtime.update_proximity_with_spawned_entities(13, &[]);
    assert!(runtime.engine_actions.iter().any(|action| match action {
        EngineAction::RandomGrenadeFuse(action) => runtime.random_grenade_fuse_action_valid(*action),
        _ => false,
    }));
    assert!(!runtime.grenade_guidance_action_valid(queued_grenade_guidance_action(&runtime)));
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 5.0);
}

#[test]
fn losing_he_lock_resumes_the_native_and_random_countdowns() {
    use crate::runtime::proximity;
    use std::{cell::RefCell, sync::atomic::Ordering::Relaxed};

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let runtime = RefCell::new(associated_grenade_guidance_runtime_with_fuse(
        r#""random_grenade_fuse":{"short_seconds":[0.75],"guidance_first":true},"#,
    ));
    let action = queued_grenade_guidance_action(&runtime.borrow());
    proximity::execute_guidance(
        action,
        |action| runtime.borrow().grenade_guidance_action_valid(action),
        || runtime.borrow_mut().confirm_grenade_guidance_fuse_pause(action),
    )
    .unwrap();
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 13.5);

    GRENADE_GUIDANCE_RUNTIME_X.store(-40, Relaxed);
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.25f32.to_bits(), Relaxed);
    runtime.borrow_mut().engine_actions.clear();
    runtime.borrow_mut().update_proximity_with_spawned_entities(13, &[]);
    let adjust = match runtime.borrow().engine_actions.as_slice() {
        [EngineAction::RandomGrenadeFuse(action)] => *action,
        _ => panic!("searching should release the extra native hold"),
    };
    proximity::execute_random_grenade_fuse(
        adjust,
        |action| runtime.borrow().random_grenade_fuse_action_valid(action),
        |handle| runtime.borrow_mut().complete_random_grenade_fuse(adjust, handle),
    )
    .unwrap();
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 5.25);

    // The last tracking interval was paused; the 0.75 second draw expires
    // at 5.00, rather than 4.75 or the native backup deadline of 5.25.
    for (tick, now, due) in [(14, 4.75_f32, false), (15, 5.0, true)] {
        GRENADE_GUIDANCE_RUNTIME_TIME.store(now.to_bits(), Relaxed);
        let mut runtime = runtime.borrow_mut();
        runtime.engine_actions.clear();
        runtime.update_proximity_with_spawned_entities(tick, &[]);
        assert_eq!(
            runtime
                .engine_actions
                .iter()
                .any(|action| matches!(action, EngineAction::RandomGrenadeFuse(_))),
            due
        );
    }
}

#[test]
fn late_relock_holds_the_already_owned_random_deadline_before_it_can_expire() {
    use crate::runtime::proximity;
    use std::{cell::RefCell, sync::atomic::Ordering::Relaxed};

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    GRENADE_GUIDANCE_RUNTIME_X.store(-40, Relaxed);
    let runtime = RefCell::new(associated_grenade_guidance_runtime_with_fuse(
        r#""random_grenade_fuse":{"short_seconds":[2.0],"guidance_first":true},"#,
    ));
    let adjustment = runtime.borrow_mut().take_immediate_random_grenade_fuses().pop().unwrap();
    let adjust = |action| {
        proximity::execute_random_grenade_fuse(
            action,
            |action| runtime.borrow().random_grenade_fuse_action_valid(action),
            |handle| runtime.borrow_mut().complete_random_grenade_fuse(action, handle),
        )
        .unwrap();
    };
    adjust(adjustment);
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 6.0);

    GRENADE_GUIDANCE_RUNTIME_X.store(40, Relaxed);
    GRENADE_GUIDANCE_RUNTIME_TIME.store(5.995f32.to_bits(), Relaxed);
    runtime.borrow_mut().update_proximity_with_spawned_entities(13, &[]);
    let (steer, adjustment) = match runtime.borrow().engine_actions.as_slice() {
        [EngineAction::GrenadeGuidance(steer), EngineAction::RandomGrenadeFuse(adjustment)] => (*steer, *adjustment),
        _ => panic!("late acquisition must also queue a native deadline hold"),
    };
    proximity::execute_guidance(steer, |action| runtime.borrow().grenade_guidance_action_valid(action), || false).unwrap();
    adjust(adjustment);
    assert!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() > 6.01);

    GRENADE_GUIDANCE_RUNTIME_TIME.store(6.01f32.to_bits(), Relaxed);
    runtime.borrow_mut().engine_actions.clear();
    runtime.borrow_mut().update_proximity_with_spawned_entities(14, &[]);
    assert!(
        runtime
            .borrow()
            .grenade_guidance_action_valid(queued_grenade_guidance_action(&runtime.borrow()))
    );

    runtime.borrow_mut().stop_grenade_guidance_for_cleanup();
    let mut action = runtime.borrow_mut().take_grenade_guidance_fuse_restore_actions().pop().unwrap();
    proximity::execute_guidance_fuse_restore(&mut action, |action| runtime.borrow().grenade_guidance_fuse_restore_action_valid(action)).unwrap();
    assert_eq!(
        *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(),
        5.0,
        "restore the original native deadline, not the randomized deadline"
    );
}

#[test]
fn completing_a_timed_native_detonation_does_not_queue_projectile_removal() {
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let mut runtime = associated_grenade_guidance_runtime_with_fuse(r#""random_grenade_fuse":{"short_seconds":[0.6],"guidance_first":false},"#);
    runtime.engine_actions.clear();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.7f32.to_bits(), Relaxed);
    runtime.update_proximity_with_spawned_entities(13, &[]);
    let action = runtime
        .engine_actions
        .iter()
        .find_map(|action| match action {
            super::EngineAction::RandomGrenadeFuse(action) => Some(*action),
            _ => None,
        })
        .expect("the native grenade fuse is due");

    assert!(runtime.complete_random_grenade_fuse(action, -1));
    assert!(!runtime.random_grenade_fuse_action_valid(action));
    // A native projectile can remain alive while its effect is active.
    assert!(runtime.projectiles.cleanup_actions().is_empty());
}

#[test]
fn guided_zero_fuse_waits_for_actual_steering_to_yield() {
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let mut runtime = associated_grenade_guidance_runtime_with_fuse(r#""random_grenade_fuse":{"short_seconds":[0.0],"guidance_first":true},"#);
    assert!(runtime.grenade_guidance_action_valid(queued_grenade_guidance_action(&runtime)));
    assert!(
        !runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, super::EngineAction::RandomGrenadeFuse(_)))
    );
    runtime.engine_actions.clear();
    assert!(runtime.players.disconnect(1));
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.25f32.to_bits(), Relaxed);
    runtime.update_proximity_with_spawned_entities(13, &[]);
    assert!(runtime.engine_actions.iter().any(|action| match action {
        super::EngineAction::RandomGrenadeFuse(action) => runtime.random_grenade_fuse_action_valid(*action),
        _ => false,
    }));
}

#[test]
fn guidance_uses_the_current_lease_before_a_short_fuse_extends_it() {
    use crate::runtime::proximity;
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let runtime = std::cell::RefCell::new(associated_grenade_guidance_runtime_with_fuse(
        r#""random_grenade_fuse":{"short_seconds":[4.0],"guidance_first":true},"#,
    ));
    let initial = runtime.borrow_mut().take_immediate_random_grenade_fuses().pop().unwrap();
    let execute = |action| {
        proximity::execute_random_grenade_fuse(
            action,
            |action| runtime.borrow().random_grenade_fuse_action_valid(action),
            |handle| runtime.borrow_mut().complete_random_grenade_fuse(action, handle),
        )
        .unwrap();
    };
    execute(initial);
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 8.0);
    runtime.borrow_mut().engine_actions.clear();
    // The old target task no longer matches, but the current target can be selected anew.
    runtime.borrow_mut().players.spawn(2, 2, 200).unwrap();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.25f32.to_bits(), Relaxed);
    runtime.borrow_mut().update_proximity_with_spawned_entities(13, &[]);
    let (steering, extend) = match runtime.borrow().engine_actions.as_slice() {
        [
            super::EngineAction::GrenadeGuidance(steering),
            super::EngineAction::RandomGrenadeFuse(extend),
        ] => (*steering, *extend),
        _ => panic!("expected steering then one deadline extension"),
    };
    assert!(runtime.borrow().grenade_guidance_action_valid(steering));
    execute(extend);
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 8.25);
}

#[test]
fn refused_first_random_fuse_extension_retries_without_adopting_a_foreign_write() {
    use crate::s2sdk;
    use std::cell::RefCell;
    use std::sync::atomic::Ordering::Relaxed;

    unsafe extern "C" fn refuse_extension(_: usize, _: &plugify::Str, _: &plugify::Str, _: f64, _: bool, _: i32) {}
    unsafe extern "C" fn foreign_extension(_: usize, _: &plugify::Str, _: &plugify::Str, _: f64, _: bool, _: i32) {
        *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 5.5;
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (foreign_during_write, foreign_between_ticks) in [(false, false), (true, false), (false, true)] {
        let _reset = ResetGrenadeGuidanceRuntimeImports;
        let runtime = RefCell::new(associated_grenade_guidance_runtime_with_fuse(
            r#""random_grenade_fuse":{"long_seconds":[4.0],"guidance_first":false},"#,
        ));
        let initial = runtime.borrow_mut().take_immediate_random_grenade_fuses().pop().unwrap();
        let execute = |action| {
            super::proximity::execute_random_grenade_fuse(
                action,
                |action| runtime.borrow().random_grenade_fuse_action_valid(action),
                |handle| runtime.borrow_mut().complete_random_grenade_fuse(action, handle),
            )
            .unwrap();
        };
        unsafe {
            s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(if foreign_during_write { foreign_extension } else { refuse_extension });
        }
        execute(initial);
        assert_eq!(
            *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(),
            if foreign_during_write { 5.5 } else { 5.0 }
        );
        if foreign_between_ticks {
            *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 5.5;
        }

        runtime.borrow_mut().engine_actions.clear();
        GRENADE_GUIDANCE_RUNTIME_TIME.store(4.25f32.to_bits(), Relaxed);
        runtime.borrow_mut().update_proximity_with_spawned_entities(13, &[]);
        let retry = runtime.borrow().engine_actions.iter().find_map(|action| match action {
            super::EngineAction::RandomGrenadeFuse(action) => Some(*action),
            _ => None,
        });
        if foreign_during_write || foreign_between_ticks {
            assert!(retry.is_none(), "must not replace a foreign deadline");
        } else {
            unsafe { s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(grenade_guidance_runtime_set_fuse) };
            execute(retry.expect("unchanged native deadline must retry"));
            assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 8.0);
        }
    }
}

fn queued_grenade_guidance_action(runtime: &Runtime) -> super::proximity::GuidanceAction {
    runtime
        .engine_actions
        .iter()
        .find_map(|action| match action {
            super::EngineAction::GrenadeGuidance(action) => Some(*action),
            _ => None,
        })
        .expect("closed spawn/throw association should queue HE guidance")
}

#[test]
fn same_tick_he_spawn_association_queues_a_valid_zero_delta_pause_action() {
    use crate::runtime::proximity;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let runtime = associated_grenade_guidance_runtime();
    let action = queued_grenade_guidance_action(&runtime);
    assert!(
        runtime.grenade_guidance_action_valid(action),
        "the immediate zero-delta action remains current"
    );

    let runtime = std::cell::RefCell::new(runtime);
    proximity::execute_guidance(
        action,
        |action| runtime.borrow().grenade_guidance_action_valid(action),
        || runtime.borrow_mut().confirm_grenade_guidance_fuse_pause(action),
    )
    .unwrap();
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 13.5);

    let mut runtime = runtime.into_inner();
    runtime.engine_actions.clear();
    runtime.players.spawn(2, 2, 200).unwrap();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.1f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    runtime.update_proximity_with_spawned_entities(13, &[]);
    let stale_target_action = queued_grenade_guidance_action(&runtime);
    assert!(runtime.grenade_guidance_action_valid(stale_target_action));
    runtime.players.spawn(2, 3, 200).unwrap();
    assert!(!runtime.check_grenade_guidance_action(stale_target_action, true));
    runtime.engine_actions.clear();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.2f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    runtime.update_proximity_with_spawned_entities(14, &[]);
    let retargeted_action = queued_grenade_guidance_action(&runtime);
    assert!(runtime.grenade_guidance_action_valid(retargeted_action));

    runtime.engine_actions.clear();
    runtime.players.spawn(1, 2, 100).unwrap();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(6.0f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    runtime.update_proximity_with_spawned_entities(15, &[]);
    let mut restore = runtime
        .engine_actions
        .iter()
        .find_map(|action| match action {
            super::EngineAction::GrenadeGuidanceFuseRestore(action) => Some(*action),
            _ => None,
        })
        .expect("stale proximity source must retain fuse recovery after the thrower life changes");
    assert!(runtime.grenade_guidance_fuse_restore_action_valid(restore));
    let runtime = std::cell::RefCell::new(runtime);
    proximity::execute_guidance_fuse_restore(&mut restore, |action| runtime.borrow().grenade_guidance_fuse_restore_action_valid(action)).unwrap();
    runtime.borrow_mut().complete_grenade_guidance_fuse_restore(restore);
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 7.0);
}

#[test]
fn he_searches_through_cover_reacquires_and_spends_only_the_original_guidance_budget() {
    use crate::runtime::proximity;
    use std::{cell::RefCell, sync::atomic::Ordering::Relaxed};

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    GRENADE_GUIDANCE_RUNTIME_X.store(-40, Relaxed);
    let runtime = RefCell::new(associated_grenade_guidance_runtime());
    unsafe extern "C" fn refuse_restore(_: usize, _: &plugify::Str, _: &plugify::Str, _: f64, _: bool, _: i32) {}
    let fuse = || *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap();
    let steering_queued = || {
        runtime
            .borrow()
            .engine_actions
            .iter()
            .any(|a| matches!(a, EngineAction::GrenadeGuidance(_)))
    };
    let update = |tick, now: f32, x| {
        GRENADE_GUIDANCE_RUNTIME_TIME.store(now.to_bits(), Relaxed);
        GRENADE_GUIDANCE_RUNTIME_X.store(x, Relaxed);
        let mut runtime = runtime.borrow_mut();
        runtime.engine_actions.clear();
        runtime.update_proximity_with_spawned_entities(tick, &[]);
    };
    let steer = || {
        let action = queued_grenade_guidance_action(&runtime.borrow());
        proximity::execute_guidance(
            action,
            |action| runtime.borrow_mut().check_grenade_guidance_action(action, true),
            || runtime.borrow_mut().confirm_grenade_guidance_fuse_pause(action),
        )
        .unwrap();
    };
    let resume = || {
        let mut action = runtime.borrow_mut().take_grenade_guidance_fuse_restore_actions().pop().unwrap();
        assert!(runtime.borrow().grenade_guidance_fuse_restore_action_valid(action));
        let result =
            proximity::execute_guidance_fuse_restore(&mut action, |action| runtime.borrow().grenade_guidance_fuse_restore_action_valid(action));
        match result {
            Ok(()) => runtime.borrow_mut().complete_grenade_guidance_fuse_restore(action),
            Err(error) => {
                assert_eq!(error.scope, crate::fault::Scope::Operation("grenade_guidance.restore"));
                runtime.borrow_mut().retry_grenade_guidance_fuse_restore(action);
            }
        }
    };

    assert!(!steering_queued());
    assert_eq!(fuse(), 5.0, "no spawn target: the native timer is left alone");
    update(13, 4.25, 20);
    steer();
    assert_eq!(fuse(), 13.25);
    assert!(GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap().x > 0.0);

    update(14, 4.375, 25);
    GUIDANCE_VISIBILITY_TRACES.store(0, Relaxed);
    steer();
    assert_eq!(
        GUIDANCE_VISIBILITY_TRACES.load(Relaxed),
        1,
        "steering a held fuse samples visibility once"
    );
    assert_eq!(fuse(), 13.25);

    update(15, 4.5, -10);
    assert!(!steering_queued());
    unsafe {
        crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(refuse_restore);
    }
    resume();
    assert_eq!(fuse(), 13.25, "refusal leaves the old hold installed");
    unsafe {
        crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(grenade_guidance_runtime_set_fuse);
    }
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.5625f32.to_bits(), Relaxed);
    runtime.borrow_mut().update_proximity_with_spawned_entities(16, &[]);
    assert!(!steering_queued());
    resume();
    assert_eq!(fuse(), 5.25, "retry must keep the deadline from the first attempt");

    update(16, 4.625, -2);
    assert!(!steering_queued());
    assert_eq!(fuse(), 5.25, "while behind cover the fuse keeps ticking");
    update(17, 4.75, 40);
    steer();
    assert_eq!(fuse(), 13.0, "relocking captures the remaining 0.5 seconds");

    update(18, 12.0, 40);
    assert!(!steering_queued());
    resume();
    assert_eq!(fuse(), 12.5, "budget expires 8 seconds after spawn, not the re-lock");
    update(19, 12.125, 40);
    assert!(!steering_queued());
}

#[test]
fn stopping_guidance_at_or_after_fuse_confirmation_resumes_saved_time() {
    use crate::runtime::proximity;
    use std::sync::atomic::Ordering::Relaxed;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    for stop_at_confirmation in [false, true] {
        let runtime = std::cell::RefCell::new(associated_grenade_guidance_runtime());
        let action = queued_grenade_guidance_action(&runtime.borrow());
        proximity::execute_guidance(
            action,
            |action| runtime.borrow_mut().check_grenade_guidance_action(action, true),
            || {
                let mut runtime = runtime.borrow_mut();
                if stop_at_confirmation {
                    runtime.stop_grenade_guidance_for_cleanup();
                }
                runtime.confirm_grenade_guidance_fuse_pause(action)
            },
        )
        .unwrap();
        assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 13.5);
        GRENADE_GUIDANCE_RUNTIME_TIME.store(6.0f32.to_bits(), Relaxed);
        if !stop_at_confirmation {
            runtime.borrow_mut().stop_grenade_guidance_for_cleanup();
        }
        let mut restore = runtime.borrow_mut().take_grenade_guidance_fuse_restore_actions().pop().unwrap();
        proximity::execute_guidance_fuse_restore(&mut restore, |action| runtime.borrow().grenade_guidance_fuse_restore_action_valid(action)).unwrap();
        runtime.borrow_mut().complete_grenade_guidance_fuse_restore(restore);
        assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 7.0);
        assert!(!runtime.borrow().has_guidance_fuse_recovery());
    }
}

#[test]
fn queued_guidance_yields_to_an_earlier_native_fuse_before_its_first_write() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let runtime = std::cell::RefCell::new(associated_grenade_guidance_runtime());
    let action = queued_grenade_guidance_action(&runtime.borrow());
    *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 4.5;
    let velocity = *GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap();
    super::proximity::execute_guidance(
        action,
        |action| runtime.borrow_mut().check_grenade_guidance_action(action, true),
        || runtime.borrow_mut().confirm_grenade_guidance_fuse_pause(action),
    )
    .unwrap();
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 4.5);
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_VELOCITY.lock().unwrap(), velocity);
}

#[test]
fn a_foreign_reset_to_the_original_he_fuse_deadline_is_not_reacquired() {
    use crate::runtime::proximity;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let runtime = associated_grenade_guidance_runtime();
    let action = queued_grenade_guidance_action(&runtime);
    let runtime = std::cell::RefCell::new(runtime);
    proximity::execute_guidance(
        action,
        |action| runtime.borrow().grenade_guidance_action_valid(action),
        || runtime.borrow_mut().confirm_grenade_guidance_fuse_pause(action),
    )
    .unwrap();
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 13.5);

    *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() = 5.0;
    GRENADE_GUIDANCE_RUNTIME_X.store(-40, std::sync::atomic::Ordering::Relaxed);
    runtime.borrow_mut().engine_actions.clear();
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.1f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    runtime.borrow_mut().update_proximity_with_spawned_entities(13, &[]);
    assert!(
        !runtime
            .borrow()
            .engine_actions
            .iter()
            .any(|action| matches!(action, super::EngineAction::GrenadeGuidance(_))),
        "a changed deadline relinquishes this fuse and ends this guidance lease"
    );
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 5.0);

    GRENADE_GUIDANCE_RUNTIME_X.store(40, std::sync::atomic::Ordering::Relaxed);
    GRENADE_GUIDANCE_RUNTIME_TIME.store(4.2f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
    runtime.borrow_mut().update_proximity_with_spawned_entities(14, &[]);
    assert!(
        !runtime
            .borrow()
            .engine_actions
            .iter()
            .any(|action| matches!(action, super::EngineAction::GrenadeGuidance(_))),
        "a later update must not treat the old native deadline as a pending initial pause"
    );
    assert_eq!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap(), 5.0);
}

#[test]
fn interaction_hooks_follow_effective_reload_without_holding_runtime_lock() {
    use crate::{imomoe_native_base as native, s2sdk};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SUPPORT_CALLS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn supported() -> bool {
        true
    }
    unsafe extern "C" fn healthshot(_: native::HealthshotCanUseCallback, _: native::HealthshotEffectCallback) -> bool {
        crate::RUNTIME.try_lock().is_ok()
    }
    unsafe extern "C" fn use_target(_: native::UseTargetCallback) -> bool {
        crate::RUNTIME.try_lock().is_ok()
    }
    unsafe extern "C" fn use_target_support() -> bool {
        SUPPORT_CALLS.fetch_add(1, Ordering::Relaxed);
        USE_TARGET_SUPPORT_READY.load(Ordering::Relaxed)
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_FindConVar = Some(takeover_find_convar);
        s2sdk::__s2sdk_GetConVarValue = Some(takeover_get_convar);
        s2sdk::__s2sdk_SetConVarValue = Some(takeover_set_convar);
        native::__imomoe_native_base_HasHealthshotSupport = Some(supported);
        native::__imomoe_native_base_HookHealthshot = Some(healthshot);
        native::__imomoe_native_base_UnhookHealthshot = Some(healthshot);
        native::__imomoe_native_base_HasUseTargetSupport = Some(use_target_support);
        native::__imomoe_native_base_HookUseTarget = Some(use_target);
        native::__imomoe_native_base_UnhookUseTarget = Some(use_target);
    }
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
    const PLAIN: &str = r#"{
    "modes": [
        {
            "id": "plain",
            "enabled": true,
            "name": "Plain",
            "description": "Reload fixture"
        }
    ]
}"#;
    let configured = PLAIN.replacen('{', r#"{"healthshot":{},"chicken":{},"#, 1);
    for registration_ok in [true, false] {
        let mut runtime = running_chicken_runtime(PLAIN, "plain");
        runtime.use_target_hook_ready = false;
        runtime.healthshot = healthshot::State::default();
        runtime.use_target_hook_requested = false;
        TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Ordering::Relaxed);
        USE_TARGET_SUPPORT_READY.store(false, Ordering::Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
        TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
        assert_eq!(runtime.take_interaction_hook_requests(), (false, false));
        runtime.controller.queue_config(parse_test_config(&configured).unwrap());
        assert_eq!(runtime.take_interaction_hook_requests(), (false, false), "reload is not immediate");
        assert!(runtime.controller.queue_reload("invalid").is_err());
        let round = runtime.controller.round_key(2);
        runtime.controller.start_round(round, false, &mut runtime.rng);
        unsafe {
            native::__imomoe_native_base_HookHealthshot = registration_ok.then_some(healthshot);
            native::__imomoe_native_base_HookUseTarget = registration_ok.then_some(use_target);
        }
        SUPPORT_CALLS.store(0, Ordering::Relaxed);
        *crate::RUNTIME.lock().unwrap() = Some(runtime);
        crate::sync_interaction_hooks();
        assert_eq!(SUPPORT_CALLS.load(Ordering::Relaxed), 0, "use-target schema probe waits for a live pawn");
        let runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert!(!runtime.use_target_hook_requested, "a temporarily unavailable live-pawn probe is retried");
        TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        *crate::RUNTIME.lock().unwrap() = Some(runtime);
        crate::sync_interaction_hooks();
        if registration_ok {
            assert_eq!(
                SUPPORT_CALLS.load(Ordering::Relaxed),
                1,
                "native support is queried once after a live pawn appears"
            );
            let runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
            assert!(!runtime.use_target_hook_requested, "an unavailable late-map native observer is retried");
            TAKEOVER_GAME_TIME.store(1.1f32.to_bits(), Ordering::Relaxed);
            USE_TARGET_SUPPORT_READY.store(true, Ordering::Relaxed);
            *crate::RUNTIME.lock().unwrap() = Some(runtime);
            crate::sync_interaction_hooks();
        }
        let mut runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(
            SUPPORT_CALLS.load(Ordering::Relaxed),
            usize::from(registration_ok) * 2,
            "late native support is reprobed after map readiness"
        );
        assert_eq!(runtime.use_target_hook_ready, registration_ok);
        assert_eq!(runtime.healthshot_active(), registration_ok);
        assert_eq!(
            runtime.controller.current_mode().unwrap().id,
            "plain",
            "failure cannot clear an unrelated round"
        );
        assert_eq!(
            runtime.take_interaction_hook_requests(),
            (false, false),
            "no duplicate registration or unbounded retries"
        );
        runtime.controller.set_enabled(false);
        assert!(!runtime.healthshot_active());
        runtime.controller.set_enabled(true);
        assert_eq!(runtime.healthshot_active(), registration_ok);
        runtime.controller.queue_config(parse_test_config(PLAIN).unwrap());
        let round = runtime.controller.round_key(3);
        runtime.controller.start_round(round, false, &mut runtime.rng);
        assert!(!runtime.healthshot_active());
        assert!(!runtime.chicken_use_configured());
    }
    crate::HEALTHSHOT_HOOKED.store(false, Ordering::Release);
    crate::USE_TARGET_HOOKED.store(false, Ordering::Release);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Ordering::Relaxed);
    USE_TARGET_SUPPORT_READY.store(true, Ordering::Relaxed);
    unsafe {
        native::__imomoe_native_base_HasHealthshotSupport = None;
        native::__imomoe_native_base_HookHealthshot = None;
        native::__imomoe_native_base_UnhookHealthshot = None;
        native::__imomoe_native_base_HasUseTargetSupport = None;
        native::__imomoe_native_base_HookUseTarget = None;
        native::__imomoe_native_base_UnhookUseTarget = None;
        clear_takeover_imports();
    }
}

fn deferred_warmup_runtime() -> Runtime {
    use funrounds_core::{Capabilities, Phase, PlayerTask};

    let source = r#"{
    "warmup": {
        "loadout": {
            "weapons": [
                "mp5sd"
            ],
            "give_knife": "none"
        },
        "rules": {
            "c4_count": 1
        },
        "stats": {
            "health": 100,
            "health_decay": true,
            "health_decay_settings": {
                "interval": 0.5,
                "percent": 10,
                "floor_percent": 100
            }
        }
    },
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Synthetic active round before warmup transaction regression"
        }
    ]
}"#;
    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        speed: true,
        helmet: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        health_decay: true,
        respawn: true,
        c4_assignment: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "base", capabilities);
    runtime.controller.clear_active_round();
    assert!(
        runtime.controller.start_warmup(),
        "warmup mode is unavailable: {:?}",
        runtime
            .controller
            .config()
            .and_then(|config| config.warmup.as_ref())
            .map(|warmup| v2::missing_for_warmup(runtime.controller.capabilities(), &warmup.mode, runtime.controller.config().unwrap()))
    );
    assert_eq!(runtime.controller.phase(), Phase::Warmup);
    runtime.round = None;
    runtime.prestarted_round = None;
    runtime.effects.clear();
    runtime.combat.lives.clear();
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.pending.clear();
    runtime.engine_actions.clear();
    runtime.last_tick = Some(100);
    runtime.warmup_active = true;
    runtime.warmup_activation_pending = false;
    runtime.effects_ready = true;
    runtime.refresh_round_demands();
    runtime.suicides.c4_assigned = false;
    DEFERRED_TEST_B_IS_CT.store(true, std::sync::atomic::Ordering::Relaxed);

    for slot in [2, 3] {
        assert!(runtime.players.connect(slot));
        let player = runtime.players.spawn(slot, 100, (200 + slot) as u32).expect("test player gets a life");
        runtime.controllers.insert(slot, 100 + slot);
        let task = PlayerTask {
            player,
            round: runtime.controller.generation(),
        };
        let mode = runtime.controller.current_mode().expect("warmup mode is active");
        let mut layers = super::player_overlay::LifeLayers::sample(mode, slot == 2, &mut runtime.rng);
        let state = layers.resolve(&[], &mut runtime.rng);
        runtime.combat.lives.insert(slot, (task, v2::CombatLife::from_v2(&state, 2.0)));
        runtime.birth_layers.insert(slot, (task, layers, state));
        runtime.queue(player, 100, super::PendingAction::Loadout);
    }
    runtime
}

fn apply_test_loadout(runtime: &mut Runtime, action: super::EngineAction) -> (i32, bool) {
    let super::EngineAction::Loadout(_, player, equipment) = &action else {
        panic!("expected loadout action")
    };
    let slot = player.slot;
    let super::PreparedEquipmentEffect { map_epoch, mut effect, .. } = runtime
        .take_equipment_effect(&action)
        .expect("loadout preparation is valid")
        .expect("current player loadout is prepared");
    let result = effect.apply(equipment, || runtime.action_valid(&action));
    assert!(result.is_ok(), "loadout transaction failed: {:?}", result.err());
    let pending = effect.has_pending_loadout();
    let _ = runtime.finish_equipment_effect(map_epoch, &action, effect, Ok(result));
    (slot, pending)
}

#[test]
fn spawn_transaction_grants_both_configured_grenades() {
    use std::sync::atomic::{AtomicU8, Ordering};
    static GRENADES: AtomicU8 = AtomicU8::new(0);

    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        if slot != 2 {
            return -1;
        }
        let (flag, handle) = match name.as_str() {
            "weapon_hegrenade" => (1, 304),
            "weapon_flashbang" => (2, 305),
            _ => return -1,
        };
        GRENADES.fetch_or(flag, Ordering::Relaxed);
        handle
    }

    unsafe extern "C" fn weapons(slot: i32) -> plugify::Arr<i32> {
        let present = if slot == 2 { GRENADES.load(Ordering::Relaxed) } else { 0 };
        plugify::Arr::from(
            [(1, 304), (2, 305)]
                .into_iter()
                .filter_map(|(flag, handle)| (present & flag != 0).then_some(handle))
                .collect::<Vec<_>>(),
        )
    }

    unsafe extern "C" fn valid(handle: i32) -> bool {
        matches!(handle, 304 | 305) || unsafe { deferred_test_valid(handle) }
    }

    unsafe extern "C" fn classname(handle: i32) -> plugify::Str {
        match handle {
            304 => plugify::Str::from_str("weapon_hegrenade"),
            305 => plugify::Str::from_str("weapon_flashbang"),
            _ => unsafe { deferred_test_class(handle) },
        }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _imports = install_deferred_equipment_imports();
    let _grenades = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GiveNamedItem = give;
            s2sdk::__s2sdk_GetClientWeapons = weapons;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityClassname = classname;
        }
    };
    GRENADES.store(0, Ordering::Relaxed);
    let mut runtime = deferred_warmup_runtime();
    let task = runtime.combat_task(crate::game::LivePlayer::resolve(2).unwrap()).unwrap();
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    let mode = parse_test_config(
        r#"{
            "warmup":{"loadout":{"weapons":{"give":["hegrenade","flashbang"]}}},
            "modes":[{"id":"base","enabled":true,"name":"Base","description":"Base"}]
        }"#,
    )
    .unwrap()
    .warmup
    .unwrap()
    .mode;
    let give = v2::sample_weapons_plan(&test_mode_state(&mode).loadout.weapons, &mut runtime.rng);
    let (_, pending) = apply_test_loadout(&mut runtime, super::EngineAction::Loadout(task, player, give));
    assert!(!pending);
    assert_eq!(crate::s2sdk::GetClientWeapons(2).iter().copied().collect::<Vec<_>>(), [304, 305]);
}

#[test]
fn negative_damage_heals_only_the_current_victim_life_to_the_spawn_cap() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_deferred_equipment_imports();
    let mut runtime = deferred_warmup_runtime();
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 3);
    let victim = crate::game::LivePlayer::resolve(2).unwrap();
    let attacker = crate::game::LivePlayer::resolve(3).unwrap();
    let mut hit = crate::damage::Damage {
        victim: victim.pawn_handle,
        attacker: attacker.pawn_handle,
        inflictor: -1,
        weapon_kind: 1,
        hit_group: -1,
        traced_head: false,
        amount: 12.0,
        damage_type: crate::damage::DMG_FALL,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    DEFERRED_TEST_HEALTH_A.store(85, Ordering::Relaxed);
    let players = crate::game::DamagePlayers {
        victim: Some(victim),
        attacker: Some(attacker),
    };
    runtime.heal_negative_damage(&hit, &players, -12.9);
    assert_eq!(crate::s2sdk::GetClientHealth(2), 85);
    hit.damage_type = 0;
    runtime.heal_negative_damage(
        &hit,
        &crate::game::DamagePlayers {
            victim: Some(victim),
            attacker: Some(victim),
        },
        -12.9,
    );
    assert_eq!(crate::s2sdk::GetClientHealth(2), 85);
    runtime.heal_negative_damage(&hit, &players, -12.9);
    assert_eq!(crate::s2sdk::GetClientHealth(2), 97);
    runtime.heal_negative_damage(&hit, &players, -12.9);
    assert_eq!(crate::s2sdk::GetClientHealth(2), 100);
    runtime.heal_negative_damage(&hit, &players, -12.9);
    assert_eq!(DEFERRED_TEST_HEALTH_WRITES_A.load(Ordering::Relaxed), 2);
    assert_eq!(DEFERRED_TEST_HEALTH_WRITES_B.load(Ordering::Relaxed), 0);
}

fn deferred_warmup_pair() -> (Runtime, bool) {
    let mut runtime = deferred_warmup_runtime();
    let actions = runtime.update();
    let mut saw_c4_action = false;
    let mut results = HashMap::new();
    for action in actions {
        match action {
            action @ super::EngineAction::Loadout(..) => {
                let (slot, pending) = apply_test_loadout(&mut runtime, action);
                results.insert(slot, pending);
            }
            action @ super::EngineAction::Suicide(super::suicide::Action::GrantC4(task, player)) => {
                saw_c4_action = true;
                assert_eq!(task.player.slot, 2, "A is the only T-side C4 candidate");
                assert!(
                    !runtime.action_valid(&action),
                    "the selected recipient cannot receive C4 before its own loadout is confirmed"
                );
                assert!(runtime.defer_pending_loadout_c4_grant(task, player));
            }
            action @ super::EngineAction::Suicide(super::suicide::Action::RemoveC4(..)) => {
                saw_c4_action = true;
                assert!(runtime.action_valid(&action), "unrelated C4 cleanup can continue for other players");
            }
            _ => {}
        }
    }
    assert_eq!(results, HashMap::from([(2, true), (3, false)]));
    assert!(
        runtime.effects_ready,
        "one player's pending receipt does not change global mechanism readiness"
    );
    assert_eq!(DEFERRED_TEST_HEALTH_A.load(std::sync::atomic::Ordering::Relaxed), 150);
    assert_eq!(DEFERRED_TEST_HEALTH_WRITES_A.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(DEFERRED_TEST_HEALTH_B.load(std::sync::atomic::Ordering::Relaxed), 100);
    (runtime, saw_c4_action)
}

unsafe extern "C" fn lifecycle_empty_clients() -> i32 {
    0
}

unsafe extern "C" fn lifecycle_entity_valid(handle: i32) -> bool {
    !LIFECYCLE_REMOVED_HANDLES.lock().unwrap().contains(&handle) && matches!(handle, 1 | 500 | 501 | 502 | 503 | 900 | 901 | 903)
}

unsafe extern "C" fn lifecycle_entity_class(handle: i32) -> plugify::Str {
    plugify::Str::from_str(match handle {
        500 | 503 => "chicken",
        903 => "entityflame",
        _ => "CCSGameRules",
    })
}

unsafe extern "C" fn lifecycle_entity_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
    match (entity, class.as_str(), field.as_str()) {
        (500, "CBaseEntity", "m_iHealth") => 100,
        (500, "CBaseEntity", "m_lifeState") => 0,
        _ => 0,
    }
}

unsafe extern "C" fn lifecycle_entity_origin(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn lifecycle_remove_entity(handle: i32) {
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().push(handle);
}

unsafe extern "C" fn lifecycle_chicken_follow_blocking(_: bool) -> bool {
    true
}

unsafe extern "C" fn lifecycle_find_convar(_: &plugify::Str) -> u64 {
    u64::from(u16::MAX)
}

struct RoundEventCallbackObservation {
    removed_after_prestart: Vec<i32>,
    queued_chicken_cleanup_after_prestart: Vec<i32>,
    mode_after_prestart: Option<String>,
    forced_next_after_prestart: Option<String>,
    has_global_chicken_after_prestart: bool,
    mode_after_round_start: Option<String>,
    forced_next_after_round_start: Option<String>,
    phase_after_round_start: funrounds_core::Phase,
    effects_ready_after_round_start: bool,
    cleanup_complete_after_round_start: bool,
    panic_pending: bool,
}

fn run_round_prestart_then_immediate_round_start(runtime: Runtime) -> RoundEventCallbackObservation {
    use crate::s2sdk;
    use std::sync::atomic::Ordering;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    assert!(crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_none());
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();

    let prior_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let prior_panic_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    let prior_chicken_damage_active = crate::CHICKEN_DAMAGE_ACTIVE.swap(false, Ordering::AcqRel);
    let prior_follow_active = crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.swap(false, Ordering::AcqRel);
    let prior_follow_cleanup = crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.swap(false, Ordering::AcqRel);
    let prior_follow_failure = crate::CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(false, Ordering::AcqRel);
    let prior_takeover_tick = TAKEOVER_TICK.swap(2, Ordering::Relaxed);
    let prior_chicken_target = TAKEOVER_CHICKEN_TARGET.swap(-1, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients);
        s2sdk::__s2sdk_IsValidEntHandle = Some(lifecycle_entity_valid);
        s2sdk::__s2sdk_GetEntityClassname = Some(lifecycle_entity_class);
        s2sdk::__s2sdk_GetEntSchema2 = Some(lifecycle_entity_schema);
        s2sdk::__s2sdk_FindConVar = Some(lifecycle_find_convar);
        s2sdk::__s2sdk_RemoveEntity = Some(lifecycle_remove_entity);
        crate::imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking = Some(lifecycle_chicken_follow_blocking);
    }
    *crate::RUNTIME.lock().unwrap() = Some(runtime);

    // Exercise the registered event callback sequence exactly as the engine may deliver it.
    // There is deliberately no Runtime::update or helper event between these two calls.
    unsafe { crate::on_event(&plugify::Str::from_str("round_prestart"), 0, false) };
    crate::RUNTIME.clear_poison();
    let (
        removed_after_prestart,
        queued_chicken_cleanup_after_prestart,
        mode_after_prestart,
        forced_next_after_prestart,
        has_global_chicken_after_prestart,
    ) = {
        let guard = crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let runtime = guard.as_ref().unwrap();
        (
            LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clone(),
            runtime.ordinary_chickens.cleanup.clone(),
            runtime.controller.current_mode().map(|mode| mode.id.clone()),
            runtime.controller.forced_next().map(str::to_owned),
            runtime.controller.config().is_some_and(|config| config.chicken.is_some()),
        )
    };

    unsafe { crate::on_event(&plugify::Str::from_str("round_start"), 0, false) };
    crate::RUNTIME.clear_poison();
    let (
        mode_after_round_start,
        forced_next_after_round_start,
        phase_after_round_start,
        effects_ready_after_round_start,
        cleanup_complete_after_round_start,
    ) = {
        let guard = crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let runtime = guard.as_ref().unwrap();
        (
            runtime.controller.current_mode().map(|mode| mode.id.clone()),
            runtime.controller.forced_next().map(str::to_owned),
            runtime.controller.phase(),
            runtime.effects_ready,
            runtime.cleanup_complete(),
        )
    };
    let panic_pending = crate::PANIC_PENDING.load(Ordering::Acquire);
    crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    crate::RUNTIME.clear_poison();
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_IsValidEntHandle = None;
        s2sdk::__s2sdk_GetEntityClassname = None;
        s2sdk::__s2sdk_GetEntSchema2 = None;
        s2sdk::__s2sdk_FindConVar = None;
        s2sdk::__s2sdk_RemoveEntity = None;
        crate::imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking = None;
    }
    crate::ACTIVE.store(prior_active, Ordering::Release);
    crate::PANIC_PENDING.store(prior_panic_pending, Ordering::Release);
    crate::CHICKEN_DAMAGE_ACTIVE.store(prior_chicken_damage_active, Ordering::Release);
    crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.store(prior_follow_active, Ordering::Release);
    crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.store(prior_follow_cleanup, Ordering::Release);
    crate::CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.store(prior_follow_failure, Ordering::Release);
    TAKEOVER_TICK.store(prior_takeover_tick, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(prior_chicken_target, Ordering::Relaxed);

    RoundEventCallbackObservation {
        removed_after_prestart,
        queued_chicken_cleanup_after_prestart,
        mode_after_prestart,
        forced_next_after_prestart,
        has_global_chicken_after_prestart,
        mode_after_round_start,
        forced_next_after_round_start,
        phase_after_round_start,
        effects_ready_after_round_start,
        cleanup_complete_after_round_start,
        panic_pending,
    }
}

#[test]
fn fault_cleanup_cancels_a_pending_round_lifetime_preservation_reason() {
    use crate::fault::Fault;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    TAKEOVER_TICK.store(1, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {},
    "modes": [
        {
            "id": "lifetime",
            "enabled": true,
            "name": "Lifetime",
            "description": "Faults must not inherit the round wait cleanup reason"
        }
    ]
}"#,
        "lifetime",
    );
    assert!(runtime.ordinary_chickens.entities.track(500, runtime.controller.generation()));
    assert!(runtime.track_suicide_feedback(900, 0.0));
    runtime.round_transition_waiting = true;
    runtime.record_fault(Fault::global("synthetic cleanup fault"));
    assert!(!runtime.round_transition_waiting);
    runtime.recover_incomplete_effects();
    assert!(runtime.ordinary_chickens.entities.is_empty());
    assert!(runtime.suicides.feedback.is_empty());
    runtime.take_chicken_cleanup();
    runtime.take_suicide_feedback_cleanup();
    unsafe { clear_takeover_imports() };
}

#[test]
fn protected_dodgeball_damage_consumes_once_without_replaying_the_impact() {
    use crate::s2sdk;
    use funrounds_core::{Capabilities, PlayerTask};
    use rand::SeedableRng;
    use std::sync::atomic::Ordering;

    unsafe extern "C" fn victim_health(_: i32) -> i32 {
        100
    }

    struct Restore {
        active: bool,
        panic_pending: bool,
        chicken_damage_active: bool,
        previous_runtime: Option<Runtime>,
        pawn: usize,
        alive: bool,
        projectile: i32,
        second_pawn: i32,
        controller_handle: i32,
        pawn_controller: i32,
        game_time: u32,
    }

    impl Drop for Restore {
        fn drop(&mut self) {
            *crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = self.previous_runtime.take();
            crate::ACTIVE.store(self.active, Ordering::Release);
            crate::PANIC_PENDING.store(self.panic_pending, Ordering::Release);
            crate::CHICKEN_DAMAGE_ACTIVE.store(self.chicken_damage_active, Ordering::Release);
            unsafe {
                clear_takeover_imports();
                s2sdk::__s2sdk_GetClientTeam = None;
                s2sdk::__s2sdk_GetEntityAbsOrigin = None;
                s2sdk::__s2sdk_GetEntityAbsVelocity = None;
            }
            TAKEOVER_PAWN.store(self.pawn, Ordering::Relaxed);
            TAKEOVER_PLAYER_ALIVE.store(self.alive, Ordering::Relaxed);
            TAKEOVER_CHICKEN_TARGET.store(self.projectile, Ordering::Relaxed);
            TAKEOVER_SECOND_PAWN.store(self.second_pawn, Ordering::Relaxed);
            TAKEOVER_CONTROLLER_HANDLE.store(self.controller_handle, Ordering::Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(self.pawn_controller, Ordering::Relaxed);
            TAKEOVER_GAME_TIME.store(self.game_time, Ordering::Relaxed);
        }
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let restore = Restore {
        active: crate::ACTIVE.swap(true, Ordering::AcqRel),
        panic_pending: crate::PANIC_PENDING.swap(false, Ordering::AcqRel),
        chicken_damage_active: crate::CHICKEN_DAMAGE_ACTIVE.swap(false, Ordering::AcqRel),
        previous_runtime: crate::RUNTIME.lock().unwrap().take(),
        pawn: TAKEOVER_PAWN.swap(200, Ordering::Relaxed),
        alive: TAKEOVER_PLAYER_ALIVE.swap(true, Ordering::Relaxed),
        projectile: TAKEOVER_CHICKEN_TARGET.swap(600, Ordering::Relaxed),
        second_pawn: TAKEOVER_SECOND_PAWN.swap(500, Ordering::Relaxed),
        controller_handle: TAKEOVER_CONTROLLER_HANDLE.swap(102, Ordering::Relaxed),
        pawn_controller: TAKEOVER_PAWN_CONTROLLER.swap(102, Ordering::Relaxed),
        game_time: TAKEOVER_GAME_TIME.swap(0.0f32.to_bits(), Ordering::Relaxed),
    };
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_GetClientHealth = Some(victim_health);
        s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        s2sdk::__s2sdk_GetEntityAbsVelocity = Some(takeover_entity_velocity);
    }

    let capabilities = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        dodgeball: true,
        combat_protection: true,
        equipment: true,
        clear_weapons: true,
        give_weapons: true,
        fast_switch: true,
        ..Capabilities::default()
    };
    let source = r#"{"schema_version":2,"modes":[{
        "id":"protected-dodgeball","enabled":true,"name":"Dodgeball","description":"Protected decoy contact",
        "base":{"loadout":{"weapons":{"give":["decoy"]}},"mechanisms":{"dodgeball":true}}
    }]}"#;
    let parsed = parse_test_config(source).unwrap();
    let mode = parsed.modes.first().unwrap();
    assert!(
        v2::supports_mode(capabilities, mode, &parsed),
        "missing capabilities: {:?}",
        v2::missing_for_mode(capabilities, mode, &parsed)
    );
    let mut runtime = running_chicken_runtime_with_capabilities(source, "protected-dodgeball", capabilities);
    let round = runtime.controller.generation();
    let thrower = PlayerTask {
        round,
        player: runtime.players.identity(2).expect("thrower identity exists"),
    };
    assert!(runtime.players.connect(5));
    let victim_identity = runtime.players.spawn(5, 1, 500).expect("victim life is tracked");
    runtime.controllers.insert(5, 105);
    let victim = PlayerTask {
        round,
        player: victim_identity,
    };
    let mode = runtime.controller.current_mode().expect("dodgeball mode is running").clone();
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let mut life = test_combat_life(&mode, 0.0, &mut rng);
    life.protect(0.0);
    assert!(life.protected(0.0));
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 5);
    runtime.combat.lives.insert(5, (victim, life));
    runtime.projectiles.track_dodgeball_for_test(600, thrower);
    assert_eq!(s2sdk::GetClientPawn(5), 500);
    assert_eq!(s2sdk::PlayerSlotToEntHandle(5), 105);
    assert!(s2sdk::IsValidEntHandle(500));
    assert_eq!(LivePlayer::resolve_present(5).map(|player| player.pawn_handle), Some(500));
    let damage_players = crate::game::DamagePlayers::resolve(500, 200);
    assert_eq!(damage_players.victim.map(|player| player.slot), Some(5));
    assert!(runtime.combat_protected(&damage_players));
    assert!(runtime.classic_round());
    *crate::RUNTIME.lock().unwrap() = Some(runtime);

    let incoming = crate::damage::Damage {
        victim: 500,
        attacker: 200,
        inflictor: 600,
        weapon_kind: 0,
        hit_group: -1,
        traced_head: false,
        amount: 20.0,
        damage_type: crate::damage::DMG_BLAST,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    let mut multiplier = 0.0;
    let mut mark_headshot = false;
    assert_eq!(crate::damage_decision(incoming, &mut multiplier, &mut mark_headshot), 1);
    assert_eq!(multiplier, 1.0);
    assert!(!mark_headshot);

    let impact = {
        let mut guard = crate::RUNTIME.lock().unwrap();
        let runtime = guard.as_mut().expect("runtime remains installed");
        assert_eq!(runtime.impacts.len(), 1, "the first Damage callback must claim one impact");
        let queued = runtime.impacts.pop().unwrap();
        runtime.prepare_impact(queued).expect("queued impact remains current");
        queued
    };
    let synthetic = crate::damage::Damage {
        amount: impact.amount,
        ..crate::damage::Damage {
            victim: 500,
            attacker: 200,
            inflictor: 600,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount: 0.0,
            damage_type: crate::damage::DMG_BLAST,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        }
    };
    assert_eq!(crate::damage_decision(synthetic, &mut multiplier, &mut mark_headshot), 1);
    assert!(!mark_headshot, "spawn protection blocks the synthetic damage callback");

    {
        let mut guard = crate::RUNTIME.lock().unwrap();
        let runtime = guard.as_mut().expect("runtime remains installed");
        assert!(runtime.impacts.is_empty(), "protection must not enqueue a second damage dispatch");
        runtime.finish_impact(impact);
    }
    let repeated = crate::damage::Damage {
        victim: 500,
        attacker: 200,
        inflictor: 600,
        weapon_kind: 0,
        hit_group: -1,
        traced_head: false,
        amount: impact.amount,
        damage_type: crate::damage::DMG_BLAST,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    assert_eq!(crate::damage_decision(repeated, &mut multiplier, &mut mark_headshot), 1);
    let mut guard = crate::RUNTIME.lock().unwrap();
    let runtime = guard.as_mut().expect("runtime remains installed");
    assert!(runtime.impacts.is_empty(), "a repeated callback cannot replay the consumed decoy");
    let cleanup = runtime.take_projectile_cleanup();
    assert_eq!(cleanup.len(), 1);
    assert_eq!(cleanup[0].kind, crate::projectiles::ActionKind::Remove { handle: 600 });
    drop(guard);
    drop(restore);
}

#[test]
fn ghost_keeps_identification_client_local_and_restores_only_owned_render_fields() {
    use funrounds_core::Capabilities;
    use std::sync::atomic::Ordering::Relaxed;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    crate::test_support::init_plugify_uint64_vectors();
    let _reset_imports = install_formal53_imports();

    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        c4_assignment: true,
        translucent: true,
        ghost_visibility: true,
        ghost_breath: true,
        hide_player_identification: true,
        team_names: true,
        drop_weapons: true,
        drop_grenades: true,
        ..Capabilities::default()
    };
    let source = include_str!("../../../../../tests/fixtures/configs/native-live/ghost-product-acceptance.jsonc");
    let mut runtime = running_chicken_runtime_with_capabilities(source, "ghost-capability-acceptance", capabilities);
    let mode = runtime.controller.current_mode().expect("Ghost fixture mode selected").clone();
    assert_eq!(mode.id, "ghost-capability-acceptance");
    assert!(test_mode_state(&mode).visual.hud.hide_player_identification != Some(true));
    assert!(v2::OverlayStack::team_base(&mode, true).resolve(&mut runtime.rng).visual.ghost.is_some());
    assert_eq!(
        unsafe { formal53_buttons(1, 0) },
        0,
        "the Ghost-only fixture keeps movement inputs released"
    );
    assert_eq!(
        unsafe { formal53_flags(1) } & 1,
        1,
        "the Ghost-only fixture starts grounded, before any wall scan"
    );
    assert!(!crate::parameters::settings(&mode).iter().any(|(name, _)| *name == "mp_playerid"));

    let round = runtime.controller.generation();
    assert!(runtime.players.connect(1));
    let identity = runtime.players.spawn(1, 1, 201).expect("T ghost life tracked");
    let player = LivePlayer {
        slot: 1,
        controller_handle: 101,
        pawn_handle: 201,
    };
    runtime.controllers.insert(1, 101);
    let attributes = test_attributes(&mode, &mut runtime.rng);
    let mut layers = super::player_overlay::LifeLayers::sample(&mode, true, &mut runtime.rng);
    let state = layers.resolve(&[], &mut runtime.rng);
    let effect = crate::effects::Effect::capture(player, identity, round, &mode, attributes, state, layers).unwrap();
    runtime.effects.insert(1, effect);
    runtime.parameters.apply(&mode, Default::default()).unwrap();

    // The mode leaves the server ConVar untouched. Its T ghost masks only
    // the living CT client; same-team, dead, and observer clients receive no override.
    FORMAL53_RENDER_READS.store(0, Relaxed);
    runtime.refresh_translucent();
    assert_eq!(
        FORMAL53_RENDER_READS.swap(0, Relaxed),
        2,
        "capture and first write share one mode/color sample per renderable"
    );
    assert_eq!(FORMAL53_RENDER_MODE.load(Relaxed), 4, "{}", runtime.faults.reasons());
    assert_eq!(FORMAL53_RENDER_COLOR.load(Relaxed) as u32, 0x0012_3456);
    assert_eq!(*FORMAL53_RADAR_CALLS.lock().unwrap(), [(vec![201], vec![1 << 2])]);
    assert_eq!(
        *FORMAL53_PLAYER_ID_CALLS.lock().unwrap(),
        [(2, "1".into())],
        "ghost refresh did not apply the expected client override: faults={}",
        runtime.faults.reasons()
    );
    assert!(!FORMAL53_GLOBAL_CVAR_CALLS.lock().unwrap().iter().any(|(name, _)| name == "mp_playerid"));

    runtime.refresh_translucent();
    assert_eq!(
        FORMAL53_RENDER_READS.swap(0, Relaxed),
        2,
        "unchanged alpha does not trigger a second sample per renderable"
    );
    let _movement = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientAbsVelocity = takeover_entity_velocity; }
    };
    runtime.refresh_translucent();
    assert_eq!(
        FORMAL53_RENDER_READS.swap(0, Relaxed),
        2,
        "revealing a moving ghost samples each renderable once"
    );
    assert_eq!(FORMAL53_RENDER_COLOR.load(Relaxed) as u32, 0x7f12_3456);

    // Another writer uses our earlier invisible alpha, not the latest 127; leave its entire color alone.
    FORMAL53_RENDER_COLOR.store(0x00ab_cdef, Relaxed);
    runtime.controller.end_round(runtime.round.expect("active runtime round"));
    runtime.cleanup_effects(false);
    assert_eq!(FORMAL53_RENDER_MODE.load(Relaxed), 0);
    assert_eq!(FORMAL53_RENDER_COLOR.load(Relaxed), 0x00ab_cdef);
    assert_eq!(FORMAL53_RADAR_CALLS.lock().unwrap().last(), Some(&(vec![], vec![])));
    assert_eq!(*FORMAL53_PLAYER_ID_CALLS.lock().unwrap(), [(2, "1".into()), (2, "0".into())]);
    assert!(!FORMAL53_GLOBAL_CVAR_CALLS.lock().unwrap().iter().any(|(name, _)| name == "mp_playerid"));
    assert!(runtime.ghost.is_clean());
    assert!(runtime.parameters.is_restored());
}

#[test]
fn per_spawn_equipment_is_rolled_independently_while_round_equipment_is_reused() {
    use super::{EngineAction, PendingAction, Runtime};
    use funrounds_core::{NextMode, PlayerTask};
    use rand::{SeedableRng, rngs::StdRng};
    use std::sync::atomic::Ordering;

    fn pending_loadout(runtime: &mut Runtime, tick: i32) -> Vec<String> {
        let task = PlayerTask {
            round: runtime.controller.generation(),
            player: runtime.players.identity(2).expect("player connection exists"),
        };
        runtime.pending.push((task, tick - 1, PendingAction::Loadout));
        let mut actions = runtime.apply_pending(tick);
        assert_eq!(actions.len(), 1);
        match actions.remove(0) {
            EngineAction::Loadout(_, _, equipment) => equipment,
            _ => panic!("spawn should produce a loadout action"),
        }
    }

    fn start_mode(runtime: &mut Runtime, mode: &str, round_sequence: u64) {
        runtime.controller.force_next(NextMode::Id(mode.into())).unwrap();
        let key = runtime.controller.round_key(round_sequence);
        assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
        assert!(runtime.controller.freeze_end(key));
        runtime.round = Some(key);
        runtime.shared_weapon_draws = Default::default();
        runtime.player_weapon_draws.clear();
        runtime.refresh_round_demands();
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);

    let base = r#"{
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Runtime fixture"
        }
    ]
}"#;
    let source = r#"{"schema_version":2,"modes":[
      {"id":"random-start","enabled":true,"name":"Random start","description":"Independent draw per spawn",
        "base":{"loadout":{"weapons":{"pick":[{"from":["ak47","m4a1","glock","p250","hegrenade"],"per_slot":true}],"draw":"per_spawn"}}}},
      {"id":"glock-default","enabled":true,"name":"Glock default","description":"Fixed weapon",
        "base":{"loadout":{"weapons":{"give":["glock"]}}}},
      {"id":"ordinary","enabled":true,"name":"Ordinary","description":"Shared rifle draw",
        "base":{"loadout":{"weapons":{"pick":[{"from":["ak47","awp"],"count":1}],"draw":"shared"}}}}
    ]}"#;
    let mut runtime = running_chicken_runtime(base, "base");
    let mut capabilities = runtime.controller.capabilities();
    capabilities.equipment = true;
    capabilities.clear_weapons = true;
    capabilities.give_weapons = true;
    capabilities.kill_loadout = true;
    assert!(runtime.controller.set_capabilities(capabilities));
    runtime.controller.queue_config(parse_test_config(source).unwrap());

    start_mode(&mut runtime, "random-start", 2);
    let mode = runtime.controller.current_mode().expect("random start mode selected");
    let plan = test_mode_state(mode).loadout.weapons;
    assert_eq!(plan.draw, v2::WeaponDrawScope::PerSpawn);
    let seed = (0..256)
        .find(|seed| {
            let mut rng = StdRng::seed_from_u64(*seed);
            v2::sample_weapons_plan(&plan, &mut rng) != v2::sample_weapons_plan(&plan, &mut rng)
        })
        .expect("seeded runtime should sample different opening pairs");
    let mut expected_rng = StdRng::seed_from_u64(seed);
    let expected_first = v2::sample_weapons_plan(&plan, &mut expected_rng);
    let expected_second = v2::sample_weapons_plan(&plan, &mut expected_rng);
    runtime.rng = StdRng::seed_from_u64(seed);

    let first = pending_loadout(&mut runtime, 2);
    assert_eq!(first, expected_first);
    assert_eq!(first.len(), 3);
    assert_eq!(first.iter().filter(|weapon| ["ak47", "m4a1"].contains(&weapon.as_str())).count(), 1);
    assert_eq!(first.iter().filter(|weapon| ["glock", "p250"].contains(&weapon.as_str())).count(), 1);
    assert!(first.iter().any(|weapon| weapon == "hegrenade"));

    runtime.players.spawn(2, 2, 200).expect("new spawn life tracked");
    let second = pending_loadout(&mut runtime, 3);
    assert_eq!(
        second, expected_second,
        "each spawn must draw from the mode pool instead of reusing round equipment"
    );
    assert_ne!(second, first);
    assert_eq!(second.len(), 3);
    assert!(second.iter().any(|weapon| weapon == "hegrenade"));

    start_mode(&mut runtime, "glock-default", 3);
    runtime.players.spawn(2, 3, 200).expect("new life tracked");
    assert_eq!(pending_loadout(&mut runtime, 4), ["glock"]);

    start_mode(&mut runtime, "ordinary", 4);
    runtime.players.spawn(2, 4, 200).expect("new life tracked");
    let round_equipment = pending_loadout(&mut runtime, 5);
    assert_eq!(round_equipment.len(), 1);
    assert!(matches!(round_equipment[0].as_str(), "ak47" | "awp"));
    runtime.players.spawn(2, 5, 200).expect("new life tracked");
    assert_eq!(pending_loadout(&mut runtime, 6), round_equipment);
    unsafe { clear_takeover_imports() };
}
#[test]
fn old_map_eye_detach_remains_pending_until_native_retry_succeeds() {
    unsafe extern "C" fn failed_reset() -> bool {
        false
    }
    unsafe extern "C" fn successful_reset() -> bool {
        true
    }
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let mut runtime = running_chicken_runtime(include_str!("../../../../../tests/fixtures/configs/minimal.jsonc"), "synthetic");
    runtime.third_person_map_detach_pending = true;
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_ResetThirdPersonEyeTargets = Some(failed_reset);
    }
    assert!(runtime.retry_third_person_map_detach().is_err());
    assert!(runtime.third_person_map_detach_pending);
    assert!(!runtime.cleanup_complete_except_pending_and_prestart_parameters_and_bombs());
    assert!(runtime.effects.is_empty() && runtime.retired_effects.is_empty());
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_ResetThirdPersonEyeTargets = Some(successful_reset);
    }
    runtime.retry_third_person_map_detach().unwrap();
    assert!(!runtime.third_person_map_detach_pending);
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_ResetThirdPersonEyeTargets = None;
    }
}

#[test]
fn pending_spawn_and_takeover_preserve_health_baseline_and_cancel_purchases() {
    use funrounds_core::PlayerTask;
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
    }
    let _takeover_cleanup = RestoreImports(|| unsafe { clear_takeover_imports() });
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "healthshot": {},
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Pending baseline",
            "stats": {
                "health": 237
            }
        }
    ]
}"#,
        "base",
    );
    runtime.spawn(2, 2, true);
    let pending_task = runtime.combat.lives[&2].0;
    assert_eq!(pending_task.player.pawn_handle, u32::MAX);
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(999, Ordering::Relaxed);
    assert_eq!(runtime.apply_pending(3).len(), 1);
    let bound = PlayerTask {
        player: runtime.players.identity(2).unwrap(),
        ..pending_task
    };
    assert_eq!(runtime.combat.lives[&2].0, bound);
    assert_eq!(runtime.chickens.base_health(bound), Ok(237));
    assert!(runtime.chickens.base_health(pending_task).is_err());

    capture_test_life(&mut runtime, 2);
    runtime.healthshot = healthshot::State::active_fixture();
    assert_eq!(runtime.request_healthshot(2), Ok(String::new()));
    let queued = runtime.engine_actions.len();
    assert_eq!(runtime.request_healthshot(2), Ok(String::new()));
    assert_eq!(runtime.engine_actions.len(), queued, "a same-tick duplicate is silent and queues nothing");
    runtime.players.connect(5);
    runtime.controllers.insert(5, 105);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.spawn(5, 3, 500);
    capture_test_life(&mut runtime, 5);
    assert!(runtime.request_healthshot(5).is_ok());
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    let expected = runtime.players.connection_identity(5).unwrap();
    TAKEOVER_PAWN_CONTROLLER.store(105, Ordering::Relaxed);
    runtime.pending_takeovers.push(PendingTakeover {
        rollback_only: false,
        slot: 5,
        controller_handle: 105,
        expected,
        round: bound.round,
        event_tick: 3,
    });
    runtime.apply_pending_takeovers(4);
    let adopted = PlayerTask {
        player: runtime.players.identity(5).unwrap(),
        ..bound
    };
    assert_eq!(runtime.combat.lives[&5].1.attributes().health, 237);
    assert_eq!(runtime.chickens.base_health(adopted), Ok(237));
    assert!(runtime.chickens.base_health(bound).is_err());
    assert!(
        !runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, EngineAction::Healthshot(healthshot::Action::Purchase { .. })))
    );
    assert!(
        runtime.request_healthshot(5).is_ok(),
        "cancelled takeover purchase must allow the new life to buy"
    );
}

#[test]
fn interaction_callbacks_follow_the_pawn_controller_not_the_first_slot() {
    use funrounds_core::PlayerTask;
    use std::sync::atomic::Ordering;
    unsafe extern "C" fn weapons(slot: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(if matches!(slot, 2 | 5) { vec![124] } else { Vec::new() })
    }
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(weapons);
    }
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_WEAPON.store(124, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    for owner in [2, 5] {
        TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(100 + owner, Ordering::Relaxed);
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        let mut runtime = running_chicken_runtime(
            r#"{
    "chicken": {
        "spawn": {
            "per_player": 1
        }
    },
    "healthshot": {},
    "modes": [
        {
            "id": "owner",
            "enabled": true,
            "name": "Owner",
            "description": "Current controller"
        }
    ]
}"#,
            "owner",
        );
        runtime.players.connect(5);
        runtime.players.spawn(5, 1, 200);
        runtime.controllers.insert(5, 105);
        let expected = runtime.players.connection_identity(owner).unwrap();
        let identity = runtime.players.takeover(expected, 200).unwrap();
        let round = runtime.controller.generation();
        let task = PlayerTask { round, player: identity };
        capture_test_life(&mut runtime, owner);
        runtime.chickens.observe_life(task, 100);
        runtime.healthshot = healthshot::State::active_fixture();
        runtime.track_chicken(round, 500);

        runtime.observe_chicken_use_target(200, 500, true);
        assert!(
            matches!(runtime.engine_actions.last(), Some(EngineAction::Chicken(chickens::Action::Eat { task: queued, player, .. })) if *queued == task && player.slot == owner),
            "chicken owner slot={owner}"
        );
        assert!(!runtime.reject_healthshot_use(200, 124), "healthshot owner slot={owner}");
        runtime.queue_healthshot_use(200, 124);
        assert!(
            matches!(runtime.engine_actions.last(), Some(EngineAction::Healthshot(healthshot::Action::Use { task: queued, player, .. })) if *queued == task && player.slot == owner)
        );
        TAKEOVER_HEALTH.store(400, Ordering::Relaxed);
        assert!(runtime.reject_healthshot_use(200, 124), "the actual owner's baseline enforces the cap");

        // A fresh tracker life that does not match the engine pawn must not inherit callbacks.
        runtime.engine_actions.clear();
        TAKEOVER_CHICKEN_TARGET.store(501, Ordering::Relaxed);
        assert!(runtime.track_chicken(round, 501));
        runtime.players.spawn(owner, 2, 201);
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        runtime.observe_chicken_use_target(200, 501, true);
        runtime.queue_healthshot_use(200, 124);
        assert!(runtime.engine_actions.is_empty());
        assert!(runtime.reject_healthshot_use(200, 124));
    }
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_WEAPON.store(-1, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn public_chat_info_and_help_work_without_a_current_mode_but_not_when_disabled() {
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{
    "modes": [
        {
            "id": "chat-gate",
            "enabled": true,
            "name": "Chat gate",
            "description": "Synthetic chat command fixture"
        }
    ]
}"#;
    let mut runtime = running_chicken_runtime(source, "chat-gate");
    let round = runtime.round.unwrap();
    assert!(runtime.controller.end_round(round));
    runtime.effects_ready = false;

    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Idle);
    assert!(!runtime.classic_enabled());
    assert!(runtime.chat_commands_enabled());
    unsafe { crate::s2sdk::__s2sdk_GetGameTime = Some(chat_test_time) };

    for without_toml in [false, true] {
        if without_toml {
            runtime.controller = funrounds_core::v2::RoundController::new(None, runtime.controller.capabilities()).unwrap();
        }
        assert!(runtime.controller.enabled());
        assert!(runtime.chat_commands_enabled());
        let info_cmd = crate::commands::parse_chat(&["say".into(), "!info".into()], false)
            .expect("recognized !info alias")
            .parsed
            .expect("valid !info arguments");
        assert!(runtime.command(info_cmd, 2).unwrap().contains("当前模式：普通游戏"));
        let menu_cmd = crate::commands::parse_chat(&["say".into(), "!fr".into()], false)
            .expect("recognized !fr alias")
            .parsed
            .expect("valid !fr arguments");
        assert_eq!(menu_cmd, crate::commands::Command::Menu);
        for retired in ["!frinfo", "!help", "!frhelp"] {
            assert!(
                crate::commands::parse_chat(&["say".into(), retired.into()], false).is_none(),
                "retired alias {retired} must not parse"
            );
        }
    }

    runtime.controller.set_enabled(false);
    assert!(!runtime.chat_commands_enabled());
    unsafe { crate::s2sdk::__s2sdk_GetGameTime = None };
}

static PAIR_RESTORE_FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PAIR_CHILD_WRITES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
unsafe extern "C" fn pair_test_parent(handle: i32) -> i32 {
    if handle == 123 { 500 } else { -1 }
}
unsafe extern "C" fn pair_test_scale(handle: i32) -> f32 {
    if handle == 123 {
        1.0 / 1.4
    } else {
        f32::from_bits(DROP_SCALE.load(std::sync::atomic::Ordering::Relaxed))
    }
}
unsafe extern "C" fn pair_test_set_scale(handle: i32, value: f32) {
    use std::sync::atomic::Ordering;
    if handle == 123 {
        PAIR_CHILD_WRITES.fetch_add(1, Ordering::Relaxed);
    } else if !(PAIR_RESTORE_FAIL.load(Ordering::Relaxed) && (value - 1.4).abs() < 0.0001) {
        DROP_SCALE.store(value.to_bits(), Ordering::Relaxed);
    }
}

static EATING_DAMAGE_HEADSHOT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe extern "C" fn eating_damage_reentry(
    victim: i32,
    inflictor: i32,
    attacker: i32,
    _: &plugify::Vec3,
    _: &plugify::Vec3,
    amount: f32,
    damage_type: i32,
    weapon: i32,
    skip: bool,
) -> i32 {
    use std::sync::atomic::Ordering;
    crate::damage::with_test_damage_frame_token(70, || {
        let mut multiplier = 1.0;
        let mut headshot = false;
        let action = crate::damage_decision(
            crate::damage::Damage {
                victim,
                attacker,
                inflictor,
                weapon_kind: 0,
                hit_group: -1,
                traced_head: false,
                amount,
                damage_type: damage_type as u32,
                weapon,
                weapon_class: None,
                skip_plugin_rules: skip,
            },
            &mut multiplier,
            &mut headshot,
        );
        EATING_DAMAGE_HEADSHOT.store(headshot, Ordering::Relaxed);
        if action != 0 {
            return 0;
        }
        let before = TAKEOVER_HEALTH.load(Ordering::Relaxed);
        let lost = before.min((amount * multiplier) as i32);
        TAKEOVER_HEALTH.store(before - lost, Ordering::Relaxed);
        if before == lost {
            TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
            if let Some(runtime) = crate::RUNTIME.lock().unwrap().as_mut() {
                runtime.observe_chicken_death(2, 2);
                runtime.observe_chicken_death(2, 2);
            }
        }
        lost
    })
}

#[test]
fn bot_takeover_waits_for_a_real_player_pawn_then_moves_owned_state_and_cancels_old_slot_work() {
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, Phase, PlayerTask};
    use rand::{SeedableRng, rngs::StdRng};
    use std::{collections::HashMap, path::PathBuf, sync::atomic::Ordering, thread::current};

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_OBSERVER.store(false, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_TICK.store(22280, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_HEALTH_WRITES.store(0, Ordering::Relaxed);
    TAKEOVER_WEAPON_READS.store(0, Ordering::Relaxed);
    TAKEOVER_WEAPON_GRANTS.store(0, Ordering::Relaxed);
    unsafe { install_takeover_imports() };
    let _takeover_cleanup = RestoreImports(|| unsafe { clear_takeover_imports() });

    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        speed: true,
        helmet: true,
        energy_shield: true,
        combat_protection: true,
        self_damage: true,
        native_self_damage: true,
        headshots: true,
        ..Capabilities::default()
    };
    let config = parse_test_config(
        r#"{
    "modes": [
        {
            "id": "takeover",
            "enabled": true,
            "name": "Takeover",
            "description": "Synthetic bot takeover lifecycle",
            "stats": {
                "health": {
                    "min": 123,
                    "max": 987
                },
                "helmet": "random",
                "armor": 100
            },
            "combat": {
                "energy_shield": true,
                "spawn_protection": true,
                "kill_protection": true,
                "headshots": "disabled",
                "self_damage": {
                    "kind": "native",
                    "amount": 0.1
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    let mut controller = RoundController::new(Some(config), capabilities).unwrap();
    let round_key = controller.round_key(1);
    let mut rng = StdRng::seed_from_u64(19);
    assert!(controller.start_round(round_key, false, &mut rng));
    assert!(controller.freeze_end(round_key));
    assert_eq!(controller.phase(), Phase::Running);
    let round = controller.generation();
    let mode = controller.current_mode().unwrap().clone();

    let mut players = funrounds_core::PlayerTracker::default();
    players.connect(2);
    players.connect(5);
    players.connect(7);
    let bot_identity = players.spawn(5, 50, 200).unwrap();
    let second_bot_identity = players.spawn(7, 70, 200).unwrap();
    let expected = players.connection_identity(2).unwrap();
    let bot = crate::game::LivePlayer {
        slot: 5,
        controller_handle: 105,
        pawn_handle: 200,
    };
    let bot_task = PlayerTask { round, player: bot_identity };
    let second_bot_task = PlayerTask {
        round,
        player: second_bot_identity,
    };
    let respawn_task = players.respawn_task(2, round).unwrap();
    let (layers, state) = test_layers(&mode, &mut rng);
    let mut combat_life = funrounds_core::CombatLife::from_v2(&state, 0.0);
    combat_life.protect(0.0);
    let old_attributes = combat_life.attributes();
    let mut effect = crate::effects::Effect::capture(bot, bot_identity, round, &mode, old_attributes, state, layers).unwrap();
    let buff = v2::CapabilityPack {
        modifier_layers: vec![v2::ModifiersLayer {
            damage_taken_multiplier: Some(v2::NumericMod {
                set: Some(v2::DrawValue::Fixed(0.5)),
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    effect.layers.set(v2::OverlayPriority::TimedBuff, 9, Some(buff));
    effect.state = effect.layers.resolve(&[], &mut rng);
    assert_eq!(effect.state.modifiers.damage_taken_multiplier, 0.5);
    let duplicate = test_effect(
        crate::game::LivePlayer {
            slot: 7,
            controller_handle: 107,
            pawn_handle: 200,
        },
        second_bot_identity,
        round,
        &mode,
        old_attributes,
    )
    .unwrap();
    assert!(combat_life.absorb_v2(9.0) < 9.0);
    let old_shield = combat_life.shield();
    assert_eq!(old_shield, Some(94));

    let mut runtime = Runtime {
        listener_demand: ModeListenerDemand::from_config(controller.config()),
        round_demands: controller
            .current_mode()
            .zip(controller.config())
            .map_or_else(Vec::new, |(mode, config)| {
                v2::missing_capabilities_for_mode(v2::Capabilities::default(), mode, config, false)
            }),
        controller,
        config_path: PathBuf::new(),
        i18n_path: PathBuf::new(),
        texts: funrounds_core::TextBundle::embedded("zh-CN").unwrap(),
        pending_texts: None,
        game_thread: current().id(),
        rng,
        last_tick: None,
        round: Some(round_key),
        round_log: super::RoundLog::default(),
        prestarted_round: None,
        players,
        controllers: HashMap::from([(2, 102), (5, 105), (7, 107)]),
        pending_takeovers: vec![PendingTakeover {
            rollback_only: false,
            slot: 2,
            controller_handle: 102,
            expected,
            round,
            event_tick: 10,
        }],
        pending: vec![(bot_task, 9, PendingAction::Loadout), (second_bot_task, 9, PendingAction::Loadout)],
        equipment_lifecycle: crate::effects::equipment::EquipmentLifecycle::default(),
        grenade_rain: super::grenade_rain::Rain::default(),
        wood_build: Default::default(),
        wood_build_runtime_ready: false,
        reload_sync: crate::runtime::reload_sync::Reload::default(),
        hud: Default::default(),
        effects: HashMap::from([(5, effect), (7, duplicate)]),
        retired_effects: Vec::new(),
        death_presentation: Default::default(),
        third_person_map_detach_pending: false,
        birth_layers: Default::default(),
        shared_weapon_draws: Default::default(),
        player_weapon_draws: Default::default(),
        parameters: crate::parameters::Parameters::default(),
        mutators: None,
        personal_grants: Default::default(),
        healthshot: healthshot::State::default(),
        ground_reverse: crate::ground_reverse::GroundReverse::default(),
        air_strafe: Default::default(),
        pose_motion: Default::default(),
        player_ground_support: Default::default(),
        player_bunnyhop: Default::default(),
        night_vision: crate::night_vision::NightVision::default(),
        ghost: crate::effects::GhostRuntime::default(),
        silhouette_glow: crate::effects::SilhouetteGlowRuntime::default(),
        identification: crate::identification::Identification::default(),
        team_names: crate::parameters::Parameters::default(),
        last_name: None,
        welcomes: Vec::new(),
        preferences: None,
        effects_ready: true,
        capability_reasons: Vec::new(),
        faults: crate::fault::Faults::new(capabilities),
        team_match: None,
        football: crate::runtime::football::State::default(),
        chrono: Default::default(),
        devour: Default::default(),
        assist: Default::default(),
        weapon_charge: Default::default(),
        rewind: Default::default(),
        fire_rate_cycle_offset: None,
        recipe_hurt: Default::default(),
        rules: Default::default(),
        knife_strikes: Default::default(),
        team_conversions: Default::default(),
        target_attack_callback_attempted: false,
        recoil_impulse: Default::default(),
        team_flash: Default::default(),
        leave_chicken: Default::default(),
        c4_access: crate::runtime::c4_access::State::default(),
        periodic_movement: None,
        money_income: Default::default(),
        respawning: respawn::State {
            dead: vec![(respawn_task, respawn::DeathTarget::WaveController(102), 2, 5.0)],
            round: vec![(bot_task, bot, 2, 5.0)],
            ..respawn::State::default()
        },
        bombs: crate::bombs::Bombs::default(),
        carrier_chicken: Default::default(),
        projectiles: crate::projectiles::Projectiles::default(),
        launcher_flights: Default::default(),
        boss: Default::default(),
        hostage_rescue: crate::compat::hostage_rescue::State::default(),
        chickens: crate::chicken_adapter::ChickenAdapter::default(),
        ordinary_chickens: chickens::State::default(),
        use_target_hook_ready: false,
        grapple_bomb_use_ready: true,
        use_target_hook_requested: false,
        use_target_probe_retry_at: 0.0,
        grapple: super::grapple::State::default(),
        grenade_guidance_spawn_listener_available: false,
        grenade_guidance_spawn_listener_requested: false,
        grenade_guidance_spawn_listener_ready: false,
        grenade_guidance_probe_ready: false,
        composed: crate::runtime::composed::State::default(),
        regions: crate::runtime::regions::State::default(),
        shooting: crate::runtime::shooting::State::default(),
        proximity: crate::runtime::proximity::State::default(),
        teamkills: crate::runtime::teamkill::State::default(),
        afterburns: crate::afterburn::Afterburns::default(),
        impacts: Vec::new(),
        chicken_impacts: Vec::new(),
        combat: combat::State {
            lives: HashMap::from([(5, (bot_task, combat_life))]),
            ..combat::State::default()
        },
        suicides: crate::suicide::Suicides::default(),
        death_explosives: suicide::DeathExplosions::default(),
        potato_mines: Default::default(),
        engine_actions: vec![EngineAction::Loadout(bot_task, bot, vec!["ak47".into()])],
        equipment_in_flight: 0,
        settling_loadouts: Vec::new(),
        pending_round_bgm: None,
        prestart_context: None,
        warmup_active: false,
        warmup_activation_pending: false,
        warmup_round_faulted: false,
        round_transition_waiting: false,
        public_properties: public_properties::State::default(),
    };
    runtime.rules.record_buff(bot_task, 9, 1_000_000.0);
    let _scale = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
            s2sdk::__s2sdk_SetEntityModelScale = drop_test_set_scale;
        }
    };
    DROP_SCALE.store(1.0f32.to_bits(), Ordering::Relaxed);
    runtime.public_properties.set_grant_body_scale(bot_task, Some(1.6)).unwrap();
    let (refill_id, _) = runtime
        .equipment_lifecycle
        .queue(bot_task, bot, crate::effects::equipment::GrenadeKind::He);
    let refill = runtime.equipment_lifecycle.start(refill_id).unwrap();
    assert!(runtime.equipment_lifecycle.current(refill));

    // A newly connected post-match pawn can have 100 HP while still LIFE_DEAD.
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(2, Ordering::Relaxed);
    let live = crate::game::LivePlayer::resolve(2);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    assert!(live.is_none(), "positive health does not make an unspawned pawn live");

    // Health alone must not turn a live observer pawn into a takeover target.
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_OBSERVER.store(true, Ordering::Relaxed);
    assert!(crate::game::LivePlayer::resolve(2).is_none());
    runtime.apply_pending_takeovers(11);
    assert_eq!(runtime.pending_takeovers.len(), 1);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);

    // Pawn binding may lag the event by many frames; retain the pending identity.
    TAKEOVER_OBSERVER.store(false, Ordering::Relaxed);
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    runtime.apply_pending_takeovers(20);
    assert_eq!(runtime.pending_takeovers.len(), 1);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);

    static WARNINGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn capture_takeover_warning(text: &plugify::Str) {
        WARNINGS.lock().unwrap().push(text.to_string());
    }
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    crate::logging::poll();
    unsafe { crate::s2sdk::__s2sdk_PrintToServer = Some(capture_takeover_warning) };
    runtime.apply_pending_takeovers(21);
    crate::logging::poll();
    unsafe { crate::s2sdk::__s2sdk_PrintToServer = Some(takeover_print) };
    let warnings = WARNINGS.lock().unwrap();
    assert!(warnings.iter().any(|line| line.contains("operation=bot_takeover.effect")
        && line.contains("slot=2 pawn=200 controller=102 source_slot=7")
        && line.contains("duplicate effect owner was retired")));
    assert!(!runtime.effects.contains_key(&7));
    assert_eq!(runtime.controller.generation(), round);
    assert_eq!(runtime.controller.phase(), Phase::Running);
    assert!(runtime.effects_ready);
    assert_eq!(runtime.faults.operation_warning_count(), 1);
    let status = super::format_status("phase=Running", &runtime.faults, false, "");
    assert!(status.contains("recovery=Ready cleanup_pending=false operation_warnings=1"));
    let adopted = runtime.players.identity(2).unwrap();
    let adopted_task = PlayerTask { round, player: adopted };
    assert!(runtime.rules.is_clean(), "donor expiry must not remain after adoption");
    assert_eq!(runtime.effects[&2].state.modifiers.damage_taken_multiplier, 1.0);
    assert_eq!(runtime.birth_layers[&2].2.modifiers.damage_taken_multiplier, 1.0);
    assert!(!runtime.birth_layers.contains_key(&5));
    runtime.public_properties.release_body_scale(bot_identity);
    assert_eq!(
        f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)),
        1.6,
        "donor cleanup must not remove the adopted pawn's scale"
    );
    runtime.public_properties.release_body_scale(adopted);
    assert_eq!(
        f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)),
        1.0,
        "the recipient owns native scale restoration"
    );
    let human = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    assert_ne!(adopted, expected);
    assert_eq!(adopted.pawn_handle, 200);
    assert!(runtime.players.validates(adopted_task, round, 200));
    assert!(!runtime.players.validates(bot_task, round, 200));
    assert!(!runtime.players.validates(second_bot_task, round, 200));
    assert_eq!(runtime.effects.get(&2).unwrap().identity, adopted);
    assert!(!runtime.effects.contains_key(&5));
    assert_eq!(runtime.combat.lives.get(&2).unwrap().0, adopted_task);
    assert_eq!(runtime.combat.lives.get(&2).unwrap().1.shield(), old_shield);
    assert_eq!(runtime.combat.lives.get(&2).unwrap().1.attributes(), old_attributes);
    assert_eq!(runtime.effects.get(&2).unwrap().attributes, old_attributes);
    assert!(runtime.combat.lives.get(&2).unwrap().1.protected(0.25));
    assert!(!runtime.combat.lives.contains_key(&5));
    assert!(runtime.pending.is_empty());
    assert!(runtime.respawning.dead.is_empty());
    assert!(runtime.respawning.round.is_empty());
    assert!(runtime.engine_actions.is_empty());
    assert!(!runtime.equipment_lifecycle.current(refill));
    assert_eq!(TAKEOVER_HEALTH_WRITES.load(Ordering::Relaxed), 0);
    assert_eq!(TAKEOVER_WEAPON_GRANTS.load(Ordering::Relaxed), 0);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);

    // A real shield-hit receipt is consumed once; a later unhit weapon_fire keeps Native damage.
    let fired = super::fired_weapon(human, "weapon_revolver").unwrap();
    assert_eq!(fired.item_definition, 64);
    let shot = super::combat::NativeSelfDamageShot {
        task: adopted_task,
        player: human,
        tick: 22280,
        weapon: fired,
        player_hit: false,
    };
    runtime.combat.native_self_damage_shots.insert(human.slot, shot.clone());
    let absorbed_bullet = crate::damage::Damage {
        victim: 300,
        attacker: human.pawn_handle,
        inflictor: human.pawn_handle,
        weapon_kind: 1,
        hit_group: 3,
        traced_head: false,
        amount: 85.77,
        damage_type: crate::damage::DMG_BULLET,
        weapon: 123,
        weapon_class: Some("weapon_deagle".into()),
        skip_plugin_rules: false,
    };
    runtime.mark_native_shot_hit(human, &absorbed_bullet);
    assert!(runtime.combat.native_self_damage_shots.get(&human.slot).unwrap().player_hit);
    let native_self_hit = crate::damage::Damage {
        victim: human.pawn_handle,
        attacker: human.pawn_handle,
        inflictor: human.pawn_handle,
        weapon_kind: 0,
        hit_group: -1,
        traced_head: false,
        amount: 430.0,
        damage_type: 0,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    let self_damage_players = crate::game::DamagePlayers {
        victim: Some(human),
        attacker: Some(human),
    };
    assert!(runtime.suppress_hit_native_self_damage(&native_self_hit, &self_damage_players));
    assert!(!runtime.suppress_hit_native_self_damage(&native_self_hit, &self_damage_players));
    runtime
        .combat
        .native_self_damage_shots
        .insert(human.slot, super::combat::NativeSelfDamageShot { player_hit: false, ..shot });
    assert!(!runtime.suppress_hit_native_self_damage(&native_self_hit, &self_damage_players));
    assert!(!runtime.combat.native_self_damage_shots.contains_key(&human.slot));

    // A head hit is filtered before the target's shield. It is still a real
    // player hit, not a miss, whether that target currently has a shield or not.
    unsafe extern "C" fn target_pawn(slot: i32) -> usize {
        if slot == 7 { 500 } else { unsafe { takeover_current_pawn(slot) } }
    }
    unsafe extern "C" fn target_controller(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i32 {
        if (entity, class.as_str(), field.as_str()) == (500, "CBasePlayerPawn", "m_hController") {
            107
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
        }
    }
    let target_imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = target_pawn;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = target_controller;
        }
    };
    let target_identity = runtime.players.spawn(7, 71, 500).unwrap();
    runtime.controllers.insert(7, 107);
    let target = crate::game::LivePlayer {
        slot: 7,
        controller_handle: 107,
        pawn_handle: 500,
    };
    let head_players = crate::game::DamagePlayers {
        victim: Some(target),
        attacker: Some(human),
    };
    let head_hit = crate::damage::Damage {
        victim: target.pawn_handle,
        hit_group: 1,
        ..absorbed_bullet
    };
    for shield_present in [true, false] {
        let mut target_life = test_combat_life(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        target_life.protect(crate::s2sdk::GetGameTime());
        if !shield_present {
            assert!(target_life.absorb_v2(1000.0) < 1000.0);
            assert_eq!(target_life.shield(), Some(0));
        }
        let shield_before = target_life.shield();
        runtime.combat.lives.insert(
            7,
            (
                PlayerTask {
                    round,
                    player: target_identity,
                },
                target_life,
            ),
        );
        runtime.combat.native_self_damage_shots.insert(
            human.slot,
            super::combat::NativeSelfDamageShot {
                task: adopted_task,
                player: human,
                tick: 22280,
                weapon: super::fired_weapon(human, "weapon_revolver").unwrap(),
                player_hit: false,
            },
        );
        runtime.record_native_player_hit(&head_hit, &head_players);
        assert!(runtime.suppress_hit_native_self_damage(&native_self_hit, &self_damage_players));
        assert_eq!(runtime.combat.lives.get(&7).unwrap().1.shield(), shield_before);
    }

    // The receipt is established before protection, head-only filtering or
    // delayed settlement. None of these changes a real body hit into a miss.
    let mut body_hit = crate::damage::Damage { hit_group: 3, ..head_hit };
    assert!(runtime.combat_protected(&head_players));
    assert_eq!(body_hit.headshot_policy(v2::HeadshotsMode::Only, true, true).0, 1);
    for (amount, internal, kind, damage_type, expected_hit) in [
        (17.0, false, 1, crate::damage::DMG_BULLET, true),
        (17.0, false, 1, 0x1000000, true),
        (0.0, false, 1, crate::damage::DMG_BULLET, false),
        (17.0, true, 1, crate::damage::DMG_BULLET, false),
        (17.0, false, 0, crate::damage::DMG_BLAST, false),
    ] {
        body_hit.amount = amount;
        body_hit.skip_plugin_rules = internal;
        body_hit.damage_type = damage_type;
        body_hit.weapon_kind = kind;
        runtime.combat.native_self_damage_shots.insert(
            human.slot,
            super::combat::NativeSelfDamageShot {
                task: adopted_task,
                player: human,
                tick: 22280,
                weapon: super::fired_weapon(human, "weapon_revolver").unwrap(),
                player_hit: false,
            },
        );
        runtime.record_native_player_hit(&body_hit, &head_players);
        assert_eq!(
            runtime.suppress_hit_native_self_damage(&native_self_hit, &self_damage_players),
            expected_hit
        );
    }

    drop(target_imports);
    // Connection reuse and a prior-round event cannot rebind the pawn again.
    let stale_connection = runtime.players.connection_identity(2).unwrap();
    runtime.players.disconnect(2);
    assert!(runtime.players.connect(2));
    runtime.pending_takeovers.push(PendingTakeover {
        rollback_only: false,
        slot: 2,
        controller_handle: 102,
        expected: stale_connection,
        round,
        event_tick: 21,
    });
    runtime.apply_pending_takeovers(22);
    assert!(runtime.pending_takeovers.is_empty());
    assert!(runtime.players.identity(2).is_none());

    let current_connection = runtime.players.connection_identity(2).unwrap();
    let stale_round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    assert_ne!(stale_round, runtime.controller.generation());
    runtime.pending_takeovers.push(PendingTakeover {
        rollback_only: false,
        slot: 2,
        controller_handle: 102,
        expected: current_connection,
        round: stale_round,
        event_tick: 22,
    });
    runtime.apply_pending_takeovers(23);
    assert!(runtime.pending_takeovers.is_empty());
    assert!(runtime.players.identity(2).is_none());

    // Round-end cleanup restores the pawn's baseline health and leaves only its tagged Finish.
    TAKEOVER_PAWN_CONTROLLER.store(105, Ordering::Relaxed);
    let finish_source_identity = runtime.players.spawn(5, 51, 200).unwrap();
    let finish_source = crate::game::LivePlayer {
        slot: 5,
        controller_handle: 105,
        pawn_handle: 200,
    };
    let finish_source_task = PlayerTask {
        player: finish_source_identity,
        round,
    };
    runtime.effects.clear();
    let finish_effect = test_effect(
        finish_source,
        finish_source_identity,
        round,
        &mode,
        test_attributes(&mode, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1)),
    )
    .unwrap();
    runtime.effects.insert(finish_source.slot, finish_effect);
    TAKEOVER_HEALTH.store(5, Ordering::Relaxed);
    let finish_anchor = TAKEOVER_HEALTH.load(Ordering::Relaxed) as f32 * 10.0;
    assert_eq!(finish_anchor, 50.0);
    runtime.suicides.entries.insert(
        finish_source.slot,
        crate::suicide::Entry {
            task: finish_source_task,
            player: finish_source,
            c4: 901,
            look_down: false,
            sequence: Some(funrounds_core::SuicideSequence::begin(finish_source_task, 0.0, 90).unwrap()),
            owned: None,
        },
    );
    runtime.suicides.pending.push(crate::suicide::Action::Finish {
        task: finish_source_task,
        player: finish_source,
        amount: finish_anchor,
        tick: 90,
        after_round_end: false,
    });
    assert!(runtime.controller.end_round(round_key));
    runtime.cleanup_effects(true);
    assert!(runtime.suicides.entries.is_empty());
    assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 100);
    let before_takeover_finish = match runtime.suicides.pending.as_slice() {
        [action @ crate::suicide::Action::Finish { after_round_end: true, .. }] => *action,
        _ => panic!("round-end cleanup must retain exactly one tagged Finish"),
    };
    assert_eq!(runtime.prepare_suicide_finish(before_takeover_finish), Some(1000.0));

    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    let finish_takeover_round = runtime.controller.generation();
    runtime.pending_takeovers.push(PendingTakeover {
        rollback_only: false,
        slot: 2,
        controller_handle: 102,
        expected: current_connection,
        round: finish_takeover_round,
        event_tick: 30,
    });
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    runtime.apply_pending_takeovers(31);
    let finish_after_takeover = match runtime.suicides.pending.as_slice() {
        [action @ crate::suicide::Action::Finish { after_round_end: true, .. }] => *action,
        _ => panic!("same-pawn takeover must preserve the deferred Finish"),
    };
    assert_eq!(finish_after_takeover.task().player.slot, 2);
    assert_eq!(finish_after_takeover.player().slot, 2);
    assert!(runtime.action_valid(&EngineAction::Suicide(suicide::Action::SelfDestruct(finish_after_takeover))));
    assert_eq!(runtime.prepare_suicide_finish(finish_after_takeover), Some(1000.0));
    assert_eq!(runtime.prepare_suicide_finish(before_takeover_finish), None);

    // Typed handle reads preserve all CHandle bits, including the sign bit.
    let high_bit_controller = i32::MIN + 2;
    TAKEOVER_CONTROLLER_HANDLE.store(high_bit_controller, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(high_bit_controller, Ordering::Relaxed);
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    assert_eq!(player.controller_handle, high_bit_controller);
    assert_eq!(player.pawn_controller(), Some(high_bit_controller));

    assert_eq!(TAKEOVER_WEAPON_READS.load(Ordering::Relaxed), 1);
}

static COMPOSED_SPEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static FRIENDLY_FIRE_TARGET_HEALTH: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(90);
static COMPOSED_FLAGS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);
static COMPOSED_FLASH_UNTIL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static COMPOSED_FLASH_DURATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
unsafe extern "C" fn composed_velocity(_: i32) -> plugify::Vec3 {
    plugify::Vec3 {
        x: f32::from_bits(COMPOSED_SPEED.load(std::sync::atomic::Ordering::Relaxed)),
        y: 0.0,
        z: 300.0,
    }
}
unsafe extern "C" fn composed_flags(_: i32) -> i32 {
    COMPOSED_FLAGS.load(std::sync::atomic::Ordering::Relaxed)
}
unsafe extern "C" fn composed_event_float(event: usize, _: &plugify::Str) -> f32 {
    if event == 0 { 2.0 } else { event as f32 }
}
static COMPOSED_SECOND_FLASH_UNTIL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static COMPOSED_SECOND_FLASH_DURATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn composed_flash_field(pawn: usize, field: &plugify::Str) -> &'static std::sync::atomic::AtomicU32 {
    match (pawn == 500, field.as_str() == "m_blindUntilTime") {
        (false, true) => &COMPOSED_FLASH_UNTIL,
        (false, false) => &COMPOSED_FLASH_DURATION,
        (true, true) => &COMPOSED_SECOND_FLASH_UNTIL,
        (true, false) => &COMPOSED_SECOND_FLASH_DURATION,
    }
}
unsafe extern "C" fn composed_read_flash(pawn: usize, _: &plugify::Str, field: &plugify::Str, _: i32) -> f64 {
    f64::from(f32::from_bits(
        composed_flash_field(pawn, field).load(std::sync::atomic::Ordering::Relaxed),
    ))
}
unsafe extern "C" fn composed_write_flash(pawn: usize, _: &plugify::Str, field: &plugify::Str, value: f64, _: bool, _: i32) {
    use std::sync::atomic::Ordering;
    composed_flash_field(pawn, field).store((value as f32).to_bits(), Ordering::Relaxed);
}
pub(super) struct ComposedImports;
impl Drop for ComposedImports {
    fn drop(&mut self) {
        TAKEOVER_SECOND_PAWN.store(0, std::sync::atomic::Ordering::Relaxed);
        unsafe {
            clear_takeover_imports();
            crate::s2sdk::__s2sdk_GetEntityMoveType = None;
            crate::s2sdk::__s2sdk_GetClientAbsVelocity = None;
            crate::s2sdk::__s2sdk_GetClientFlags = None;
            crate::s2sdk::__s2sdk_GetClientAbsOrigin = None;
            crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = None;
            crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
            crate::s2sdk::__s2sdk_GetEventFloat = None;
            crate::s2sdk::__s2sdk_GetEventInt = None;
            crate::s2sdk::__s2sdk_GetEventString = None;
            crate::s2sdk::__s2sdk_GetEventPlayerSlot = None;
            crate::s2sdk::__s2sdk_EmitSoundToClient = None;
            crate::s2sdk::__s2sdk_DropWeapon = None;
            crate::s2sdk::__s2sdk_GetClientKills = None;
            crate::s2sdk::__s2sdk_GetClientDeaths = None;
            crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport = None;
            crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = None;
            crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = None;
        }
    }
}
pub(super) fn composed_runtime(source: &str) -> (Runtime, ComposedImports) {
    use std::sync::atomic::Ordering;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(90, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    COMPOSED_SPEED.store(0.0f32.to_bits(), Ordering::Relaxed);
    COMPOSED_FLAGS.store(1, Ordering::Relaxed);
    unsafe extern "C" fn walk(_: i32) -> crate::s2sdk::MoveType {
        crate::s2sdk::MoveType::Walk
    }
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityMoveType = Some(walk);
        crate::s2sdk::__s2sdk_GetClientAbsVelocity = Some(composed_velocity);
        crate::s2sdk::__s2sdk_GetClientFlags = Some(composed_flags);
        crate::s2sdk::__s2sdk_GetClientAbsOrigin = Some(takeover_entity_origin);
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(composed_read_flash);
        crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(composed_write_flash);
        crate::s2sdk::__s2sdk_GetEventFloat = Some(composed_event_float);
        crate::s2sdk::__s2sdk_EmitSoundToClient = Some(formal53_emit_sound);
    }

    let caps = funrounds_core::Capabilities {
        teamkill_punishment: true,
        hegrenade_impulse: true,
        weapon_damage: true,
        energy_shield: true,
        delayed_damage: true,
        health_speed: true,
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        respawn: true,
        respawn_wave: true,
        proximity_he: true,
        proximity_flash: true,
        proximity_smoke: true,
        proximity_molotov: true,
        proximity_incendiary: true,
        proximity_decoy: true,
        explosive_bullets: true,
        friendly_fire_heal: true,
        lifesteal: true,
        random_damage: true,
        medical_smoke: true,
        trampoline: true,
        money: true,
        periodic_speed: true,
        periodic_gravity: true,
        grapple: true,
        chrono: true,
        potato_mine: true,
        taser_charge: true,
        grenade_launcher: true,
        native_weapon_shot: true,
        damage_multiplier: true,
        chicken_pose: true,
        third_person: true,
        target_attack_hold: true,
        target_movement_hold: true,
        headshots: true,
        clear_weapons: true,
        fall_damage_scale: true,
        personal_hurt: true,
        personal_hit_bullet: true,
        personal_movement: true,
        recipe_on_hurt: true,
        recipe_on_lethal: true,
        ordinary_chickens: true,
        recipe_bullet_impact: true,
        spatial_transfer: true,
        leave_chicken: true,
        temporal_rewind: true,
        personal_revive_location: true,
        model_scale: true,
        health_decay: true,
        ammo: true,
        give_weapons: true,
        kill_loadout: true,
        equipment: true,
        fov: true,
        recipe_on_fire: true,
        combat_protection: true,
        hide_radar: true,
        hide_player_identification: true,
        personal_kill_heal: true,
        personal_chain_damage: true,
        regeneration: true,
        chicken_aura: true,
        dont_stop: true,
        hot_floor: true,
        long_flash: true,
        afterburn: true,
        weapon_on_fire: true,
        translucent: true,
        ghost_visibility: true,
        ghost_breath: true,
        team_names: true,
        self_damage: true,
        native_self_damage: true,
        big_head: true,
        boss_evolution: true,
        boss_battle: true,
        temporary_team_conversion: true,
        allow_full_magazine_reload: true,
        ground_knives: true,
        give_knife: true,
        team_flash: true,
        ..funrounds_core::Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "composed", caps);
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.prepare_birth(task);
    let mode = runtime.controller.current_mode().unwrap();
    let (_, layers, state) = runtime.birth_layers[&2].clone();
    let attributes = runtime.combat.lives[&2].1.attributes();
    let effect = crate::effects::Effect::capture(player, task.player, task.round, mode, attributes, state, layers).unwrap();
    runtime.equipment_lifecycle.commit_birth(task);
    runtime.effects.insert(2, effect);
    (runtime, ComposedImports)
}

pub(super) fn add_composed_second(runtime: &mut Runtime) {
    TAKEOVER_SECOND_PAWN.store(500, std::sync::atomic::Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    capture_test_life(runtime, 5);
}

fn capture_test_life(runtime: &mut Runtime, slot: i32) {
    let player = LivePlayer::resolve(slot).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.prepare_birth(task);
    let mode = runtime.controller.current_mode().unwrap();
    let (_, layers, state) = runtime.birth_layers[&slot].clone();
    let attributes = runtime.combat.lives[&slot].1.attributes();
    let effect = crate::effects::Effect::capture(player, task.player, task.round, mode, attributes, state, layers).unwrap();
    runtime.equipment_lifecycle.commit_birth(task);
    runtime.effects.insert(slot, effect);
}

#[test]
fn composed_movement_uses_horizontal_speed_and_grounding_without_catchup_or_stale_damage() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"dont_stop":{},"hot_floor":{}}}]}"#,
    );
    runtime.update_composed(0.0, 1);
    runtime.update_composed(1.5, 2);
    assert_eq!(runtime.engine_actions.len(), 1, "vertical velocity does not count as horizontal movement");
    runtime.update_composed(2.0, 3);
    assert_eq!(runtime.engine_actions.len(), 2, "first floor burn after two continuous grounded seconds");
    runtime.update_composed(4.0, 4);
    assert_eq!(runtime.afterburns.entries().len(), 1);
    assert_eq!(runtime.afterburns.entries()[0].2, 9.0);
    COMPOSED_FLAGS.store(0, Ordering::Relaxed);
    COMPOSED_SPEED.store(30.0f32.to_bits(), Ordering::Relaxed);
    runtime.engine_actions.clear();
    runtime.update_composed(4.5, 5);
    assert!(runtime.engine_actions.is_empty());
    assert_eq!(runtime.afterburns.entries()[0].2, 9.0, "airborne does not extinguish existing embers");
    COMPOSED_SPEED.store(0.0f32.to_bits(), Ordering::Relaxed);
    runtime.update_composed(5.0, 6);
    assert!(runtime.engine_actions.is_empty(), "moving starts a fresh stationary grace");
    runtime.update_composed(6.0, 7);
    let action = runtime.engine_actions.pop().unwrap();
    assert!(runtime.action_valid(&action));
    runtime.players.death(2);
    assert!(!runtime.action_valid(&action), "old queued damage cannot act on a later life");
    let (mut frozen, _frozen_imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"dont_stop":{},"hot_floor":{}}}]}"#,
    );
    let mut controller = funrounds_core::v2::RoundController::new(frozen.controller.config().cloned(), frozen.controller.capabilities()).unwrap();
    controller.force_next(funrounds_core::NextMode::Id("composed".into())).unwrap();
    let round = controller.round_key(10);
    assert!(controller.start_round(round, false, &mut frozen.rng));
    frozen.controller = controller;
    frozen.update_composed(20.0, 10);
    assert!(frozen.controller.freeze_end(round));
    frozen.update_composed(20.01, 11);
    assert!(
        frozen.engine_actions.is_empty(),
        "damage during freeze cannot accumulate movement penalty debt"
    );

    let (mut protected, _protected_imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"dont_stop":{},"hot_floor":{}}}]}"#,
    );
    protected.combat.lives.get_mut(&2).unwrap().1.protect(10.0);
    protected.update_composed(10.0, 20);
    protected.update_composed(10.49, 21);
    assert!(protected.engine_actions.is_empty(), "protection blocks both movement penalties");
    assert!(protected.afterburns.entries().is_empty(), "protection cannot accumulate an ignition");
    protected.update_composed(10.51, 22);
    protected.update_composed(11.98, 23);
    assert!(protected.engine_actions.is_empty(), "protection expiry starts a fresh stationary grace");
    protected.update_composed(12.0, 24);
    assert_eq!(protected.engine_actions.len(), 1, "stationary penalty resumes after the fresh grace");
    protected.update_composed(12.6, 25);
    assert_eq!(protected.engine_actions.len(), 2, "floor penalty resumes after a fresh grounded interval");
}

#[test]
fn round_fault_preserves_the_mode_pool_without_retrying_the_failed_warmup() {
    use funrounds_core::Phase;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}],"warmup":{"loadout":{"clear_weapons":"none","give_knife":"none","ammo":"inherit","fast_switch":false},"movement":{"self_push":false},"rules":{"respawn":false}}}"#,
    );
    let available = runtime.controller.capabilities();
    runtime.controller.clear_active_round();
    assert!(runtime.controller.start_warmup());
    runtime.warmup_active = true;
    let previous_generation = runtime.controller.generation();

    runtime.handle_fault(crate::fault::Fault::round("player property write mismatch"));
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert_ne!(runtime.controller.generation(), previous_generation);
    assert_eq!(runtime.faults.capabilities(), available);
    assert!(runtime.cleanup_complete());
    runtime.finish_recovery();
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);

    runtime.sync_warmup(Some(true), 100, None);
    assert_eq!(runtime.controller.phase(), Phase::Idle, "the failed warmup must not retry every frame");
    runtime.sync_warmup(None, 101, None);
    runtime.sync_warmup(Some(true), 102, None);
    assert_eq!(
        runtime.controller.phase(),
        Phase::Idle,
        "unreadable warmup state does not confirm its end"
    );
    runtime.sync_warmup(Some(false), 103, None);
    assert!(!runtime.warmup_round_faulted);
    runtime.controller.force_next(funrounds_core::NextMode::Id("composed".into())).unwrap();
    let next = runtime.controller.round_key(2);
    assert!(runtime.prepare_round(next, false));
    assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
}

#[test]
fn round_fault_after_prestart_keeps_the_same_engine_round_consumed() {
    use funrounds_core::Phase;
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}]}"#,
    );
    let prestarted = runtime.prestarted_round.expect("test round was preselected");
    let available = runtime.controller.capabilities();

    runtime.handle_fault(crate::fault::Fault::round("player loadout failed before round_start"));
    assert_eq!(runtime.prestarted_round, Some(prestarted));
    runtime.finish_recovery();
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    TAKEOVER_TICK.store(100, Ordering::Relaxed);
    runtime.event("round_start", 0);
    assert_eq!(runtime.round, Some(prestarted));
    assert_eq!(
        runtime.controller.phase(),
        Phase::Idle,
        "round_start must not reselect after this round failed"
    );
    assert!(runtime.controller.current_mode().is_none());
    assert_eq!(runtime.controller.capabilities(), available);
    assert!(runtime.prestarted_round.is_none());
}

#[test]
fn composed_flash_is_deferred_and_disable_restores_only_its_owned_extension() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"long_flash":{}}}]}"#,
    );
    COMPOSED_FLASH_UNTIL.store(2.0f32.to_bits(), Ordering::Relaxed);
    COMPOSED_FLASH_DURATION.store(2.0f32.to_bits(), Ordering::Relaxed);
    runtime.queue_long_flash(2, 0);
    runtime.update_composed(0.0, TAKEOVER_TICK.load(Ordering::Relaxed));
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 2.0);
    runtime.update_composed(0.1, TAKEOVER_TICK.load(Ordering::Relaxed) + 1);
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 6.0);
    assert_eq!(f32::from_bits(COMPOSED_FLASH_DURATION.load(Ordering::Relaxed)), 6.0);
    runtime.cleanup_composed();
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 2.0);
    assert_eq!(f32::from_bits(COMPOSED_FLASH_DURATION.load(Ordering::Relaxed)), 2.0);
    runtime.queue_long_flash(2, 0);
    runtime.update_composed(0.1, TAKEOVER_TICK.load(Ordering::Relaxed) + 1);
    COMPOSED_FLASH_UNTIL.store(20.0f32.to_bits(), Ordering::Relaxed);
    runtime.cleanup_composed();
    assert_eq!(
        f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)),
        20.0,
        "new native flash is not revoked"
    );
    assert_eq!(
        f32::from_bits(COMPOSED_FLASH_DURATION.load(Ordering::Relaxed)),
        6.0,
        "foreign deadline ends ownership of the paired extension"
    );
    COMPOSED_FLASH_UNTIL.store(4.0f32.to_bits(), Ordering::Relaxed);
    COMPOSED_FLASH_DURATION.store(4.0f32.to_bits(), Ordering::Relaxed);
    runtime.queue_long_flash(2, 4);
    runtime.queue_long_flash(2, 1);
    runtime.update_composed(0.1, TAKEOVER_TICK.load(Ordering::Relaxed) + 1);
    assert_eq!(
        f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)),
        12.0,
        "a weak same-tick flash cannot replace a stronger pending extension"
    );
    runtime.cleanup_composed();
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 4.0);
}

#[test]
fn flash_takeover_preserves_both_pawns_for_cleanup() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"long_flash":{}}}]}"#,
    );
    add_composed_second(&mut runtime);
    for field in [
        &COMPOSED_FLASH_UNTIL,
        &COMPOSED_FLASH_DURATION,
        &COMPOSED_SECOND_FLASH_UNTIL,
        &COMPOSED_SECOND_FLASH_DURATION,
    ] {
        field.store(2.0f32.to_bits(), Ordering::Relaxed);
    }
    runtime.queue_long_flash(2, 0);
    runtime.queue_long_flash(5, 0);
    runtime.update_composed(0.1, TAKEOVER_TICK.load(Ordering::Relaxed) + 1);
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 6.0);
    assert_eq!(f32::from_bits(COMPOSED_SECOND_FLASH_UNTIL.load(Ordering::Relaxed)), 6.0);

    let owner = runtime.players.connection_identity(2).unwrap();
    let identity = runtime.players.takeover(owner, 500).unwrap();
    let player = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 500,
    };
    runtime.takeover_composed(
        funrounds_core::PlayerTask {
            player: identity,
            round: runtime.controller.generation(),
        },
        player,
    );
    runtime.cleanup_composed();
    assert_eq!(f32::from_bits(COMPOSED_FLASH_UNTIL.load(Ordering::Relaxed)), 2.0);
    assert_eq!(f32::from_bits(COMPOSED_SECOND_FLASH_UNTIL.load(Ordering::Relaxed)), 2.0);
    assert!(runtime.composed.is_clean());
}

static COMPOSED_DROPPED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
unsafe extern "C" fn composed_drop(_: i32, handle: i32, _: &plugify::Vec3, _: &plugify::Vec3) {
    COMPOSED_DROPPED.store(handle, std::sync::atomic::Ordering::Relaxed);
}
unsafe extern "C" fn composed_knife_event(event: usize, _: &plugify::Str) -> plugify::Str {
    plugify::Str::from_str(["bayonet", "weapon_bayonet", "knife_karambit", "weapon_knife_karambit"][event])
}
unsafe extern "C" fn composed_event_slot(_: usize, _: &plugify::Str) -> i32 {
    2
}

#[test]
fn composed_weapon_change_waits_for_the_next_tick_and_never_falls_back_from_switch_to_drop() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false,"self_damage":{"kind":"miss_penalty"}},"abilities":{"weapon_on_fire":{"chance":1.0,"switch_weight":0,"drop_weight":1}}}]}"#,
    );
    unsafe extern "C" fn eyes(_: i32) -> plugify::Vec3 {
        plugify::Vec3::from([10.0, 20.0, 90.0])
    }
    let _fire_imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientEyePosition = eyes;
        }
    };
    COMPOSED_DROPPED.store(-1, Ordering::Relaxed);
    unsafe {
        crate::s2sdk::__s2sdk_DropWeapon = Some(composed_drop);
        crate::s2sdk::__s2sdk_GetEventString = Some(composed_knife_event);
        crate::s2sdk::__s2sdk_GetEventPlayerSlot = Some(composed_event_slot);
    }
    TAKEOVER_HEALTH.store(1, Ordering::Relaxed);
    for event in 0..4 {
        runtime.event("weapon_fire", event);
    }
    assert!(
        runtime.respawning.finishes.is_empty(),
        "knife swings cannot trigger firearm miss-penalty finishing"
    );
    let tick = TAKEOVER_TICK.load(Ordering::Relaxed);
    runtime.update_composed(0.0, tick + 1);
    assert!(runtime.engine_actions.is_empty(), "knife swings cannot queue weapon-on-fire actions");
    TAKEOVER_HEALTH.store(90, Ordering::Relaxed);
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    let fired = super::fired_weapon(player, "weapon_revolver").expect("mock held firearm");
    runtime.capture_fire_recipe(2, "weapon_revolver");
    let fires = runtime.take_fire_recipes(tick + 1);
    let [fire] = fires.as_slice() else {
        panic!("expected one confirmed discharge")
    };
    let receipts = super::rules::RuleReceipts {
        fire: Some(*fire),
        ..Default::default()
    };
    assert!(runtime.queue_rule_event(player, None, v2::RuleEvent::Fire, receipts));
    assert!(
        !runtime.queue_rule_event(player, None, v2::RuleEvent::Fire, receipts),
        "same-life rule cooldown"
    );
    assert!(matches!(runtime.engine_actions.pop(), Some(EngineAction::Rules(_))));
    runtime.queue_rule_weapon_action(runtime.combat_task(player).unwrap(), fired.clone(), 0, 1);
    runtime.update_composed(0.0, tick);
    assert!(
        runtime.engine_actions.is_empty(),
        "fire event and shot must complete before inventory changes"
    );
    assert_eq!(COMPOSED_DROPPED.load(Ordering::Relaxed), -1);
    runtime.update_composed(0.01, tick + 1);
    assert_eq!(runtime.engine_actions.len(), 1, "cooldown is consumed once on queue");
    let action = runtime.engine_actions.pop().unwrap();
    assert!(runtime.action_valid(&action));
    let super::EngineAction::Composed(action) = action else {
        panic!("expected deferred weapon action")
    };
    super::execute_composed(action).unwrap();
    assert_eq!(COMPOSED_DROPPED.load(Ordering::Relaxed), 123, "drops the original complete entity handle");
    let source = r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"weapon_on_fire":{"chance":1.0,"switch_weight":4294967295,"drop_weight":0}}}]}"#;
    let (mut switch_only, _second_imports) = composed_runtime(source);
    switch_only.queue_rule_weapon_action(switch_only.combat_task(player).unwrap(), fired.clone(), u32::MAX, 0);
    switch_only.update_composed(0.0, tick + 1);
    assert!(
        switch_only.engine_actions.is_empty(),
        "no alternate inventory target means no action, not a drop"
    );
    // Both maximum u32 weights are legal; their total must not overflow an action draw.
    let (mut large_weights, _third_imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"weapon_on_fire":{"chance":1.0,"switch_weight":4294967295,"drop_weight":4294967295}}}]}"#,
    );
    large_weights.queue_rule_weapon_action(large_weights.combat_task(player).unwrap(), fired, u32::MAX, u32::MAX);
}
static COMPOSED_HEAD_SUPPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
unsafe extern "C" fn composed_head_supported() -> bool {
    COMPOSED_HEAD_SUPPORTED.load(std::sync::atomic::Ordering::Relaxed)
}
static COMPOSED_KILLS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static COMPOSED_HEAD_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static COMPOSED_SECOND_HEAD_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static COMPOSED_HEAD_WRITES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
unsafe extern "C" fn composed_kills(slot: i32) -> i32 {
    if slot == 5 {
        7
    } else {
        COMPOSED_KILLS.load(std::sync::atomic::Ordering::Relaxed)
    }
}
unsafe extern "C" fn composed_deaths(_: i32) -> i32 {
    3
}
unsafe extern "C" fn composed_head_set(handle: i32, scale: f32) -> bool {
    match handle {
        200 => &COMPOSED_HEAD_SCALE,
        500 => &COMPOSED_SECOND_HEAD_SCALE,
        _ => return false,
    }
    .store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
    COMPOSED_HEAD_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
}
unsafe extern "C" fn composed_head_clear(handle: i32) -> bool {
    match handle {
        200 => &COMPOSED_HEAD_SCALE,
        500 => &COMPOSED_SECOND_HEAD_SCALE,
        _ => return false,
    }
    .store(0, std::sync::atomic::Ordering::Relaxed);
    true
}

#[test]
fn inherited_always_on_big_head_keeps_its_snapshot_through_freeze_end_and_respawn() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"defaults":{"abilities":{"big_head":{}}},"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}]}"#,
    );
    unsafe {
        crate::s2sdk::__s2sdk_GetClientKills = Some(composed_kills);
        crate::s2sdk::__s2sdk_GetClientDeaths = Some(composed_deaths);
        crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport = Some(composed_head_supported);
        crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(composed_head_set);
        crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(composed_head_clear);
    }
    COMPOSED_HEAD_SUPPORTED.store(true, Ordering::Relaxed);
    COMPOSED_KILLS.store(1, Ordering::Relaxed);
    COMPOSED_HEAD_WRITES.store(0, Ordering::Relaxed);
    let mut controller = funrounds_core::v2::RoundController::new(runtime.controller.config().cloned(), runtime.controller.capabilities()).unwrap();
    controller.force_next(funrounds_core::NextMode::Id("composed".into())).unwrap();
    let round = controller.round_key(10);
    assert!(controller.start_round(round, false, &mut runtime.rng));
    assert_eq!(controller.phase(), funrounds_core::Phase::Preparing);
    runtime.controller = controller;
    runtime.round = Some(round);
    runtime.update_big_heads(|_| panic!("always-on configuration must not draw"));
    assert_eq!(f32::from_bits(COMPOSED_HEAD_SCALE.load(Ordering::Relaxed)), 0.5);
    COMPOSED_KILLS.store(100, Ordering::Relaxed);
    assert!(runtime.controller.freeze_end(round));
    runtime.update_composed(0.1, 11);
    assert_eq!(
        COMPOSED_HEAD_WRITES.load(Ordering::Relaxed),
        1,
        "freeze_end keeps the same round snapshot"
    );
    let old = runtime.players.identity(2).unwrap();
    runtime.clear_composed_life(old);
    runtime.players.death(2);
    runtime.players.spawn(2, 12, 200).unwrap();
    capture_test_life(&mut runtime, 2);
    runtime.update_composed(0.2, 12);
    assert_eq!(
        f32::from_bits(COMPOSED_HEAD_SCALE.load(Ordering::Relaxed)),
        0.5,
        "respawn does not sample later match kills"
    );
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 2);
    // Only the cached Big Head target is owned here; the capture-only fixture
    // has not applied any of its ordinary player-property effects.
    runtime.effects.clear();
    COMPOSED_HEAD_SUPPORTED.store(false, Ordering::Relaxed);
    runtime.update_big_heads(|_| panic!("always-on configuration must not draw"));
    assert!(
        !runtime.faults.capabilities().big_head,
        "a cached target must not hide native Post failure"
    );
    assert!(!runtime.controller.capabilities().big_head);
    assert!(runtime.composed.is_clean(), "native target cleanup must run on capability failure");
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 2);
}

#[test]
fn big_head_roll_waits_for_round_start_and_reuses_the_result_until_the_next_round() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{
            "defaults":{"abilities":{"big_head":{"chance":0.25}}},
            "warmup":{
                "loadout":{"clear_weapons":"none","give_knife":"none","ammo":"inherit","fast_switch":false},
                "movement":{"self_push":false},"rules":{"respawn":false},"abilities":{"big_head":{"chance":0}}
            },
            "modes":[
                {"id":"composed","enabled":true,"name":"Random","description":"C"},
                {"id":"zero","enabled":true,"name":"Zero","description":"C","abilities":{"big_head":{"chance":0}}},
                {"id":"one","enabled":true,"name":"One","description":"C","abilities":{"big_head":{"chance":1}}},
                {"id":"off","enabled":true,"name":"Off","description":"C","abilities":{"big_head":false}}
            ]
        }"#,
    );
    unsafe {
        crate::s2sdk::__s2sdk_GetClientKills = Some(composed_kills);
        crate::s2sdk::__s2sdk_GetClientDeaths = Some(composed_deaths);
        crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport = Some(composed_head_supported);
        crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(composed_head_set);
        crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(composed_head_clear);
    }
    COMPOSED_HEAD_SUPPORTED.store(true, Ordering::Relaxed);
    COMPOSED_KILLS.store(1, Ordering::Relaxed);
    COMPOSED_HEAD_WRITES.store(0, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    runtime.effects.clear(); // The fixture captured, but never installed, the ordinary player effects.
    runtime.prestarted_round = None;
    let no_draw = |_| panic!("this update must not draw");
    assert!(runtime.controller.start_warmup());
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 5);
    runtime.update_big_heads(no_draw);
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 2, "warmup remains always on");

    for (offset, (id, roll, active)) in [
        ("composed", Some(true), true),
        ("composed", Some(false), false),
        ("zero", None, false),
        ("one", None, true),
        ("off", None, false),
    ]
    .into_iter()
    .enumerate()
    {
        let tick = i32::try_from(100 + offset).unwrap();
        TAKEOVER_TICK.store(tick, Ordering::Relaxed);
        runtime.controller.force_next(funrounds_core::NextMode::Id(id.into())).unwrap();
        let key = runtime.controller.round_key(tick as u64);
        assert!(runtime.prepare_round(key, false));
        assert_eq!(runtime.controller.current_mode().unwrap().id, id);
        assert!(runtime.composed.is_clean(), "{id}: previous round targets must be released");
        COMPOSED_HEAD_WRITES.store(0, Ordering::Relaxed);
        if roll.is_some() {
            runtime.update_big_heads(no_draw);
            assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 0, "prestart has not confirmed the round");
        }
        // Model the confirmed start, then send the duplicate through the fallback event path.
        runtime.round = Some(key);
        capture_test_life(&mut runtime, 2);
        capture_test_life(&mut runtime, 5);
        let mut draws = 0;
        runtime.update_big_heads(|chance| {
            assert_eq!(chance, 0.25);
            draws += 1;
            roll.expect("only a fractional chance draws")
        });
        assert_eq!(draws, usize::from(roll.is_some()), "{id}");
        let generation = runtime.controller.generation();
        runtime.event("round_start", 0);
        assert_eq!(runtime.controller.generation(), generation, "{id}: duplicate round_start");
        runtime.update_big_heads(no_draw);
        assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 2 * usize::from(active), "{id}");
        if active {
            assert_eq!(f32::from_bits(COMPOSED_HEAD_SCALE.load(Ordering::Relaxed)), 0.5);
            assert_eq!(f32::from_bits(COMPOSED_SECOND_HEAD_SCALE.load(Ordering::Relaxed)), 2.0);
        }
    }
}
#[test]
fn solo_big_head_follows_one_connection_without_reassigning_its_pawn() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"Solo","description":"C","abilities":{
            "big_head":{"chance":0.5,"target":{"kind":"solo","scale":2.5}}
        }}]}"#,
    );
    unsafe {
        crate::s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport = Some(composed_head_supported);
        crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(composed_head_set);
        crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(composed_head_clear);
    }
    COMPOSED_HEAD_SUPPORTED.store(true, Ordering::Relaxed);
    COMPOSED_HEAD_SCALE.store(0, Ordering::Relaxed);
    COMPOSED_SECOND_HEAD_SCALE.store(0, Ordering::Relaxed);
    COMPOSED_HEAD_WRITES.store(0, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 5);
    let round = runtime.round.take().unwrap();
    let no_draw = |_| panic!("a pending or already decided round must not draw again");
    runtime.update_big_heads(no_draw);
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 0);
    runtime.round = Some(round);
    runtime.update_big_heads(|chance| {
        assert_eq!(chance, 0.5);
        true
    });
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 1);
    let (slot, pawn, scale, other_slot) = if COMPOSED_HEAD_SCALE.load(Ordering::Relaxed) == 2.5_f32.to_bits() {
        assert_eq!(COMPOSED_SECOND_HEAD_SCALE.load(Ordering::Relaxed), 0);
        (2, 200, &COMPOSED_HEAD_SCALE, 5)
    } else {
        assert_eq!(COMPOSED_HEAD_SCALE.load(Ordering::Relaxed), 0);
        assert_eq!(COMPOSED_SECOND_HEAD_SCALE.load(Ordering::Relaxed), 2.5_f32.to_bits());
        (5, 500, &COMPOSED_SECOND_HEAD_SCALE, 2)
    };
    let selected = runtime.players.identity(slot).unwrap();
    runtime.clear_composed_life(selected);
    assert!(runtime.players.death(slot));
    runtime.update_big_heads(no_draw);
    assert_eq!(scale.load(Ordering::Relaxed), 0, "death releases the previous life");
    let respawned = runtime.players.spawn(slot, 2, pawn).unwrap();
    assert!(selected.same_connection(respawned) && selected != respawned);
    capture_test_life(&mut runtime, slot);
    runtime.update_big_heads(no_draw);
    assert_eq!(scale.load(Ordering::Relaxed), 2.5_f32.to_bits());
    assert_eq!(COMPOSED_HEAD_WRITES.load(Ordering::Relaxed), 2);

    let other = runtime.players.identity(other_slot).unwrap();
    runtime.players.takeover(other, pawn).unwrap();
    runtime.update_big_heads(no_draw);
    assert_eq!(scale.load(Ordering::Relaxed), 0, "the next controller does not inherit the pawn scale");
    runtime.forget_player(slot);
    assert!(runtime.players.connect(slot));
    runtime.controllers.insert(slot, 100 + slot);
    let replacement = runtime.players.spawn(slot, 3, pawn).unwrap();
    assert!(!selected.same_connection(replacement));
    runtime.update_big_heads(no_draw);
    assert_eq!(
        COMPOSED_HEAD_WRITES.load(Ordering::Relaxed),
        2,
        "neither the other player nor a new connection in the same slot replaces the pick"
    );
}

static SHOOTING_FFA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
unsafe extern "C" fn shooting_convar(_: &plugify::Str) -> u64 {
    1
}
unsafe extern "C" fn shooting_convar_value(_: u64) -> plugify::Str {
    plugify::Str::from_str(if SHOOTING_FFA.load(std::sync::atomic::Ordering::Relaxed) {
        "1"
    } else {
        "0"
    })
}

#[test]
fn shooting_impacts_keep_the_captured_source_and_per_life_cooldown() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for cooldown in [0.0, 1.0] {
        let (mut runtime, _imports) = composed_runtime(&format!(
            r#"{{"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","stats":{{"health":100}},"combat":{{"spawn_protection":false}},"abilities":{{"explosive_bullets":{{"cooldown_seconds":{cooldown},"damage":{{"min":75,"max":180}},"radius":{{"min":225,"max":450}}}}}}}}]}}"#
        ));
        unsafe {
            crate::s2sdk::__s2sdk_GetEventPlayerSlot = Some(composed_event_slot);
        }
        TAKEOVER_TICK.store(100, Ordering::Relaxed);
        let player = crate::game::LivePlayer::resolve(2).unwrap();
        runtime.capture_shot(player.slot, "revolver");
        runtime.bullet_impact(0);
        runtime.bullet_impact(0);
        assert_eq!(runtime.engine_actions.len(), if cooldown == 0.0 { 2 } else { 1 });
        let action = runtime.engine_actions.pop().unwrap();
        let super::EngineAction::Shooting(super::shooting::Action::Blast { config, .. }) = &action else {
            panic!("blast expected")
        };
        assert!((75.0..=180.0).contains(&config.damage));
        assert!((225.0..=450.0).contains(&config.radius));
        assert!(runtime.action_valid(&action));
        // A new fire does not reset a life-bound cooldown; stale later-tick
        // impacts cannot consume the last shot's source.
        runtime.engine_actions.clear();
        runtime.capture_shot(player.slot, "revolver");
        runtime.bullet_impact(0);
        assert_eq!(runtime.engine_actions.len(), usize::from(cooldown == 0.0));
        runtime.engine_actions.clear();
        runtime.capture_shot(player.slot, "hegrenade");
        runtime.bullet_impact(0);
        assert!(
            runtime.engine_actions.is_empty(),
            "a same-tick non-firearm fire event invalidates the old firearm source"
        );
        runtime.capture_shot(player.slot, "revolver");
        TAKEOVER_TICK.store(101, Ordering::Relaxed);
        runtime.bullet_impact(0);
        assert!(runtime.engine_actions.is_empty());
        runtime.players.death(2);
        runtime.players.spawn(2, 101, 200).unwrap();
        capture_test_life(&mut runtime, 2);
        assert!(!runtime.action_valid(&action), "same handle after respawn cannot inherit a queued blast");
        runtime.capture_shot(player.slot, "revolver");
        runtime.bullet_impact(0);
        assert_eq!(runtime.engine_actions.len(), 1, "new life gets its own cooldown");
    }
}

unsafe extern "C" fn third_player_pawn(slot: i32) -> usize {
    if slot == 7 { 700 } else { unsafe { takeover_current_pawn(slot) } }
}

unsafe extern "C" fn third_player_reverse_controller(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i32 {
    if (entity, class.as_str(), field.as_str()) == (700, "CBasePlayerPawn", "m_hController") {
        107
    } else {
        unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
    }
}

#[test]
fn shooting_heal_aggregates_each_shot_before_rounding_and_cancels_changed_lives() {
    use crate::s2sdk;
    use std::sync::atomic::Ordering;
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 700 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == 7 {
            FRIENDLY_FIRE_TARGET_HEALTH.load(Ordering::Relaxed)
        } else {
            unsafe { takeover_health(slot) }
        }
    }
    unsafe extern "C" fn heal(slot: i32, value: i32) {
        if slot == 7 {
            FRIENDLY_FIRE_TARGET_HEALTH.store(value, Ordering::Relaxed);
        } else {
            unsafe { takeover_set_health(slot, value) };
        }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false,"damage":{"multiplier":0.5},"self_damage":{"kind":"native","amount":5.0}},"abilities":{"friendly_fire_heal":{"kind":"damage_ratio","ratio":0.3}}}]}"#,
    );
    unsafe {
        crate::s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        crate::s2sdk::__s2sdk_FindConVar = Some(shooting_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(shooting_convar_value);
    }
    let _recipients = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = third_player_pawn;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = third_player_reverse_controller;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_SetClientHealth = heal;
        }
    };
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    TAKEOVER_TICK.store(200, Ordering::Relaxed);
    FRIENDLY_FIRE_TARGET_HEALTH.store(90, Ordering::Relaxed);
    add_composed_second(&mut runtime);
    let victim = LivePlayer::resolve(5).unwrap();
    let recipient = LivePlayer::resolve(7).unwrap();
    runtime.players.connect(7);
    let identity = runtime.players.spawn(7, 200, 700).unwrap();
    runtime.controllers.insert(7, 107);
    let mode = runtime.controller.current_mode().unwrap();
    let life = test_combat_life(mode, 0.0, &mut runtime.rng);
    runtime.effects.insert(
        7,
        test_effect(recipient, identity, runtime.controller.generation(), mode, life.attributes()).unwrap(),
    );
    let attacker = crate::game::LivePlayer::resolve(2).unwrap();
    let players = crate::game::DamagePlayers {
        victim: Some(victim),
        attacker: Some(attacker),
    };
    let mut hit = crate::damage::Damage {
        victim: 500,
        attacker: 200,
        inflictor: 200,
        weapon: 123,
        amount: 1.9,
        damage_type: crate::damage::DMG_BULLET,
        weapon_kind: 1,
        hit_group: 3,
        traced_head: false,
        skip_plugin_rules: false,
        weapon_class: Some("weapon_deagle".into()),
    };
    assert_eq!(
        runtime.classic_damage_scale(&hit, &players, false),
        Some(0.5),
        "direct player damage gets the common multiplier once"
    );
    hit.damage_type = crate::damage::DMG_BLAST;
    hit.weapon_kind = 0;
    assert_eq!(
        runtime.classic_damage_scale(&hit, &players, false),
        Some(0.5),
        "bullet explosions use the same ordinary stage"
    );
    hit.damage_type = crate::damage::DMG_FALL;
    assert_eq!(runtime.classic_damage_scale(&hit, &players, false), Some(1.0));
    hit.damage_type = crate::damage::DMG_BULLET;
    hit.weapon_kind = 1;
    assert_eq!(
        runtime.classic_damage_scale(
            &hit,
            &crate::game::DamagePlayers {
                victim: Some(victim),
                attacker: None
            },
            false,
        ),
        Some(1.0)
    );
    assert_eq!(
        runtime.classic_damage_scale(
            &hit,
            &crate::game::DamagePlayers {
                victim: Some(attacker),
                attacker: Some(attacker)
            },
            false,
        ),
        Some(1.0)
    );
    runtime.capture_shot(attacker.slot, "revolver");
    hit.victim = recipient.pawn_handle;
    hit.amount = 10.0;
    assert!(runtime.convert_friendly_shot(
        &hit,
        &crate::game::DamagePlayers {
            victim: Some(recipient),
            attacker: Some(attacker)
        },
    ));
    hit.victim = victim.pawn_handle;
    hit.amount = 1.9;
    assert!(runtime.convert_friendly_shot(&hit, &players));
    assert!(runtime.convert_friendly_shot(&hit, &players));
    runtime.settle_shooting(200);
    assert!(runtime.engine_actions.is_empty(), "never pay per pellet");
    // A second fire in the same tick is a second shot, not a shared tick key.
    runtime.capture_shot(attacker.slot, "revolver");
    hit.amount = 9.0;
    hit.damage_type = 0x1000000; // Native firearm classifier also supports buckshot-only damage.
    assert!(runtime.convert_friendly_shot(&hit, &players));
    SHOOTING_FFA.store(true, Ordering::Relaxed);
    assert!(!runtime.convert_friendly_shot(&hit, &players));
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    hit.damage_type = crate::damage::DMG_BLAST;
    assert!(!runtime.convert_friendly_shot(&hit, &players));
    runtime.settle_shooting(201);
    let mut actions = std::mem::take(&mut runtime.engine_actions);
    assert_eq!(actions.len(), 3);
    TAKEOVER_HEALTH.store(90, Ordering::Relaxed);
    let round = runtime.controller.generation();
    let first = actions.remove(0);
    assert!(runtime.action_valid(&first));
    let super::EngineAction::Shooting(action @ super::shooting::Action::Heal { player, .. }) = first else {
        panic!("heal expected");
    };
    assert_eq!(player, recipient);
    super::shooting::execute(action).unwrap();
    assert_eq!(s2sdk::GetClientHealth(7), 93);
    assert_eq!(runtime.faults.operation_warning_count(), 0);
    assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
    assert_eq!(runtime.controller.generation(), round);
    assert!(runtime.faults.capabilities().friendly_fire_heal);
    for action in &actions {
        assert!(runtime.action_valid(action));
        let super::EngineAction::Shooting(action) = action else {
            panic!("heal expected")
        };
        super::shooting::execute(action.clone()).unwrap();
    }
    assert_eq!(
        TAKEOVER_HEALTH.load(Ordering::Relaxed),
        93,
        "floor(.3*(1.9+1.9)) + floor(.3*9), unaffected by damage multiplier"
    );
    runtime.players.death(5);
    runtime.players.spawn(5, 201, 500).unwrap();
    assert!(actions.iter().all(|a| !runtime.action_valid(a)));

    // Losing the live policy must quarantine healing rather than guessing
    // friendly/enemy or promoting a missing ConVar to a global panic.
    hit.damage_type = crate::damage::DMG_BULLET;
    unsafe { crate::s2sdk::__s2sdk_GetConVarValue = None };
    assert!(!runtime.convert_friendly_shot(&hit, &players));
    assert!(!runtime.faults.capabilities().friendly_fire_heal);
    assert!(runtime.faults.capabilities().explosive_bullets);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Recovering);
    runtime.finish_recovery();
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
}
static PROXIMITY_ENTITY_ALIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static PROXIMITY_VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PROXIMITY_FLASH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PROXIMITY_YAW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0.0f32.to_bits());
static PROXIMITY_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0.0f32.to_bits());
static PROXIMITY_ALT_YAW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(180.0f32.to_bits());
static PROXIMITY_TARGET_TEAM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(2);
static PROXIMITY_ALT_TARGET_TEAM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(2);
static PROXIMITY_HANDLE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(800);
static PROXIMITY_SOURCE_TEAM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(2);
unsafe extern "C" fn proximity_first() -> i32 {
    if PROXIMITY_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) {
        PROXIMITY_HANDLE.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        -1
    }
}
unsafe extern "C" fn proximity_team(slot: i32) -> crate::s2sdk::CSTeam {
    let team = if slot == 2 {
        PROXIMITY_SOURCE_TEAM.load(std::sync::atomic::Ordering::Relaxed)
    } else if slot == 5 {
        PROXIMITY_TARGET_TEAM.load(std::sync::atomic::Ordering::Relaxed)
    } else if slot == 7 {
        PROXIMITY_ALT_TARGET_TEAM.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        2
    };
    if team == 3 { crate::s2sdk::CSTeam::CT } else { crate::s2sdk::CSTeam::T }
}
unsafe extern "C" fn proximity_next(_: i32) -> i32 {
    -1
}
unsafe extern "C" fn proximity_valid(handle: i32) -> bool {
    matches!(handle, 800..=803) && PROXIMITY_ENTITY_ALIVE.load(std::sync::atomic::Ordering::Relaxed) || unsafe { takeover_valid(handle) }
}
unsafe extern "C" fn proximity_class(handle: i32) -> plugify::Str {
    if handle == 803 {
        plugify::Str::from_str("decoy_projectile")
    } else if matches!(handle, 800..=802) {
        plugify::Str::from_str(if PROXIMITY_FLASH.load(std::sync::atomic::Ordering::Relaxed) {
            "flashbang_projectile"
        } else {
            "hegrenade_projectile"
        })
    } else {
        unsafe { takeover_class(handle) }
    }
}
unsafe extern "C" fn proximity_thrower(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i32 {
    if matches!(entity, 800..=803) && field.as_str() == "m_hThrower" {
        200
    } else {
        unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
    }
}
unsafe extern "C" fn proximity_eye(_: i32) -> plugify::Vec3 {
    plugify::Vec3 { x: 0.0, y: 0.0, z: 64.0 }
}
unsafe extern "C" fn proximity_time() -> f32 {
    f32::from_bits(PROXIMITY_TIME.load(std::sync::atomic::Ordering::Relaxed))
}
unsafe extern "C" fn proximity_angles(slot: i32) -> plugify::Vec3 {
    let yaw = if slot == 7 {
        PROXIMITY_ALT_YAW.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        PROXIMITY_YAW.load(std::sync::atomic::Ordering::Relaxed)
    };
    plugify::Vec3 {
        x: 0.0,
        y: f32::from_bits(yaw),
        z: 0.0,
    }
}
unsafe extern "C" fn proximity_clear(
    start: &plugify::Vec3,
    end: &plugify::Vec3,
    _: i32,
    ignore: i32,
    pos: &mut plugify::Vec3,
    fraction: &mut f64,
    hit: &mut bool,
    entity: &mut i32,
    _: &mut bool,
) -> bool {
    *pos = *end;
    *fraction = 0.5;
    *hit = true;
    if PROXIMITY_FLASH.load(std::sync::atomic::Ordering::Relaxed) {
        let flash_target_ray =
            matches!(ignore, 200 | 500 | 700) && (start.x, start.y, start.z) == (0.0, 0.0, 64.0) && (end.x, end.y, end.z) == (10.0, 20.0, 30.0);
        *hit = flash_target_ray;
        *entity = if flash_target_ray {
            PROXIMITY_HANDLE.load(std::sync::atomic::Ordering::Relaxed)
        } else {
            -1
        };
    } else {
        *hit = true;
        *entity = 500;
    }
    true
}
static DECOY_DETONATION: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
unsafe extern "C" fn proximity_detonate(handle: i32, kind: i32) -> i32 {
    if kind != 6 {
        return -1;
    }
    DECOY_DETONATION.store(handle, std::sync::atomic::Ordering::Relaxed);
    0
}

struct ProximityImports;
impl Drop for ProximityImports {
    fn drop(&mut self) {
        TAKEOVER_SECOND_PAWN.store(0, std::sync::atomic::Ordering::Relaxed);
        PROXIMITY_ENTITY_ALIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade = None;
            crate::s2sdk::__s2sdk_GetFirstActiveEntity = None;
            crate::s2sdk::__s2sdk_GetNextActiveEntity = None;
            crate::s2sdk::__s2sdk_GetClientEyePosition = None;
            crate::s2sdk::__s2sdk_GetClientEyeAngles = None;
            crate::s2sdk::__s2sdk_GetGameTime = None;
            crate::s2sdk::__s2sdk_TraceLine = None;
            crate::s2sdk::__s2sdk_GetClientTeam = None;
        }
    }
}
#[test]
fn proximity_respects_ffa_and_keeps_dead_but_not_respawned_throw_sources() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"proximity_fuse":{"grenades":["hegrenade","flashbang","decoy"]}}}]}"#,
    );
    let _proximity_imports = ProximityImports;
    unsafe {
        crate::s2sdk::__s2sdk_GetFirstActiveEntity = Some(proximity_first);
        crate::s2sdk::__s2sdk_GetNextActiveEntity = Some(proximity_next);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(proximity_valid);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(proximity_class);
        crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(proximity_thrower);
        crate::s2sdk::__s2sdk_GetClientEyePosition = Some(proximity_eye);
        crate::s2sdk::__s2sdk_GetClientEyeAngles = Some(proximity_angles);
        crate::s2sdk::__s2sdk_GetGameTime = Some(proximity_time);
        crate::s2sdk::__s2sdk_TraceLine = Some(proximity_clear);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(proximity_team);
        crate::s2sdk::__s2sdk_FindConVar = Some(shooting_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(shooting_convar_value);
    }
    TAKEOVER_TICK.store(300, Ordering::Relaxed);
    PROXIMITY_HANDLE.store(800, Ordering::Relaxed);
    PROXIMITY_VISIBLE.store(false, Ordering::Relaxed);
    PROXIMITY_FLASH.store(false, Ordering::Relaxed);
    PROXIMITY_YAW.store(0.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_ALT_YAW.store(180.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_SOURCE_TEAM.store(2, Ordering::Relaxed);
    PROXIMITY_TARGET_TEAM.store(2, Ordering::Relaxed);
    PROXIMITY_ALT_TARGET_TEAM.store(2, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 300, 500).unwrap();
    runtime.controllers.insert(5, 105);
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    runtime.observe_proximity_throw(2, Some(funrounds_core::GrenadeKind::He));
    runtime.update_proximity(300);
    assert!(runtime.engine_actions.is_empty(), "same-team target without FFA cannot trigger");
    PROXIMITY_VISIBLE.store(true, Ordering::Relaxed);
    runtime.update_proximity(300);
    SHOOTING_FFA.store(true, Ordering::Relaxed);
    runtime.update_proximity(301);
    assert_eq!(runtime.engine_actions.len(), 1);
    let action = runtime.engine_actions.pop().unwrap();
    assert!(runtime.action_valid(&action));
    runtime.players.death(2);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    assert!(runtime.action_valid(&action), "death alone keeps original thrown grenade credit");
    PROXIMITY_SOURCE_TEAM.store(3, Ordering::Relaxed);
    assert!(!runtime.action_valid(&action), "team change is not the allowed dead-source exception");
    PROXIMITY_SOURCE_TEAM.store(2, Ordering::Relaxed);
    runtime.update_proximity(302);
    assert!(runtime.engine_actions.is_empty(), "queued trigger is claimed only once");
    runtime.players.spawn(2, 303, 200).unwrap();
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    assert!(
        !runtime.action_valid(&action),
        "even the same pawn handle after respawn is a new source life"
    );
    runtime.update_proximity(303);
    assert!(runtime.engine_actions.is_empty());
    // Like the retained Decoy discovery path, a native projectile may be
    // discovered before its corresponding real throw event is delivered.
    TAKEOVER_TICK.store(304, Ordering::Relaxed);
    PROXIMITY_HANDLE.store(801, Ordering::Relaxed);
    runtime.update_proximity(304);
    assert!(runtime.engine_actions.is_empty());
    runtime.observe_proximity_throw(2, Some(funrounds_core::GrenadeKind::He));
    runtime.update_proximity(305);
    assert_eq!(
        runtime.engine_actions.len(),
        1,
        "pre-event discovery is not swallowed by the seen baseline"
    );

    // The same real proximity path uses the target's current eye facing
    // for Flash only, including the second action-validation boundary.
    runtime.engine_actions.clear();
    PROXIMITY_FLASH.store(true, Ordering::Relaxed);
    PROXIMITY_HANDLE.store(802, Ordering::Relaxed);
    TAKEOVER_TICK.store(306, Ordering::Relaxed);
    runtime.update_proximity(306); // Discover the new native projectile first.
    runtime.observe_proximity_throw(2, Some(funrounds_core::GrenadeKind::Flash));
    runtime.update_proximity(306);
    assert_eq!(runtime.engine_actions.len(), 1, "front-facing target admits Flash proximity");
    let action = runtime.engine_actions.pop().unwrap();
    let EngineAction::Proximity(action) = action else {
        panic!("expected Flash proximity action");
    };
    assert!(runtime.action_valid(&EngineAction::Proximity(action)));
    PROXIMITY_YAW.store(180.0f32.to_bits(), Ordering::Relaxed);
    assert!(
        !runtime.begin_proximity_action(action, true),
        "turning away before execution invalidates queued Flash action"
    );
    runtime.update_proximity(307);
    assert!(runtime.engine_actions.is_empty(), "rear-facing target keeps the native fuse");

    // Decoy discovery and matching do not require Flash's facing condition.
    PROXIMITY_FLASH.store(false, Ordering::Relaxed);
    SHOOTING_FFA.store(true, Ordering::Relaxed);
    PROXIMITY_HANDLE.store(803, Ordering::Relaxed);
    TAKEOVER_TICK.store(309, Ordering::Relaxed);
    PROXIMITY_YAW.store(f32::NAN.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(309); // Discover the native Decoy before its throw event.
    runtime.observe_proximity_throw(2, Some(funrounds_core::GrenadeKind::Decoy));
    runtime.update_proximity(309);
    let action = runtime.engine_actions.pop().expect("Decoy proximity does not need valid eye angles");
    assert!(runtime.action_valid(&action));
    let EngineAction::Proximity(action) = action else {
        panic!("expected Decoy proximity action")
    };
    DECOY_DETONATION.store(-1, Ordering::Relaxed);
    unsafe { crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade = Some(proximity_detonate) };
    super::proximity::execute(action).unwrap();
    assert_eq!(DECOY_DETONATION.load(Ordering::Relaxed), 803);
}

#[test]
fn proximity_delay_restarts_when_facing_or_target_life_changes() {
    use std::sync::atomic::Ordering;
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 700 || unsafe { proximity_valid(handle) }
    }
    unsafe extern "C" fn handle(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i32 {
        if entity == 700 {
            unsafe { third_player_reverse_controller(entity, class, field, index) }
        } else {
            unsafe { proximity_thrower(entity, class, field, index) }
        }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"proximity_fuse":{"radius":200.0,"delay_seconds":0.1,"grenades":["flashbang"]}}}]}"#,
    );
    let _proximity_imports = ProximityImports;
    unsafe {
        crate::s2sdk::__s2sdk_GetFirstActiveEntity = Some(proximity_first);
        crate::s2sdk::__s2sdk_GetNextActiveEntity = Some(proximity_next);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(proximity_class);
        crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(handle);
        crate::s2sdk::__s2sdk_GetClientPawn = Some(third_player_pawn);
        crate::s2sdk::__s2sdk_GetClientAbsOrigin = Some(takeover_entity_origin);
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        crate::s2sdk::__s2sdk_GetClientEyePosition = Some(proximity_eye);
        crate::s2sdk::__s2sdk_GetClientEyeAngles = Some(proximity_angles);
        crate::s2sdk::__s2sdk_GetGameTime = Some(proximity_time);
        crate::s2sdk::__s2sdk_TraceLine = Some(proximity_clear);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(proximity_team);
        crate::s2sdk::__s2sdk_FindConVar = Some(shooting_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(shooting_convar_value);
    }
    TAKEOVER_TICK.store(600, Ordering::Relaxed);
    PROXIMITY_TIME.store(10.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_HANDLE.store(802, Ordering::Relaxed);
    PROXIMITY_VISIBLE.store(false, Ordering::Relaxed);
    PROXIMITY_FLASH.store(true, Ordering::Relaxed);
    PROXIMITY_YAW.store(0.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_ALT_YAW.store(180.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_SOURCE_TEAM.store(2, Ordering::Relaxed);
    PROXIMITY_TARGET_TEAM.store(3, Ordering::Relaxed);
    PROXIMITY_ALT_TARGET_TEAM.store(3, Ordering::Relaxed);
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 599, 500).unwrap();
    runtime.controllers.insert(5, 105);
    runtime.players.connect(7);
    runtime.players.spawn(7, 599, 700).unwrap();
    runtime.controllers.insert(7, 107);
    runtime.update_proximity(600); // Initialize this round before grenade discovery.
    PROXIMITY_VISIBLE.store(true, Ordering::Relaxed);
    runtime.update_proximity(601); // Discover the native projectile before its event.
    TAKEOVER_TICK.store(601, Ordering::Relaxed);
    runtime.observe_proximity_throw(2, Some(funrounds_core::GrenadeKind::Flash));
    runtime.update_proximity(601);
    assert!(runtime.engine_actions.is_empty(), "positive delay does not queue on first qualification");

    PROXIMITY_TIME.store(10.05f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(602);
    assert!(runtime.engine_actions.is_empty(), "wait remains pending before delay expires");
    PROXIMITY_YAW.store(180.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_ALT_YAW.store(0.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_TIME.store(10.1f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(603);
    assert!(
        runtime.engine_actions.is_empty(),
        "rear-facing slot 5 is skipped; slot 7 starts its own timer"
    );

    // Slot 7's respawn has the same pawn handle but a different PlayerTask;
    // the replacement life must wait again rather than inherit the timer.
    runtime.players.death(7);
    runtime.players.spawn(7, 605, 700).unwrap();
    PROXIMITY_TIME.store(10.2f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(604);
    assert!(runtime.engine_actions.is_empty(), "replacement life starts a fresh delay");
    PROXIMITY_TIME.store(10.25f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(605);
    assert!(runtime.engine_actions.is_empty());
    PROXIMITY_TIME.store(10.31f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(606);
    assert_eq!(
        runtime.engine_actions.len(),
        1,
        "the still-facing, revalidated slot 7 receives the fuse after 0.1 seconds"
    );
    let EngineAction::Proximity(action) = runtime.engine_actions.pop().unwrap() else {
        panic!("expected delayed Flash action");
    };
    assert!(runtime.action_valid(&EngineAction::Proximity(action)));
    PROXIMITY_ALT_YAW.store(180.0f32.to_bits(), Ordering::Relaxed);
    assert!(!runtime.begin_proximity_action(action, true), "late turn invalidates the queued action");
    PROXIMITY_ALT_YAW.store(0.0f32.to_bits(), Ordering::Relaxed);
    PROXIMITY_TIME.store(10.32f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(608);
    assert!(runtime.engine_actions.is_empty(), "cancelled queued action does not retain its timer");
    PROXIMITY_TIME.store(10.43f32.to_bits(), Ordering::Relaxed);
    runtime.update_proximity(609);
    assert_eq!(runtime.engine_actions.len(), 1, "a new qualifying interval can trigger normally");
}
#[test]
fn teamkill_threshold_deduplicates_lives_and_revalidates_the_offender() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    {
        let (mut ordinary, _ordinary_imports) = composed_runtime(
            r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}]}"#,
        );
        unsafe {
            crate::s2sdk::__s2sdk_FindConVar = None;
            crate::s2sdk::__s2sdk_GetConVarValue = None;
        }
        ordinary.count_teamkill(5, 2);
        assert!(ordinary.engine_actions.is_empty(), "ordinary modes do not read teamkill ConVars");
    }
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false,"teamkill_limit":2}}]}"#,
    );
    let _proximity_imports = ProximityImports;
    unsafe {
        crate::s2sdk::__s2sdk_GetClientTeam = Some(proximity_team);
        crate::s2sdk::__s2sdk_FindConVar = Some(shooting_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(shooting_convar_value);
    }
    PROXIMITY_SOURCE_TEAM.store(2, Ordering::Relaxed);
    PROXIMITY_TARGET_TEAM.store(2, Ordering::Relaxed);
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 300, 500).unwrap();
    runtime.controllers.insert(5, 105);
    runtime.count_teamkill(5, 2);
    runtime.count_teamkill(5, 2);
    assert!(runtime.engine_actions.is_empty(), "one victim life counts once");
    runtime.players.death(5);
    runtime.players.spawn(5, 301, 500).unwrap();
    SHOOTING_FFA.store(true, Ordering::Relaxed);
    runtime.count_teamkill(5, 2);
    assert!(runtime.engine_actions.is_empty(), "FFA is not a teammate kill");
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    runtime.count_teamkill(5, 2);
    let EngineAction::Teamkill(action) = runtime.engine_actions.pop().unwrap() else {
        panic!("penalty expected")
    };
    assert!(runtime.action_valid(&EngineAction::Teamkill(action)));
    SHOOTING_FFA.store(true, Ordering::Relaxed);
    assert!(
        !runtime.action_valid(&EngineAction::Teamkill(action)),
        "current FFA policy cancels a queued penalty"
    );
    assert!(!runtime.begin_teamkill(action), "execution cancels and releases that exact FFA receipt");
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    runtime.players.death(5);
    runtime.players.spawn(5, 302, 500).unwrap();
    runtime.count_teamkill(5, 2);
    assert!(runtime.engine_actions.is_empty(), "a new batch still follows the threshold");
    runtime.players.death(5);
    runtime.players.spawn(5, 303, 500).unwrap();
    runtime.count_teamkill(5, 2);
    let EngineAction::Teamkill(new_action) = runtime.engine_actions.pop().unwrap() else {
        panic!("new penalty expected")
    };
    assert!(
        !runtime.begin_teamkill(action),
        "a late cancelled receipt cannot execute or clear its replacement"
    );
    let action = new_action;
    assert!(runtime.action_valid(&EngineAction::Teamkill(action)));
    PROXIMITY_SOURCE_TEAM.store(3, Ordering::Relaxed);
    assert!(
        !runtime.action_valid(&EngineAction::Teamkill(action)),
        "team changes invalidate punishment"
    );
    PROXIMITY_SOURCE_TEAM.store(2, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(107, Ordering::Relaxed);
    assert!(
        !runtime.action_valid(&EngineAction::Teamkill(action)),
        "native ownership change invalidates old controller before takeover is processed"
    );
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    assert!(runtime.begin_teamkill(action));
    assert!(runtime.is_teamkill_punishment(2));
    runtime.finish_teamkill(action);
    assert!(!runtime.is_teamkill_punishment(2));
    runtime.players.death(2);
    runtime.players.spawn(2, 302, 200).unwrap();
    assert!(
        !runtime.action_valid(&EngineAction::Teamkill(action)),
        "new life cannot inherit the penalty"
    );
}

#[test]
fn legacy_impulse_and_suicide_paths_need_no_movement_button_import() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"hegrenade_impulse":{"impulse":300}}}]}"#,
    );
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.suicides.entries.insert(
        player.slot,
        crate::suicide::Entry {
            task,
            player,
            c4: -1,
            look_down: false,
            sequence: Some(funrounds_core::SuicideSequence::begin(task, 1.0, 1).unwrap()),
            owned: None,
        },
    );

    struct RestoreButtonImport(Option<crate::s2sdk::_GetClientButtons>);
    impl Drop for RestoreButtonImport {
        fn drop(&mut self) {
            unsafe { crate::s2sdk::__s2sdk_GetClientButtons = self.0 };
        }
    }
    let restore = RestoreButtonImport(unsafe {
        let import = std::ptr::addr_of_mut!(crate::s2sdk::__s2sdk_GetClientButtons);
        let previous = import.read();
        import.write(None);
        previous
    });
    assert!(runtime.interrupt_movement_for_impulse(player).is_ok());
    runtime.refresh_movement();
    assert!(runtime.suicides.active(player));
    drop(restore);
}

#[test]
fn wall_hang_native_capability_is_retried_before_warmup_activation() {
    use funrounds_core::Phase;
    use std::sync::atomic::{AtomicBool, Ordering};

    static SUPPORT: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn support() -> bool {
        SUPPORT.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn move_type(_: i32) -> crate::s2sdk::MoveType {
        crate::s2sdk::MoveType::Walk
    }
    unsafe extern "C" fn client_flags(_: i32) -> i32 {
        0
    }
    unsafe extern "C" fn client_buttons(_: i32, _: i32) -> u64 {
        0
    }
    unsafe extern "C" fn client_origin(_: i32) -> plugify::Vec3 {
        plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 }
    }
    unsafe extern "C" fn entity_velocity(_: i32) -> plugify::Vec3 {
        plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 }
    }
    unsafe extern "C" fn set_entity_velocity(_: i32, _: &plugify::Vec3) {}
    unsafe extern "C" fn valid_handle(_: i32) -> bool {
        true
    }
    unsafe extern "C" fn handle_pointer(_: i32) -> usize {
        1
    }
    unsafe extern "C" fn entity_index(_: i32) -> i32 {
        1
    }
    unsafe extern "C" fn classname(_: i32) -> plugify::Str {
        plugify::Str::from_str("player")
    }
    unsafe extern "C" fn schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
        0
    }
    unsafe extern "C" fn schema_value(_: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> i64 {
        0
    }
    unsafe extern "C" fn schema_vector(_: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> plugify::Vec3 {
        plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 }
    }
    unsafe extern "C" fn gravity(_: i32) -> f32 {
        1.0
    }
    unsafe extern "C" fn set_gravity(_: i32, _: f32) {}

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}],"warmup":{"movement":{"wall_hang":true},"loadout":{"ammo":"inherit","clear_weapons":"none","give_weapons":"none","give_knife":"none"},"rules":{"respawn":false}}}"#,
    );
    let capabilities = funrounds_core::Capabilities {
        fast_switch: true,
        self_push: true,
        ..runtime.faults.capabilities()
    };
    runtime.faults = crate::fault::Faults::new(capabilities);
    runtime.controller.set_capabilities(capabilities);
    struct ResetWallHangImports;
    impl Drop for ResetWallHangImports {
        fn drop(&mut self) {
            unsafe {
                crate::s2sdk::__s2sdk_FindConVar = None;
                crate::s2sdk::__s2sdk_GetConVarValue = None;
                crate::s2sdk::__s2sdk_SetConVarValue = None;
                crate::s2sdk::__s2sdk_GetEntityMoveType = None;
                crate::s2sdk::__s2sdk_GetClientFlags = None;
                crate::s2sdk::__s2sdk_GetClientButtons = None;
                crate::s2sdk::__s2sdk_GetClientAbsOrigin = None;
                crate::s2sdk::__s2sdk_GetEntityAbsVelocity = None;
                crate::s2sdk::__s2sdk_SetEntityAbsVelocity = None;
                crate::s2sdk::__s2sdk_IsValidEntHandle = None;
                crate::s2sdk::__s2sdk_EntHandleToEntPointer = None;
                crate::s2sdk::__s2sdk_EntIndexToEntHandle = None;
                crate::s2sdk::__s2sdk_GetEntityClassname = None;
                crate::s2sdk::__s2sdk_GetSchemaOffset = None;
                crate::s2sdk::__s2sdk_GetEntSchema2 = None;
                crate::s2sdk::__s2sdk_GetEntSchemaVector3D2 = None;
                crate::s2sdk::__s2sdk_GetClientGravity = None;
                crate::s2sdk::__s2sdk_SetClientGravity = None;
                crate::imomoe_native_base::__imomoe_native_base_HasPlayerMovementHullSupport = None;
            }
        }
    }
    let _reset = ResetWallHangImports;
    unsafe {
        crate::s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients);
        crate::s2sdk::__s2sdk_FindConVar = Some(takeover_find_convar);
        crate::s2sdk::__s2sdk_GetConVarValue = Some(takeover_get_convar);
        crate::s2sdk::__s2sdk_SetConVarValue = Some(takeover_set_convar);
        crate::s2sdk::__s2sdk_GetEntityMoveType = Some(move_type);
        crate::s2sdk::__s2sdk_GetClientFlags = Some(client_flags);
        crate::s2sdk::__s2sdk_GetClientButtons = Some(client_buttons);
        crate::s2sdk::__s2sdk_GetClientAbsOrigin = Some(client_origin);
        crate::s2sdk::__s2sdk_GetEntityAbsVelocity = Some(entity_velocity);
        crate::s2sdk::__s2sdk_SetEntityAbsVelocity = Some(set_entity_velocity);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(valid_handle);
        crate::s2sdk::__s2sdk_EntHandleToEntPointer = Some(handle_pointer);
        crate::s2sdk::__s2sdk_EntIndexToEntHandle = Some(entity_index);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(classname);
        crate::s2sdk::__s2sdk_GetSchemaOffset = Some(schema_offset);
        crate::s2sdk::__s2sdk_GetEntSchema2 = Some(schema_value);
        crate::s2sdk::__s2sdk_GetEntSchemaVector3D2 = Some(schema_vector);
        crate::s2sdk::__s2sdk_GetClientGravity = Some(gravity);
        crate::s2sdk::__s2sdk_SetClientGravity = Some(set_gravity);
        crate::imomoe_native_base::__imomoe_native_base_HasPlayerMovementHullSupport = Some(support);
    }
    let mut reasons = Vec::new();
    assert!(!super::wall_hang_capability(&mut reasons));
    assert!(!runtime.faults.capabilities().wall_hang);

    runtime.sync_warmup(Some(true), 12, None);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.warmup_activation_available());

    SUPPORT.store(true, Ordering::Relaxed);
    runtime.sync_warmup(Some(true), 13, None);
    assert!(runtime.faults.capabilities().wall_hang);
    assert!(runtime.controller.capabilities().wall_hang);
    let warmup = &runtime.controller.config().unwrap().warmup.as_ref().unwrap().mode;
    assert!(
        runtime.warmup_activation_available(),
        "{:?}",
        v2::missing_for_warmup(runtime.controller.capabilities(), warmup, runtime.controller.config().unwrap())
    );
    assert_eq!(runtime.controller.phase(), Phase::Warmup);
    assert!(runtime.wall_hang_active());
}

#[test]
fn normal_headshot_uses_the_same_unscaled_decision_on_immediate_and_delayed_damage() {
    use std::sync::atomic::Ordering;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();

    for delayed in [false, true] {
        let (mut runtime, _imports) = composed_runtime(if delayed {
            r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false,"delayed_damage":true}}]}"#
        } else {
            r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false}}]}"#
        });
        let _team = unsafe { mock_imports!(s2sdk::__s2sdk_GetClientTeam = takeover_team;) };
        TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
        assert!(runtime.players.connect(5));
        runtime.players.spawn(5, 300, 500).unwrap();
        runtime.controllers.insert(5, 105);
        let was_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
        let was_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
        let mut previous = crate::RUNTIME.lock().unwrap().replace(runtime);
        let _restore = RestoreImports(|| {
            *crate::RUNTIME.lock().unwrap() = previous.take();
            crate::ACTIVE.store(was_active, Ordering::Release);
            crate::PANIC_PENDING.store(was_pending, Ordering::Release);
        });

        for (hit_group, head) in [(0, true), (2, false)] {
            let damage = crate::damage::Damage {
                victim: 200,
                attacker: 500,
                inflictor: 500,
                weapon_kind: 2,
                hit_group,
                traced_head: true,
                amount: 15.0,
                damage_type: crate::damage::DMG_SLASH,
                weapon: -1,
                weapon_class: None,
                skip_plugin_rules: false,
            };
            let mut multiplier = -1.0;
            let mut mark = true;
            let action = crate::damage_decision(damage, &mut multiplier, &mut mark);
            assert_eq!(multiplier, 1.0);
            assert_eq!(action, i32::from(delayed));
            assert_eq!(mark, head && !delayed);
            let mut guard = crate::RUNTIME.lock().unwrap();
            let pending = &mut guard.as_mut().unwrap().combat.delayed_damage;
            if delayed {
                let receipt = pending.pop().unwrap();
                assert_eq!((receipt.amount, receipt.headshot), (15.0, head));
            }
            assert!(pending.is_empty());
        }
    }
}

#[test]
fn wave_dispatches_staggered_deaths_with_the_current_pawn_at_one_deadline() {
    use crate::s2sdk::CSTeam;
    use funrounds_core::Capabilities;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static VACANT_TEAM_READS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn ct(_: i32) -> CSTeam {
        CSTeam::CT
    }
    unsafe extern "C" fn only_first_in_game(slot: i32) -> bool {
        slot == 2
    }
    unsafe extern "C" fn track_team_reads(slot: i32) -> CSTeam {
        if slot == 5 {
            VACANT_TEAM_READS.fetch_add(1, Ordering::Relaxed);
        }
        CSTeam::CT
    }
    unsafe extern "C" fn dead(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn zero_health(_: i32) -> i32 {
        0
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 201 || unsafe { takeover_valid(handle) }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let source = r#"{
    "modes": [
        {
            "id": "wave",
            "enabled": true,
            "name": "Wave",
            "description": "A shared deadline",
            "combat": {
                "spawn_protection": false
            },
            "rules": {
                "round_respawn": "all",
                "respawn": {
                    "team": "counter_terrorists",
                    "wave_seconds": 8
                }
            }
        }
    ]
}"#;
    let caps = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        respawn: true,
        respawn_wave: true,
        round_respawn_all: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "wave", caps);
    let old_time = TAKEOVER_GAME_TIME.swap(100.0f32.to_bits(), Ordering::Relaxed);
    let old_pawn = TAKEOVER_PAWN.swap(200, Ordering::Relaxed);
    let old_second = TAKEOVER_SECOND_PAWN.swap(500, Ordering::Relaxed);
    let old_ctrl = TAKEOVER_CONTROLLER_HANDLE.swap(102, Ordering::Relaxed);
    let _restore = RestoreImports(|| {
        unsafe { clear_takeover_imports() };
        TAKEOVER_GAME_TIME.store(old_time, Ordering::Relaxed);
        TAKEOVER_PAWN.store(old_pawn, Ordering::Relaxed);
        TAKEOVER_SECOND_PAWN.store(old_second, Ordering::Relaxed);
        TAKEOVER_CONTROLLER_HANDLE.store(old_ctrl, Ordering::Relaxed);
    });
    unsafe { install_takeover_imports() };
    let _overrides = unsafe {
        mock_imports!(
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_IsClientAlive = dead;
            s2sdk::__s2sdk_GetClientHealth = zero_health;
            s2sdk::__s2sdk_GetClientTeam = ct;
        )
    };
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    let settings = test_mode_state(runtime.controller.current_mode().unwrap()).mechanisms.respawn.unwrap();
    runtime.respawning.start_wave();
    for (when, slot) in [(101.0f32, 2), (104.0, 5)] {
        TAKEOVER_GAME_TIME.store(when.to_bits(), Ordering::Relaxed);
        assert!(runtime.players.death(slot));
        runtime.queue_respawn(slot, settings);
    }

    TAKEOVER_PAWN.store(201, Ordering::Relaxed);
    let mut actions = Vec::new();
    runtime.collect_respawn_actions(107.9, &mut actions);
    assert!(actions.is_empty());
    TAKEOVER_GAME_TIME.store(108.0f32.to_bits(), Ordering::Relaxed);
    runtime.collect_respawn_actions(108.0, &mut actions);
    let [
        first @ EngineAction::Respawn(respawn::Action::Wave(first_task, first_controller, first_team)),
        second @ EngineAction::Respawn(respawn::Action::Wave(second_task, second_controller, _)),
    ] = actions.as_slice()
    else {
        panic!("expected both CTs in one wave");
    };
    assert_eq!((first_task.player.slot, *first_controller), (2, 102));
    assert_eq!((second_task.player.slot, *second_controller), (5, 105));
    assert!(runtime.action_valid(first) && runtime.action_valid(second));

    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    assert!(runtime.action_valid(first), "the current dead Pawn may change before execution");
    assert!(runtime.claim_wave_respawn(*first_task, *first_controller, *first_team));
    assert!(!runtime.action_valid(first), "a consumed ticket cannot respawn a second time");
    assert!(runtime.action_valid(second));
    let second_player = LivePlayer::resolve_present(5).unwrap();
    assert!(runtime.round_respawn_current(*second_task, second_player, 3, 108.0));

    let _disconnect = unsafe {
        mock_imports!(
            s2sdk::__s2sdk_IsClientInGame = only_first_in_game;
            s2sdk::__s2sdk_GetClientTeam = track_team_reads;
        )
    };
    runtime.queue_respawn(5, settings);
    runtime.queue_round_respawn(5, 1, 0.0);
    assert!(!runtime.action_valid(second));
    assert!(!runtime.round_respawn_current(*second_task, second_player, 3, 108.0));
    actions.clear();
    runtime.collect_respawn_actions(108.0, &mut actions);
    assert!(runtime.respawning.dead.is_empty() && runtime.respawning.round.is_empty());
    assert_eq!(VACANT_TEAM_READS.load(Ordering::Relaxed), 0);
}

#[test]
fn boss_fight_ending_before_the_wave_cancels_respawns_through_ffa() {
    use funrounds_core::{BossBattleRound, Capabilities};
    use std::sync::atomic::Ordering;

    unsafe extern "C" fn ct(_: i32) -> crate::s2sdk::CSTeam {
        crate::s2sdk::CSTeam::CT
    }
    unsafe extern "C" fn dead_test_players(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn zero_health(_: i32) -> i32 {
        0
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _outputs = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    let caps = Capabilities {
        boss_battle: true,
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        respawn: true,
        respawn_wave: true,
        ..Capabilities::default()
    };
    let source = r#"{
    "boss_abilities": {
        "simple": {
            "speed": 1.1
        }
    },
    "modes": [
        {
            "id": "battle",
            "enabled": true,
            "name": "Battle",
            "description": "Waves",
            "abilities": {
                "boss_battle": true
            },
            "combat": {
                "spawn_protection": false
            },
            "rules": {
                "respawn": {
                    "team": "counter_terrorists",
                    "wave_seconds": 5
                }
            }
        }
    ]
}"#;
    let mode = parse_test_config(source).unwrap().modes.remove(0);
    assert!(v2::missing_for_mode(caps, &mode, &parse_test_config(source).unwrap()).is_empty());
    let mut runtime = running_chicken_runtime_with_capabilities(source, "battle", caps);
    let old_time = TAKEOVER_GAME_TIME.swap(100.0f32.to_bits(), Ordering::Relaxed);
    let old_pawn = TAKEOVER_PAWN.swap(200, Ordering::Relaxed);
    let old_second = TAKEOVER_SECOND_PAWN.swap(500, Ordering::Relaxed);
    let old_ctrl = TAKEOVER_CONTROLLER_HANDLE.swap(102, Ordering::Relaxed);
    let _restore = RestoreImports(|| {
        unsafe { clear_takeover_imports() };
        TAKEOVER_GAME_TIME.store(old_time, Ordering::Relaxed);
        TAKEOVER_PAWN.store(old_pawn, Ordering::Relaxed);
        TAKEOVER_SECOND_PAWN.store(old_second, Ordering::Relaxed);
        TAKEOVER_CONTROLLER_HANDLE.store(old_ctrl, Ordering::Relaxed);
    });
    unsafe { install_takeover_imports() };
    let _overrides = unsafe {
        mock_imports!(
            s2sdk::__s2sdk_IsClientAlive = dead_test_players;
            s2sdk::__s2sdk_GetClientHealth = zero_health;
            s2sdk::__s2sdk_GetClientTeam = ct;
            s2sdk::__s2sdk_FindConVar = formal53_find_convar;
            s2sdk::__s2sdk_GetConVarValue = formal53_get_convar;
            s2sdk::__s2sdk_SetConVarValue = formal53_set_convar;
            s2sdk::__s2sdk_PrintToChat = test_print_chat;
        )
    };
    assert!(runtime.players.connect(5));
    let a = runtime.players.identity(2).unwrap();
    let b = runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    let mode = runtime.controller.current_mode().unwrap();
    let settings = mode.world.boss_battle.as_ref().unwrap().ct_respawn.unwrap();
    let roles = BossBattleRound::select_roles(
        mode.world.boss_battle.as_ref().unwrap().count,
        mode.world.boss_battle.as_ref().unwrap().post_boss_outcome,
        &[a.pawn_handle, b.pawn_handle],
        &mut runtime.rng,
    )
    .unwrap();
    let (boss, defender) = if roles.is_boss(a.pawn_handle) { (a, b) } else { (b, a) };
    runtime.seed_boss_fight_fixture(roles);
    runtime.respawning.start_wave();
    TAKEOVER_GAME_TIME.store(101.0f32.to_bits(), Ordering::Relaxed);
    assert!(runtime.players.death(defender.slot));
    runtime.queue_respawn(defender.slot, settings);
    let [(task, _, team, due)] = runtime.respawning.dead.as_slice() else {
        panic!("expected a single defender queued")
    };
    assert_eq!(*due, 105.0);
    let old_action = respawn::Action::Player(*task, LivePlayer::resolve_present(defender.slot).unwrap(), *team);
    assert!(runtime.respawn_action_current(&old_action));

    let mut actions = Vec::new();
    runtime.collect_respawn_actions(103.0, &mut actions);
    assert!(actions.is_empty());
    runtime.boss_battle_eliminate(boss);
    assert!(runtime.respawning.dead.is_empty());
    assert!(take_outputs().is_empty());
    assert!(runtime.take_boss_battle_work().unwrap().is_none()); // Enters FFA.
    assert!(runtime.take_boss_battle_work().unwrap().is_none());
    assert!(take_outputs().iter().any(|line| line.slot == 2 && line.message == "混战开始！"));
    TAKEOVER_GAME_TIME.store(106.0f32.to_bits(), Ordering::Relaxed);
    assert!(!runtime.respawn_action_current(&old_action));
    runtime.queue_respawn(defender.slot, settings);
    runtime.collect_respawn_actions(106.0, &mut actions);
    assert!(actions.is_empty());
}

#[test]
fn native_he_impulse_and_damage_scale_are_independent() {
    use std::sync::atomic::Ordering;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100,"armor":100},"combat":{"spawn_protection":false,"damage":{"weapons":{"hegrenade":0}},"energy_shield":true,"delayed_damage":true},"abilities":{"hegrenade_impulse":{"impulse":300}}}]}"#,
    );
    let _proximity_imports = ProximityImports;
    unsafe {
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(proximity_valid);
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(proximity_class);
        crate::s2sdk::__s2sdk_GetClientTeam = Some(proximity_team);
    }
    PROXIMITY_FLASH.store(false, Ordering::Relaxed);
    PROXIMITY_ENTITY_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.connect(5);
    let identity = runtime.players.spawn(5, 300, 500).unwrap();
    runtime.controllers.insert(5, 105);
    let target = funrounds_core::PlayerTask {
        player: identity,
        round: runtime.controller.generation(),
    };
    let target_life = test_combat_life(runtime.controller.current_mode().unwrap(), 0.0, &mut runtime.rng);
    let shield = target_life.shield();
    assert!(shield.is_some_and(|shield| shield > 0));
    runtime.combat.lives.insert(5, (target, target_life));

    let mut hit = crate::damage::Damage {
        victim: 500,
        attacker: 200,
        inflictor: 800,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        amount: 4.0,
        damage_type: 0,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    let players = crate::game::DamagePlayers::resolve(hit.victim, hit.attacker);
    assert!(hit.is_native_he());
    runtime.observe_he_blast(&hit, players.victim);
    assert!(runtime.engine_actions.is_empty(), "native contact cannot push");
    assert_eq!(runtime.classic_damage_scale(&hit, &players, true), Some(0.0));

    hit.damage_type = crate::damage::DMG_BLAST;
    let was_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let was_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    let previous = crate::RUNTIME.lock().unwrap().replace(runtime);
    let mut multiplier = 0.0;
    let mut headshot = false;
    let hook_results = [0, 1].map(|_| crate::damage_decision(crate::damage::Damage { weapon_class: None, ..hit }, &mut multiplier, &mut headshot));
    let mut runtime = std::mem::replace(&mut *crate::RUNTIME.lock().unwrap(), previous).unwrap();
    crate::ACTIVE.store(was_active, Ordering::Release);
    assert!(!crate::PANIC_PENDING.swap(was_pending, Ordering::AcqRel));
    assert_eq!(hook_results, [1, 1], "the native hook blocks zero-scaled HE");
    assert_eq!(runtime.combat.lives[&5].1.shield(), shield);
    assert!(runtime.combat.delayed_damage.is_empty());
    assert_eq!(
        runtime.engine_actions.len(),
        1,
        "one impulse even when the HE was not registered by grenade_thrown"
    );
    hit.victim = 200;
    let own = crate::game::DamagePlayers::resolve(hit.victim, hit.attacker);
    runtime.observe_he_blast(&hit, own.victim);
    assert_eq!(runtime.engine_actions.len(), 2, "a native self hit can push the thrower");
    assert_eq!(runtime.classic_damage_scale(&hit, &own, true), Some(0.0));
    let action = runtime.engine_actions.pop().unwrap();
    PROXIMITY_ENTITY_ALIVE.store(false, Ordering::Relaxed);
    assert!(runtime.action_valid(&action), "projectile deletion does not discard a claimed impulse");
    PROXIMITY_ENTITY_ALIVE.store(true, Ordering::Relaxed);

    hit.inflictor = 801;
    runtime.observe_he_blast(&hit, players.victim);
    assert_eq!(runtime.engine_actions.len(), 2, "another HE may push the same target");
    hit.skip_plugin_rules = true;
    assert!(!hit.is_native_he(), "internal replays are outside this capability");
    hit.skip_plugin_rules = false;
    hit.damage_type = crate::damage::DMG_FALL;
    assert!(!hit.is_native_he());
    assert_eq!(runtime.classic_damage_scale(&hit, &own, false), Some(1.0));
    hit.damage_type = crate::damage::DMG_BLAST;
    hit.inflictor = 123;
    assert!(!hit.is_native_he());
    assert_eq!(runtime.classic_damage_scale(&hit, &players, false), Some(1.0));

    let nonplayer = crate::game::DamagePlayers::resolve(500, 800);
    assert_eq!(nonplayer.victim, players.victim);
    assert!(nonplayer.attacker.is_none());
    assert!(LivePlayer::resolve_pawn_owner(800).is_none());

    let explicit_alias = crate::game::DamagePlayers::resolve(500, 107).attacker.unwrap();
    assert_eq!(explicit_alias.slot, 7, "explicit controller attribution is not pawn ownership");
    assert_eq!(explicit_alias.pawn_controller_handle(), Some(102));
    assert!(explicit_alias.pawn_controller().is_none());
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    let explicit_dead = crate::game::DamagePlayers::resolve(500, 102).attacker;
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    assert_eq!(explicit_dead, players.attacker);

    runtime.players.death(2);
    runtime.players.spawn(2, 301, 200).unwrap();
    assert!(!runtime.action_valid(&action), "queued impulse does not follow a respawn");
    runtime.command(crate::commands::Command::Enable(false), -1).unwrap();
    assert!(runtime.engine_actions.is_empty(), "disable discards pending impulses");
}
unsafe extern "C" fn teamkill_test_frame() -> u64 {
    905
}
unsafe extern "C" fn teamkill_test_damage(
    victim: i32,
    inflictor: i32,
    attacker: i32,
    force: &plugify::Vec3,
    position: &plugify::Vec3,
    amount: f32,
    kind: i32,
    weapon: i32,
    skip: bool,
) -> i32 {
    use std::sync::atomic::Ordering;
    assert_eq!((victim, inflictor, attacker), (200, 200, 200));
    assert_eq!(*force, plugify::Vec3::default());
    assert_eq!(*position, plugify::Vec3::default());
    assert_eq!(weapon, -1);
    assert!(skip);
    assert!(amount > 10_000.0);
    let replay = crate::damage::Damage {
        victim,
        inflictor,
        attacker,
        amount,
        damage_type: kind as u32,
        weapon,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        weapon_class: None,
        skip_plugin_rules: skip,
    };
    assert_eq!(
        crate::damage::apply_internal_damage(&replay, &mut false, || panic!("punishment cannot be protected")),
        Some(0)
    );
    assert_eq!(crate::damage::internal_damage_hurt(2, 2), Ok(true), "no lifesteal during punishment");
    assert!(!crate::damage::internal_suicide_hurt(2, 2), "no C4 finish");
    assert!(crate::damage::internal_damage_death_weapon(2, 2).is_none());
    TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    1
}
#[test]
fn teamkill_without_entity_origin_admits_and_applies_punishment_once() {
    use crate::s2sdk;
    use std::sync::atomic::Ordering;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false,"teamkill_limit":1}}]}"#,
    );
    struct DamageImports;
    impl Drop for DamageImports {
        fn drop(&mut self) {
            unsafe {
                crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
                crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = None;
            }
        }
    }
    let _damage_imports = DamageImports;
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(teamkill_test_damage);
        crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = Some(teamkill_test_frame);
    }
    let _team = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            s2sdk::__s2sdk_FindConVar = shooting_convar;
            s2sdk::__s2sdk_GetConVarValue = shooting_convar_value;
        }
    };
    let origin_import = unsafe { std::ptr::replace(&raw mut s2sdk::__s2sdk_GetEntityAbsOrigin, None) };
    let manifest = crate::RESOURCE_MANIFEST_CALLBACK_REGISTERED.swap(true, Ordering::AcqRel);
    SHOOTING_FFA.store(false, Ordering::Relaxed);
    let events = super::EventCapabilities {
        combat_events: true,
        damage: true,
        grenade_thrown: false,
        smoke_events: false,
        spawn_listener_available: false,
        weapon_fire: false,
        item_equip: false,
        weapon_reload: false,
        bullet_impact: false,
        player_hurt: false,
        player_blind: false,
        chicken_damage: false,
        chicken_follow_block_support: false,
        temporary_team_events: false,
        bot_takeover: Default::default(),
        round_prestart: false,
        bombs: Default::default(),
        grapple_bomb_use: false,
        bomb_plant_tracking: Default::default(),
        moving_blast: Default::default(),
        healthshot: false,
    };
    let mut caps = funrounds_core::Capabilities::default();
    let mut reasons = Vec::new();
    super::teamkill::probe(&events, &mut caps, &mut reasons);
    assert!(caps.teamkill_punishment, "{reasons:?}");
    add_composed_second(&mut runtime);
    TAKEOVER_HEALTH.store(10_000, Ordering::Relaxed);
    runtime.count_teamkill(5, 2);
    let action = runtime.take_teamkill_actions().remove(0);
    let round = runtime.controller.generation();
    let active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let panic = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    *crate::RUNTIME.lock().unwrap() = Some(runtime);
    crate::process_teamkill_action(action);
    assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 0);
    assert!(crate::game::LivePlayer::resolve(2).is_none());
    TAKEOVER_HEALTH.store(10_000, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    crate::process_teamkill_action(action);
    let runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
    crate::ACTIVE.store(active, Ordering::Release);
    crate::PANIC_PENDING.store(panic, Ordering::Release);
    crate::RESOURCE_MANIFEST_CALLBACK_REGISTERED.store(manifest, Ordering::Release);
    unsafe { s2sdk::__s2sdk_GetEntityAbsOrigin = origin_import };
    assert_eq!(
        TAKEOVER_HEALTH.load(Ordering::Relaxed),
        10_000,
        "the same receipt cannot apply lethal damage again"
    );
    assert!(runtime.controller.capabilities().teamkill_punishment);
    assert_eq!(runtime.controller.generation(), round);
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
    assert_eq!(runtime.faults.operation_warning_count(), 0);
}

#[test]
fn v2_world_draw_exposes_player_preset_layers_and_occupied_keys() {
    use std::sync::atomic::Ordering::Relaxed;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{
            "schema_version": 2,
            "presets": {
                "quick": { "mutator_key": "speed", "modifiers": { "speed": { "mul": 0.8 } } }
            },
            "modes": [{
                "id": "composed", "enabled": true, "name": "V2", "description": "World draw",
                "world": { "mutators": { "chance": 1.0, "entries": ["quick"] } }
            }]
        }"#,
    );
    runtime.prestarted_round = None;
    let key = runtime.controller.round_key(101);
    assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
    runtime.round = Some(key);
    let state = runtime.prepare_v2_world_mutators().unwrap().expect("v2 draw in preparing phase");
    assert!(state.player_layers().iter().any(|pack| !pack.modifier_layers.is_empty()));
    assert!(state.occupied_world_keys().contains(&v2::MutatorKey::Speed));
    assert!(state.indeterminate_world_keys().is_empty());
    assert_eq!(COMPOSED_HEAD_SCALE.load(Relaxed), 0);
}

fn v2_big_head_runtime() -> (Runtime, ComposedImports) {
    let (mut runtime, imports) = composed_runtime(
        r#"{
            "schema_version": 2,
            "presets": {
                "big": { "modifiers": { "head_scale": { "set": 1.5 } } }
            },
            "modes": [{
                "id": "composed", "enabled": true, "name": "V2", "description": "Big head",
                "base": { "include": ["big"] }
            }]
        }"#,
    );
    unsafe {
        crate::s2sdk::__s2sdk_GetClientKills = Some(composed_kills);
        crate::s2sdk::__s2sdk_GetClientDeaths = Some(composed_deaths);
        crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport = Some(composed_head_supported);
        crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(composed_head_set);
        crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(composed_head_clear);
    }
    COMPOSED_HEAD_SUPPORTED.store(true, std::sync::atomic::Ordering::Relaxed);
    COMPOSED_HEAD_SCALE.store(0, std::sync::atomic::Ordering::Relaxed);
    COMPOSED_SECOND_HEAD_SCALE.store(0, std::sync::atomic::Ordering::Relaxed);
    COMPOSED_HEAD_WRITES.store(0, std::sync::atomic::Ordering::Relaxed);
    add_composed_second(&mut runtime);
    runtime.prestarted_round = None;
    let key = runtime.controller.round_key(101);
    assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
    runtime.round = Some(key);
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 5);
    (runtime, imports)
}

#[test]
fn v2_base_big_head_rejection_does_not_block_peer() {
    use std::sync::atomic::Ordering::Relaxed;
    unsafe extern "C" fn reject_first(pawn: i32, scale: f32) -> bool {
        pawn != 200 && unsafe { composed_head_set(pawn, scale) }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = v2_big_head_runtime();
    unsafe { crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(reject_first) };
    runtime.update_big_heads(|_| panic!("explicit v2 base scale must not roll"));
    assert_eq!(COMPOSED_HEAD_SCALE.load(Relaxed), 0, "rejected pawn stays unscaled");
    assert_eq!(
        COMPOSED_SECOND_HEAD_SCALE.load(Relaxed),
        1.5_f32.to_bits(),
        "peer still receives the v2 base scale"
    );
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert!(runtime.controller.capabilities().big_head);
}

#[test]
fn v2_base_big_head_unrestorable_write_gates_recovery() {
    use std::sync::atomic::Ordering::Relaxed;
    unsafe extern "C" fn partial_write(pawn: i32, scale: f32) -> bool {
        unsafe { composed_head_set(pawn, scale) };
        COMPOSED_HEAD_SUPPORTED.store(false, Relaxed);
        false
    }
    unsafe extern "C" fn cannot_restore(_: i32) -> bool {
        false
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = v2_big_head_runtime();
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget = Some(partial_write);
        crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(cannot_restore);
    }
    runtime.update_big_heads(|_| panic!("explicit v2 base scale must not roll"));
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Idle);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Recovering);
    assert_ne!(COMPOSED_HEAD_SCALE.load(Relaxed), 0);
    assert!(!runtime.cleanup_complete());
    unsafe { crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget = Some(composed_head_clear) };
    runtime.cleanup_effects(false);
    runtime.finish_recovery();
    assert_eq!(COMPOSED_HEAD_SCALE.load(Relaxed), 0);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert!(!runtime.controller.capabilities().big_head);
}

#[test]
fn chicken_pose_skips_big_head_target_without_fault() {
    use std::sync::atomic::Ordering::Relaxed;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = v2_big_head_runtime();
    if let Some(effect) = runtime.effects.get_mut(&2) {
        effect.state.mechanisms.chicken_pose = Some(Default::default());
    }
    runtime.update_big_heads(|_| panic!("explicit v2 base scale must not roll"));
    assert_eq!(COMPOSED_HEAD_SCALE.load(Relaxed), 0, "chicken pose pawn must not receive big head scale");
    assert_eq!(
        COMPOSED_SECOND_HEAD_SCALE.load(Relaxed),
        1.5_f32.to_bits(),
        "non-chicken peer still receives the v2 base scale"
    );
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert!(runtime.controller.capabilities().big_head);
}

#[test]
fn nvg_command_and_status_capability_summary_report_clear_outcomes() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut unconfigured, _imports) =
        composed_runtime(r#"{"schema_version": 2, "modes": [{"id": "composed", "enabled": true, "name": "C", "description": "C"}]}"#);
    unconfigured.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    assert_eq!(
        crate::i18n::plain_text(&unconfigured.command(crate::commands::Command::NightVision, 2).unwrap()),
        "Night vision is not configured."
    );

    unconfigured.controller.set_enabled(false);
    assert_eq!(
        crate::i18n::plain_text(&unconfigured.command(crate::commands::Command::NightVision, 2).unwrap()),
        "Night vision is currently unavailable."
    );

    let (mut configured, _cfg_imports) = composed_runtime(
        r#"{"schema_version": 2, "night_vision": {}, "modes": [{"id": "composed", "enabled": true, "name": "C", "description": "C"}]}"#,
    );
    configured.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    assert_eq!(
        crate::i18n::plain_text(&configured.command(crate::commands::Command::NightVision, 2).unwrap()),
        "Night vision is currently unavailable."
    );

    let empty = super::format_capabilities(funrounds_core::Capabilities::default());
    assert!(empty.starts_with("0/") && empty.contains("missing=[equipment"), "{empty}");

    let partial = funrounds_core::Capabilities {
        equipment: true,
        grenade_rain: funrounds_core::GrenadeSet::HE,
        ..Default::default()
    };
    let partial_summary = super::format_capabilities(partial);
    assert!(partial_summary.starts_with("2/"), "{partial_summary}");
    assert!(!partial_summary.contains("missing=[equipment"));
}

mod mode_loss_audit;
mod operation_isolation;
mod player_equipment;
