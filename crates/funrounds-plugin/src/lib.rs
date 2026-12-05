// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

mod afterburn;
mod autostrafe;
mod bombs;
mod capability;
mod cash;
mod chicken_adapter;
mod chicken_entities;
mod chicken_motion;
mod commands;
mod compat;
mod damage;
mod disconnect;
mod effects;
mod fault;
mod game;
mod ground_reverse;
mod i18n;
mod identification;
#[allow(dead_code)]
mod imomoe_native_base;
mod knife_trail;
mod legacy_textmsg;
mod logging;
mod night_vision;
mod parameters;
mod permissions;
mod preferences;
mod projectiles;
mod random_spawn;
mod runtime;
#[allow(dead_code)]
mod s2sdk;
mod sounds;
mod suicide;
#[cfg(test)]
mod test_support;
mod touch;

use funrounds_core::LogLevel;
use plugify::{Arr, Str, register_plugin};
use s2sdk::{ConCommandContext, ConVarFlag, EventHookError, HookMode, ResultType};
use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::thread::ThreadId;

const EVENTS: &[&str] = &[
    "round_start",
    "round_freeze_end",
    "round_end",
    "player_spawn",
    "player_disconnect",
    "player_death",
    "grenade_thrown",
    "weapon_fire",
    "player_hurt",
    "player_team",
    "player_connect_full",
    "bot_takeover",
    "bomb_beginplant",
    "bomb_abortplant",
    "bomb_planted",
    "bomb_begindefuse",
    "bomb_abortdefuse",
    "bomb_defused",
    "bomb_exploded",
    "round_prestart",
    "item_pickup",
    "player_blind",
    "bullet_impact",
    "smokegrenade_detonate",
    "smokegrenade_expired",
    "item_equip",
    "weapon_reload",
];
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_PENDING: AtomicBool = AtomicBool::new(false);
static PENDING: AtomicBool = AtomicBool::new(false);
static HOOKS: AtomicU32 = AtomicU32::new(0);
static COMMANDS: AtomicU32 = AtomicU32::new(0);
static CHAT_HOOKED: AtomicBool = AtomicBool::new(false);
static CAN_ACQUIRE_HOOKED: AtomicBool = AtomicBool::new(false);
// True while a successful or partial native registration may still need cleanup.
static TOUCH_CLEANUP_PENDING: AtomicBool = AtomicBool::new(false);
static TOUCH_RELEASE_SUPPRESSED: AtomicBool = AtomicBool::new(false);
static KNIFE_DEATH_PRE_HOOKED: AtomicBool = AtomicBool::new(false);
static CHICKEN_DAMAGE_ACTIVE: AtomicBool = AtomicBool::new(false);
static CHICKEN_FOLLOW_BLOCK_ACTIVE: AtomicBool = AtomicBool::new(false);
static CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING: AtomicBool = AtomicBool::new(false);
static CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED: AtomicBool = AtomicBool::new(false);
static RESOURCE_MANIFEST_CALLBACK_REGISTERED: AtomicBool = AtomicBool::new(false);
static GAME_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();
static HEALTHSHOT_HOOKED: AtomicBool = AtomicBool::new(false);
static USE_TARGET_HOOKED: AtomicBool = AtomicBool::new(false);
static GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED: AtomicBool = AtomicBool::new(false);
static GRENADE_GUIDANCE_SPAWN_ACTIVE: AtomicBool = AtomicBool::new(false);
static GRENADE_GUIDANCE_SPAWN_EPOCH: AtomicU64 = AtomicU64::new(0);
static GRENADE_GUIDANCE_SPAWN_QUEUE: Mutex<Vec<runtime::proximity::SpawnObservation>> = Mutex::new(Vec::new());
static RUNTIME: Mutex<Option<runtime::Runtime>> = Mutex::new(None);
static DISCONNECT_BRIDGE: Mutex<Option<disconnect::Bridge>> = Mutex::new(None);
static DAMAGE_BRIDGE: Mutex<Option<damage::Bridge>> = Mutex::new(None);
static CHICKEN_DAMAGE_BRIDGE: Mutex<Option<damage::EntityBridge>> = Mutex::new(None);
#[cfg(test)]
pub(crate) static NATIVE_IMPORT_TEST: Mutex<()> = Mutex::new(());
#[cfg(test)]
pub(crate) static CALLBACK_TEST: Mutex<()> = Mutex::new(());

fn callbacks_active() -> bool {
    ACTIVE.load(Ordering::Acquire) && !PANIC_PENDING.load(Ordering::Acquire)
}

pub(crate) fn publish_grenade_guidance_spawn_active(active: bool) {
    if GRENADE_GUIDANCE_SPAWN_ACTIVE.swap(active, Ordering::AcqRel) != active {
        GRENADE_GUIDANCE_SPAWN_EPOCH.fetch_add(1, Ordering::AcqRel);
    }
}

fn missing_native_abi() -> Option<String> {
    let mut missing = Vec::new();
    macro_rules! require_import {
        ($module:ident, $name:ident) => {
            if unsafe { std::ptr::addr_of!($module::$name).read() }.is_none() {
                missing.push(stringify!($name).trim_start_matches("__"));
            }
        };
    }
    require_import!(imomoe_native_base, __imomoe_native_base_HasPlayerTakeDamagePre);
    require_import!(imomoe_native_base, __imomoe_native_base_HookPlayerTakeDamagePre);
    require_import!(imomoe_native_base, __imomoe_native_base_UnhookPlayerTakeDamagePre);
    require_import!(imomoe_native_base, __imomoe_native_base_GetCurrentDamageFrameToken);
    require_import!(imomoe_native_base, __imomoe_native_base_TakeEntityDamageWithWeapon);
    require_import!(imomoe_native_base, __imomoe_native_base_IsEntityTouchPreHookAvailable);
    require_import!(imomoe_native_base, __imomoe_native_base_HookEntityTouchPre);
    require_import!(imomoe_native_base, __imomoe_native_base_UnhookEntityTouchPre);
    require_import!(imomoe_native_base, __imomoe_native_base_SetEntityDefaultCollisionGroup);
    require_import!(effects, __s2sdk_GetWeaponItemDefinition);
    require_import!(disconnect, __s2sdk_OnClientDisconnect_Register);
    require_import!(disconnect, __s2sdk_OnClientDisconnect_Unregister);
    (!missing.is_empty()).then(|| format!("FunRounds missing required imports: {}", missing.join(", ")))
}

fn healthshot_native_available() -> bool {
    let (support, hook, unhook, find_convar, get_convar, set_convar, get_health, set_health) = unsafe {
        (
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasHealthshotSupport).read(),
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HookHealthshot).read(),
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_UnhookHealthshot).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_FindConVar).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_GetConVarValue).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_SetConVarValue).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_GetClientHealth).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_SetClientHealth).read(),
        )
    };
    if support.is_none()
        || hook.is_none()
        || unhook.is_none()
        || find_convar.is_none()
        || get_convar.is_none()
        || set_convar.is_none()
        || get_health.is_none()
        || set_health.is_none()
    {
        return false;
    }
    parameters::has_convar("healthshot_health")
        && parameters::has_convar("healthshot_allow_use_at_full")
        && imomoe_native_base::HasHealthshotSupport()
}

fn use_target_native_imports_available() -> bool {
    let (support, hook, unhook) = unsafe {
        (
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasUseTargetSupport).read(),
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HookUseTarget).read(),
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_UnhookUseTarget).read(),
        )
    };
    support.is_some() && hook.is_some() && unhook.is_some()
}

fn grenade_guidance_spawn_listener_imports_available() -> bool {
    let (register, unregister) = unsafe {
        (
            std::ptr::addr_of!(s2sdk::__s2sdk_OnEntitySpawned_Register).read(),
            std::ptr::addr_of!(s2sdk::__s2sdk_OnEntitySpawned_Unregister).read(),
        )
    };
    register.is_some() && unregister.is_some()
}

fn take_grenade_guidance_spawn_queue() -> Vec<runtime::proximity::SpawnObservation> {
    std::mem::take(&mut *GRENADE_GUIDANCE_SPAWN_QUEUE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

fn invalidate_grenade_guidance_spawn_epoch() {
    GRENADE_GUIDANCE_SPAWN_ACTIVE.store(false, Ordering::Release);
    GRENADE_GUIDANCE_SPAWN_EPOCH.fetch_add(1, Ordering::AcqRel);
    GRENADE_GUIDANCE_SPAWN_QUEUE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

fn sync_grenade_guidance_spawn_listener() {
    let requested = {
        let mut guard = RUNTIME.lock().expect("FunRounds runtime poisoned");
        let Some(runtime) = guard.as_mut() else { return };
        runtime.take_grenade_guidance_spawn_listener_request()
    };
    if !requested || GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.load(Ordering::Acquire) {
        return;
    }
    if !grenade_guidance_spawn_listener_imports_available() {
        return;
    }
    GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.store(true, Ordering::Release);
    s2sdk::OnEntitySpawned_Register(on_grenade_guidance_entity_spawned);
    if let Some(runtime) = RUNTIME.lock().expect("FunRounds runtime poisoned").as_mut() {
        runtime.grenade_guidance_spawn_listener_ready();
        runtime.sync_grenade_guidance_spawn_epoch();
    }
}

fn unregister_grenade_guidance_spawn_listener() -> Result<(), Box<dyn Error>> {
    if !GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.load(Ordering::Acquire) {
        invalidate_grenade_guidance_spawn_epoch();
        return Ok(());
    }
    let unregister = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_OnEntitySpawned_Unregister).read() }
        .ok_or("FunRounds: entity spawn listener unregistration import is unavailable")?;
    unsafe { unregister(on_grenade_guidance_entity_spawned) };
    GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.store(false, Ordering::Release);
    invalidate_grenade_guidance_spawn_epoch();
    Ok(())
}

unsafe extern "C" fn on_grenade_guidance_entity_spawned(handle: i32) {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active()
            || !GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.load(Ordering::Acquire)
            || !GRENADE_GUIDANCE_SPAWN_ACTIVE.load(Ordering::Acquire)
        {
            return;
        }
        assert_game_thread();
        let tick = s2sdk::GetGameTickCount();
        let game_time = s2sdk::GetGameTime();
        if tick >= 0 && game_time.is_finite() {
            GRENADE_GUIDANCE_SPAWN_QUEUE
                .lock()
                .expect("HE guidance spawn queue poisoned")
                .push(runtime::proximity::SpawnObservation {
                    handle,
                    tick,
                    epoch: GRENADE_GUIDANCE_SPAWN_EPOCH.load(Ordering::Acquire),
                    game_time,
                });
        }
    }))
    .unwrap_or_else(|_| contain_failure("entity spawn listener callback panic contained"));
}

// Install once when the effective configuration first needs the service. The callbacks
// remain attached until unload; Runtime gates behavior on the current config/enabled state.
fn sync_interaction_hooks() {
    let (healthshot, chicken) = {
        let mut guard = RUNTIME.lock().expect("FunRounds runtime poisoned");
        let Some(runtime) = guard.as_mut() else { return };
        runtime.take_interaction_hook_requests()
    };
    // Native registration can re-enter engine callbacks: never hold RUNTIME here.
    let healthshot_result = healthshot.then(|| {
        if !healthshot_native_available() {
            return false;
        }
        HEALTHSHOT_HOOKED.store(true, Ordering::Release);
        imomoe_native_base::HookHealthshot(on_healthshot_can_use, on_healthshot_effect)
    });
    let chicken_result = chicken.then(|| {
        if !use_target_native_imports_available() {
            return Some(false);
        }
        if !imomoe_native_base::HasUseTargetSupport() {
            return None;
        }
        USE_TARGET_HOOKED.store(true, Ordering::Release);
        Some(imomoe_native_base::HookUseTarget(on_use_target))
    });
    if healthshot_result.is_none() && chicken_result.is_none() {
        return;
    }
    let mut guard = RUNTIME.lock().expect("FunRounds runtime poisoned");
    let Some(runtime) = guard.as_mut() else { return };
    if let Some(ready) = healthshot_result {
        if ready {
            runtime.healthshot_hook_ready();
        } else {
            runtime.healthshot_hook_failure("native healthshot hooks or required ConVars unavailable, or registration failed");
        }
    }
    if let Some(None) = chicken_result {
        runtime.chicken_use_hook_deferred();
    } else if let Some(Some(ready)) = chicken_result {
        if ready {
            runtime.chicken_use_hook_ready();
        } else {
            runtime.chicken_use_hook_failure("native committed use-target selector unavailable or registration failed");
        }
    }
}

fn process_grapple_cleanup(actions: Vec<runtime::grapple::Action>) {
    for action in actions {
        let _ = runtime::grapple::execute(action, || true);
    }
}

fn chicken_follow_block_native_available() -> bool {
    let (support, set) = unsafe {
        (
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasChickenFollowBlockSupport).read(),
            std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking).read(),
        )
    };
    support.is_some() && set.is_some() && imomoe_native_base::HasChickenFollowBlockSupport()
}

fn set_chicken_follow_blocking(active: bool) -> bool {
    let set = unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking).read() };
    set.is_some_and(|set| unsafe { set(active) })
}

fn disable_chicken_follow_block(force: bool) -> bool {
    let active = CHICKEN_FOLLOW_BLOCK_ACTIVE.load(Ordering::Acquire);
    let pending = CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire);
    if !force && !active && !pending {
        CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.store(false, Ordering::Release);
        return true;
    }
    if set_chicken_follow_blocking(false) {
        CHICKEN_FOLLOW_BLOCK_ACTIVE.store(false, Ordering::Release);
        CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.store(false, Ordering::Release);
        CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.store(false, Ordering::Release);
        true
    } else {
        CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.store(true, Ordering::Release);
        false
    }
}

fn sync_chicken_follow_blocking(runtime: &mut runtime::Runtime) {
    let desired = runtime.chicken_follow_block_desired();
    if !desired {
        if !disable_chicken_follow_block(false) && !CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(true, Ordering::AcqRel) {
            // The process-wide detour may still call into the plugin.
            runtime.handle_fault(fault::Fault::global(
                "native chicken-follow detour cleanup is pending; FunRounds remains stopped until detach is confirmed",
            ));
        }
        return;
    }
    if !runtime.chicken_follow_block_supported() {
        // The configured capability is already excluded during Runtime construction.
        return;
    }
    if CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire) {
        if !disable_chicken_follow_block(true) && !CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(true, Ordering::AcqRel) {
            // The process-wide detour may still call into the plugin.
            runtime.handle_fault(fault::Fault::global(
                "native chicken-follow detour cleanup is pending; FunRounds remains stopped until detach is confirmed",
            ));
        }
        return;
    }
    if CHICKEN_FOLLOW_BLOCK_ACTIVE.load(Ordering::Acquire) || CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.load(Ordering::Acquire) {
        return;
    }
    if set_chicken_follow_blocking(true) {
        CHICKEN_FOLLOW_BLOCK_ACTIVE.store(true, Ordering::Release);
        return;
    }
    if disable_chicken_follow_block(true) {
        if !CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(true, Ordering::AcqRel) {
            runtime.handle_fault(fault::Fault::mechanism(
                fault::Mechanism::ChickenFollowBlocking,
                "native chicken-follow detour setup failed; ordinary chicken presets are unavailable",
            ));
        }
    } else if !CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(true, Ordering::AcqRel) {
        // Failed installation may have left a live native detour.
        runtime.handle_fault(fault::Fault::global(
            "native chicken-follow detour setup failed and owned-hook cleanup is not confirmed",
        ));
    }
}

fn contain_failure(context: &str) {
    // A synchronous callback may be unwinding while another frame still holds RUNTIME.
    // Publish the stop without locking; the next game update owns restoration.
    if !PANIC_PENDING.swap(true, Ordering::AcqRel) {
        logging::event(LogLevel::Critical, "lifecycle", &format!("{context}; global stop queued"));
    }
}

fn apply_pending_fault() -> Result<(), Box<dyn Error>> {
    if !PANIC_PENDING.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut guard = match RUNTIME.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return Err("FunRounds: runtime busy while applying global stop".into()),
    };
    if let Some(runtime) = guard.as_ref() {
        assert!(runtime.on_game_thread(), "FunRounds recovery is not on the game thread");
    }
    PANIC_PENDING.store(false, Ordering::Release);
    RUNTIME.clear_poison();
    if let Some(runtime) = guard.as_mut() {
        // Unwinding does not establish that the shared runtime/native state is still valid.
        runtime.handle_fault(fault::Fault::global("callback failure or panic contained at ABI boundary"));
    }
    Ok(())
}

fn boundary(action: impl FnOnce() -> Result<(), Box<dyn Error>>) -> Result<(), Box<dyn Error>> {
    catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|_| {
        contain_failure("panic contained at plugin boundary");
        Err("FunRounds: panic contained at plugin boundary".into())
    })
}

fn assert_game_thread() {
    let current = std::thread::current().id();
    if let Some(expected) = GAME_THREAD_ID.get() {
        assert_eq!(expected, &current, "FunRounds engine callback is not on the game thread");
    } else if let Err(current) = GAME_THREAD_ID.set(current) {
        assert_eq!(GAME_THREAD_ID.get(), Some(&current), "FunRounds engine callback thread changed");
    }
}

fn register_resource_manifest_callback() -> Result<(), Box<dyn Error>> {
    if !suicide::resource_probe().available() {
        logging::event(
            LogLevel::Error,
            "capability",
            "Resource manifest imports unavailable; dependent modes are excluded",
        );
        return Ok(());
    }
    suicide::precache_feedback_resource();
    runtime::launcher::precache();
    runtime::native_weapon_shot::precache();
    effects::chicken_pose::precache();
    runtime::wood_build::precache();
    runtime::potato_mine::precache();
    runtime::chickens::c4_revenge::precache();
    runtime::football::precache();
    runtime::weapon_charge::precache_stock();
    s2sdk::OnBuildGameSessionManifest_Register(on_build_game_session_manifest);
    RESOURCE_MANIFEST_CALLBACK_REGISTERED.store(true, Ordering::Release);
    logging::event(LogLevel::Debug, "lifecycle", "Gameplay resource manifest callback ready");
    Ok(())
}

fn unregister_resource_manifest_callback() -> Result<(), Box<dyn Error>> {
    if !RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire) {
        return Ok(());
    }
    let unregister = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_OnBuildGameSessionManifest_Unregister).read() }
        .ok_or("FunRounds: S2SDK manifest listener unregistration import is unavailable")?;
    unsafe { unregister(on_build_game_session_manifest) };
    RESOURCE_MANIFEST_CALLBACK_REGISTERED.store(false, Ordering::Release);
    runtime::weapon_charge::clear_particle_manifest();
    Ok(())
}

unsafe extern "C" fn on_build_game_session_manifest() {
    if catch_unwind(AssertUnwindSafe(|| {
        if !RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire) {
            return;
        }
        assert_game_thread();
        suicide::precache_feedback_resource();
        runtime::launcher::precache();
        runtime::native_weapon_shot::precache();
        effects::chicken_pose::precache();
        let mounted = runtime::wood_build::precache();
        runtime::potato_mine::precache();
        runtime::chickens::c4_revenge::precache();
        runtime::football::precache();
        runtime::weapon_charge::precache_manifest();
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            runtime.refresh_wood_build_assets(mounted);
        }
    }))
    .is_err()
    {
        contain_failure("resource manifest callback panic contained");
    }
}

fn start() -> Result<(), Box<dyn Error>> {
    let mut logging_started = false;
    let result = boundary(|| {
        if HOOKS.load(Ordering::Acquire) != 0
            || COMMANDS.load(Ordering::Acquire) != 0
            || CHAT_HOOKED.load(Ordering::Acquire)
            || RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire)
            || GRENADE_GUIDANCE_SPAWN_LISTENER_REGISTERED.load(Ordering::Acquire)
            || legacy_textmsg::hooked()
            || TOUCH_CLEANUP_PENDING.load(Ordering::Acquire)
            || CHICKEN_FOLLOW_BLOCK_ACTIVE.load(Ordering::Acquire)
            || CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire)
            || KNIFE_DEATH_PRE_HOOKED.load(Ordering::Acquire)
            || CHICKEN_DAMAGE_BRIDGE
                .lock()
                .map_err(|_| "FunRounds: chicken damage bridge poisoned")?
                .is_some()
            || DISCONNECT_BRIDGE.lock().map_err(|_| "FunRounds: disconnect bridge poisoned")?.is_some()
            || DAMAGE_BRIDGE.lock().map_err(|_| "FunRounds: damage bridge poisoned")?.is_some()
            || RUNTIME.lock().map_err(|_| "FunRounds: runtime poisoned")?.is_some()
        {
            return Err("FunRounds: previous callbacks or owned-state cleanup remain".into());
        }
        PANIC_PENDING.store(false, Ordering::Release);
        let config_path = i18n::config_path(&std::path::PathBuf::from(plugify::get_configs_dir().to_string()));
        let config = funrounds_core::Config::load(&config_path).ok();
        let log_dir = std::path::PathBuf::from(plugify::get_logs_dir().to_string()).join("funrounds");
        logging_started = true;
        logging::start(log_dir, config.as_ref().map_or_else(Default::default, |config| config.logging));
        if let Some(error) = missing_native_abi() {
            return Err(error.into());
        }
        compat::server_fixes::initialize();
        runtime::weapon_charge::set_pending_particles(config.as_ref(), false);
        logging::event(LogLevel::Debug, "lifecycle", "Waiting for first game simulation before subscribing");
        register_resource_manifest_callback()?;
        PENDING.store(true, Ordering::Release);
        Ok(())
    });
    if logging_started && let Err(error) = &result {
        logging::event(LogLevel::Critical, "lifecycle", &format!("Plugin start failed: {error}"));
        logging::shutdown();
    }
    result
}

fn update(_dt: f32) -> Result<(), Box<dyn Error>> {
    boundary(|| {
        assert_game_thread();
        logging::poll();
        if PENDING.swap(false, Ordering::AcqRel)
            && let Err(error) = subscribe()
        {
            logging::event(LogLevel::Critical, "lifecycle", &format!("Plugin subscription failed: {error}"));
            logging::shutdown();
            return Err(error);
        }
        if !ACTIVE.load(Ordering::Acquire) && CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire) {
            let _ = disable_chicken_follow_block(true);
        }
        if ACTIVE.load(Ordering::Acquire) {
            sync_interaction_hooks();
            sync_grenade_guidance_spawn_listener();
            apply_pending_fault()?;
            apply_pending_bomb_explosion();
            process_team_conversion_work();
            let spawned_entities = take_grenade_guidance_spawn_queue();
            let mut guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
            if let Some(runtime) = guard.as_mut() {
                if !runtime.on_game_thread() {
                    return Err("FunRounds: update is not on the game thread".into());
                }
                let actions = runtime.update_with_spawned_entities(spawned_entities);
                sync_chicken_follow_blocking(runtime);
                drop(guard);
                process_boss_battle_work();
                runtime::carrier_chicken::update();
                for action in actions {
                    match action {
                        action @ runtime::EngineAction::Rollback(..) => process_rollback_action(action),
                        action @ runtime::EngineAction::SettleLoadout(..) => process_loadout_settlement_action(action),
                        action @ (runtime::EngineAction::Loadout(..)
                        | runtime::EngineAction::Upgrade(..)
                        | runtime::EngineAction::Presentation(..)) => process_loadout_action(action),
                        runtime::EngineAction::Suicide(action) => runtime::suicide::execute(action)?,
                        runtime::EngineAction::PotatoMine(blast) => runtime::potato_mine::execute(blast),
                        runtime::EngineAction::GrenadeLauncher(shot) => runtime::launcher::execute(shot),
                        runtime::EngineAction::WeaponChargeFeedback(action) => runtime::weapon_charge::execute(action),
                        runtime::EngineAction::KnifeParry(action) => runtime::knife_bullet_parry::execute(action),
                        runtime::EngineAction::Teamkill(action) => process_teamkill_action(action),
                        runtime::EngineAction::Shockwave(action) => {
                            let checked = runtime::EngineAction::Shockwave(action);
                            execute_valid_action(checked, || {
                                {
                                    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                                    let Some(runtime) = guard.as_mut() else { return Ok(()) };
                                    runtime.interrupt_movement_for_impulse(action.player())?;
                                }
                                let current = runtime::EngineAction::Shockwave(action);
                                if engine_action_current(&current) {
                                    runtime::proximity::execute_shockwave(action)
                                } else {
                                    Ok(())
                                }
                            })?;
                        }
                        runtime::EngineAction::GrenadeGuidance(action) => {
                            process_grenade_guidance_action(action);
                        }
                        runtime::EngineAction::GrenadeGuidanceFuseRestore(action) => {
                            process_grenade_guidance_fuse_restore(action);
                        }
                        runtime::EngineAction::RandomGrenadeFuse(action) => {
                            process_random_grenade_fuse(action);
                        }
                        runtime::EngineAction::RandomFuseRelease(action) => {
                            process_random_fuse_release(action);
                        }
                        runtime::EngineAction::Bomb(bomb) => process_bomb_action(bomb),
                        runtime::EngineAction::Grapple(action) => {
                            let checked = runtime::EngineAction::Grapple(action);
                            execute_valid_action(checked, || {
                                let current = runtime::EngineAction::Grapple(action);
                                runtime::grapple::execute(action, || engine_action_current(&current))
                            })?;
                        }
                        runtime::EngineAction::Chicken(action) => runtime::chickens::execute(action),
                        runtime::EngineAction::Proximity(action) => {
                            let ready = RUNTIME
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .as_mut()
                                .is_some_and(|runtime| runtime.begin_proximity_action(action, callbacks_active()));
                            if ready {
                                handle_action_result(runtime::proximity::execute(action));
                            }
                        }
                        runtime::EngineAction::Shooting(action) => {
                            let checked = runtime::EngineAction::Shooting(action.clone());
                            execute_valid_action(checked, || runtime::shooting::execute(action))?;
                        }
                        runtime::EngineAction::Stasis(finish) => {
                            execute_valid_action(runtime::EngineAction::Stasis(finish), || runtime::chrono::stasis::finish(finish))?;
                        }
                        runtime::EngineAction::Recipe(context) => runtime::recipes::execute(context),
                        runtime::EngineAction::LethalRecipe(work) => runtime::recipes::execute_lethal(work),
                        runtime::EngineAction::Composed(action) => {
                            let checked = runtime::EngineAction::Composed(action.clone());
                            execute_valid_action(checked, || runtime::execute_composed(action))?;
                        }
                        runtime::EngineAction::Afterburn(action) => runtime::afterburn::execute(action),
                        runtime::EngineAction::Healthshot(action) => runtime::healthshot::execute(action)?,
                        runtime::EngineAction::Equipment(action) => process_equipment_action(action),
                        runtime::EngineAction::GroundKnives(batch) => process_ground_knives(batch)?,
                        runtime::EngineAction::WoodBuild(round, now) => runtime::wood_build::execute(round, now),
                        runtime::EngineAction::GrenadeRain(action) => {
                            let checked = runtime::EngineAction::GrenadeRain(action);
                            execute_valid_action(checked, || {
                                runtime::grenade_rain::execute(action, || engine_action_current(&runtime::EngineAction::GrenadeRain(action)))
                            })?;
                        }
                        runtime::EngineAction::Projectile(action) => process_projectile_action(action),
                        runtime::EngineAction::Combat(action) => runtime::combat::execute(action),
                        runtime::EngineAction::ProjectileImpact(impact) => {
                            execute_valid_action(runtime::EngineAction::ProjectileImpact(impact), || {
                                apply_projectile_impact(impact);
                                Ok(())
                            })?
                        }
                        runtime::EngineAction::Respawn(action) => runtime::respawn::execute(action)?,
                        runtime::EngineAction::HostageRescue(action) => process_hostage_rescue(action),
                        runtime::EngineAction::Hud(generation) => execute_valid_action(runtime::EngineAction::Hud(generation), || {
                            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            if let Some(runtime) = guard.as_mut() {
                                runtime.refresh_hud();
                            }
                            Ok(())
                        })?,
                        runtime::EngineAction::Football(action) => process_football_action(action),
                        runtime::EngineAction::FootballGoal(round, reason) => {
                            execute_valid_action(runtime::EngineAction::FootballGoal(round, reason), || {
                                finish_team_round(reason, fault::Mechanism::Football);
                                Ok(())
                            })?
                        }
                        runtime::EngineAction::EndRound(round, reason) => {
                            execute_valid_action(runtime::EngineAction::EndRound(round, reason), || {
                                finish_team_round(reason, fault::Mechanism::TeamDeathmatch);
                                Ok(())
                            })?
                        }
                    }
                }
                runtime::launcher::advance();
                let rescue_active = if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
                    if callbacks_active() {
                        // Recipe and launcher actions above can claim the primary deadline this frame.
                        runtime.settle_fire_rates();
                        // Fire-rate settlement reads the native clip decrement before the refill.
                        runtime.settle_ammo();
                        let now = f64::from(s2sdk::GetGameTime());
                        runtime.settle_regeneration(now);
                        runtime.update_regions(now);
                    }
                    runtime.hostage_rescue_touch_enabled()
                } else {
                    false
                };
                if !rescue_active {
                    touch::clear_rescue_zones();
                }
                release_touch_hook_if_unused();
            }
        }
        Ok(())
    })
}

fn inspect_valid_action<T>(action: &runtime::EngineAction, inspect: impl FnOnce(&runtime::Runtime) -> T) -> Result<Option<T>, Box<dyn Error>> {
    let guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
    Ok(guard
        .as_ref()
        .filter(|runtime| callbacks_active() && runtime.action_valid(action))
        .map(inspect))
}

fn execute_valid_action(action: runtime::EngineAction, execute: impl FnOnce() -> Result<(), fault::Fault>) -> Result<(), Box<dyn Error>> {
    if inspect_valid_action(&action, |_| ())?.is_some() {
        handle_action_result(execute());
    }
    Ok(())
}

fn handle_action_result(result: Result<(), fault::Fault>) {
    if let Err(error) = result
        && let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut()
    {
        runtime.handle_fault(error);
    }
}

fn engine_action_current(action: &runtime::EngineAction) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    (callbacks_active() || matches!(action, runtime::EngineAction::Rollback(..)))
        && guard
            .as_ref()
            .is_some_and(|runtime| runtime.on_game_thread() && runtime.action_valid(action))
}

fn process_ground_knives(batch: effects::equipment::GroundKnives) -> Result<(), Box<dyn Error>> {
    {
        let mut guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
        let Some(runtime) = guard.as_mut().filter(|runtime| callbacks_active() && runtime.on_game_thread()) else {
            return Ok(());
        };
        if !runtime.begin_ground_knives(batch) {
            return Ok(());
        }
    }
    for position in batch.positions() {
        if !engine_action_current(&runtime::EngineAction::GroundKnives(batch)) {
            break;
        }
        let handle = imomoe_native_base::CreateWorldItem(batch.definition, &position, false);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            if handle == -1 {
                runtime.handle_fault(fault::Fault::mechanism(
                    fault::Mechanism::GroundKnives,
                    format!("world knife {} could not be created", batch.definition),
                ));
                break;
            }
            runtime.finish_world_item(batch.map_epoch, batch.task.round, handle);
            if logging::debug_enabled() {
                logging::event(
                    LogLevel::Debug,
                    "equipment",
                    &format!(
                        "Ground knife task={:?} itemdef={} handle={handle} position={position:?}",
                        batch.task, batch.definition,
                    ),
                );
            }
        }
    }
    Ok(())
}

fn grenade_guidance_action_current(action: runtime::proximity::GuidanceAction) -> bool {
    RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.check_grenade_guidance_action(action, callbacks_active()))
}

fn process_random_fuse_release(action: runtime::proximity::RandomFuseRelease) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.random_fuse_release_current(action));
    if !current {
        return;
    }
    let result = runtime::proximity::execute_random_fuse_release(action);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.complete_random_fuse_release(action, result);
    }
}

fn process_random_grenade_fuse(action: runtime::proximity::RandomGrenadeFuseAction) {
    handle_action_result(runtime::proximity::execute_random_grenade_fuse(
        action,
        |action| engine_action_current(&runtime::EngineAction::RandomGrenadeFuse(action)),
        |world_item_handle| {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .as_mut()
                .is_some_and(|runtime| runtime.complete_random_grenade_fuse(action, world_item_handle))
        },
    ));
}

fn process_grenade_guidance_action(action: runtime::proximity::GuidanceAction) {
    handle_action_result(runtime::proximity::execute_guidance(action, grenade_guidance_action_current, || {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().is_some_and(|runtime| runtime.confirm_grenade_guidance_fuse_pause(action))
    }));
}

fn grenade_guidance_fuse_restore_current(action: runtime::proximity::GuidanceFuseRestoreAction) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.grenade_guidance_fuse_restore_action_valid(action))
}

fn process_grenade_guidance_fuse_restore(action: runtime::proximity::GuidanceFuseRestoreAction) {
    let result = runtime::proximity::execute_guidance_fuse_restore(action, || grenade_guidance_fuse_restore_current(action));
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        match result {
            Ok(()) => runtime.complete_grenade_guidance_fuse_restore(action),
            Err(error) => runtime.handle_fault(error),
        }
    }
}

fn process_rollback_action(action: runtime::EngineAction) {
    let (map_epoch, effect) = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread()) else {
            return;
        };
        (runtime.world_item_epoch(), runtime.take_rollback_effect(&action))
    };
    let Some(mut effect) = effect else { return };
    let aborted_birth = effect.birth_aborted();
    let current = || {
        if !engine_action_current(&action) {
            return false;
        }
        if !aborted_birth {
            return true;
        }
        let runtime::EngineAction::Rollback(task, _) = action else {
            return false;
        };
        RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|runtime| runtime.birth_life_current(task))
    };
    let result =
        catch_unwind(AssertUnwindSafe(|| effect.restore_previous(current))).map_err(|_| fault::Fault::global("equipment rollback panic contained"));
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        let _ = runtime.finish_equipment_effect(map_epoch, &action, effect, result);
    }
}

fn process_loadout_settlement_action(action: runtime::EngineAction) {
    let runtime::EngineAction::SettleLoadout(_, _, handle) = &action else {
        return;
    };
    let (map_epoch, mut effect) = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread() && callbacks_active()) else {
            return;
        };
        let Some(effect) = runtime.take_settle_loadout_effect(&action) else {
            return;
        };
        (runtime.world_item_epoch(), effect)
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        effect.settle_pending_loadout(*handle, || engine_action_current(&action))
    }))
    .map_err(|_| fault::Fault::global("deferred equipment settlement panic contained"));
    let presentation = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|runtime| runtime.finish_equipment_effect(map_epoch, &action, effect, result));
    if let Some(presentation) = presentation {
        process_loadout_action(presentation);
    }
}

fn c4_grant_map_current(map_epoch: u64) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().is_some_and(|runtime| runtime.world_item_epoch() == map_epoch)
}

fn retain_failed_c4_grant(map_epoch: u64, handle: i32) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut().filter(|runtime| runtime.world_item_epoch() == map_epoch) {
        runtime.retain_failed_c4_grant(handle);
    }
}

fn process_loadout_action(action: runtime::EngineAction) {
    let prepared = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread() && callbacks_active()) else {
            return;
        };
        match runtime.take_equipment_effect(&action) {
            Ok(prepared) => prepared,
            Err(error) => {
                if let runtime::EngineAction::Loadout(task, ..) = &action {
                    runtime.handle_fault(error.into_fault(task.player));
                }
                return;
            }
        }
    };
    let Some(runtime::PreparedEquipmentEffect {
        map_epoch,
        mut effect,
        mode,
        upgrade,
    }) = prepared
    else {
        return;
    };
    let rooting =
        matches!(action, runtime::EngineAction::Presentation(..)) && matches!(effect.potato_mine, Some(runtime::potato_mine::Fuse::Requested));
    let current = || engine_action_current(&action);
    // A panic can interrupt the native equipment ownership handoff.
    let result = catch_unwind(AssertUnwindSafe(|| match &action {
        runtime::EngineAction::Loadout(_, player, equipment) => {
            random_spawn::apply(*player, &mode, current)?;
            if mode.give_knife.has_extras() && current() {
                effect.ground_knife_origin = Some(s2sdk::GetEntityAbsOrigin(player.pawn_handle));
            }
            Ok(effect.apply(&mode, equipment, current))
        }
        runtime::EngineAction::Presentation(..) => effect.update_presentation(&mode, current).map(Ok),
        runtime::EngineAction::Upgrade(..) => {
            let upgrade = upgrade.as_ref().expect("upgrade action is prepared with its final target and candidate");
            Ok(effect
                .replace_upgrade_weapon(upgrade.target, std::slice::from_ref(&upgrade.weapon), &mode, current)
                .map(|_| ()))
        }
        _ => unreachable!("equipment action"),
    }))
    .unwrap_or_else(|_| Err(fault::Fault::global("equipment transaction panic contained")));
    let presentation = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(|runtime| {
            if rooting
                && matches!(&result, Ok(Ok(())))
                && effect.potato_mine.is_some_and(runtime::potato_mine::Fuse::rooted)
                && runtime.action_valid(&action)
            {
                runtime.say(effect.identity.slot, "potato_mine.rooted", &[]);
            }
            runtime.finish_equipment_effect(map_epoch, &action, effect, result)
        })
    };
    if let Some(presentation) = presentation {
        process_loadout_action(presentation);
    }
}

unsafe extern "C" fn on_can_acquire(pawn: i32, controller: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return 0;
        }
        let Ok(guard) = RUNTIME.try_lock() else { return 0 };
        guard
            .as_ref()
            .filter(|runtime| runtime.on_game_thread())
            .is_some_and(|runtime| runtime.blocks_suicide_pickup(pawn, controller)) as i32
    }))
    .unwrap_or_else(|_| {
        contain_failure("suicide pickup callback panic contained");
        1
    })
}

fn suicide_action_current(action: suicide::Action) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active()
        && guard.as_ref().is_some_and(|runtime| {
            runtime.on_game_thread() && runtime.action_valid(&runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action)))
        })
}

fn queue_feedback_cleanup(handle: i32, map_epoch: u64) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut().filter(|r| r.world_item_epoch() == map_epoch) {
        runtime.queue_suicide_feedback_cleanup(handle);
    }
}

pub(crate) fn remove_tracked_feedback(handle: i32) {
    let map_epoch = RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(runtime::Runtime::world_item_epoch);
    if !game::engine_removal_acknowledged(handle) {
        suicide::remove_feedback(handle);
        if let Some(epoch) = map_epoch
            && !game::engine_removal_acknowledged(handle)
        {
            queue_feedback_cleanup(handle, epoch);
        }
    }
}

fn process_teamkill_action(action: runtime::teamkill::Action) {
    let map_epoch = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(r) = guard.as_mut().filter(|r| callbacks_active() && r.on_game_thread()) else {
            return;
        };
        if !r.begin_teamkill(action) {
            return;
        }
        r.world_item_epoch()
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut errors = Vec::new();
        let warn = |error| {
            fault::Fault::operation(
                "teamkill.feedback",
                format!("slot={} pawn={}: {error}", action.player.slot, action.player.pawn_handle),
            )
        };
        // Register visual lifetime before the lethal call: the resulting
        // round_end must preserve this already-started short-lived feedback.
        match suicide::spawn_feedback_at_with_cleanup(action.player.pawn_handle, action.origin, suicide::EXPLOSION_PARTICLE, |handle| {
            queue_feedback_cleanup(handle, map_epoch)
        }) {
            Ok(handle) => {
                let tracked = {
                    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
                    guard.as_mut().filter(|r| r.world_item_epoch() == map_epoch).is_some_and(|r| {
                        if r.track_suicide_feedback(handle, s2sdk::GetGameTime()) {
                            true
                        } else {
                            r.queue_suicide_feedback_cleanup(handle);
                            false
                        }
                    })
                };
                if !tracked {
                    errors.push(warn(format!("feedback handle={handle} lifetime registration failed")));
                }
            }
            Err(error) => errors.push(warn(error)),
        }
        // Particle creation can run engine callbacks; revalidate the life and policy.
        let punish = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .as_mut()
                .is_some_and(|r| callbacks_active() && r.on_game_thread() && r.can_punish_teamkill(action))
        };
        if punish && let Err(error) = runtime::teamkill::punish(action.player) {
            errors.push(error);
        }
        errors
    }))
    // A panic during native damage callbacks leaves shared runtime state uncertain.
    .unwrap_or_else(|_| vec![fault::Fault::global("teamkill punishment panic contained")]);
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_teamkill(action);
        for error in result {
            runtime.handle_fault(error);
        }
    }
}

fn process_suicide_action(action: suicide::Action) {
    {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| callbacks_active() && runtime.on_game_thread()) else {
            return;
        };
        if !runtime.action_valid(&runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action))) {
            if let suicide::Action::Purchase { task, start, .. } = action {
                let command = if start { "fr_suicide" } else { "fr_c4" };
                record_purchase_failure(runtime, task.player, command, &cash::PurchaseError::Rejected("purchase.cancelled"));
            }
            return;
        }
    }
    match action {
        suicide::Action::Purchase { task, player, start, price } => {
            let (existing, map_epoch) = {
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(runtime) = guard.as_ref() else { return };
                (runtime.existing_suicide_c4(player), runtime.world_item_epoch())
            };
            let result = existing.map(Ok).unwrap_or_else(|| {
                suicide::purchase(
                    player,
                    price,
                    map_epoch,
                    || suicide_action_current(action),
                    || {
                        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        guard.as_ref().is_some_and(|runtime| runtime.suicide_buyer_current(action))
                    },
                )
            });
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(runtime) = guard.as_mut() {
                if let Err(error) = &result {
                    record_purchase_failure(runtime, task.player, if start { "fr_suicide" } else { "fr_c4" }, error);
                }
                runtime.finish_suicide_purchase(action, result);
            }
        }
        suicide::Action::Start { owned, .. } => {
            if let Err(error) = owned.start(|| suicide_action_current(action)) {
                if suicide_action_current(action) {
                    suicide_fault(error);
                }
            } else {
                let is_terrorist = s2sdk::GetClientTeam(owned.player.slot) as i32 == 2;
                if is_terrorist {
                    suicide::play_start_sound(owned.player);
                }
                let key = if is_terrorist {
                    "suicide.countdown_started"
                } else {
                    "suicide.destroying_c4"
                };
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(runtime) = guard.as_ref() {
                    runtime.broadcast(key, &[("actor", &game::player_name(owned.player.slot))]);
                }
            }
        }
        suicide::Action::Blast { .. } => {
            suicide::stop_start_sound(action.player());
            process_player_blast(
                action.player(),
                s2sdk::GetEntityAbsOrigin(action.player().pawn_handle),
                runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action)),
                fault::Mechanism::Suicide,
            );
        }
        suicide::Action::Finish { player, .. } => {
            let amount = {
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if !callbacks_active() {
                    return;
                }
                guard
                    .as_ref()
                    .filter(|runtime| runtime.on_game_thread())
                    .and_then(|runtime| runtime.prepare_suicide_finish(action))
            };
            let Some(amount) = amount else { return };
            if let Err(error) = suicide::hit(player, player, amount, true) {
                suicide_fault(error);
            }
        }
    }
}

fn process_player_blast(source: game::LivePlayer, origin: plugify::Vec3, action: runtime::EngineAction, mechanism: fault::Mechanism) {
    let targets = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(runtime) = guard
            .as_mut()
            .filter(|r| callbacks_active() && r.on_game_thread() && r.action_valid(&action))
        else {
            return;
        };
        if let runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(c4)) = action {
            runtime.prepare_suicide_finish_after_blast(c4);
        }
        // If native death dispatch has ended the round, preserve the recorded
        // explosion at the corpse but do not touch damage or friendly fire.
        if runtime.classic_round() {
            match runtime.prepare_blast_targets(source, origin) {
                Ok(targets) => targets,
                Err(error) => {
                    runtime.handle_fault(if mechanism == fault::Mechanism::DeathExplosion {
                        fault::Fault::mechanism(mechanism, error.to_string())
                    } else {
                        error
                    });
                    return;
                }
            }
        } else {
            Vec::new()
        }
    };
    if mechanism == fault::Mechanism::DeathExplosion && logging::debug_enabled() {
        logging::event(
            LogLevel::Debug,
            "combat",
            &format!(
                "Death explosion detonated slot={} pawn={} origin={},{},{} targets={}",
                source.slot,
                source.pawn_handle,
                origin.x,
                origin.y,
                origin.z,
                targets.len()
            ),
        );
    }
    let mut errors = Vec::new();
    let mut sound_source = source.pawn_handle;
    match suicide::spawn_feedback_at(source.pawn_handle, origin, suicide::EXPLOSION_PARTICLE) {
        Ok(handle) => {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            let tracked = guard
                .as_mut()
                .is_some_and(|runtime| runtime.action_valid(&action) && runtime.track_suicide_feedback(handle, s2sdk::GetGameTime()));
            drop(guard);
            if tracked {
                sound_source = handle;
            } else {
                suicide::remove_feedback(handle);
            }
        }
        Err(error) => errors.push(error),
    }
    let feedback_current = engine_action_current(&action);
    if feedback_current {
        suicide::play_explosion_sound(sound_source);
    }
    let mut kills = 0;
    for (task, player, amount) in targets {
        if mechanism == fault::Mechanism::DeathExplosion && source.pawn_controller() != Some(source.controller_handle) {
            break;
        }
        let valid = {
            let guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .as_ref()
                .is_some_and(|runtime| runtime.blast_target_valid(task, player) && runtime.action_valid(&action))
        };
        if valid {
            match suicide::hit(source, player, amount, false) {
                Ok(lost) if lost > 0 && game::LivePlayer::resolve_present(player.slot) == Some(player) && !s2sdk::IsClientAlive(player.slot) => {
                    kills += 1;
                }
                Ok(_) => {}
                Err(error) => {
                    errors.push(error);
                    break;
                }
            }
        }
    }
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_suicide_blast();
        if feedback_current && game::LivePlayer::resolve_present(source.slot) == Some(source) {
            runtime.announce_player_blast_result(mechanism, &game::player_name(source.slot), kills);
        }
        if !errors.is_empty() && runtime.action_valid(&action) {
            runtime.handle_fault(fault::Fault::mechanism(mechanism, errors.join("; ")));
        }
    }
}

fn suicide_fault(error: String) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.handle_fault(fault::Fault::mechanism(fault::Mechanism::Suicide, error));
    }
}

fn process_delayed_damage(hit: damage::DelayedDamage) {
    let Some((inflictor, weapon)) = hit.native_handles(s2sdk::IsValidEntHandle) else {
        return;
    };
    let context = damage::Damage {
        victim: hit.target_live.pawn_handle,
        attacker: hit.source_live.pawn_handle,
        inflictor,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        amount: hit.amount,
        damage_type: hit.damage_type,
        weapon,
        weapon_class: hit.weapon_class.clone(),
        skip_plugin_rules: false,
    };
    let players = game::DamagePlayers {
        victim: Some(hit.target_live),
        attacker: Some(hit.source_live),
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    if !callbacks_active() || !runtime.action_valid(&runtime::EngineAction::Combat(runtime::combat::Action::DelayedDamage(hit.clone()))) {
        return;
    }
    let blocked = runtime.combat_damage(&context, &players, 1.0, true, false);
    drop(guard);
    if blocked {
        return;
    }
    if let Err(error) = hit.execute(s2sdk::IsValidEntHandle) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(error);
        }
    }
}

fn process_reflection(hit: damage::Reflection) {
    let Some((inflictor, weapon)) = hit.native_handles(s2sdk::IsValidEntHandle) else {
        return;
    };
    let context = damage::Damage {
        victim: hit.target_live.pawn_handle,
        attacker: hit.source_live.pawn_handle,
        inflictor,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        amount: hit.amount,
        damage_type: hit.damage_type,
        weapon,
        weapon_class: hit.weapon_class.clone(),
        skip_plugin_rules: false,
    };
    let players = game::DamagePlayers {
        victim: Some(hit.target_live),
        attacker: Some(hit.source_live),
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    let action = runtime::EngineAction::Combat(runtime::combat::Action::Reflection(hit.clone()));
    if !callbacks_active() || !runtime.action_valid(&action) {
        return;
    }
    let blocked = runtime.combat_damage(&context, &players, 1.0, false, false);
    drop(guard);
    if !blocked && let Err(error) = hit.execute(s2sdk::IsValidEntHandle) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(error);
        }
    }
}

fn process_bomb_action(action: bombs::Action) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    if (!callbacks_active() && !action.is_cleanup()) || !runtime.action_valid(&runtime::EngineAction::Bomb(action)) {
        runtime.cancel_bomb_action(action);
        return;
    }
    let prepared = runtime.prepare_bomb_action_scales(action);
    drop(guard);

    let result = if prepared {
        bombs::execute(action)
    } else {
        Ok(bombs::ActionResult::ScaleRestorePending)
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_bomb_action(action, result);
    }
}

fn process_chicken_spawn(round: funrounds_core::RoundGeneration, origin: plugify::Vec3, scale: f32) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Spawn { round, origin, scale });
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.action_valid(&action));
    if !current {
        return;
    }
    let handle = match chicken_entities::spawn(origin) {
        Ok(handle) => handle,
        Err(error) => {
            logging::emit!(Warn, "chicken", "Ordinary chicken spawn failed: {error}");
            return;
        }
    };
    let tracked = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.track_placed_chicken(round, handle, origin, scale));
    if tracked {
        if logging::debug_enabled() {
            logging::event(LogLevel::Debug, "chicken", &format!("Ordinary chicken spawned handle={handle}"));
        }
    } else {
        chicken_entities::remove(handle);
    }
}

fn chicken_purchase_action(task: funrounds_core::PlayerTask, player: game::LivePlayer, price: u32, origin: plugify::Vec3) -> runtime::EngineAction {
    runtime::EngineAction::Chicken(runtime::chickens::Action::Purchase { task, player, price, origin })
}

fn chicken_buyer_identity_current(task: funrounds_core::PlayerTask, player: game::LivePlayer) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active() && guard.as_ref().is_some_and(|runtime| runtime.chicken_buyer_identity_current(task, player))
}

fn record_purchase_failure(
    runtime: &mut runtime::Runtime,
    player: funrounds_core::PlayerIdentity,
    command: &'static str,
    error: &cash::PurchaseError,
) {
    use cash::PurchaseError;
    let (reason, message) = match error {
        PurchaseError::Insufficient { price, .. } => (Some("insufficient_funds"), format!("Purchase failed: insufficient funds (price={price})")),
        PurchaseError::Debit(error) => (None, format!("Purchase debit failed: {error}")),
        PurchaseError::Rejected(reason) => (Some(*reason), format!("Purchase rejected reason={reason}")),
        PurchaseError::Delivery { detail, refund } => (None, format!("Purchase delivery failed: {detail}; refund={refund:?}")),
    };
    let fault = fault::Fault::operation(command, message).for_player(player);
    runtime.record_fault(match reason {
        Some(reason) => fault.with_reason(reason),
        None => fault,
    });
}

fn process_chicken_purchase(task: funrounds_core::PlayerTask, player: game::LivePlayer, price: u32, origin: plugify::Vec3) {
    let action = chicken_purchase_action(task, player, price, origin);
    let result = if !engine_action_current(&action) {
        Err(cash::PurchaseError::Rejected("purchase.cancelled"))
    } else {
        crate::cash::purchase(
            player,
            price,
            cash::PurchaseItem::Chicken,
            || chicken_buyer_identity_current(task, player),
            || {
                if !engine_action_current(&action) {
                    return Err("chicken purchase cancelled".to_owned());
                }
                let scale = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .ok_or("chicken purchase cancelled")?
                    .sample_chicken_scale();
                let at = runtime::chickens::placement::ground(origin, 128.0, player.pawn_handle)
                    .filter(|at| runtime::chickens::placement::clear(*at, scale, player.pawn_handle))
                    .ok_or("no room for a chicken here")?;
                let handle = chicken_entities::spawn(at)?;
                let tracked = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .is_some_and(|runtime| {
                        callbacks_active()
                            && runtime.on_game_thread()
                            && runtime.action_valid(&action)
                            && runtime.track_placed_chicken(task.round, handle, at, scale)
                    });
                if !tracked {
                    chicken_entities::remove(handle);
                    return Err("chicken purchase invalidated after creation".to_owned());
                }
                Ok(handle)
            },
        )
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_chicken_purchase(task);
        if let Err(error) = &result {
            record_purchase_failure(runtime, task.player, "fr_chicken", error);
        }
    }
    drop(guard);
    if callbacks_active() && game::LivePlayer::resolve_present(player.slot) == Some(player) {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_ref() {
            let message = match result {
                Ok(_) => i18n::Message::new("chicken.purchased").arg("price", price),
                Err(error) => runtime.purchase_error(player.slot, error),
            };
            runtime.say_message(player.slot, message);
        }
    }
}

fn healthshot_buyer_current(task: funrounds_core::PlayerTask, player: game::LivePlayer) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active() && guard.as_ref().is_some_and(|runtime| runtime.healthshot_buyer_current(task, player))
}

fn process_healthshot_purchase(task: funrounds_core::PlayerTask, player: game::LivePlayer, price: u32) {
    let action = runtime::EngineAction::Healthshot(runtime::healthshot::Action::Purchase { task, player, price });
    let result = if !engine_action_current(&action) {
        Err(cash::PurchaseError::Rejected("purchase.cancelled"))
    } else {
        crate::cash::purchase(
            player,
            price,
            cash::PurchaseItem::Healthshot,
            || healthshot_buyer_current(task, player),
            || {
                if !engine_action_current(&action) {
                    return Err("healthshot purchase cancelled".to_owned());
                }
                let before = s2sdk::GetClientWeapons(player.slot).to_vec();
                let handle = s2sdk::GiveNamedItem(player.slot, &Str::from_str("weapon_healthshot"));
                let created = s2sdk::IsValidEntHandle(handle) && !before.contains(&handle);
                let delivered = healthshot_buyer_current(task, player)
                    && created
                    && s2sdk::GetEntityClassname(handle).as_str() == "weapon_healthshot"
                    && s2sdk::GetEntityOwner(handle) == player.pawn_handle
                    && s2sdk::GetClientWeapons(player.slot).iter().any(|owned| *owned == handle);
                if delivered {
                    return Ok(handle);
                }
                if created && s2sdk::IsValidEntHandle(handle) {
                    if s2sdk::GetEntityOwner(handle) == player.pawn_handle
                        && s2sdk::GetClientWeapons(player.slot).iter().any(|owned| *owned == handle)
                    {
                        s2sdk::RemoveWeapon(player.slot, handle);
                    }
                    if s2sdk::IsValidEntHandle(handle) {
                        s2sdk::RemoveEntity(handle);
                    }
                }
                Err("healthshot delivery failed".to_owned())
            },
        )
    };
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_healthshot_purchase(task);
        if let Err(error) = &result {
            record_purchase_failure(runtime, task.player, "fr_healthshot", error);
        }
    }
    if callbacks_active() && game::LivePlayer::resolve_present(player.slot) == Some(player) {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_ref() {
            let message = match result {
                Ok(_) => i18n::Message::new("healthshot.purchased").arg("price", price),
                Err(error) => runtime.purchase_error(player.slot, error),
            };
            runtime.say_message(player.slot, message);
        }
    }
}

fn process_afterburn_ignite(task: funrounds_core::PlayerTask, player: game::LivePlayer) {
    if !callbacks_active() {
        return;
    }
    let now = f64::from(s2sdk::GetGameTime());
    let Some(remaining) = (|| {
        let mut guard = RUNTIME.try_lock().ok()?;
        let runtime = guard.as_mut()?;
        runtime
            .on_game_thread()
            .then(|| runtime.begin_afterburn_ignite(task, player, now))
            .flatten()
    })() else {
        return;
    };

    if let Some(attached) = afterburn::attached_effect(player) {
        let removals = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.as_mut().map_or_else(Vec::new, |runtime| {
                runtime.afterburn_attachment_seen(task, player, now, Some(attached));
                runtime.take_afterburn_cleanup()
            })
        };
        for handle in removals {
            afterburn::remove_flame(handle);
        }
        return;
    }

    let flame = imomoe_native_base::TryIgnitePlayer(player.pawn_handle, remaining);
    if flame == -1 {
        if let Some(attached) = afterburn::attached_effect(player) {
            let removals = {
                let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.as_mut().map_or_else(Vec::new, |runtime| {
                    runtime.afterburn_attachment_seen(task, player, f64::from(s2sdk::GetGameTime()), Some(attached));
                    runtime.take_afterburn_cleanup()
                })
            };
            for handle in removals {
                afterburn::remove_flame(handle);
            }
            return;
        }
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.afterburn_ignition_failed("native TryIgnitePlayer failed to attach a verified player flame");
        }
        return;
    }

    if !s2sdk::IsValidEntHandle(flame) || s2sdk::GetEntityClassname(flame).as_str() != "entityflame" {
        afterburn::remove_flame(flame);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.afterburn_ignition_failed("native TryIgnitePlayer returned an invalid entityflame handle");
        }
        return;
    }
    let recorded = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.record_afterburn_flame(task, player, flame, f64::from(s2sdk::GetGameTime())));
    if !recorded {
        // The callback is still outside the runtime lock; remove only the full handle returned by our native call.
        afterburn::remove_flame(flame);
    }
}

fn process_chicken_eat(task: funrounds_core::PlayerTask, player: game::LivePlayer, chicken: i32, outcome: funrounds_core::ChickenEatOutcome) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Eat {
        task,
        player,
        chicken,
        outcome,
    });
    if engine_action_current(&action) {
        runtime::chickens::settle_harm(task, chicken, || match outcome {
            funrounds_core::ChickenEatOutcome::Heal { healed, .. } => {
                let health = player.add_health(healed);
                chicken_feedback(
                    player,
                    "chicken.eat_heal",
                    "funrounds.tactical.chicken_eat_heal",
                    &[("health", &health.to_string()), ("amount", &healed.to_string())],
                );
            }
            funrounds_core::ChickenEatOutcome::Damage { amount } => {
                apply_chicken_eating_damage(task, player, chicken, outcome, amount.max(1));
            }
            funrounds_core::ChickenEatOutcome::Death => {
                let amount = s2sdk::GetClientHealth(player.slot)
                    .saturating_add(s2sdk::GetClientArmor(player.slot))
                    .max(1);
                apply_chicken_eating_damage(task, player, chicken, outcome, amount);
            }
            funrounds_core::ChickenEatOutcome::RiskBlast(config) => {
                let headshot = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_ref()
                    .is_some_and(|runtime| runtime.headshots() == funrounds_core::Headshots::Only);
                if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref() {
                    runtime.broadcast("chicken.announce.switch", &[("player", &game::player_name(player.slot))]);
                }
                if let Some(origin) = chicken_entities::position(chicken) {
                    sounds::tactical("funrounds.tactical.chicken_eat_switch", player.pawn_handle, 0.0);
                    process_chicken_blast(task.round, chicken, Some(player.pawn_handle), origin, config, false);
                }
                finish_chicken_risk_blast(task, player, chicken, headshot);
            }
        });
    }
    chicken_entities::remove(chicken);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_use(task.round, chicken);
    }
}

fn process_chicken_retaliation(task: funrounds_core::PlayerTask, player: game::LivePlayer, chicken: i32, amount: f32) {
    if !RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.chicken_retaliation_current(task, player, chicken))
    {
        return;
    }
    let headshot = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.headshots() == funrounds_core::Headshots::Only)
        && amount >= s2sdk::GetClientHealth(player.slot).saturating_add(s2sdk::GetClientArmor(player.slot)) as f32;
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: true,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::Retaliation,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount,
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken retaliation damage rejected",
            )
        },
    );
    match result {
        Ok(applied) if applied > 0 => {
            chicken_feedback(
                player,
                "chicken.retaliated",
                "funrounds.tactical.chicken_revenge",
                &[("amount", &applied.to_string())],
            );
        }
        Ok(_) => {}
        Err(error) => logging::emit!(Warn, "chicken", "Chicken retaliation failed slot={}: {error}", player.slot),
    }
}

// Synchronous continuation: the blast may end the round, but not cancel this
// accepted eater's forced death. Never carry it over to another pawn or life.
fn finish_chicken_risk_blast(task: funrounds_core::PlayerTask, player: game::LivePlayer, chicken: i32, headshot: bool) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.chicken_risk_finish_current(task, player));
    if !current {
        return;
    }
    let amount = (s2sdk::GetClientHealth(player.slot).max(0) as f32 + s2sdk::GetClientArmor(player.slot).max(0) as f32) * 10.0;
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::RiskFinish,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount: amount.max(1.0),
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken risk forced death rejected",
            )
        },
    );
    if let Err(error) = result {
        logging::emit!(Warn, "chicken", "Chicken risk forced death failed slot={}: {error}", player.slot);
    }
}

fn apply_chicken_eating_damage(
    task: funrounds_core::PlayerTask,
    player: game::LivePlayer,
    chicken: i32,
    outcome: funrounds_core::ChickenEatOutcome,
    amount: i32,
) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Eat {
        task,
        player,
        chicken,
        outcome,
    });
    if !engine_action_current(&action) {
        return;
    }
    let headshot = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.headshots() == funrounds_core::Headshots::Only)
        && amount >= s2sdk::GetClientHealth(player.slot).saturating_add(s2sdk::GetClientArmor(player.slot));
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    // The native skip flag identifies the call; only this exact scoped replay
    // bypasses ordinary self/headshot/combination rules in the damage callback.
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: matches!(outcome, funrounds_core::ChickenEatOutcome::Damage { .. }),
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::Eating,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount: amount.max(1) as f32,
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken eating damage rejected after identity validation",
            )
        },
    );
    match result {
        Ok(lost) if lost > 0 && s2sdk::IsClientAlive(player.slot) => {
            chicken_feedback(
                player,
                "chicken.eat_overfull",
                "funrounds.tactical.chicken_eat_overfull",
                &[("amount", &lost.to_string())],
            );
        }
        Ok(_) => {}
        Err(error) => logging::emit!(Warn, "chicken", "Chicken eating damage failed slot={}: {error}", player.slot),
    }
}

fn chicken_feedback(player: game::LivePlayer, key: &'static str, cue: &str, args: &[(&str, &str)]) {
    if game::LivePlayer::resolve_present(player.slot) != Some(player) {
        return;
    }
    sounds::tactical(cue, player.pawn_handle, 0.0);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref() {
        runtime.say(player.slot, key, args);
    }
}

fn process_chicken_blast(
    round: funrounds_core::RoundGeneration,
    chicken: i32,
    attacker: Option<i32>,
    origin: plugify::Vec3,
    config: funrounds_core::ChickenBlastConfig,
    play_cue: bool,
) {
    let current = || {
        callbacks_active()
            && RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
                .is_some_and(|runtime| runtime.on_game_thread() && runtime.chicken_blast_current(round, chicken))
    };
    if !current() {
        return;
    }
    let (effect, credited_attacker) = match chicken_entities::prepare_explosion(chicken, attacker, origin, config) {
        Ok(prepared) => prepared,
        Err(error) => {
            logging::emit!(Warn, "chicken", "Ordinary chicken blast setup failed chicken={chicken}: {error}");
            return;
        }
    };
    let tracked = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.track_chicken_explosion(round, effect, chicken));
    if !tracked {
        chicken_entities::remove(effect);
        return;
    }
    if current() {
        // Pure visual feedback is registered before damage can synchronously end
        // the round. It shares the existing short-lived, round-end-safe lease.
        let mut sound_source = effect;
        match suicide::spawn_feedback_at(chicken, origin, chicken_entities::EXPLOSION_PARTICLE) {
            Ok(handle) => {
                let now = s2sdk::GetGameTime();
                let tracked = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .is_some_and(|runtime| runtime.track_suicide_feedback(handle, now));
                if tracked {
                    sound_source = handle;
                } else {
                    suicide::remove_feedback(handle);
                }
            }
            Err(error) => logging::emit!(Warn, "chicken", "Chicken blast particle failed chicken={chicken}: {error}"),
        }
        if play_cue {
            sounds::tactical("funrounds.tactical.chicken_explosion", sound_source, config.radius);
        }
        if catch_unwind(AssertUnwindSafe(|| chicken_entities::detonate_blast(effect, chicken, credited_attacker))).is_err() {
            contain_failure("chicken blast callback panic contained");
        }
    }
    chicken_entities::remove(effect);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_explosion(round, effect);
    }
    if logging::debug_enabled() {
        logging::event(
            LogLevel::Debug,
            "chicken",
            &format!(
                "Ordinary chicken blast chicken={chicken} damage={} radius={}",
                config.damage, config.radius
            ),
        );
    }
}

fn process_equipment_action(action: effects::equipment::Action) {
    let result = effects::equipment::execute(action, || {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_some_and(|runtime| {
            assert!(runtime.on_game_thread(), "FunRounds equipment action is not on the game thread");
            (callbacks_active() || matches!(action, effects::equipment::Action::Remove { .. }))
                && runtime.action_valid(&runtime::EngineAction::Equipment(action))
        })
    });
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_equipment_action(action, result);
    }
}

fn apply_pending_bomb_explosion() {
    if !callbacks_active() {
        return;
    }
    let explosion = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|runtime| {
            assert!(runtime.on_game_thread(), "FunRounds bomb explosion is not on the game thread");
            runtime.take_bomb_explosion()
        });
    if let Some(explosion) = explosion {
        let (temporary, result) = bombs::explode(explosion);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.finish_bomb_explosion(explosion, temporary, result);
        }
    }
}

fn process_football_action(action: runtime::football::Action) {
    {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut() else { return };
        let allowed = callbacks_active() || matches!(action, runtime::football::Action::Remove { .. });
        if !allowed || !runtime.on_game_thread() || !runtime.action_valid(&runtime::EngineAction::Football(action)) {
            runtime.cancel_football_action(action);
            return;
        }
    }
    let result = runtime::football::execute(action, || engine_action_current(&runtime::EngineAction::Football(action)));
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_football_action(action, result);
    }
}

fn process_team_conversion_work() {
    let slots = {
        let guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        guard.as_ref().map(runtime::Runtime::team_conversion_slots).unwrap_or_default()
    };
    for slot in slots {
        let work = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard.as_mut().and_then(|runtime| runtime.prepare_team_switch(slot))
        };
        let Some(work) = work else { continue };
        // SwitchClientTeam can synchronously re-enter player_team.
        runtime::team_conversion::switch_team(work);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            runtime.finish_team_switch(work);
        }
    }
}

fn process_boss_battle_work() {
    use runtime::boss_battle::Work;
    loop {
        let work = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(runtime) = guard.as_mut() else { return };
            match runtime.take_boss_battle_work() {
                Ok(Some(work)) => work,
                Ok(None) => return,
                Err(fault) => {
                    runtime.handle_fault(fault);
                    return;
                }
            }
        };
        match work {
            Work::Switch(switch) => {
                runtime::boss_battle::switch_team(switch);
                let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(runtime) = guard.as_mut()
                    && let Err(fault) = runtime.finish_boss_team_switch(switch)
                {
                    runtime.handle_fault(fault);
                    return;
                }
            }
            Work::Settle(reason) => {
                finish_team_round(reason, fault::Mechanism::BossBattle);
                return;
            }
        }
    }
}

fn finish_team_round(reason: s2sdk::CSRoundEndReason, mechanism: fault::Mechanism) {
    if let Err(error) = game::finish_team_round(reason) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(fault::Fault::mechanism(mechanism, error));
        }
    }
}

fn register_game_events(
    names: &[&str],
    hooks: &AtomicU32,
    mut register: impl FnMut(&str, HookMode) -> EventHookError,
    mut report: impl FnMut(LogLevel, &str),
) -> Result<(), Box<dyn Error>> {
    if hooks.load(Ordering::Acquire) != 0 {
        return Err("FunRounds: previous event subscriptions remain".into());
    }
    for (index, &event) in names.iter().enumerate() {
        let result = register(event, event_hook_mode(event));
        if result == EventHookError::Okay {
            hooks.fetch_or(1 << index, Ordering::Release);
            continue;
        }
        let effect = match event {
            "round_prestart" => "purchase, chicken-bomb, and team-deathmatch modes excluded",
            "item_pickup" => "weapon scale pickup recovery uses inventory reconciliation",
            "smokegrenade_detonate" | "smokegrenade_expired" => "medical_smoke modes excluded",
            "bomb_beginplant" | "bomb_abortplant" | "bomb_planted" | "bomb_begindefuse" | "bomb_abortdefuse" | "bomb_defused" | "bomb_exploded" => {
                "dependent bomb capabilities unavailable"
            }
            "grenade_thrown" => "dependent grenade capabilities unavailable",
            "weapon_fire" => "dependent shooting capabilities unavailable",
            "player_hurt" => "dependent damage capabilities unavailable",
            "player_connect_full" => "classic public behavior capability unavailable",
            "item_equip" | "weapon_reload" => "fire-rate modes excluded",
            "bullet_impact" => "dependent bullet-impact capabilities unavailable",
            "player_blind" => "player-blind sound cue unavailable",
            "bot_takeover" => return Err(format!("FunRounds requires the {event} event for player lifecycle tracking: {result:?}").into()),
            _ => return Err(format!("FunRounds: cannot subscribe to {event}: {result:?}").into()),
        };
        let level = if event == "item_pickup" { LogLevel::Warn } else { LogLevel::Error };
        report(level, &format!("{event} unavailable ({result:?}); {effect}"));
    }
    Ok(())
}

fn subscribe() -> Result<(), Box<dyn Error>> {
    let result = boundary(|| {
        register_game_events(
            EVENTS,
            &HOOKS,
            |event, mode| s2sdk::HookEvent(&Str::from_str(event), on_event, mode),
            |level, message| logging::event(level, "capability", message),
        )?;
        if unsafe { s2sdk::__s2sdk_SetEventString }.is_some() {
            let event = Str::from_str("player_death");
            let result = s2sdk::HookEvent(&event, on_player_death_pre, HookMode::Pre);
            if result == EventHookError::Okay {
                KNIFE_DEATH_PRE_HOOKED.store(true, Ordering::Release);
            } else {
                logging::event(
                    LogLevel::Warn,
                    "presentation",
                    &format!("Throwing-knife kill icon hook unavailable: {result:?}"),
                );
            }
        } else {
            logging::event(
                LogLevel::Warn,
                "presentation",
                "SetEventString unavailable; throwing-knife kill icon remains unchanged",
            );
        }
        *DISCONNECT_BRIDGE.lock().map_err(|_| "FunRounds: disconnect bridge poisoned")? = Some(disconnect::Bridge::subscribe(on_client_disconnect));
        let hooks = HOOKS.load(Ordering::Acquire);
        let bridge = damage::Bridge::subscribe(on_damage);
        let damage_ready = bridge.is_some();
        *DAMAGE_BRIDGE.lock().map_err(|_| "FunRounds: damage bridge poisoned")? = bridge;
        if !damage_ready {
            logging::event(LogLevel::Error, "capability", "Damage hook unavailable; dependent modes are excluded");
        }
        let (chicken_bridge, chicken_damage_ready) = damage::EntityBridge::subscribe(on_chicken_entity_damage);
        *CHICKEN_DAMAGE_BRIDGE.lock().map_err(|_| "FunRounds: chicken damage bridge poisoned")? = chicken_bridge;
        if !chicken_damage_ready {
            logging::event(
                LogLevel::Error,
                "capability",
                "Ordinary chicken damage filtering unavailable; configured chickens are disabled",
            );
        }
        if unsafe { s2sdk::__s2sdk_AddCommandListener }.is_some() {
            let hooked = s2sdk::AddCommandListener(&Str::from_str(""), on_chat, HookMode::Pre);
            CHAT_HOOKED.store(hooked, Ordering::Release);
        }
        let (support, inspect, hook, unhook) = unsafe {
            (
                imomoe_native_base::__imomoe_native_base_HasSuicideSupport,
                imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState,
                imomoe_native_base::__imomoe_native_base_HookPlayerCanAcquire,
                imomoe_native_base::__imomoe_native_base_UnhookPlayerCanAcquire,
            )
        };
        let suicide_ready = support.is_some()
            && inspect.is_some()
            && hook.is_some()
            && unhook.is_some()
            && imomoe_native_base::HasSuicideSupport()
            && imomoe_native_base::HookPlayerCanAcquire(on_can_acquire);
        CAN_ACQUIRE_HOOKED.store(suicide_ready, Ordering::Release);
        let probe = |events: &[&str]| subscribed_events(EVENTS, hooks, events);
        let mut moving_blast = probe(&["bomb_exploded"]);
        moving_blast.require(damage_ready, "hook:entity_damage");
        let mut bot_takeover = probe(&["bot_takeover"]);
        bot_takeover.include(game::bot_takeover_probe());
        let mut combat_events = probe(&["player_spawn", "player_death"]);
        combat_events.include(bot_takeover.clone());
        let mut bomb_events = probe(&[
            "bomb_beginplant",
            "bomb_abortplant",
            "bomb_planted",
            "bomb_begindefuse",
            "bomb_abortdefuse",
        ]);
        bomb_events.include(bot_takeover.clone());
        let grapple_bomb_use = probe(&[
            "bomb_beginplant",
            "bomb_abortplant",
            "bomb_planted",
            "bomb_begindefuse",
            "bomb_abortdefuse",
            "bomb_defused",
        ])
        .available();
        let bomb_plant_tracking = probe(&["bomb_beginplant", "bomb_planted"]);
        let healthshot_support = healthshot_native_available();
        let chicken_follow_block_support = chicken_follow_block_native_available();
        let runtime = runtime::Runtime::new(runtime::EventCapabilities {
            grenade_thrown: probe(&["grenade_thrown"]).available(),
            smoke_events: probe(&["smokegrenade_detonate", "smokegrenade_expired"]).available(),
            spawn_listener_available: grenade_guidance_spawn_listener_imports_available(),
            weapon_fire: probe(&["weapon_fire"]).available(),
            item_equip: probe(&["item_equip"]).available(),
            weapon_reload: probe(&["weapon_reload"]).available(),
            bullet_impact: probe(&["bullet_impact"]).available(),
            player_hurt: probe(&["player_hurt"]).available(),
            player_blind: probe(&["player_blind"]).available(),
            damage: damage_ready,
            chicken_damage: chicken_damage_ready,
            chicken_follow_block_support,
            combat_events: combat_events.available(),
            temporary_team_events: probe(&["player_team", "player_spawn", "player_death", "player_disconnect", "round_end"]).available(),
            bot_takeover: bot_takeover.clone(),
            round_prestart: probe(&["round_prestart"]).available(),
            bombs: bomb_events,
            grapple_bomb_use,
            bomb_plant_tracking,
            moving_blast,
            healthshot: healthshot_support,
        })?;
        *RUNTIME.lock().map_err(|_| "FunRounds: runtime poisoned")? = Some(runtime);
        sync_interaction_hooks();
        sync_grenade_guidance_spawn_listener();
        {
            let mut guard = RUNTIME.lock().map_err(|_| "FunRounds: runtime poisoned")?;
            sync_chicken_follow_blocking(guard.as_mut().expect("runtime was just installed"));
        }
        let legacy_filter_enabled = RUNTIME
            .lock()
            .map_err(|_| "FunRounds: runtime poisoned")?
            .as_ref()
            .is_some_and(runtime::Runtime::legacy_textmsg_enabled);
        legacy_textmsg::set_enabled(legacy_filter_enabled);
        match legacy_textmsg::install() {
            Ok(()) => logging::event(LogLevel::Debug, "presentation", "Legacy cash/score TextMsg filter ready"),
            Err(reason) => logging::event(LogLevel::Warn, "presentation", reason),
        }
        register_commands()?;
        ACTIVE.store(true, Ordering::Release);
        logging::event(
            LogLevel::Info,
            "lifecycle",
            &format!(
                "FunRounds {} loaded; subscribed to {} events",
                funrounds_core::VERSION,
                hooks.count_ones()
            ),
        );
        Ok(())
    });
    if result.is_err() {
        boundary(cleanup)?;
    }
    result
}

fn subscribed_events(names: &[&str], hooks: u32, events: &[&str]) -> capability::Probe {
    let mut probe = capability::Probe::default();
    for event in events {
        probe.require(
            names.iter().position(|name| name == event).is_some_and(|index| hooks & (1 << index) != 0),
            format!("event:{event}"),
        );
    }
    probe
}

fn cleanup() -> Result<(), Box<dyn Error>> {
    ACTIVE.store(false, Ordering::Release);
    legacy_textmsg::set_enabled(false);
    CHICKEN_DAMAGE_ACTIVE.store(false, Ordering::Release);
    let mut failed = Vec::new();
    if !runtime::native_weapon_shot::uninstall() {
        failed.push("native weapon command callback unsubscription failed".into());
    }
    if let Err(error) = unregister_resource_manifest_callback() {
        failed.push(error.to_string());
    }
    if let Err(error) = unregister_grenade_guidance_spawn_listener() {
        invalidate_grenade_guidance_spawn_epoch();
        failed.push(error.to_string());
    }
    if !disable_chicken_follow_block(false) {
        failed.push("native chicken-follow detour cleanup is not confirmed".into());
    }
    if legacy_textmsg::hooked() && !legacy_textmsg::uninstall() {
        failed.push("legacy TextMsg hook unsubscription failed".into());
    }
    if CAN_ACQUIRE_HOOKED.load(Ordering::Acquire) {
        if imomoe_native_base::UnhookPlayerCanAcquire(on_can_acquire) {
            CAN_ACQUIRE_HOOKED.store(false, Ordering::Release);
        } else {
            failed.push("suicide pickup unsubscription failed".into());
        }
    }
    if HEALTHSHOT_HOOKED.load(Ordering::Acquire) {
        if imomoe_native_base::UnhookHealthshot(on_healthshot_can_use, on_healthshot_effect) {
            HEALTHSHOT_HOOKED.store(false, Ordering::Release);
        } else {
            failed.push("healthshot callback unsubscription failed".into());
        }
    }
    if USE_TARGET_HOOKED.load(Ordering::Acquire) {
        if imomoe_native_base::UnhookUseTarget(on_use_target) {
            USE_TARGET_HOOKED.store(false, Ordering::Release);
        } else {
            failed.push("player use-target callback unsubscription failed".into());
        }
    }
    if TOUCH_CLEANUP_PENDING.load(Ordering::Acquire) {
        if imomoe_native_base::UnhookEntityTouchPre(on_touch) {
            TOUCH_CLEANUP_PENDING.store(false, Ordering::Release);
            TOUCH_RELEASE_SUPPRESSED.store(false, Ordering::Release);
            touch::clear();
            touch::clear_rescue_zones();
        } else {
            failed.push("projectile touch unsubscription failed".into());
        }
    }
    if CHAT_HOOKED.load(Ordering::Acquire) {
        if s2sdk::RemoveCommandListener(&Str::from_str(""), on_chat, HookMode::Pre) {
            CHAT_HOOKED.store(false, Ordering::Release);
        } else {
            failed.push("chat listener unsubscription failed".into());
        }
    }
    if KNIFE_DEATH_PRE_HOOKED.load(Ordering::Acquire) {
        let result = s2sdk::UnhookEvent(&Str::from_str("player_death"), on_player_death_pre, HookMode::Pre);
        if result == EventHookError::Okay {
            KNIFE_DEATH_PRE_HOOKED.store(false, Ordering::Release);
        } else {
            failed.push(format!("player_death pre hook: {result:?}"));
        }
    }
    let mut chicken_damage_bridge = CHICKEN_DAMAGE_BRIDGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(registered) = chicken_damage_bridge.as_ref() {
        if registered.unsubscribe() {
            *chicken_damage_bridge = None;
        } else {
            failed.push("ordinary chicken damage unsubscription failed".into());
        }
    }
    drop(chicken_damage_bridge);
    let mut bridge = DAMAGE_BRIDGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(registered) = bridge.as_ref() {
        if !registered.unsubscribe() {
            failed.push("damage callback unsubscription failed".into());
        } else {
            *bridge = None;
        }
    }
    drop(bridge);
    if let Some(bridge) = DISCONNECT_BRIDGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        bridge.unsubscribe();
    }
    let mut shutdown_error = None;
    let mut shutdown_settled = false;
    for _ in 0..4 {
        let (
            actions,
            equipment,
            projectiles,
            rollbacks,
            chickens,
            afterburns,
            suicide_feedback,
            grapples,
            guidance_fuses,
            random_fuses,
            football,
            boss,
            team,
            error,
        ) = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(runtime) = guard.as_mut() else { break };
            let error = runtime.shutdown().err();
            let mut feedback = runtime.take_suicide_feedback_cleanup();
            feedback.extend(runtime.take_weapon_charge_feedback_cleanup());
            (
                runtime.take_bomb_actions(),
                runtime.take_equipment_cleanup(),
                runtime.take_projectile_cleanup(),
                runtime.take_rollbacks(),
                runtime.take_chicken_cleanup(),
                runtime.take_afterburn_cleanup(),
                feedback,
                runtime.take_grapple_cleanup(),
                runtime.take_grenade_guidance_fuse_restore_actions(),
                runtime.take_random_fuse_releases(),
                runtime.take_football_cleanup(),
                runtime.boss_battle_needs_cleanup(),
                !runtime.team_conversion_slots().is_empty(),
                error,
            )
        };
        shutdown_error = error;
        if actions.is_empty()
            && equipment.is_empty()
            && projectiles.is_empty()
            && rollbacks.is_empty()
            && chickens.is_empty()
            && afterburns.is_empty()
            && suicide_feedback.is_empty()
            && grapples.is_empty()
            && guidance_fuses.is_empty()
            && random_fuses.is_empty()
            && football.is_none()
            && !boss
            && !team
        {
            shutdown_settled = true;
            break;
        }
        for handle in chickens {
            chicken_entities::remove(handle);
        }
        for handle in afterburns {
            afterburn::remove_flame(handle);
        }
        for handle in suicide_feedback {
            remove_tracked_feedback(handle);
        }
        process_grapple_cleanup(grapples);
        for action in guidance_fuses {
            process_grenade_guidance_fuse_restore(action);
        }
        for action in random_fuses {
            process_random_fuse_release(action);
        }
        if let Some(action) = football {
            process_football_action(action);
        }
        if team {
            process_team_conversion_work();
        }
        if boss {
            process_boss_battle_work();
        }
        for action in actions {
            process_bomb_action(action);
        }
        for action in equipment {
            process_equipment_action(action);
        }
        for action in projectiles {
            process_projectile_action(action);
        }
        for action in rollbacks {
            process_rollback_action(action);
        }
    }
    if !shutdown_settled {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            shutdown_error = runtime.shutdown().err();
        }
    }
    if let Some(error) = shutdown_error {
        failed.push(error);
    }
    for (index, name) in commands::NAMES.iter().enumerate() {
        let bit = 1 << index;
        if COMMANDS.load(Ordering::Acquire) & bit == 0 {
            continue;
        }
        if s2sdk::RemoveCommand(&Str::from_str(name), on_command) {
            COMMANDS.fetch_and(!bit, Ordering::Release);
        } else {
            failed.push(format!("command remains: {name}"));
        }
    }
    for (index, event) in EVENTS.iter().enumerate() {
        let bit = 1 << index;
        if HOOKS.load(Ordering::Acquire) & bit == 0 {
            continue;
        }
        let result = s2sdk::UnhookEvent(&Str::from_str(event), on_event, event_hook_mode(event));
        if result == EventHookError::Okay {
            HOOKS.fetch_and(!bit, Ordering::Release);
        } else {
            failed.push(format!("{event}: {result:?}"));
        }
    }
    let preferences = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(runtime::Runtime::take_preferences)
    };
    if let Some(mut preferences) = preferences
        && let Err(error) = preferences.shutdown()
    {
        failed.push(format!("player preferences: {error}"));
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.restore_preferences(preferences);
        } else {
            failed.push("runtime disappeared while retaining unsaved player preferences".into());
        }
    }
    if !failed.is_empty() {
        return Err(format!("FunRounds: event cleanup failed: {}", failed.join(", ")).into());
    }
    *RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    RUNTIME.clear_poison();
    DAMAGE_BRIDGE.clear_poison();
    DISCONNECT_BRIDGE.clear_poison();
    PANIC_PENDING.store(false, Ordering::Release);
    Ok(())
}

fn end() -> Result<(), Box<dyn Error>> {
    let result = boundary(|| {
        PENDING.store(false, Ordering::Release);
        cleanup()
    });
    match &result {
        Ok(()) => logging::event(LogLevel::Info, "lifecycle", "Unloaded; all event subscriptions removed"),
        Err(error) => logging::event(LogLevel::Critical, "lifecycle", &format!("Plugin unload cleanup failed: {error}")),
    }
    logging::shutdown();
    result
}

fn hook_knife_touch(handle: i32) -> bool {
    TOUCH_RELEASE_SUPPRESSED.store(false, Ordering::Release);
    let hooked = touch::register_with_retry(|| imomoe_native_base::HookEntityTouchPre(handle, on_touch));
    // A failed Hook can leave a native-owned partial detour if its rollback also
    // failed. Retain the cleanup gate until Unhook confirms full detachment.
    TOUCH_CLEANUP_PENDING.store(true, Ordering::Release);
    hooked
}

fn release_touch_hook_if_unused() {
    if TOUCH_CLEANUP_PENDING.load(Ordering::Acquire) && !touch::has_owners() && !TOUCH_RELEASE_SUPPRESSED.load(Ordering::Acquire) {
        if imomoe_native_base::UnhookEntityTouchPre(on_touch) {
            TOUCH_CLEANUP_PENDING.store(false, Ordering::Release);
            TOUCH_RELEASE_SUPPRESSED.store(false, Ordering::Release);
        } else {
            // Avoid retrying an unchanged detach failure every game frame; plugin
            // cleanup makes one final explicit attempt before reporting failure.
            TOUCH_RELEASE_SUPPRESSED.store(true, Ordering::Release);
        }
    }
}

fn sync_hostage_rescue_touch() {
    let zones = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(runtime::Runtime::hostage_rescue_zones);
    let Some(zones) = zones else {
        touch::clear_rescue_zones();
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.hostage_rescue_hook_ready();
        }
        release_touch_hook_if_unused();
        return;
    };

    let target_zones = match zones {
        Ok(zones) => zones,
        Err(reason) => {
            touch::clear_rescue_zones();
            if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
                runtime.hostage_rescue_hook_failure(reason);
            }
            release_touch_hook_if_unused();
            return;
        }
    };
    let targets = target_zones.iter().copied().collect::<std::collections::HashSet<_>>();
    touch::retain_rescue_zones(&targets);
    let mut failure = None;
    for handle in target_zones {
        if touch::owns_rescue_zone(handle) {
            continue;
        }
        if hook_knife_touch(handle) {
            touch::track_rescue_zone(handle);
        } else {
            failure = Some(format!("native Touch hook failed for rescue trigger {handle}"));
        }
    }
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        if let Some(reason) = failure {
            runtime.hostage_rescue_hook_failure(reason);
        } else {
            runtime.hostage_rescue_hook_ready();
        }
    }
    release_touch_hook_if_unused();
}

unsafe extern "C" fn on_chicken_entity_damage(
    victim: i32,
    attacker: i32,
    inflictor: i32,
    ability: i32,
    damage: f32,
    damage_type: u32,
    _skip_plugin_rules: bool,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() || !CHICKEN_DAMAGE_ACTIVE.load(Ordering::Acquire) {
            return 0;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in chicken damage callback");
        let Some(runtime) = guard.as_mut() else { return 0 };
        assert!(runtime.on_game_thread(), "FunRounds chicken damage callback is not on the game thread");
        i32::from(runtime.chicken_damage_blocked(chicken_entities::EntityDamageSource {
            victim,
            attacker,
            inflictor,
            ability,
            damage_type,
            damage,
        }))
    }))
    .unwrap_or_else(|_| {
        contain_failure("chicken damage callback panic contained");
        0
    })
}

unsafe extern "C" fn on_target_attack_input(pawn: i32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        callbacks_active()
            && RUNTIME.try_lock().ok().is_some_and(|guard| {
                guard
                    .as_ref()
                    .is_some_and(|runtime| runtime.on_game_thread() && runtime.blocks_target_attack(pawn))
            })
    }))
    .unwrap_or_else(|_| {
        contain_failure("target attack input callback panic contained");
        false
    })
}

unsafe extern "C" fn on_chrono_attack(weapon: i32, post: bool) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return true;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in Zeus attack callback");
        let Some(runtime) = guard.as_mut() else { return true };
        assert!(runtime.on_game_thread(), "FunRounds Zeus callback is not on game thread");
        if !post {
            return runtime.chrono_attempt(weapon);
        }
        let Some(shot) = runtime.take_chrono_shot(weapon) else { return true };
        drop(guard);
        let pawn = shot.player.pawn_handle;
        let origin = s2sdk::GetEntityAbsOrigin(pawn);
        // Eye pitch is not the Pawn's body orientation. Leave angles untouched.
        let unchanged = plugify::Vec3::from([f32::NAN; 3]);
        s2sdk::TeleportEntity(pawn, &shot.destination(), &unchanged, &plugify::Vec3::default());
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.finish_chrono_shot(shot, origin);
        }
        true
    }))
    .unwrap_or_else(|_| {
        contain_failure("Zeus attack callback panic contained");
        false
    })
}

unsafe extern "C" fn on_healthshot_can_use(pawn_handle: i32, weapon_handle: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return 0;
        }
        let guard = RUNTIME.try_lock().expect("FunRounds runtime busy in healthshot eligibility callback");
        let Some(runtime) = guard.as_ref() else { return 0 };
        assert!(
            runtime.on_game_thread(),
            "FunRounds healthshot eligibility callback is not on game thread"
        );
        i32::from(runtime.reject_healthshot_use(pawn_handle, weapon_handle))
    }))
    .unwrap_or_else(|_| {
        contain_failure("healthshot eligibility callback panic contained");
        0
    })
}

unsafe extern "C" fn on_healthshot_effect(pawn_handle: i32, weapon_handle: i32) {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in healthshot effect callback");
        let Some(runtime) = guard.as_mut() else { return };
        assert!(runtime.on_game_thread(), "FunRounds healthshot effect callback is not on game thread");
        runtime.queue_healthshot_use(pawn_handle, weapon_handle);
    }))
    .unwrap_or_else(|_| contain_failure("healthshot effect callback panic contained"));
}

unsafe extern "C" fn on_use_target(pawn_handle: i32, target_handle: i32, in_use: bool) {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in player use-target callback");
        let Some(runtime) = guard.as_mut() else { return };
        assert!(runtime.on_game_thread(), "FunRounds player use-target callback is not on game thread");
        runtime.observe_grapple_target(pawn_handle, target_handle, in_use);
        runtime.observe_chicken_use_target(pawn_handle, target_handle, in_use);
    }))
    .unwrap_or_else(|_| contain_failure("player use-target callback panic contained"));
}

unsafe extern "C" fn on_touch(entity: i32, other: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // The native detour covers a shared Touch implementation, including ordinary weapons.
        if !callbacks_active() || !touch::owns_touch_pair(entity, other) {
            return 0;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in touch callback");
        let Some(runtime) = guard.as_mut() else { return 0 };
        assert!(runtime.on_game_thread(), "FunRounds touch callback is not on game thread");
        let damageable_chicken = runtime.is_damageable_chicken(other);
        let block = runtime.projectile_touch(entity, other, damageable_chicken);
        let chicken_impacts = runtime.take_chicken_impacts();
        let rescue = runtime.hostage_rescue_touch(entity, other);
        drop(guard);
        for impact in chicken_impacts {
            process_projectile_chicken_impact(impact);
        }
        if let Some(action) = rescue {
            process_hostage_rescue(action);
        }
        i32::from(block)
    }))
    .unwrap_or_else(|_| {
        contain_failure("touch callback panic contained");
        1
    })
}

fn process_projectile_chicken_impact(impact: projectiles::ChickenImpact) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|runtime| callbacks_active() && runtime.on_game_thread())
        .is_some_and(|runtime| runtime.chicken_impact_current(impact));
    let result = if current { projectiles::apply_chicken_impact(impact) } else { Ok(0) };
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_impact(impact, result);
    }
}

fn process_hostage_rescue(action: compat::hostage_rescue::ForwardAction) {
    let input = Str::from_str("OnRescueZoneTouch");
    let value = plugify::Var::new(&plugify::Any::Invalid);
    let _ = execute_valid_action(runtime::EngineAction::HostageRescue(action), || {
        s2sdk::AcceptEntityInput(action.hostage, &input, -1, -1, &value, s2sdk::FieldType::Auto, 0);
        Ok(())
    });
}

fn process_projectile_action(action: projectiles::Action) {
    let result = projectiles::execute(action, || {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_some_and(|runtime| {
            assert!(runtime.on_game_thread(), "FunRounds projectile action is not on the game thread");
            (callbacks_active() || matches!(action.kind, projectiles::ActionKind::Remove { .. }))
                && runtime.action_valid(&runtime::EngineAction::Projectile(action))
        })
    });
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_projectile_action(action, result);
    }
}

fn apply_projectile_impact(impact: projectiles::Impact) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let diagnostics = logging::debug_enabled();
    let prepared = guard.as_mut().and_then(|runtime| runtime.prepare_impact(impact));
    drop(guard);
    let result = prepared.map(projectiles::apply_impact);
    if diagnostics && let Some(Ok(applied)) = result.as_ref() {
        let prepared = prepared.expect("prepared impact produced a result");
        logging::event(
            LogLevel::Debug,
            "combat",
            &format!(
                "Projectile {:?} entity={} attacker={} victim={} base={} head={} applied={applied}",
                prepared.kind, prepared.projectile, prepared.task.player.slot, prepared.victim.slot, prepared.amount, prepared.headshot
            ),
        );
    }
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_impact(prepared.unwrap_or(impact));
        if let Some(Err(error)) = result {
            runtime.handle_fault(error);
        }
    }
}

fn probe_player(slot: i32) {
    if let Some(player) = game::LivePlayer::resolve(slot) {
        logging::event(
            LogLevel::Debug,
            "probe",
            &format!(
                "Player probe slot={slot} health={} armor={} gravity={} active_weapon_handle={} controller_handle={} pawn_handle={} warmup={:?} helmet={:?} team={:?}",
                s2sdk::GetClientHealth(slot),
                s2sdk::GetClientArmor(slot),
                s2sdk::GetClientGravity(slot),
                s2sdk::GetClientActiveWeapon(slot),
                player.controller_handle,
                player.pawn_handle,
                game::warmup(),
                player.helmet(),
                s2sdk::GetClientTeam(slot),
            ),
        );
    }
}

fn event_hook_mode(name: &str) -> HookMode {
    if name == "round_prestart" { HookMode::Pre } else { HookMode::Post }
}

fn probe_event_players(name: &str, event: usize, diagnostics: bool) {
    if !diagnostics {
        return;
    }
    if name == "player_spawn" {
        let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
        probe_player(slot);
    } else if name == "round_freeze_end" {
        for slot in 0..s2sdk::GetMaxClients() {
            probe_player(slot);
        }
    }
}

// The native pre-disconnect listener runs before CS2 deletes the carrier's children.
unsafe extern "C" fn on_client_disconnect(slot: i32, _reason: i32) {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let action = {
            let mut guard = RUNTIME.try_lock().expect("FunRounds runtime busy in pre-disconnect callback");
            let Some(runtime) = guard.as_mut() else { return };
            assert!(runtime.on_game_thread(), "FunRounds pre-disconnect is not on the game thread");
            runtime.prepare_carrier_disconnect(slot)
        };
        if let Some(action) = action {
            process_bomb_action(action);
        }
    }));
    if result.is_err() {
        contain_failure("pre-disconnect callback panic contained");
    }
}

// The event and string are borrowed for this callback only. No pointers or player slots are retained.
unsafe extern "C" fn on_event(name: &Str, event: usize, _dont_broadcast: bool) -> ResultType {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let name = name.to_string();
        if name == "round_end" {
            // CS2 has committed the winner, but mode health/armor have not been restored yet.
            apply_pending_bomb_explosion();
        }
        let (
            diagnostics,
            bomb_cleanup,
            chicken_cleanup,
            particle_feedback_cleanup,
            afterburn_cleanup,
            grapple_cleanup,
            football_cleanup,
            prestart_context,
            (guidance_fuses, random_fuses, equipment_cleanup, projectile_cleanup),
            immediate_fuses,
            round_bgm,
            chicken_death_pose,
        ) = if let Ok(mut guard) = RUNTIME.try_lock() {
            if let Some(runtime) = guard.as_mut() {
                if !runtime.on_game_thread() {
                    panic!("FunRounds event is not on the game thread");
                }
                // Capture the still-owned pose before the death handler restores it.
                let chicken_death_pose = (name == "player_death").then(|| runtime.chicken_death_pose(event)).flatten();
                runtime.event(&name, event);
                if let Some((pawn, _)) = chicken_death_pose {
                    runtime.suppress_chicken_ragdoll(pawn);
                }
                if matches!(name.as_str(), "round_prestart" | "round_start" | "round_end") {
                    invalidate_grenade_guidance_spawn_epoch();
                }
                runtime.sync_grenade_guidance_spawn_epoch();
                sync_chicken_follow_blocking(runtime);
                let prestart_context = if name == "round_prestart" {
                    runtime.take_prestart_context()
                } else {
                    None
                };
                let cleanup = if name == "round_prestart" {
                    runtime.take_bomb_actions()
                } else {
                    Vec::new()
                };
                let chicken_cleanup = if name == "round_prestart" {
                    runtime.take_chicken_cleanup()
                } else {
                    Vec::new()
                };
                let mut particle_feedback_cleanup = runtime.take_weapon_charge_feedback_cleanup();
                if name == "round_prestart" {
                    particle_feedback_cleanup.extend(runtime.take_suicide_feedback_cleanup());
                }
                let afterburn_cleanup = if name == "round_prestart" {
                    runtime.take_afterburn_cleanup()
                } else {
                    Vec::new()
                };
                let grapple_cleanup = runtime.take_grapple_cleanup();
                let football_cleanup = prestart_context.and_then(|_| runtime.take_football_cleanup());
                let prestart_cleanup = if prestart_context.is_some() {
                    (
                        runtime.take_grenade_guidance_fuse_restore_actions(),
                        runtime.take_random_fuse_releases(),
                        runtime.take_equipment_cleanup(),
                        runtime.take_projectile_cleanup(),
                    )
                } else {
                    Default::default()
                };
                let immediate_fuses = if name == "grenade_thrown" {
                    runtime.take_immediate_random_grenade_fuses()
                } else {
                    Vec::new()
                };
                (
                    logging::debug_enabled(),
                    cleanup,
                    chicken_cleanup,
                    particle_feedback_cleanup,
                    afterburn_cleanup,
                    grapple_cleanup,
                    football_cleanup,
                    prestart_context,
                    prestart_cleanup,
                    immediate_fuses,
                    runtime.pending_round_bgm.take(),
                    chicken_death_pose,
                )
            } else {
                (
                    false,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    None,
                    None,
                    Default::default(),
                    Vec::new(),
                    None,
                    None,
                )
            }
        } else {
            panic!("FunRounds runtime busy or poisoned in event callback");
        };
        for fuse in immediate_fuses {
            process_random_grenade_fuse(fuse);
        }
        if let Some((pawn, origin)) = chicken_death_pose {
            match suicide::spawn_feedback_at(pawn, origin, effects::chicken_pose::FEATHERS) {
                Ok(handle) => {
                    let tracked = RUNTIME
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .as_mut()
                        .is_some_and(|runtime| callbacks_active() && runtime.track_suicide_feedback(handle, s2sdk::GetGameTime()));
                    if !tracked {
                        suicide::remove_feedback(handle);
                    }
                }
                Err(error) => logging::emit!(Warn, "chicken", "Chicken death feathers failed pawn={pawn}: {error}"),
            }
        }
        if name == "player_death" {
            // Run the claimed self-only penalty before native death dispatch can
            // end the round and cancel ordinary next-frame actions.
            let penalties = {
                let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
                guard.as_mut().map(runtime::Runtime::take_teamkill_actions).unwrap_or_default()
            };
            for action in penalties {
                process_teamkill_action(action);
            }
        }
        // Submit old helpers before the native round reset flushes entity deletions.
        for handle in chicken_cleanup {
            chicken_entities::remove(handle);
        }
        for handle in particle_feedback_cleanup {
            remove_tracked_feedback(handle);
        }
        for handle in afterburn_cleanup {
            // The first formal round can start on this tick, before the frame drain.
            afterburn::remove_flame(handle);
        }
        for action in bomb_cleanup {
            process_bomb_action(action);
        }
        process_grapple_cleanup(grapple_cleanup);
        // Settle old-round fuse leases and removals before prestart checks recovery.
        for action in guidance_fuses {
            process_grenade_guidance_fuse_restore(action);
        }
        for action in random_fuses {
            process_random_fuse_release(action);
        }
        for action in equipment_cleanup {
            process_equipment_action(action);
        }
        for action in projectile_cleanup {
            process_projectile_action(action);
        }
        if name == "round_prestart" {
            process_team_conversion_work();
        }
        if matches!(name.as_str(), "round_start" | "round_end" | "round_prestart") {
            process_boss_battle_work();
        }
        if let Some(action) = football_cleanup {
            process_football_action(action);
        }
        // Install the shared selector observer before prestart picks a mode that may
        // require its capability. The runtime refuses to query until a live pawn exists.
        sync_interaction_hooks();
        if let Some(context) = prestart_context {
            let (chicken_cleanup, grapple_cleanup) = {
                let mut guard = RUNTIME
                    .try_lock()
                    .expect("FunRounds runtime busy or poisoned after round_prestart cleanup");
                if let Some(runtime) = guard.as_mut() {
                    if !runtime.on_game_thread() {
                        panic!("FunRounds round_prestart completion is not on the game thread");
                    }
                    runtime.finish_round_prestart(context);
                    (runtime.take_chicken_cleanup(), runtime.take_grapple_cleanup())
                } else {
                    (Vec::new(), Vec::new())
                }
            };
            // Round selection can disable ordinary chickens after the first cleanup drain.
            // Submit that newly queued work before round_start can confirm the engine reset.
            for handle in chicken_cleanup {
                chicken_entities::remove(handle);
            }
            process_grapple_cleanup(grapple_cleanup);
        }
        if diagnostics {
            logging::event(LogLevel::Debug, "engine", &format!("Received engine event event={name}"));
        }
        if name == "round_start" {
            if let Some(cue) = round_bgm {
                sounds::broadcast_round_start(&cue);
            }
            sync_hostage_rescue_touch();
        }
        probe_event_players(&name, event, diagnostics);
    }));
    if result.is_err() {
        contain_failure("event callback panic contained");
    }
    ResultType::Continue
}

unsafe extern "C" fn on_player_death_pre(_name: &Str, event: usize, _dont_broadcast: bool) -> ResultType {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let victim = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
        let attacker = s2sdk::GetEventPlayerSlot(event, &Str::from_str("attacker"));
        let replay_weapon = damage::internal_damage_death_weapon(victim, attacker).or_else(|| runtime::shooting::death_weapon(victim, attacker));
        let matches_knife_impact = {
            let guard = RUNTIME.try_lock().expect("FunRounds runtime busy or poisoned in death pre hook");
            let Some(runtime) = guard.as_ref() else { return };
            assert!(runtime.on_game_thread(), "FunRounds death pre hook is not on the game thread");
            runtime.active_knife_death(victim, attacker)
        };
        if let Some(weapon) = replay_weapon {
            s2sdk::SetEventString(event, &Str::from_str("weapon"), &Str::from_str(&weapon));
        } else if matches_knife_impact {
            s2sdk::SetEventString(event, &Str::from_str("weapon"), &Str::from_str("knife"));
        }
    }));
    if result.is_err() {
        contain_failure("player_death pre callback panic contained");
    }
    ResultType::Continue
}

register_plugin!(start: start, update: update, end: end);

unsafe extern "C" fn on_damage(
    victim: i32,
    attacker: i32,
    inflictor: i32,
    weapon_kind: i32,
    hit_group: i32,
    traced_head: bool,
    damage: f32,
    damage_type: u32,
    multiplier: &mut f32,
    mark_headshot: &mut bool,
    weapon: i32,
    skip_plugin_rules: bool,
) -> i32 {
    damage_decision(
        damage::Damage {
            victim,
            attacker,
            inflictor,
            weapon_kind,
            hit_group,
            traced_head,
            amount: damage,
            damage_type,
            weapon,
            weapon_class: None,
            skip_plugin_rules,
        },
        multiplier,
        mark_headshot,
    )
}

fn observer_team(team: i32) -> bool {
    team == 1
}

fn observer_slot(slot: i32) -> bool {
    let imports_available = unsafe {
        std::ptr::addr_of!(s2sdk::__s2sdk_GetMaxClients).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_IsClientInGame).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientTeam).read().is_some()
    };
    imports_available && slot >= 0 && slot < s2sdk::GetMaxClients() && s2sdk::IsClientInGame(slot) && observer_team(s2sdk::GetClientTeam(slot) as i32)
}

fn observer_attacker_matches(attacker: i32, team: i32, controller: i32, pawn: Option<i32>) -> bool {
    observer_team(team) && (attacker == controller || pawn == Some(attacker))
}

fn observer_attacker_handle(attacker: i32) -> bool {
    if attacker == -1 || !s2sdk::IsValidEntHandle(attacker) {
        return false;
    }
    for slot in 0..s2sdk::GetMaxClients() {
        if !s2sdk::IsClientInGame(slot) {
            continue;
        }
        let team = s2sdk::GetClientTeam(slot) as i32;
        if !observer_team(team) {
            continue;
        }
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) {
            continue;
        }
        if observer_attacker_matches(attacker, team, controller, None) {
            return true;
        }
        let pawn = game::LivePlayer::resolve_present(slot)
            .filter(|player| player.controller_handle == controller && player.pawn_controller() == Some(controller))
            .map(|player| player.pawn_handle);
        if observer_attacker_matches(attacker, team, controller, pawn) {
            return true;
        }
    }
    false
}

fn observer_damage_should_block(internal_attacker_is_observer: Option<bool>, native_observer_attacker: impl FnOnce() -> bool) -> bool {
    internal_attacker_is_observer.unwrap_or_else(native_observer_attacker)
}

fn chicken_blast_action(owned_chicken_blast: bool, protected: bool, headshots: funrounds_core::Headshots) -> Option<(i32, bool)> {
    owned_chicken_blast.then(|| {
        // Chicken explosions have no hit trace or weapon hitgroup. In a
        // headshots-only round classify their accepted blast damage as a
        // headshot regardless of whether that individual blast is lethal.
        // Protection remains an independent block above this classification.
        let mark_headshot = !protected && headshots == funrounds_core::Headshots::Only;
        (i32::from(protected), mark_headshot)
    })
}

fn damage_decision(mut context: damage::Damage, multiplier: &mut f32, mark_headshot: &mut bool) -> i32 {
    *multiplier = 1.0;
    *mark_headshot = false;
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return 0;
        }
        let internal_observer = damage::internal_damage_attacker_slot(&context).map(observer_slot);
        if observer_damage_should_block(internal_observer, || observer_attacker_handle(context.attacker)) {
            return 1;
        }
        if let Some(action) = damage::apply_internal_damage(&context, mark_headshot, || {
            let mut guard = RUNTIME.try_lock().expect("FunRounds damage runtime busy or poisoned");
            guard.as_mut().is_some_and(|runtime| {
                assert!(runtime.on_game_thread(), "FunRounds damage callback is not on game thread");
                let players = game::DamagePlayers::resolve(context.victim, context.attacker);
                runtime.blocks_boss_friendly_damage(&players)
                    || runtime.combat_protected(&players)
                    || players.victim.zip(players.attacker).is_some_and(|(victim, attacker)| {
                        damage::parry_return_frame(victim.slot, attacker.slot) && runtime.absorbs_parry_return(&players, context.amount)
                    })
            })
        }) {
            return action;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds damage runtime busy or poisoned");
        let Some(runtime) = guard.as_mut() else { return 0 };
        assert!(runtime.on_game_thread(), "FunRounds damage callback is not on game thread");
        runtime.mark_grenade_guidance_detonated(context.inflictor, context.damage_type, context.skip_plugin_rules);
        context.weapon_class = damage::capture_weapon_class(context.weapon, context.inflictor, context.weapon_kind);
        runtime::shooting::attribute_damage(&mut context);
        if runtime.blocks_native_bomb_damage(context.inflictor) || runtime.blocks_chrono_damage(&context) {
            return 1;
        }
        if !s2sdk::IsValidEntHandle(context.victim) || !context.amount.is_finite() || context.amount < 0.0 {
            return 1;
        }
        let players = game::DamagePlayers::resolve(context.victim, context.attacker);
        if runtime.blocks_boss_friendly_damage(&players) {
            return 1;
        }
        let native_he = runtime.classifies_native_he() && context.is_native_he();
        if native_he {
            runtime.observe_he_blast(&context, players.victim);
        }
        runtime.observe_chicken_blast_player_damage(&context, &players);
        let Some((projectile_scale, projectile_head)) = runtime.projectile_damage(&mut context) else {
            return 1;
        };
        // A physical player hit is not a miss even when a later configured rule
        // blocks it, defers it, or changes its amount to zero.
        runtime.record_native_player_hit(&context, &players);
        if runtime.convert_friendly_shot(&context, &players) {
            return 1;
        }
        if runtime.chicken_blast_damage(&context)
            && let Some((action, is_headshot)) = chicken_blast_action(true, runtime.combat_protected(&players), runtime.headshots())
        {
            if action == 0
                && let Some(victim) = players.victim
            {
                runtime.observe_chicken_blast_frame(&context, victim);
            }
            *mark_headshot = is_headshot;
            return action;
        }
        let headshots = runtime.headshots();
        if headshots == funrounds_core::Headshots::Normal && !runtime.classic_round() {
            if !runtime.combat_protected(&players) && runtime.blocks_knife_parried_bullet(&context, &players, context.amount) {
                return 1;
            }
            let receipt = runtime.recipe_hurt_receipt(&context, &players);
            runtime.observe_recipe_hurt(receipt);
            *mark_headshot = projectile_head;
            return 0;
        }
        if runtime.suppress_hit_native_self_damage(&context, &players) {
            return 1;
        }
        if runtime.combat_protected(&players) {
            return 1;
        }
        let (action, scale, headshot) = context.headshot_policy(headshots, players.attacker.is_some(), runtime.classic_round());
        if action != 0 {
            return action;
        }
        let Some(common) = runtime.classic_damage_scale(&context, &players, native_he) else {
            return 1;
        };
        let combined_scale = common * scale * projectile_scale;
        if combined_scale == 0.0 || context.amount == 0.0 {
            return 1;
        }
        if runtime.blocks_knife_parried_bullet(&context, &players, context.amount * combined_scale)
            || (runtime.classic_round() && runtime.helmet_blocks_headshot(&context, &players))
        {
            return 1;
        }
        let afterburn_damage = runtime.afterburn_flame_damage(&context, &players);
        let mut effective_damage = afterburn_damage.unwrap_or(context.amount) * combined_scale;
        let mut damage_scale = if afterburn_damage.is_some() {
            effective_damage / context.amount
        } else {
            combined_scale
        };
        let mut random_heal = 0;
        if let Some(result) = runtime.random_damage_roll(&context, &players, effective_damage) {
            effective_damage = result.amount;
            random_heal = result.attacker_heal;
            damage_scale = effective_damage / context.amount;
        }
        if !effective_damage.is_finite() || effective_damage <= 0.0 {
            if effective_damage.is_finite() && effective_damage < 0.0 {
                runtime.heal_negative_damage(&context, &players, effective_damage);
            }
            return 1;
        }
        if !damage_scale.is_finite() {
            return 1;
        }
        let recipe_receipt = runtime.recipe_hurt_receipt(&context, &players);
        if let Some(mut delayed_hit) =
            runtime.prepare_delayed_damage_with_heal(&context, &players, effective_damage, headshot || projectile_head, random_heal)
        {
            // Record the genuine source tick before the delayed hit is deferred. The
            // internal skip-rules replay cannot recreate this ground-burn contact.
            runtime.queue_afterburn_ground_tick(&context, &players);
            delayed_hit.recipe_receipt = recipe_receipt;
            runtime.defer_damage(delayed_hit);
            return 1;
        }
        if runtime.combat_damage(&context, &players, damage_scale, true, native_he) {
            return 1;
        }
        if let Some(victim) = players.victim
            && let Err(error) = runtime.interrupt_movement_for_impulse(victim)
        {
            runtime.handle_fault(error.context("accepted damage interrupted temporary movement"));
        }
        if let Err(error) = runtime.queue_random_heal(&players, random_heal) {
            runtime.handle_fault(error);
            return 1;
        }
        runtime.queue_afterburn_ground_tick(&context, &players);
        runtime.observe_recipe_hurt(recipe_receipt);
        *multiplier = runtime
            .target_knife_strike_scale(&context, &players, damage_scale)
            .unwrap_or(damage_scale);
        *mark_headshot = headshot || projectile_head;
        action
    }))
    .unwrap_or_else(|_| {
        contain_failure("damage callback panic contained");
        1
    })
}

#[cfg(test)]
mod damage_decision_tests {
    use super::*;

    #[test]
    fn observer_damage_filter_matches_only_player_attributed_observer_sources() {
        // Native damage may attribute the observer through its controller or its
        // validated current pawn. Dead T/CT projectile owners and map sources stay legal.
        assert!(observer_attacker_matches(-880_574_160, 1, -901, Some(-880_574_160)));
        assert!(observer_attacker_matches(-901, 1, -901, None));
        assert!(!observer_attacker_matches(-880_574_160, 2, -901, Some(-880_574_160)));
        assert!(!observer_attacker_matches(-880_574_160, 3, -901, Some(-880_574_160)));
        assert!(!observer_attacker_matches(-1, 1, -901, None));
        assert!(!observer_attacker_matches(2048, 1, -901, None));
        assert!(observer_team(1));
        assert!(!observer_team(2));
        assert!(!observer_team(3));
    }

    #[test]
    fn observer_damage_uses_internal_attacker_slot_or_native_handle_path() {
        assert!(observer_damage_should_block(Some(true), || false));
        assert!(!observer_damage_should_block(Some(false), || true));
        assert!(observer_damage_should_block(None, || true));
        assert!(!observer_damage_should_block(None, || false));
    }

    #[test]
    fn owned_chicken_explosion_preserves_protection_and_marks_headshots_only_damage() {
        // This is the decision branch used by damage_decision after observer
        // filtering, and before self-damage and damage-scaling rules.
        use funrounds_core::Headshots;
        assert_eq!(chicken_blast_action(false, false, Headshots::Only), None);
        assert_eq!(chicken_blast_action(true, true, Headshots::Only), Some((1, false)));
        assert_eq!(chicken_blast_action(true, false, Headshots::Only), Some((0, true)));
        assert_eq!(chicken_blast_action(true, false, Headshots::Normal), Some((0, false)));
    }
}

unsafe extern "C" fn on_chat(slot: i32, context: ConCommandContext, args: &Arr<Str>) -> ResultType {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() || slot < 0 {
            return ResultType::Continue;
        }
        if !s2sdk::IsClientInGame(slot) {
            // ClientCommand Pre still carries the real slot before SDK alias conversion.
            // Console context also describes client binds; only slot -1 is the server.
            let chat = context == ConCommandContext::Chat
                || args
                    .iter()
                    .next()
                    .is_some_and(|arg| arg.as_str().eq_ignore_ascii_case("say") || arg.as_str().eq_ignore_ascii_case("say_team"));
            if chat && !compat::server_fixes::external_owns(compat::server_fixes::CHAT) {
                logging::warning(
                    "commands",
                    i64::from(slot),
                    "pre_ingame_chat",
                    &format!("Blocked pre-ingame chat slot={slot}"),
                );
                return ResultType::Stop;
            }
            return ResultType::Continue;
        }
        let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
        let Some(command) = commands::parse_chat(&args, context == ConCommandContext::Chat) else {
            return ResultType::Continue;
        };
        let mut guard = RUNTIME.try_lock().expect("FunRounds chat runtime busy or poisoned");
        let Some(runtime) = guard.as_mut() else { return ResultType::Continue };
        assert!(runtime.on_game_thread(), "FunRounds chat is not on the game thread");
        if !runtime.chat_commands_enabled() {
            return ResultType::Continue;
        }
        let run = command.dispatch(|command| command.authorize(slot), |command| runtime.command(command, slot));
        let message = command_message(runtime, slot, None, run);
        drop(guard);
        i18n::send_chat(slot, &message);
        ResultType::Handled
    }))
    .unwrap_or_else(|_| {
        contain_failure("chat callback panic contained");
        ResultType::Handled
    })
}

fn register_commands() -> Result<(), Box<dyn Error>> {
    for (index, name) in commands::NAMES.iter().enumerate() {
        if !s2sdk::AddConsoleCommand(
            &Str::from_str(name),
            &Str::from_str("FunRounds"),
            if commands::client_executable(name) {
                ConVarFlag::ClientCanExecute
            } else {
                ConVarFlag::None
            },
            on_command,
            HookMode::Pre,
        ) {
            return Err(format!("FunRounds: cannot register {name}").into());
        }
        COMMANDS.fetch_or(1 << index, Ordering::Release);
    }
    Ok(())
}

fn reply_to_command(slot: i32, context: ConCommandContext, wire_reply: bool, line_reply: bool, message: &str) {
    if wire_reply || (slot >= 0 && context == ConCommandContext::Chat) {
        i18n::send_chat(slot, message);
        return;
    }
    let message = i18n::plain_text(message);
    let reply = |part| s2sdk::ReplyToCommand(context, slot, &Str::from_str(part));
    if line_reply {
        commands::line_reply_parts(&message).for_each(reply);
    } else {
        i18n::console_parts(&message).for_each(reply);
    }
}

fn audit_actor(runtime: &runtime::Runtime, slot: i32) -> String {
    if slot == -1 {
        "actor=server_console".to_owned()
    } else if let Some(account) = preferences::authenticated_id(slot) {
        format!("actor=steamid64:{account} slot={slot}")
    } else if let Some(connection) = runtime.command_connection_id(slot) {
        format!("actor=connection slot={slot} connection_id={connection}")
    } else {
        format!("actor=connection slot={slot}")
    }
}

fn command_message(runtime: &mut runtime::Runtime, slot: i32, audit_actor: Option<String>, run: commands::CommandRun) -> String {
    if let Some(record) = run.record {
        if record.admin {
            let actor = audit_actor.expect("management invocation captured its actor");
            let mut message = format!("{actor} command={:?} result={}", record.command, record.outcome);
            if let Some(reason) = record.reason {
                message.push_str(&format!(" reason={reason}"));
            }
            if let Some(id) = record.mode_id {
                message.push_str(&format!(" mode_id={id:?}"));
            }
            logging::audit(&message);
        } else {
            let reason = record.reason.expect("personal command logs are failures");
            runtime.record_fault(fault::Fault::operation_for_slot(
                record.command,
                slot,
                format!("Personal command failed result={} reason={reason}", record.outcome),
            ));
        }
    }

    run.reply.unwrap_or_else(|failure| {
        let error = match failure {
            commands::CommandFailure::Invalid(key) | commands::CommandFailure::Denied(key) => runtime.text(slot, key, &[]),
            commands::CommandFailure::Failed(error) => error,
        };
        let error = i18n::plain_text(&error);
        runtime.text(slot, "feedback.error", &[("error", &error)])
    })
}

unsafe extern "C" fn on_command(slot: i32, context: ConCommandContext, args: &Arr<Str>) -> ResultType {
    let invoke = || -> Result<(), Box<dyn Error>> {
        if !callbacks_active() {
            return Ok(());
        }
        let mut guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
        let runtime = guard.as_mut().ok_or("FunRounds: runtime unavailable")?;
        if !runtime.on_game_thread() {
            return Err("FunRounds: command is not on the game thread".into());
        }
        let invocation = commands::Invocation::console(args.iter().map(Str::as_str));
        // A client bind has Console context; wire decisions and errors must still be visible in game.
        let wire_reply = slot >= 0 && invocation.name == "fr_wire";
        let actor = invocation.is_management().then(|| audit_actor(runtime, slot));
        let run = invocation.dispatch(|command| command.authorize(slot), |command| runtime.command(command, slot));
        let (sync_touch, line_reply) = (run.sync_touch, run.line_reply);
        let message = command_message(runtime, slot, actor, run);
        if sync_touch {
            sync_chicken_follow_blocking(runtime);
            legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
        }
        drop(guard);
        if sync_touch {
            sync_hostage_rescue_touch();
        }
        reply_to_command(slot, context, wire_reply, line_reply, &message);
        Ok(())
    };
    let result = catch_unwind(AssertUnwindSafe(invoke));
    if !matches!(result, Ok(Ok(()))) {
        contain_failure("command callback failed");
    }
    ResultType::Handled
}

#[cfg(test)]
mod tests {
    use super::*;

    static CHAT_TEST_IN_GAME: AtomicBool = AtomicBool::new(false);
    static CHAT_TEST_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

    #[test]
    fn boundary_invalidation_republishes_a_new_active_epoch_before_the_first_update() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        struct Restore {
            active: bool,
            epoch: u64,
            queued: Vec<runtime::proximity::SpawnObservation>,
        }
        impl Drop for Restore {
            fn drop(&mut self) {
                GRENADE_GUIDANCE_SPAWN_ACTIVE.store(self.active, Ordering::Release);
                GRENADE_GUIDANCE_SPAWN_EPOCH.store(self.epoch, Ordering::Release);
                *GRENADE_GUIDANCE_SPAWN_QUEUE.lock().unwrap() = std::mem::take(&mut self.queued);
            }
        }
        let restore = Restore {
            active: GRENADE_GUIDANCE_SPAWN_ACTIVE.load(Ordering::Acquire),
            epoch: GRENADE_GUIDANCE_SPAWN_EPOCH.load(Ordering::Acquire),
            queued: take_grenade_guidance_spawn_queue(),
        };

        GRENADE_GUIDANCE_SPAWN_ACTIVE.store(true, Ordering::Release);
        invalidate_grenade_guidance_spawn_epoch();
        assert!(!GRENADE_GUIDANCE_SPAWN_ACTIVE.load(Ordering::Acquire));
        publish_grenade_guidance_spawn_active(true);
        let spawn = runtime::proximity::SpawnObservation {
            handle: -800,
            tick: 24,
            epoch: GRENADE_GUIDANCE_SPAWN_EPOCH.load(Ordering::Acquire),
            game_time: 4.25,
        };
        publish_grenade_guidance_spawn_active(true); // grenade_thrown arrives before Update
        assert!(GRENADE_GUIDANCE_SPAWN_ACTIVE.load(Ordering::Acquire));
        assert_eq!(spawn.epoch, GRENADE_GUIDANCE_SPAWN_EPOCH.load(Ordering::Acquire));
        drop(restore);
    }

    unsafe extern "C" fn chat_test_in_game(_: i32) -> bool {
        CHAT_TEST_IN_GAME.load(Ordering::Relaxed)
    }

    unsafe extern "C" fn chat_test_print(message: &Str) {
        CHAT_TEST_LOG.lock().unwrap().push(message.to_string());
    }

    #[test]
    fn chat_admission_blocks_unready_client_say_and_aliases_without_gating_other_commands_or_console() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_string_vectors();
        struct Restore {
            active: bool,
            pending: bool,
            in_game: Option<s2sdk::_IsClientInGame>,
            print: Option<s2sdk::_PrintToServer>,
        }
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.store(self.active, Ordering::Release);
                PANIC_PENDING.store(self.pending, Ordering::Release);
                unsafe {
                    s2sdk::__s2sdk_IsClientInGame = self.in_game;
                    s2sdk::__s2sdk_PrintToServer = self.print;
                }
            }
        }
        let _restore = Restore {
            active: ACTIVE.swap(true, Ordering::AcqRel),
            pending: PANIC_PENDING.swap(false, Ordering::AcqRel),
            in_game: unsafe { s2sdk::__s2sdk_IsClientInGame },
            print: unsafe { s2sdk::__s2sdk_PrintToServer },
        };
        unsafe {
            s2sdk::__s2sdk_IsClientInGame = Some(chat_test_in_game);
            s2sdk::__s2sdk_PrintToServer = Some(chat_test_print);
        }
        CHAT_TEST_IN_GAME.store(false, Ordering::Relaxed);
        CHAT_TEST_LOG.lock().unwrap().clear();
        let call = |slot, context, words: &[&str]| {
            let args = Arr::from(words.iter().map(|s| Str::from_str(s)).collect::<Vec<_>>());
            unsafe { on_chat(slot, context, &args) }
        };
        // No Runtime, mode, pawn, life or team is needed to enforce admission.
        let guard = RUNTIME.lock().unwrap();
        for slot in [0, 4] {
            for command in ["say", "say_team", "SAY", "SaY_TeAm"] {
                for text in ["admission-marker", "!info", "/frinfo", ""] {
                    assert_eq!(call(slot, ConCommandContext::Console, &[command, text]), ResultType::Stop);
                }
            }
            assert_eq!(call(slot, ConCommandContext::Chat, &["info"]), ResultType::Stop);
            for command in ["joingame", "jointeam", "cl_fullupdate", "status", "say_something_else"] {
                assert_eq!(call(slot, ConCommandContext::Console, &[command]), ResultType::Continue);
            }
            assert_eq!(call(slot, ConCommandContext::Console, &[]), ResultType::Continue);
        }
        assert_eq!(call(-1, ConCommandContext::Console, &["say", "admin-marker"]), ResultType::Continue);
        drop(guard);
        // FULL includes dead players and observers: admission never consults alive/team.
        CHAT_TEST_IN_GAME.store(true, Ordering::Relaxed);
        for command in ["say", "say_team", "SAY", "SaY_TeAm"] {
            assert_eq!(call(0, ConCommandContext::Console, &[command, "normal-marker"]), ResultType::Continue);
            assert_eq!(call(0, ConCommandContext::Console, &[command, "!info"]), ResultType::Continue);
        }
        assert_eq!(call(0, ConCommandContext::Chat, &["info"]), ResultType::Continue);
        ACTIVE.store(false, Ordering::Release);
        CHAT_TEST_IN_GAME.store(false, Ordering::Relaxed);
        assert_eq!(call(0, ConCommandContext::Console, &["say", "unload-marker"]), ResultType::Continue);
        assert!(
            CHAT_TEST_LOG.lock().unwrap().is_empty(),
            "the chat callback must not print autonomous logs"
        );
        logging::poll();
        let log = CHAT_TEST_LOG.lock().unwrap();
        assert_eq!(log.len(), 34);
        assert!(
            log.iter()
                .all(|line| line.contains("Blocked pre-ingame chat slot=") && !line.contains("marker"))
        );
        assert!(!PANIC_PENDING.load(Ordering::Acquire));
    }

    #[test]
    fn command_chat_replies_split_long_utf8_while_console_keeps_lines() {
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        unsafe extern "C" fn chat(_: i32, message: &Str) {
            CHAT_TEST_LOG.lock().unwrap().push(message.to_string());
        }
        unsafe extern "C" fn console(context: ConCommandContext, _: i32, message: &Str) {
            if context == ConCommandContext::Console {
                CHAT_TEST_LOG.lock().unwrap().push(message.to_string());
            }
        }
        let previous = unsafe {
            let saved = (s2sdk::__s2sdk_PrintToChat, s2sdk::__s2sdk_ReplyToCommand);
            s2sdk::__s2sdk_PrintToChat = Some(chat);
            s2sdk::__s2sdk_ReplyToCommand = Some(console);
            saved
        };
        CHAT_TEST_LOG.lock().unwrap().clear();
        let long_line = "玩法".repeat(140);
        let message = format!("{long_line}\n末行");
        reply_to_command(1, ConCommandContext::Chat, false, false, &message);
        let chat_parts = std::mem::take(&mut *CHAT_TEST_LOG.lock().unwrap());
        reply_to_command(-1, ConCommandContext::Console, false, true, &message);
        let console_parts = std::mem::take(&mut *CHAT_TEST_LOG.lock().unwrap());
        unsafe {
            s2sdk::__s2sdk_PrintToChat = previous.0;
            s2sdk::__s2sdk_ReplyToCommand = previous.1;
        }
        assert!(chat_parts.iter().all(|part| part.len() <= 190));
        assert_eq!(chat_parts.concat(), format!("{long_line}末行"));
        assert_eq!(console_parts, [long_line, "末行".into()]);
    }

    static FOLLOW_BLOCK_SET_RESULT: AtomicBool = AtomicBool::new(true);
    static FOLLOW_BLOCK_LAST_VALUE: AtomicBool = AtomicBool::new(true);
    static MANIFEST_PRECACHED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static MANIFEST_REGISTERED: Mutex<Vec<s2sdk::OnBuildGameSessionManifestCallback>> = Mutex::new(Vec::new());
    static MANIFEST_UNREGISTERED: Mutex<Vec<s2sdk::OnBuildGameSessionManifestCallback>> = Mutex::new(Vec::new());

    unsafe extern "C" fn manifest_precache(resource: &Str) {
        MANIFEST_PRECACHED.lock().unwrap().push(resource.as_str().to_owned());
    }

    unsafe extern "C" fn manifest_register(callback: s2sdk::OnBuildGameSessionManifestCallback) {
        MANIFEST_REGISTERED.lock().unwrap().push(callback);
    }

    unsafe extern "C" fn manifest_unregister(callback: s2sdk::OnBuildGameSessionManifestCallback) {
        MANIFEST_UNREGISTERED.lock().unwrap().push(callback);
    }

    unsafe extern "C" fn manifest_print(_: &Str) {}

    struct ManifestCallbackTestState {
        precache: Option<s2sdk::_Precache>,
        register: Option<s2sdk::_OnBuildGameSessionManifest_Register>,
        unregister: Option<s2sdk::_OnBuildGameSessionManifest_Unregister>,
        print: Option<s2sdk::_PrintToServer>,
        registered: bool,
    }

    impl ManifestCallbackTestState {
        fn install() -> Self {
            let state = unsafe {
                Self {
                    precache: s2sdk::__s2sdk_Precache,
                    register: s2sdk::__s2sdk_OnBuildGameSessionManifest_Register,
                    unregister: s2sdk::__s2sdk_OnBuildGameSessionManifest_Unregister,
                    print: s2sdk::__s2sdk_PrintToServer,
                    registered: RESOURCE_MANIFEST_CALLBACK_REGISTERED.swap(false, Ordering::AcqRel),
                }
            };
            MANIFEST_PRECACHED.lock().unwrap().clear();
            MANIFEST_REGISTERED.lock().unwrap().clear();
            MANIFEST_UNREGISTERED.lock().unwrap().clear();
            unsafe {
                s2sdk::__s2sdk_Precache = Some(manifest_precache);
                s2sdk::__s2sdk_OnBuildGameSessionManifest_Register = Some(manifest_register);
                s2sdk::__s2sdk_OnBuildGameSessionManifest_Unregister = Some(manifest_unregister);
                s2sdk::__s2sdk_PrintToServer = Some(manifest_print);
            }
            state
        }
    }

    impl Drop for ManifestCallbackTestState {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_Precache = self.precache;
                s2sdk::__s2sdk_OnBuildGameSessionManifest_Register = self.register;
                s2sdk::__s2sdk_OnBuildGameSessionManifest_Unregister = self.unregister;
                s2sdk::__s2sdk_PrintToServer = self.print;
            }
            RESOURCE_MANIFEST_CALLBACK_REGISTERED.store(self.registered, Ordering::Release);
            MANIFEST_PRECACHED.lock().unwrap().clear();
            MANIFEST_REGISTERED.lock().unwrap().clear();
            MANIFEST_UNREGISTERED.lock().unwrap().clear();
        }
    }

    unsafe extern "C" fn follow_block_set(active: bool) -> bool {
        FOLLOW_BLOCK_LAST_VALUE.store(active, Ordering::Relaxed);
        FOLLOW_BLOCK_SET_RESULT.load(Ordering::Relaxed)
    }

    struct FollowBlockTestState {
        set: Option<imomoe_native_base::_SetChickenFollowBlocking>,
        active: bool,
        pending: bool,
        reported: bool,
        set_result: bool,
        last_value: bool,
    }

    impl FollowBlockTestState {
        fn capture() -> Self {
            Self {
                set: unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking).read() },
                active: CHICKEN_FOLLOW_BLOCK_ACTIVE.swap(true, Ordering::AcqRel),
                pending: CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.swap(false, Ordering::AcqRel),
                reported: CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.swap(false, Ordering::AcqRel),
                set_result: FOLLOW_BLOCK_SET_RESULT.swap(false, Ordering::Relaxed),
                last_value: FOLLOW_BLOCK_LAST_VALUE.swap(true, Ordering::Relaxed),
            }
        }
    }

    impl Drop for FollowBlockTestState {
        fn drop(&mut self) {
            unsafe {
                imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking = self.set;
            }
            CHICKEN_FOLLOW_BLOCK_ACTIVE.store(self.active, Ordering::Release);
            CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.store(self.pending, Ordering::Release);
            CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.store(self.reported, Ordering::Release);
            FOLLOW_BLOCK_SET_RESULT.store(self.set_result, Ordering::Relaxed);
            FOLLOW_BLOCK_LAST_VALUE.store(self.last_value, Ordering::Relaxed);
        }
    }

    #[test]
    fn startup_requires_baseline_native_base_imports_but_not_optional_hooks() {
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        let missing = missing_native_abi().unwrap();
        for method in [
            "imomoe_native_base_HasPlayerTakeDamagePre",
            "HookPlayerTakeDamagePre",
            "UnhookPlayerTakeDamagePre",
            "GetCurrentDamageFrameToken",
            "TakeEntityDamageWithWeapon",
            "IsEntityTouchPreHookAvailable",
            "HookEntityTouchPre",
            "UnhookEntityTouchPre",
            "SetEntityDefaultCollisionGroup",
            "s2sdk_GetWeaponItemDefinition",
            "s2sdk_OnClientDisconnect_Register",
            "s2sdk_OnClientDisconnect_Unregister",
        ] {
            assert!(missing.contains(method), "missing native import list omitted {method}");
        }
        assert!(!missing.contains("HasChickenFollowBlockSupport"));
        assert!(!missing.contains("SetChickenFollowBlocking"));
        assert!(!missing.contains("HasAttackInputFilterSupport"));
        assert!(!missing.contains("SetAttackInputFilterCallback"));
    }

    #[test]
    fn gameplay_resources_are_registered_on_start_and_each_manifest_then_listener_is_unregistered() {
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _state = ManifestCallbackTestState::install();

        register_resource_manifest_callback().unwrap();
        unsafe { on_build_game_session_manifest() };
        let resources = [
            suicide::EXPLOSION_PARTICLE,
            chicken_entities::EXPLOSION_PARTICLE,
            runtime::launcher::ICE_SHELL,
            runtime::native_weapon_shot::IMPACT,
            effects::chicken_pose::MODEL,
            effects::chicken_pose::FEATHERS,
            runtime::potato_mine::MODEL,
            chicken_entities::C4_MODEL,
            runtime::football::BALL_MODEL,
            runtime::weapon_charge::CHARGE_PARTICLE,
            runtime::weapon_charge::FIRE_PARTICLE,
        ];
        assert_eq!(MANIFEST_PRECACHED.lock().unwrap().as_slice(), [resources, resources].concat());
        assert_eq!(MANIFEST_REGISTERED.lock().unwrap().len(), 1);
        assert_eq!(MANIFEST_UNREGISTERED.lock().unwrap().len(), 0);

        unregister_resource_manifest_callback().unwrap();
        assert_eq!(MANIFEST_UNREGISTERED.lock().unwrap().len(), 1);
        assert!(std::ptr::fn_addr_eq(
            MANIFEST_REGISTERED.lock().unwrap()[0],
            MANIFEST_UNREGISTERED.lock().unwrap()[0]
        ));
        assert!(!RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire));

        unsafe { on_build_game_session_manifest() };
        assert_eq!(MANIFEST_PRECACHED.lock().unwrap().len(), 2 * resources.len());
    }

    #[test]
    fn missing_suicide_resource_import_excludes_only_the_dependent_capability() {
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        for missing in 0..3 {
            let _state = ManifestCallbackTestState::install();
            unsafe {
                match missing {
                    0 => s2sdk::__s2sdk_Precache = None,
                    1 => s2sdk::__s2sdk_OnBuildGameSessionManifest_Register = None,
                    _ => s2sdk::__s2sdk_OnBuildGameSessionManifest_Unregister = None,
                }
            }
            assert!(!suicide::resource_probe().available());
            register_resource_manifest_callback().unwrap();
            assert!(!RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire));
            assert!(MANIFEST_REGISTERED.lock().unwrap().is_empty());
            assert!(MANIFEST_PRECACHED.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn chicken_follow_detach_failure_remains_a_cleanup_blocker_until_retry_confirms() {
        let _imports = NATIVE_IMPORT_TEST.lock().unwrap();
        let _state = FollowBlockTestState::capture();
        unsafe {
            imomoe_native_base::__imomoe_native_base_SetChickenFollowBlocking = Some(follow_block_set);
        }

        let detached_first_try = disable_chicken_follow_block(false);
        let false_was_requested = !FOLLOW_BLOCK_LAST_VALUE.load(Ordering::Relaxed);
        let active_after_failed_detach = CHICKEN_FOLLOW_BLOCK_ACTIVE.load(Ordering::Acquire);
        let pending_after_failed_detach = CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire);

        FOLLOW_BLOCK_SET_RESULT.store(true, Ordering::Relaxed);
        let detached_after_retry = disable_chicken_follow_block(true);
        let active_after_retry = CHICKEN_FOLLOW_BLOCK_ACTIVE.load(Ordering::Acquire);
        let pending_after_retry = CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(Ordering::Acquire);
        drop(_state);

        assert!(!detached_first_try);
        assert!(false_was_requested);
        assert!(active_after_failed_detach);
        assert!(pending_after_failed_detach);
        assert!(detached_after_retry);
        assert!(!active_after_retry);
        assert!(!pending_after_retry);
    }

    #[test]
    fn weapon_reload_failure_only_disables_its_own_capability_in_any_order() {
        let reversed = EVENTS.iter().rev().copied().collect::<Vec<_>>();
        for names in [EVENTS, reversed.as_slice()] {
            let hooks = AtomicU32::new(0);
            let mut reported = Vec::new();
            register_game_events(
                names,
                &hooks,
                |event, mode| {
                    assert_eq!(mode, if event == "round_prestart" { HookMode::Pre } else { HookMode::Post }, "{event}");
                    if event == "weapon_reload" {
                        EventHookError::InvalidEvent
                    } else {
                        EventHookError::Okay
                    }
                },
                |level, message| reported.push((level, message.to_owned())),
            )
            .unwrap();
            assert_eq!(
                reported,
                [(
                    LogLevel::Error,
                    "weapon_reload unavailable (InvalidEvent); fire-rate modes excluded".to_owned()
                )]
            );
            let probe = |events: &[&str]| subscribed_events(names, hooks.load(Ordering::Acquire), events);
            assert!(!probe(&["weapon_fire", "item_equip", "weapon_reload"]).available());
            assert!(probe(&["grenade_thrown", "weapon_fire", "player_hurt"]).available());
            assert!(probe(&["smokegrenade_detonate", "smokegrenade_expired"]).available());
            assert!(probe(&["bomb_beginplant", "bomb_planted", "bomb_exploded", "round_prestart"]).available());
        }
    }

    #[test]
    fn required_event_failure_leaves_only_successful_hooks_for_rollback() {
        for missing in ["player_death", "bot_takeover"] {
            let names = ["round_prestart", missing, "weapon_fire"];
            let hooks = AtomicU32::new(0);
            let error = register_game_events(
                &names,
                &hooks,
                |event, _| {
                    if event == missing {
                        EventHookError::NotActive
                    } else {
                        EventHookError::Okay
                    }
                },
                |_, _| panic!("required event failure must surface as a startup error"),
            )
            .unwrap_err();
            assert!(error.to_string().contains(missing));
            let mask = hooks.load(Ordering::Acquire);
            assert!(subscribed_events(&names, mask, &["round_prestart"]).available());
            for event in [missing, "weapon_fire"] {
                assert!(!subscribed_events(&names, mask, &[event]).available());
            }
        }
    }

    #[test]
    fn disabled_event_probes_do_not_access_the_sdk_or_event_pointer() {
        probe_event_players("player_spawn", usize::MAX, false);
        probe_event_players("round_freeze_end", usize::MAX, false);
    }

    #[test]
    fn damage_panic_queues_a_global_stop_without_relocking_the_held_runtime() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let runtime = RUNTIME.lock().unwrap();
        assert!(runtime.is_none());
        let was_active = ACTIVE.swap(true, Ordering::AcqRel);
        let was_pending = PANIC_PENDING.swap(false, Ordering::AcqRel);
        let mut multiplier = 9.0;
        let mut headshot = true;
        assert_eq!(
            damage_decision(
                damage::Damage {
                    victim: 1,
                    attacker: 2,
                    inflictor: 2,
                    weapon_kind: 0,
                    hit_group: 0,
                    traced_head: false,
                    amount: 1.0,
                    damage_type: 0,
                    weapon: -1,
                    weapon_class: None,
                    skip_plugin_rules: false,
                },
                &mut multiplier,
                &mut headshot
            ),
            1
        );
        assert_eq!(multiplier, 1.0);
        assert!(!headshot);
        assert!(PANIC_PENDING.load(Ordering::Acquire));
        assert!(ACTIVE.load(Ordering::Acquire));
        assert!(!callbacks_active());
        drop(runtime);
        apply_pending_fault().unwrap();
        assert!(!PANIC_PENDING.load(Ordering::Acquire));
        ACTIVE.store(was_active, Ordering::Release);
        PANIC_PENDING.store(was_pending, Ordering::Release);
    }

    #[test]
    fn skipped_damage_replay_allows_native_damage_without_relocking_runtime() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let runtime = RUNTIME.lock().unwrap();
        assert!(runtime.is_none());
        let was_active = ACTIVE.swap(true, Ordering::AcqRel);
        let was_pending = PANIC_PENDING.swap(false, Ordering::AcqRel);
        let mut multiplier = 9.0;
        let mut headshot = true;
        let result = damage::with_internal_damage_context(
            damage::InternalDamageContext {
                victim: 43,
                attacker: 42,
                inflictor: 77,
                weapon: 98,
                victim_slot: 3,
                attacker_slot: 2,
                headshot: false,
                check_protection: false,
                suppress_lifesteal: true,
                random_heal: None,
                death_weapon: None,
            },
            || {
                damage_decision(
                    damage::Damage {
                        victim: 43,
                        attacker: 42,
                        inflictor: 77,
                        weapon_kind: 0,
                        hit_group: -1,
                        traced_head: false,
                        amount: 17.2,
                        damage_type: 4,
                        weapon: 98,
                        weapon_class: None,
                        skip_plugin_rules: true,
                    },
                    &mut multiplier,
                    &mut headshot,
                )
            },
        );
        assert_eq!(result, 0);
        assert_eq!(multiplier, 1.0);
        assert!(!headshot);
        drop(runtime);
        ACTIVE.store(was_active, Ordering::Release);
        PANIC_PENDING.store(was_pending, Ordering::Release);
    }

    #[test]
    fn boundary_panic_recovers_the_poisoned_mutex_before_the_next_cleanup() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let was_pending = PANIC_PENDING.swap(false, Ordering::AcqRel);
        assert!(
            boundary(|| {
                let runtime = RUNTIME.lock().unwrap();
                assert!(runtime.is_none());
                panic!("fixture failure with runtime held");
            })
            .is_err()
        );
        assert!(RUNTIME.is_poisoned());
        assert!(PANIC_PENDING.load(Ordering::Acquire));
        apply_pending_fault().unwrap();
        assert!(!RUNTIME.is_poisoned());
        assert!(!PANIC_PENDING.load(Ordering::Acquire));
        PANIC_PENDING.store(was_pending, Ordering::Release);
    }

    #[test]
    fn missing_event_diagnostics_identify_the_actual_subscription() {
        let subscribed_events = |hooks, events: &[&str]| super::subscribed_events(EVENTS, hooks, events);
        let hook = EVENTS.iter().position(|name| *name == "bomb_beginplant").unwrap();
        let planted_hook = EVENTS.iter().position(|name| *name == "bomb_planted").unwrap();
        let probe = subscribed_events(1 << hook, &["bomb_beginplant", "bomb_planted"]);
        let mut reasons = Vec::new();
        assert!(!probe.clone().record("bomb_timing", &mut reasons));
        assert_eq!(reasons, ["bomb_timing:[event:bomb_planted]"]);
        let mut ct_reasons = Vec::new();
        let ct_probe = subscribed_events(1 << hook, &["bomb_beginplant", "bomb_planted"]);
        assert!(!ct_probe.record("bomb_tracking", &mut ct_reasons));
        assert_eq!(ct_reasons, ["bomb_tracking:[event:bomb_planted]"]);
        let no_beginplant = subscribed_events(1 << planted_hook, &["bomb_beginplant", "bomb_planted"]);
        let mut no_beginplant_reasons = Vec::new();
        assert!(!no_beginplant.record("bomb_tracking", &mut no_beginplant_reasons));
        assert_eq!(no_beginplant_reasons, ["bomb_tracking:[event:bomb_beginplant]"]);
        let plant_tracking_hooks = (1 << hook) | (1 << planted_hook);
        assert!(subscribed_events(plant_tracking_hooks, &["bomb_beginplant", "bomb_planted"]).available());

        let item_pickup = EVENTS.iter().position(|name| *name == "item_pickup").unwrap();
        let player_blind = EVENTS.iter().position(|name| *name == "player_blind").unwrap();
        let bullet_impact = EVENTS.iter().position(|name| *name == "bullet_impact").unwrap();
        assert!(!subscribed_events(1 << item_pickup, &["player_blind"]).available());
        assert!(!subscribed_events(1 << player_blind, &["bullet_impact"]).available());
        assert!(subscribed_events(1 << player_blind, &["player_blind"]).available());
        assert!(subscribed_events(1 << bullet_impact, &["bullet_impact"]).available());

        let defused_hook = EVENTS.iter().position(|name| *name == "bomb_defused").unwrap();
        let grapple_bomb_use_events: &[&str] = &[
            "bomb_beginplant",
            "bomb_abortplant",
            "bomb_planted",
            "bomb_begindefuse",
            "bomb_abortdefuse",
            "bomb_defused",
        ];
        assert!(subscribed_events(u32::MAX, grapple_bomb_use_events).available());
        assert!(!subscribed_events(!(1 << defused_hook), grapple_bomb_use_events).available());
        let hook = EVENTS.iter().position(|name| *name == "round_prestart").unwrap();
        assert!(subscribed_events(1 << hook, &["round_prestart"]).available());
        assert!(!subscribed_events(!(1 << hook), &["round_prestart"]).record("team_deathmatch", &mut reasons));
        assert_eq!(reasons[1], "team_deathmatch:[event:round_prestart]");
        let takeover_hook = EVENTS.iter().position(|name| *name == "bot_takeover").unwrap();
        let mut takeover_reasons = Vec::new();
        assert!(subscribed_events(1 << takeover_hook, &["bot_takeover"]).record("bot_takeover", &mut takeover_reasons));
        assert!(takeover_reasons.is_empty());
        assert!(!subscribed_events(0, &["bot_takeover"]).record("bot_takeover", &mut takeover_reasons));
        assert_eq!(takeover_reasons, ["bot_takeover:[event:bot_takeover]"]);
    }

    #[test]
    fn shared_touch_ignores_unowned_entities_before_acquiring_runtime() {
        let _serial = CALLBACK_TEST.lock().unwrap();
        let _runtime = RUNTIME.lock().unwrap();
        let was_active = ACTIVE.swap(true, Ordering::AcqRel);
        assert_eq!(unsafe { on_touch(0x12345678, -1) }, 0);
        assert!(ACTIVE.load(Ordering::Acquire));
        ACTIVE.store(was_active, Ordering::Release);
    }
}
