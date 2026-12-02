// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub(crate) mod afterburn;
mod boss;
pub(crate) mod boss_battle;
mod c4_access;
pub(crate) mod carrier_chicken;
pub(crate) mod chickens;
pub(crate) mod chrono;
pub(crate) mod combat;
mod composed;
mod equipment_transactions;
pub(crate) mod football;
pub(crate) mod grapple;
mod grenade_factory;
pub(crate) mod grenade_rain;
pub(crate) mod healthshot;
mod hud;
pub(crate) mod knife_bullet_parry;
mod knife_fan;
mod knife_strike;
pub(crate) mod launcher;
pub(crate) mod leases;
mod leave_chicken;
mod map_geometry;
mod mutators;
pub(crate) mod native_weapon_shot;
mod player_overlay;
pub(crate) mod potato_mine;
pub(crate) mod proximity;
mod public_properties;
pub(crate) mod recipe_hurt;
pub(crate) mod recipes;
mod recoil_impulse;
mod regions;
mod reload_sync;
pub(crate) mod respawn;
mod rewind;
pub(crate) mod shooting;
mod spatial_transfer;
pub(crate) mod suicide;
pub(crate) mod team_conversion;
mod team_flash;
pub(crate) mod teamkill;
pub(crate) mod weapon_charge;
pub(crate) mod wood_build;

const WOOD_BUILD_ASSETS_PENDING: &str = "wood_build:[waiting for mounted wood_build assets (local or Workshop VPK)]";
pub(crate) use combat::RandomHealReceipt;
pub(crate) use composed::execute as execute_composed;

use crate::{
    capability::Probe,
    commands::Command,
    effects::{Effect, equipment, weapon_rules::fire_rate},
    fault::{Fault, Faults, Mechanism, Recovery, Scope},
    game::{self, LivePlayer},
    logging,
    parameters::{self, Parameters},
    s2sdk,
};
use funrounds_core::{
    Ammo, Config, Headshots, LogLevel, MoneyIncome, Phase, PlayerIdentity, PlayerTask, PlayerTracker, RoundController, RoundGeneration, RoundKey,
    RoundRespawn, SelfDamage, TeamDeathmatch,
};
use plugify::Str;
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::thread::{ThreadId, current};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    Loadout,
    Grenade(u64),
    AmmoObservation(i32),
}

pub struct EventCapabilities {
    pub grenade_thrown: bool,
    pub smoke_events: bool,
    pub spawn_listener_available: bool,
    pub weapon_fire: bool,
    pub item_equip: bool,
    pub weapon_reload: bool,
    pub bullet_impact: bool,
    pub player_hurt: bool,
    pub player_blind: bool,
    pub damage: bool,
    pub chicken_damage: bool,
    pub chicken_follow_block_support: bool,
    pub combat_events: bool,
    pub temporary_team_events: bool,
    pub bot_takeover: crate::capability::Probe,
    pub round_prestart: bool,
    pub bombs: crate::capability::Probe,
    pub grapple_bomb_use: bool,
    pub bomb_plant_tracking: crate::capability::Probe,
    pub moving_blast: crate::capability::Probe,
    pub healthshot: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GrenadeThrownRoute {
    track_dodgeball_decoy: bool,
    replenish: bool,
}

#[derive(Clone, Copy)]
struct PendingTakeover {
    slot: i32,
    controller_handle: i32,
    expected: PlayerIdentity,
    round: RoundGeneration,
    event_tick: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FiredWeapon {
    handle: i32,
    classname: String,
    item_definition: u16,
}

fn tracked_upgrade_weapon(effect: &Effect, player: LivePlayer) -> Option<KillWeaponTarget> {
    let inventory = s2sdk::GetClientWeapons(player.slot);
    let (handle, classname, item_definition) = effect.upgraded_weapon().filter(|(handle, classname, expected_item_definition)| {
        s2sdk::IsValidEntHandle(*handle)
            && s2sdk::GetEntityOwner(*handle) == player.pawn_handle
            && inventory.iter().any(|owned| owned == handle)
            && s2sdk::GetEntityClassname(*handle).as_str() == classname
            && unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition.expect("required native ABI checked at startup")(*handle) }
                == *expected_item_definition
    })?;
    if !crate::effects::equipment::kill_loadout_source_weapon(&classname) {
        return None;
    }
    Some(KillWeaponTarget {
        attacker: effect.identity,
        handle,
        classname,
        item_definition,
    })
}

fn prepare_kill_loadout_upgrade(mode: &funrounds_core::Mode, rng: &mut impl rand::Rng, target: &KillWeaponTarget) -> Option<PreparedUpgrade> {
    if !crate::effects::equipment::kill_loadout_source_weapon(&target.classname) {
        return None;
    }
    let excluded = mode
        .kill_loadout_candidates()
        .into_iter()
        .filter(|candidate| crate::effects::equipment::kill_loadout_candidate_matches_classname(candidate, &target.classname))
        .collect::<Vec<_>>();
    let weapon = mode.select_kill_weapon_excluding(rng, &excluded).ok()?.to_owned();
    Some(PreparedUpgrade {
        target: target.handle,
        weapon,
    })
}

fn kill_weapon_target_readback_matches(
    target: &KillWeaponTarget,
    attacker: PlayerIdentity,
    valid: bool,
    owner: i32,
    inventory: &[i32],
    classname: &str,
    item_definition: u16,
) -> bool {
    target.attacker == attacker
        && valid
        && owner == attacker.pawn_handle as i32
        && inventory.contains(&target.handle)
        && target.classname == classname
        && target.item_definition == item_definition
        && crate::effects::equipment::kill_loadout_source_weapon(classname)
}

fn tracks_chicken_life(phase: Phase) -> bool {
    matches!(phase, Phase::Preparing | Phase::Running | Phase::Warmup)
}

#[derive(Default)]
struct ModeListenerDemand {
    grenade_guidance: bool,
    grapple: bool,
}

impl ModeListenerDemand {
    fn from_config(config: Option<&Config>) -> Self {
        let mut demand = Self::default();
        if let Some(config) = config {
            let formal = config.modes.iter().filter(|mode| mode.enabled);
            let warmup = config.warmup.iter().filter(|warmup| warmup.enabled).map(|warmup| &warmup.mode);
            for mode in formal.chain(warmup) {
                demand.grenade_guidance |= mode.grenade_guidance.is_some();
                demand.grapple |= Runtime::mode_grants_grapple(mode);
            }
        }
        demand
    }
}

fn active_combat_phase(phase: Phase) -> bool {
    matches!(phase, Phase::Running | Phase::Warmup)
}

fn wall_hang_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetEntityMoveType, __s2sdk_GetClientFlags, __s2sdk_GetClientButtons,
        __s2sdk_GetClientAbsOrigin, __s2sdk_GetEntityAbsVelocity, __s2sdk_SetEntityAbsVelocity,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntIndexToEntHandle,
        __s2sdk_GetEntityClassname, __s2sdk_GetSchemaOffset, __s2sdk_GetEntSchema2,
        __s2sdk_GetEntSchemaVector3D2, __s2sdk_GetClientGravity, __s2sdk_SetClientGravity,
    );
    let native = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasPlayerMovementHullSupport).read() };
    probe.require(unsafe { native.is_some_and(|support| support()) }, "native:HasPlayerMovementHullSupport");
    for (class, field) in [
        ("CBasePlayerPawn", "m_pMovementServices"),
        ("CPlayer_MovementServices", "m_nQueuedButtonDownMask"),
        ("CPlayer_MovementServices", "m_nQueuedButtonChangeMask"),
        ("CPlayer_MovementServices", "m_nButtons"),
        ("CInButtonState", "m_pButtonStates"),
        ("CBaseEntity", "m_pCollision"),
        ("CCollisionProperty", "m_vecMins"),
        ("CCollisionProperty", "m_vecMaxs"),
    ] {
        probe.schema(class, field);
    }
    probe.record("wall_hang", reasons)
}

fn damageable_chicken(handle: i32) -> bool {
    const BASE_ENTITY: &str = "CBaseEntity";

    if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).as_str() != "chicken" {
        return false;
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
        return false;
    }
    s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_bTakesDamage"), 0) == 1
        && s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_iHealth"), 0) > 0
        && s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_lifeState"), 0) == 0
}

// Execute after releasing the runtime lock: these engine calls can fire synchronous events.
pub enum EngineAction {
    Composed(composed::Action),
    Shooting(shooting::Action),
    Proximity(proximity::Action),
    Shockwave(proximity::ShockwaveAction),
    GrenadeGuidance(proximity::GuidanceAction),
    GrenadeGuidanceFuseRestore(proximity::GuidanceFuseRestoreAction),
    RandomGrenadeFuse(proximity::RandomGrenadeFuseAction),
    RandomFuseRelease(proximity::RandomFuseRelease),
    GroundKnives(equipment::GroundKnives),
    GrenadeRain(grenade_rain::Action),
    WoodBuild(RoundGeneration, f32),
    Teamkill(teamkill::Action),
    PotatoMine(potato_mine::Blast),
    GrenadeLauncher(launcher::Shot),
    Rollback(PlayerTask, LivePlayer),
    Loadout(PlayerTask, LivePlayer, Vec<String>),
    SettleLoadout(PlayerTask, LivePlayer, i32),
    Upgrade(PlayerTask, LivePlayer, Option<KillWeaponTarget>),
    Presentation(PlayerTask, LivePlayer),
    Suicide(suicide::Action),
    WeaponChargeFeedback(weapon_charge::Action),
    KnifeParry(knife_bullet_parry::Action),
    Respawn(respawn::Action),
    EndRound(RoundGeneration, s2sdk::CSRoundEndReason),
    FootballGoal(RoundGeneration, s2sdk::CSRoundEndReason),
    Football(football::Action),
    Hud(RoundGeneration),
    Projectile(crate::projectiles::Action),
    HostageRescue(crate::compat::hostage_rescue::ForwardAction),
    Bomb(crate::bombs::Action),
    Equipment(equipment::Action),
    ProjectileImpact(crate::projectiles::Impact),
    Combat(combat::Action),
    Chicken(chickens::Action),
    Healthshot(healthshot::Action),
    Afterburn(afterburn::Action),
    Grapple(grapple::Action),
    Stasis(chrono::stasis::Finish),
    Recipe(recipes::TriggerContext),
    LethalRecipe(recipes::PreparedLethal),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KillWeaponTarget {
    pub attacker: PlayerIdentity,
    pub handle: i32,
    pub classname: String,
    pub item_definition: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PreparedUpgrade {
    pub target: i32,
    pub weapon: String,
}

pub struct PreparedEquipmentEffect {
    pub map_epoch: u64,
    pub effect: Effect,
    pub mode: funrounds_core::Mode,
    pub upgrade: Option<PreparedUpgrade>,
}

#[derive(Default)]
struct RoundLog {
    key: Option<RoundKey>,
    sequence: u64,
    last_start: Option<(RoundKey, i32)>,
    ordinary_reason: Option<(LogLevel, String)>,
}

pub struct Runtime {
    launcher_flights: launcher::Flights,
    pub controller: RoundController,
    listener_demand: ModeListenerDemand,
    config_path: PathBuf,
    i18n_path: PathBuf,
    texts: funrounds_core::TextBundle,
    pending_texts: Option<funrounds_core::TextBundle>,
    game_thread: ThreadId,
    rng: StdRng,
    last_tick: Option<i32>,
    round: Option<RoundKey>,
    round_log: RoundLog,
    prestarted_round: Option<RoundKey>,
    players: PlayerTracker,
    controllers: HashMap<i32, i32>,
    pending_takeovers: Vec<PendingTakeover>,
    pending: Vec<(PlayerTask, i32, PendingAction)>,
    equipment_lifecycle: equipment::EquipmentLifecycle,
    grenade_rain: grenade_rain::Rain,
    wood_build: wood_build::State,
    wood_build_runtime_ready: bool,
    reload_sync: reload_sync::Reload,
    hud: hud::Display,
    effects: HashMap<i32, Effect>,
    retired_effects: Vec<Effect>,
    death_presentation: crate::effects::death_presentation::DeathPresentation,
    third_person_map_detach_pending: bool,
    equipment: Vec<String>,
    parameters: Parameters,
    mutators: Option<mutators::State>,
    healthshot: healthshot::State,
    ground_reverse: crate::ground_reverse::GroundReverse,
    player_ground_support: crate::autostrafe::MovementAssist,
    air_strafe: crate::autostrafe::MovementAssist,
    pose_motion: crate::autostrafe::MovementAssist,
    player_bunnyhop: crate::autostrafe::MovementAssist,
    night_vision: crate::night_vision::NightVision,
    ghost: crate::effects::GhostRuntime,
    identification: crate::identification::Identification,
    team_names: Parameters,
    last_name: Option<crate::i18n::ModeNames>,
    welcomes: Vec<(PlayerIdentity, f32)>,
    preferences: Option<crate::preferences::Preferences>,
    effects_ready: bool,
    capability_reasons: Vec<String>,
    faults: Faults,
    team_match: Option<TeamDeathmatch>,
    football: football::State,
    chrono: chrono::State,
    rewind: rewind::State,
    recipe_hurt: recipe_hurt::State,
    recipes: recipes::State,
    knife_strikes: std::collections::HashMap<i32, knife_strike::Lease>,
    team_conversions: team_conversion::State,
    target_attack_callback_attempted: bool,
    recoil_impulse: recoil_impulse::Hook,
    team_flash: team_flash::Hook,
    leave_chicken: leave_chicken::State,
    weapon_charge: weapon_charge::State,
    fire_rate_cycle_offset: Option<usize>,
    periodic_movement: Option<(RoundGeneration, funrounds_core::PeriodicMovement)>,
    money_income: Option<(RoundGeneration, MoneyIncome, f32)>,
    respawning: respawn::State,
    bombs: crate::bombs::Bombs,
    carrier_chicken: carrier_chicken::CarrierChicken,
    c4_access: c4_access::State,
    projectiles: crate::projectiles::Projectiles,
    boss: boss::State,
    hostage_rescue: crate::compat::hostage_rescue::State,
    chickens: crate::chicken_adapter::ChickenAdapter,
    ordinary_chickens: chickens::State,
    use_target_hook_ready: bool,
    grapple_bomb_use_ready: bool,
    use_target_hook_requested: bool,
    use_target_probe_retry_at: f32,
    grapple: grapple::State,
    grenade_guidance_spawn_listener_available: bool,
    grenade_guidance_spawn_listener_requested: bool,
    grenade_guidance_spawn_listener_ready: bool,
    grenade_guidance_probe_ready: bool,
    composed: composed::State,
    regions: regions::State,
    shooting: shooting::State,
    proximity: proximity::State,
    teamkills: teamkill::State,
    afterburns: crate::afterburn::Afterburns,
    impacts: Vec<crate::projectiles::Impact>,
    chicken_impacts: Vec<crate::projectiles::ChickenImpact>,
    combat: combat::State,
    suicides: crate::suicide::Suicides,
    death_explosives: suicide::DeathExplosions,
    potato_mines: potato_mine::Samples,
    engine_actions: Vec<EngineAction>,
    equipment_in_flight: usize,
    settling_loadouts: Vec<(PlayerTask, i32, i32)>,
    pub(crate) pending_round_bgm: Option<String>,
    prestart_context: Option<(i32, bool)>,
    warmup_active: bool,
    warmup_activation_pending: bool,
    warmup_round_faulted: bool,
    round_transition_waiting: bool,
    public_properties: public_properties::State,
}

fn target_attack_support() -> bool {
    unsafe {
        std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SetTargetAttackCallback)
            .read()
            .is_some()
            && crate::imomoe_native_base::__imomoe_native_base_HasTargetAttackSupport.is_some_and(|probe| probe())
    }
}

fn target_attack_probe() -> Probe {
    let mut attack = crate::effects::weapon_rules::attack_hold_probe();
    attack.require(target_attack_support(), "native:RunPlayerCommand attack input");
    attack
}

fn set_target_attack_callback(enabled: bool) -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_SetTargetAttackCallback.is_some_and(|set| set(enabled, crate::on_target_attack_input)) }
}

impl Runtime {
    pub fn new(events: EventCapabilities) -> Result<Self, String> {
        let mut takeover_reasons = Vec::new();
        if !events.bot_takeover.clone().record("bot_takeover", &mut takeover_reasons) {
            return Err(format!("required bot takeover tracking unavailable: {}", takeover_reasons.join("; ")));
        }
        let config_root = PathBuf::from(plugify::get_configs_dir().to_string());
        let config_path = crate::i18n::config_path(&config_root);
        let i18n_path = config_root.join("funrounds/i18n");
        let mut config = Config::load(&config_path);
        let default = config.as_ref().map_or("zh-CN", |config| config.default_language.as_str());
        let texts = crate::i18n::load(&i18n_path, default, false, config.as_ref().ok())?;
        if let Ok(candidate) = &config
            && let Err(error) = texts.validate_config(candidate)
        {
            config = Err(error);
        }
        let listener_demand = ModeListenerDemand::from_config(config.as_ref().ok());
        weapon_charge::set_pending_particles(config.as_ref().ok(), false);
        let healthshot_configured = config.as_ref().is_ok_and(|config| config.healthshot.is_some());
        match &config {
            Ok(config) => {
                logging::configure(config.logging);
                report_config_warnings(config);
            }
            Err(error) => logging::event(
                LogLevel::Error,
                "config",
                &format!("event=config_unavailable Ordinary gameplay only: {error}"),
            ),
        }
        let mut capability_reasons = Vec::new();
        let mut capabilities = parameters::capabilities(events.weapon_fire, events.round_prestart, &mut capability_reasons);
        let (fire_rate, fire_rate_cycle_offset) =
            fire_rate::probe(events.weapon_fire && events.item_equip && events.weapon_reload && events.combat_events);
        capabilities.fire_rate = fire_rate.record("fire_rate", &mut capability_reasons);
        capabilities.recoil_impulse = recoil_impulse::probe(&events).record("recoil_impulse", &mut capability_reasons);
        capabilities.team_flash = team_flash::probe().record("team_flash", &mut capability_reasons);
        boss::probe(&events, &mut capabilities, &mut capability_reasons);
        capabilities.boss_battle = boss_battle::probe(&events, &mut capability_reasons);
        let mut autostrafe = crate::capability::Probe::default();
        autostrafe.require(crate::autostrafe::available(), "native:air_move");
        autostrafe.require(events.combat_events, "events:player_spawn/player_death");
        capabilities.autostrafe = autostrafe.record("autostrafe", &mut capability_reasons);
        let mut player_ground = Probe::default();
        player_ground.require(crate::autostrafe::player_ground_support_available(), "native:player_ground_support");
        capabilities.player_ground_as_world = player_ground.record("player_ground_as_world", &mut capability_reasons);
        capabilities.healthshot = events.healthshot;
        if healthshot_configured && !events.healthshot {
            capability_reasons.push("healthshot:[native hooks or required health ConVars unavailable]".into());
        }
        capabilities.translucent = crate::effects::translucent_probe().record("translucent", &mut capability_reasons);
        let mut chicken_pose = crate::effects::chicken_pose::probe();
        chicken_pose.require(events.combat_events, "events:player_spawn/player_death");
        chicken_pose.require(events.round_prestart, "event:round_prestart");
        capabilities.chicken_pose = chicken_pose.record("chicken_pose", &mut capability_reasons);
        capabilities.ghost_visibility = crate::effects::ghost_visibility_probe().record("ghost_visibility", &mut capability_reasons);
        // A provider can become ready after Rust start, when the map manifest is built.
        // Keep the runtime fault flag separate from that changing availability.
        capabilities.ghost_breath = true;
        capabilities.grenade_replenishment = equipment::refill_probe(events.grenade_thrown).record("grenade_replenishment", &mut capability_reasons);
        capabilities.lifesteal = events.player_hurt;
        capabilities.headshots = events.damage;
        let mut random_damage = crate::capability::Probe::default();
        random_damage.require(events.damage, "hook:entity_damage");
        random_damage.require(events.player_hurt, "event:player_hurt");
        random_damage.require(events.combat_events, "events:player_spawn/player_death");
        random_damage.require(crate::damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
        random_damage.require(unsafe { crate::s2sdk::__s2sdk_SetClientHealth }.is_some(), "import:SetClientHealth");
        capabilities.random_damage = random_damage.record("random_damage", &mut capability_reasons);
        let mut suicide = crate::suicide::probe(crate::CAN_ACQUIRE_HOOKED.load(std::sync::atomic::Ordering::Acquire));
        suicide.require(events.player_hurt, "event:player_hurt");
        suicide.require(events.combat_events, "events:player_spawn/player_death");
        suicide.require(
            crate::KNIFE_DEATH_PRE_HOOKED.load(std::sync::atomic::Ordering::Acquire),
            "hook:player_death_pre",
        );
        suicide.require(unsafe { s2sdk::__s2sdk_SetEventString }.is_some(), "import:SetEventString");
        capabilities.suicide = suicide.record("suicide", &mut capability_reasons);
        let mut death_explosion = crate::suicide::blast_probe();
        death_explosion.require(events.damage, "hook:entity_damage");
        death_explosion.require(events.player_hurt, "event:player_hurt");
        death_explosion.require(events.combat_events, "events:player_spawn/player_death");
        death_explosion.require(crate::damage::reflection_available(), "import:TakeEntityDamageWithWeapon");
        death_explosion.require(
            crate::KNIFE_DEATH_PRE_HOOKED.load(std::sync::atomic::Ordering::Acquire),
            "hook:player_death_pre",
        );
        death_explosion.require(unsafe { s2sdk::__s2sdk_SetEventString }.is_some(), "import:SetEventString");
        capabilities.death_explosion = death_explosion.record("death_explosion", &mut capability_reasons);
        let mut mine = potato_mine::probe();
        mine.require(capabilities.death_explosion, "native: player blast");
        capabilities.potato_mine = mine.record("potato_mine", &mut capability_reasons);
        let mut launcher = launcher::probe();
        launcher.require(events.combat_events, "events: launcher player lifecycle");
        capabilities.grenade_launcher = launcher.record("grenade_launcher", &mut capability_reasons);
        capabilities.grenade_launcher_he = grenade_factory::available(funrounds_core::GrenadeKind::He, false);
        capabilities.grenade_launcher_smoke = grenade_factory::available(funrounds_core::GrenadeKind::Smoke, false);
        capabilities.grenade_launcher_fire = grenade_factory::available(funrounds_core::GrenadeKind::Molotov, false);
        capabilities.grenade_launcher_flight = launcher::flight_support();
        capabilities.native_weapon_shot = events.bullet_impact && native_weapon_shot::available();
        let mut source_damage = crate::capability::Probe::default();
        source_damage.require(events.damage, "hook:entity_damage");
        capabilities.weapon_damage = source_damage.clone().record("weapon_damage", &mut capability_reasons);
        source_damage.require(crate::damage::reflection_available(), "import:TakeEntityDamageWithWeapon");
        capabilities.native_self_damage = source_damage.clone().record("native_self_damage", &mut capability_reasons);
        capabilities.reflect_damage = source_damage.record("reflect_damage", &mut capability_reasons);
        let mut reflection_lifesteal_frame = crate::capability::Probe::default();
        reflection_lifesteal_frame.require(crate::damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
        capabilities.reflection_lifesteal_frame = reflection_lifesteal_frame.record("reflection_lifesteal_frame", &mut capability_reasons);
        let mut delayed_damage = crate::capability::Probe::default();
        delayed_damage.require(events.damage, "hook:entity_damage");
        delayed_damage.require(crate::damage::reflection_available(), "import:TakeEntityDamageWithWeapon");
        delayed_damage.require(events.combat_events, "events:player_spawn/player_death");
        capabilities.delayed_damage = delayed_damage.record("delayed_damage", &mut capability_reasons);
        let mut combat = crate::capability::Probe::default();
        combat.require(events.damage, "hook:entity_damage");
        combat.require(events.combat_events, "events:player_spawn/player_death");
        capabilities.energy_shield = combat.clone().record("energy_shield", &mut capability_reasons);
        capabilities.combat_protection = combat.record("combat_protection", &mut capability_reasons);
        let bomb_capabilities = crate::bombs::capabilities(
            events.bombs.clone(),
            events.bomb_plant_tracking.clone(),
            events.moving_blast.clone(),
            events.round_prestart,
            &mut capability_reasons,
        );
        capabilities.football = football::capability(&mut capability_reasons);
        capabilities.chrono = chrono::capability(events.damage, &mut capability_reasons);
        capabilities.temporal_stasis = chrono::stasis::capability(&events, &mut capability_reasons);
        capabilities.weapon_mode_switch = chrono::stasis::switch_capability(&mut capability_reasons);
        capabilities.temporal_rewind = rewind::capability(&mut capability_reasons);
        capabilities.recipe_on_hurt = recipe_hurt::capability(&events, &mut capability_reasons);
        capabilities.recipe_on_lethal = recipe_hurt::lethal_capability(&events, &mut capability_reasons);
        let mut fire_recipe = shooting::fire_source_probe(&events);
        crate::capability::imports!(fire_recipe; __s2sdk_GetClientEyePosition, __s2sdk_GetEntityAbsOrigin);
        capabilities.recipe_on_fire = fire_recipe.clone().record("triggers.on_fire", &mut capability_reasons);
        fire_recipe.require(events.bullet_impact, "events:bullet_impact");
        crate::capability::imports!(fire_recipe; __s2sdk_GetEventFloat);
        capabilities.recipe_bullet_impact = fire_recipe.record("spatial_transfer.bullet_impact", &mut capability_reasons);
        capabilities.direct_firearm_contact = recipe_hurt::direct_firearm_contact_available();
        capabilities.knife_strike =
            events.damage && knife_strike::available() && spatial_transfer::probe().record("knife_strike", &mut capability_reasons);
        knife_bullet_parry::probe(&events, &mut capabilities, &mut capability_reasons);
        capabilities.temporary_team_conversion = team_conversion::probe(&events, &mut capability_reasons);
        capabilities.spatial_transfer = recipes::transfer_capability(&mut capability_reasons);
        capabilities.view_turn = recipes::view_turn_capability(&mut capability_reasons);
        capabilities.recipe_inspect = recipes::inspect_capability(&mut capability_reasons);
        capabilities.recipe_inspect_target = spatial_transfer::probe().record("recipe_inspect_target", &mut capability_reasons);
        capabilities.target_movement_hold = recipes::movement_hold_capability(&mut capability_reasons);
        capabilities.target_attack_hold = target_attack_probe().record("target_attack_hold", &mut capability_reasons);
        capabilities.leave_chicken = leave_chicken::capability(&mut capability_reasons);
        let weapon_charge_events = events.combat_events && events.weapon_fire;
        capabilities.weapon_charge = weapon_charge::capability(weapon_charge_events, &mut capability_reasons);
        capabilities.bomb_timing = bomb_capabilities.bomb_timing;
        capabilities.bomb_tracking = bomb_capabilities.bomb_tracking;
        (capabilities.c4_defuse_access, capabilities.block_c4_plant) = c4_access::capabilities(&mut capability_reasons);
        capabilities.chicken_bomb = bomb_capabilities.chicken_bomb;
        capabilities.carry_bomb = bomb_capabilities.carry_bomb;
        capabilities.bomb_bounce = bomb_capabilities.bomb_bounce;
        let (mut decoys, mut knives) = crate::projectiles::Projectiles::capabilities(events.damage);
        decoys.require(events.grenade_thrown, "event:grenade_thrown");
        capabilities.knife_fan = knife_fan::probe(knives.clone()).record("knife_fan", &mut capability_reasons);
        knives.require(events.weapon_fire, "event:weapon_fire");
        capabilities.dodgeball = decoys.record("dodgeball", &mut capability_reasons);
        capabilities.throwing_knives = knives.record("throwing_knives", &mut capability_reasons);
        let mut speed = crate::capability::Probe::default();
        crate::capability::imports!(speed; __s2sdk_GetClientSpeed, __s2sdk_SetClientSpeed);
        capabilities.health_speed = speed.record("health_speed", &mut capability_reasons);
        capabilities.health_damage = events.damage;
        let mut decay = crate::capability::Probe::default();
        crate::capability::imports!(decay; __s2sdk_GetClientHealth, __s2sdk_SetClientHealth);
        capabilities.health_decay = decay.record("health_decay", &mut capability_reasons);
        let mut push = crate::capability::Probe::default();
        crate::capability::imports!(push;
            __s2sdk_GetClientAbsVelocity, __s2sdk_SetClientAbsVelocity, __s2sdk_GetClientEyeAngles,
            __s2sdk_GetClientButtons, __s2sdk_GetClientFlags,
        );
        push.require(events.weapon_fire, "event:weapon_fire");
        capabilities.self_push = push.record("self_push", &mut capability_reasons);
        let mut reload_sync = Probe::default();
        reload_sync.require(self::reload_sync::sync_supported(), "native weapon reload dispatcher");
        capabilities.reload_sync = reload_sync.record("reload_sync", &mut capability_reasons);
        let mut full_reload = Probe::default();
        full_reload.require(self::reload_sync::full_magazine_supported(), "native full-magazine admission");
        capabilities.allow_full_magazine_reload = full_reload.record("allow_full_magazine_reload", &mut capability_reasons);
        capabilities.wall_hang = wall_hang_capability(&mut capability_reasons);
        (capabilities.grenade_rain, capabilities.grenade_rain_self_damage) = grenade_rain::capability(events.damage, &mut capability_reasons);
        let mut wood = wood_build::probe();
        wood.require(events.round_prestart, "event:round_prestart");
        let wood_build_runtime_ready = wood.record("wood_build", &mut capability_reasons);
        capabilities.wood_build = wood_build_runtime_ready && wood_build::assets_mounted();
        if wood_build_runtime_ready && !capabilities.wood_build {
            capability_reasons.push(WOOD_BUILD_ASSETS_PENDING.into());
        }
        capabilities.grapple = false;
        if listener_demand.grapple {
            capability_reasons.push("grapple:[waiting for a live pawn and the shared use-target observer]".into());
        }
        let mut model_scale = crate::capability::Probe::default();
        crate::capability::imports!(model_scale; __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale);
        capabilities.model_scale = model_scale.record("model_scale", &mut capability_reasons);
        let mut c4 = crate::suicide::c4_probe(false);
        c4.require(capabilities.c4_assignment, "convar:mp_give_player_c4/event:round_prestart");
        capabilities.c4_assignment = c4.record("c4_assignment", &mut capability_reasons);
        capabilities.c4_purchase = crate::suicide::c4_probe(true).record("c4_purchase", &mut capability_reasons);
        let mut respawn = crate::capability::Probe::default();
        crate::capability::imports!(respawn; __s2sdk_RespawnClient);
        respawn.require(events.combat_events, "events:player_spawn/player_death");
        capabilities.round_respawn = respawn.clone().record("round_respawn", &mut capability_reasons);
        capabilities.respawn = respawn.clone().record("respawn", &mut capability_reasons);
        respawn.include(parameters::convar_probe(parameters::NATIVE_DEATH_RESPAWN.map(|(_, name)| name)));
        capabilities.respawn_wave = respawn.record("respawn_wave", &mut capability_reasons);
        let mut round_respawn_all = crate::capability::Probe::default();
        let force_respawn = unsafe { crate::imomoe_native_base::__imomoe_native_base_ForceRespawnClient };
        round_respawn_all.require(force_respawn.is_some(), "import:ForceRespawnClient");
        round_respawn_all.require(events.combat_events, "events:player_spawn/player_death");
        capabilities.round_respawn_all = round_respawn_all.record("round_respawn_all", &mut capability_reasons);
        if !events.player_hurt {
            capability_reasons.push("lifesteal:[event:player_hurt]".into());
        }
        if !events.damage {
            capability_reasons.push("headshots:[hook:entity_damage]".into());
        }
        let chicken_configured = config.as_ref().is_ok_and(|config| config.chicken.is_some());
        let chicken_ready = events.chicken_damage && crate::chicken_entities::available();
        let mut ordinary_chickens = chickens::State::new(chicken_ready, events.chicken_follow_block_support);
        ordinary_chickens.set_c4_revenge_damage_hook(events.damage);
        // The config-aware core gate preserves legacy configurations with no
        // `[chicken]` section. Keep the capability itself truthful so a later
        // reload that adds `[chicken]` cannot enable unsupported live behavior.
        capabilities.ordinary_chickens = chicken_ready && events.chicken_follow_block_support;
        if chicken_configured && !events.chicken_follow_block_support {
            capability_reasons.push("ordinary_chickens:[native chicken-follow blocking unavailable]".into());
        }
        if chicken_configured && !chicken_ready {
            capability_reasons.push(format!(
                "chicken:[hook:entity_damage={}, schemas_and_entity_api={}]",
                events.chicken_damage,
                crate::chicken_entities::available()
            ));
        }
        let mut afterburn = crate::capability::Probe::default();
        crate::capability::imports!(afterburn;
            __s2sdk_GetGameTime, __s2sdk_GetClientHealth, __s2sdk_GetEntityClassname, __s2sdk_IsValidEntHandle,
            __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle, __s2sdk_GetEntSchemaEnt2,
        );
        afterburn.require(events.damage, "hook:entity_damage");
        afterburn.require(
            unsafe {
                std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_TryIgnitePlayer)
                    .read()
                    .is_some()
            },
            "native:TryIgnitePlayer",
        );
        afterburn.schema("CBaseEntity", "m_hEffectEntity");
        afterburn.schema("CEntityFlame", "m_hEntAttached");
        capabilities.afterburn = afterburn.record("afterburn", &mut capability_reasons);
        composed::probe(&events, &mut capabilities, &mut capability_reasons);
        regions::probe(&events, &mut capabilities, &mut capability_reasons);
        shooting::probe(&events, &mut capabilities, &mut capability_reasons);
        proximity::probe(&events, &mut capabilities, &mut capability_reasons);
        let mut world_items = Probe::default();
        crate::capability::imports!(world_items; __s2sdk_GetEntityOwner, __s2sdk_IsValidEntHandle, __s2sdk_RemoveEntity);
        let world_support = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasWorldItemFactorySupport).read() };
        let world_create = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_CreateWorldItem).read() };
        world_items.require(world_create.is_some(), "native_import:CreateWorldItem");
        world_items.require(world_support.is_some(), "native_import:HasWorldItemFactorySupport");
        let mut ground_knives = world_items.clone();
        crate::capability::imports!(ground_knives; __s2sdk_GetEntityAbsOrigin, __s2sdk_GetClientTeam);
        ground_knives.require(crate::parameters::has_convar("mp_drop_knife_enable"), "convar:mp_drop_knife_enable");
        if let Some(support) = world_support {
            ground_knives.require(unsafe { support(false) }, "native:world_item_factory");
            world_items.require(unsafe { support(true) }, "native:world_grenade_ammo");
        }
        capabilities.ground_knives = ground_knives.record("ground_knives", &mut capability_reasons);
        capabilities.he_dud_conversion &= world_items.record("he_dud_world_item", &mut capability_reasons);
        let grenade_guidance_probe_ready = capabilities.grenade_guidance;
        capabilities.grenade_guidance = false;
        if grenade_guidance_probe_ready && listener_demand.grenade_guidance {
            capability_reasons.push("grenade_guidance:[waiting for entity spawn listener registration]".into());
        }
        teamkill::probe(&events, &mut capabilities, &mut capability_reasons);
        let controller = RoundController::new(config.ok(), capabilities)?;
        let rng = StdRng::try_from_rng(&mut rand::rngs::SysRng).map_err(|error| format!("cannot initialize randomness: {error}"))?;
        let preferences = crate::preferences::Preferences::new();
        let mut runtime = Self {
            controller,
            listener_demand,
            config_path,
            i18n_path,
            texts,
            pending_texts: None,
            game_thread: current().id(),
            rng,
            last_tick: None,
            round: None,
            round_log: RoundLog::default(),
            prestarted_round: None,
            players: PlayerTracker::default(),
            controllers: HashMap::new(),
            pending_takeovers: Vec::new(),
            pending: Vec::new(),
            equipment_lifecycle: equipment::EquipmentLifecycle::default(),
            grenade_rain: grenade_rain::Rain::default(),
            wood_build: Default::default(),
            wood_build_runtime_ready,
            reload_sync: reload_sync::Reload::default(),
            hud: Default::default(),
            effects: HashMap::new(),
            retired_effects: Vec::new(),
            death_presentation: Default::default(),
            third_person_map_detach_pending: false,
            equipment: Vec::new(),
            parameters: Parameters::default(),
            mutators: None,
            healthshot: healthshot::State::default(),
            ground_reverse: crate::ground_reverse::GroundReverse::default(),
            player_ground_support: Default::default(),
            air_strafe: Default::default(),
            pose_motion: Default::default(),
            player_bunnyhop: Default::default(),
            night_vision: crate::night_vision::NightVision::default(),
            ghost: crate::effects::GhostRuntime::default(),
            identification: crate::identification::Identification::default(),
            team_names: Parameters::default(),
            last_name: None,
            welcomes: Vec::new(),
            preferences: Some(preferences),
            effects_ready: true,
            capability_reasons,
            faults: Faults::new(capabilities),
            team_match: None,
            football: football::State::default(),
            chrono: chrono::State::default(),
            rewind: rewind::State::default(),
            recipe_hurt: recipe_hurt::State::default(),
            recipes: recipes::State::default(),
            knife_strikes: Default::default(),
            team_conversions: Default::default(),
            target_attack_callback_attempted: false,
            recoil_impulse: recoil_impulse::Hook::default(),
            team_flash: team_flash::Hook::default(),
            leave_chicken: leave_chicken::State::default(),
            weapon_charge: weapon_charge::State::new(weapon_charge_events),
            fire_rate_cycle_offset,
            periodic_movement: None,
            money_income: None,
            respawning: respawn::State::default(),
            bombs: crate::bombs::Bombs::default(),
            carrier_chicken: carrier_chicken::CarrierChicken::default(),
            c4_access: c4_access::State::default(),
            projectiles: crate::projectiles::Projectiles::new(crate::knife_trail::available()),
            launcher_flights: launcher::Flights::default(),
            boss: boss::State::default(),
            hostage_rescue: crate::compat::hostage_rescue::State::new(),
            chickens: crate::chicken_adapter::ChickenAdapter::default(),
            ordinary_chickens,
            use_target_hook_ready: false,
            grapple_bomb_use_ready: events.grapple_bomb_use,
            use_target_hook_requested: false,
            use_target_probe_retry_at: 0.0,
            grapple: grapple::State::default(),
            grenade_guidance_spawn_listener_available: events.spawn_listener_available,
            grenade_guidance_spawn_listener_requested: false,
            grenade_guidance_spawn_listener_ready: false,
            grenade_guidance_probe_ready,
            composed: crate::runtime::composed::State::default(),
            regions: regions::State::default(),
            shooting: crate::runtime::shooting::State::default(),
            proximity: crate::runtime::proximity::State::default(),
            teamkills: crate::runtime::teamkill::State::default(),
            afterburns: crate::afterburn::Afterburns::default(),
            impacts: Vec::new(),
            chicken_impacts: Vec::new(),
            combat: combat::State::default(),
            suicides: crate::suicide::Suicides::default(),
            death_explosives: suicide::DeathExplosions::default(),
            potato_mines: potato_mine::Samples::default(),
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
        };
        runtime.publish_capabilities();
        if runtime.diagnostics() {
            logging::event(
                LogLevel::Debug,
                "capabilities",
                &format!(
                    "event=capability_inventory capabilities={:?} capability_reasons={}",
                    runtime.controller.capabilities(),
                    runtime.capability_reasons.join(";")
                ),
            );
        }
        Ok(runtime)
    }

    fn publish_capabilities(&mut self) {
        if self.controller.set_capabilities(self.faults.capabilities()) && !self.controller.active_mode_supported() {
            self.handle_fault(Fault::round("an active mode lost a required capability"));
        }
    }

    pub(crate) fn refresh_wood_build_assets(&mut self, mounted: bool) {
        let available = self.wood_build_runtime_ready && mounted;
        self.faults.set_wood_build_available(available);
        self.capability_reasons.retain(|reason| reason != WOOD_BUILD_ASSETS_PENDING);
        if self.wood_build_runtime_ready && !mounted {
            self.capability_reasons.push(WOOD_BUILD_ASSETS_PENDING.into());
        }
        self.publish_capabilities();
    }

    pub(crate) fn take_grenade_guidance_spawn_listener_request(&mut self) -> bool {
        let requested = self.listener_demand.grenade_guidance
            && self.grenade_guidance_spawn_listener_available
            && !self.grenade_guidance_spawn_listener_requested;
        self.grenade_guidance_spawn_listener_requested |= requested;
        requested
    }

    pub(crate) fn grenade_guidance_spawn_listener_ready(&mut self) {
        self.grenade_guidance_spawn_listener_ready = true;
        if !self.grenade_guidance_probe_ready || !self.faults.enable_grenade_guidance() {
            return;
        }
        self.capability_reasons
            .retain(|reason| !reason.starts_with("grenade_guidance:[waiting for entity spawn listener registration]"));
        self.publish_capabilities();
        logging::event(
            LogLevel::Info,
            "capabilities",
            "event=capability_ready capability=grenade_guidance HE guidance is available after registering the entity spawn listener",
        );
    }

    pub(crate) fn sync_grenade_guidance_spawn_epoch(&self) {
        crate::publish_grenade_guidance_spawn_active(self.grenade_guidance_active());
    }

    fn grenade_guidance_active(&self) -> bool {
        self.grenade_guidance_spawn_listener_ready
            && self.classic_round()
            && active_combat_phase(self.controller.phase())
            && self.faults.capabilities().grenade_guidance
            && self.controller.current_mode().is_some_and(|mode| mode.grenade_guidance.is_some())
    }

    pub(crate) fn take_interaction_hook_requests(&mut self) -> (bool, bool) {
        self.bind_pending_warmup_spawns();
        let healthshot = self.take_healthshot_hook_request();
        let chicken = self.wants_use_target_hook()
            && !self.use_target_hook_requested
            && s2sdk::GetGameTime() >= self.use_target_probe_retry_at
            && self.use_target_probe_ready();
        self.use_target_hook_requested |= chicken;
        (healthshot, chicken)
    }

    fn bind_pending_warmup_spawns(&mut self) {
        if !self.warmup_active || self.controller.phase() != Phase::Idle || !self.listener_demand.grapple {
            return;
        }

        for slot in 0..s2sdk::GetMaxClients() {
            let Some(expected) = self.players.pending_identity(slot) else { continue };
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if !self.players.validates_connection(expected)
                || self.controllers.get(&slot) != Some(&player.controller_handle)
                || player.pawn_controller() != Some(player.controller_handle)
            {
                continue;
            }

            self.players.bind_spawn(expected, player.pawn_handle as u32);
        }
    }

    pub(crate) fn chicken_use_hook_ready(&mut self) {
        self.use_target_hook_ready = true;
        self.grapple_use_hook_ready();
    }

    pub(crate) fn chicken_use_hook_failure(&mut self, reason: impl Into<String>) {
        self.use_target_hook_ready = false;
        let reason = reason.into();
        if self.chicken_use_configured() {
            self.capability_reasons.push(format!("chicken_eating:[{reason}]"));
            logging::event(
                LogLevel::Error,
                "capabilities",
                &format!("event=capability_unavailable capability=chicken_eating Chicken eating unavailable: {reason}"),
            );
        }
        if self.listener_demand.grapple {
            self.grapple_use_hook_failure(reason);
        }
    }

    pub(crate) fn chicken_use_hook_deferred(&mut self) {
        self.use_target_hook_requested = false;
        let now = s2sdk::GetGameTime();
        self.use_target_probe_retry_at = if now.is_finite() { now + 1.0 } else { 0.0 };
    }

    pub fn on_game_thread(&self) -> bool {
        current().id() == self.game_thread
    }

    pub fn take_preferences(&mut self) -> Option<crate::preferences::Preferences> {
        self.preferences.take()
    }

    pub fn restore_preferences(&mut self, preferences: crate::preferences::Preferences) {
        assert!(self.preferences.is_none(), "player preferences already attached");
        self.preferences = Some(preferences);
    }

    pub fn projectile_damage(&mut self, damage: &mut crate::damage::Damage) -> Option<(f32, bool)> {
        if let Some(impact) = self.projectiles.attribute_synthetic_impact(damage) {
            return Some((1.0, impact.headshot));
        }
        let mode = self.controller.current_mode();
        let claim = self.projectiles.claim_damage(
            damage,
            self.controller.generation(),
            &self.players,
            mode.is_some_and(|mode| mode.dodgeball),
            self.knife_modes(),
        );
        (!self.queue_projectile_claim(claim)).then_some((1.0, false))
    }

    pub fn active_knife_death(&self, victim: i32, attacker: i32) -> bool {
        self.projectiles.active_knife_death(victim, attacker)
    }

    pub fn projectile_touch(&mut self, entity: i32, other: i32, damageable_chicken: bool) -> bool {
        let claim = self.projectiles.claim_touch(
            entity,
            other,
            self.controller.generation(),
            &self.players,
            crate::projectiles::TouchContext {
                dodgeball_enabled: active_combat_phase(self.controller.phase()) && self.controller.current_mode().is_some_and(|mode| mode.dodgeball),
                knives: self.knife_modes(),
                damageable_chicken,
            },
        );
        self.queue_projectile_claim(claim)
    }

    fn queue_projectile_claim(&mut self, claim: crate::projectiles::Claim) -> bool {
        match claim {
            crate::projectiles::Claim::Ignore => false,
            crate::projectiles::Claim::Block { projectile, remove } => {
                if remove {
                    self.projectiles.retire(projectile);
                }
                true
            }
            crate::projectiles::Claim::Apply(impact) => {
                self.impacts.push(impact);
                true
            }
            crate::projectiles::Claim::DamageChicken(impact) => {
                self.chicken_impacts.push(impact);
                true
            }
        }
    }

    pub fn is_damageable_chicken(&self, handle: i32) -> bool {
        !self.chicken_revenge_protects(handle) && damageable_chicken(handle)
    }

    pub fn take_chicken_impacts(&mut self) -> Vec<crate::projectiles::ChickenImpact> {
        std::mem::take(&mut self.chicken_impacts)
    }

    pub fn chicken_impact_current(&self, impact: crate::projectiles::ChickenImpact) -> bool {
        let round = self.controller.generation();
        let player = impact.task.player.slot;
        let Some(live) = LivePlayer::resolve(player) else { return false };
        self.classic_round()
            && active_combat_phase(self.controller.phase())
            && self.launched_knife_allowed(impact.projectile, live)
            && self.projectiles.chicken_impact_current(impact, round, &self.players)
            && self.players.validates(impact.task, round, live.pawn_handle as u32)
            && self.controllers.get(&player) == Some(&live.controller_handle)
            && self.players.identity(player) == Some(impact.task.player)
            && self.is_damageable_chicken(impact.chicken)
    }

    pub fn finish_chicken_impact(&mut self, impact: crate::projectiles::ChickenImpact, result: Result<i32, Fault>) {
        self.projectiles.finish_chicken_impact(impact);
        if let Err(error) = result {
            self.handle_fault(error);
        }
    }

    pub fn prepare_impact(&mut self, mut impact: crate::projectiles::Impact) -> Option<crate::projectiles::Impact> {
        let mode = self.controller.current_mode()?;
        if !active_combat_phase(self.controller.phase())
            || !(match impact.kind {
                crate::projectiles::Kind::Knife => {
                    LivePlayer::resolve(impact.task.player.slot).is_some_and(|player| self.launched_knife_allowed(impact.projectile, player))
                }
                crate::projectiles::Kind::Dodgeball => mode.dodgeball,
            })
            || !LivePlayer::resolve(impact.task.player.slot).is_some_and(|player| {
                self.players
                    .validates(impact.task, self.controller.generation(), player.pawn_handle as u32)
            })
            || LivePlayer::resolve(impact.victim.slot) != Some(impact.victim)
            || !self
                .players
                .validates(impact.victim_task, self.controller.generation(), impact.victim.pawn_handle as u32)
            || !s2sdk::IsValidEntHandle(impact.projectile)
        {
            return None;
        }
        if impact.kind == crate::projectiles::Kind::Dodgeball {
            impact.amount = funrounds_core::dodgeball_damage(s2sdk::GetClientHealth(impact.victim.slot));
        }
        self.projectiles.begin_native_impact(impact).then_some(impact)
    }

    pub fn finish_impact(&mut self, impact: crate::projectiles::Impact) {
        self.projectiles.finish_native_impact(impact)
    }

    pub fn take_projectile_cleanup(&mut self) -> Vec<crate::projectiles::Action> {
        self.projectiles.cleanup_actions()
    }

    pub fn finish_projectile_action(&mut self, action: crate::projectiles::Action, result: crate::projectiles::ActionResult) {
        let accept = self.action_valid(&EngineAction::Projectile(action));
        if self.diagnostics()
            && let crate::projectiles::ActionKind::SpawnKnife { task, player, fan } = action.kind
        {
            use crate::projectiles::ActionResult;
            let (handle, outcome) = match &result {
                ActionResult::Spawned { created, result } => (*created, result.as_ref().map_or_else(|error| error.to_string(), |_| "created".into())),
                ActionResult::Cancelled => (None, "cancelled".into()),
                ActionResult::Removed(_) => (None, "unexpected removal result".into()),
            };
            logging::event(
                LogLevel::Debug,
                "knife",
                &format!(
                    "event=knife_spawn tick={} task={task:?} controller={} pawn={} current={accept} projectile={handle:?} outcome={outcome}",
                    s2sdk::GetGameTickCount(),
                    player.controller_handle,
                    player.pawn_handle,
                ),
            );
            if accept
                && let ActionResult::Spawned { result: Ok(knife), .. } = &result
                && let Some(Ok(trail)) = &knife.trail
            {
                logging::event(
                    LogLevel::Debug,
                    "knife",
                    &format!(
                        "event=knife_trail tick={} projectile={} beam={} style={:?}",
                        s2sdk::GetGameTickCount(),
                        knife.handle,
                        trail.handle,
                        trail.style
                    ),
                );
            }
            if let Some(fan) = fan {
                logging::event(
                    LogLevel::Debug,
                    "knife",
                    &format!(
                        "event=knife_fan tick={} slot={} weapon={} target={:?} angles={:?} origin={:?} projectile={handle:?} outcome={outcome}",
                        s2sdk::GetGameTickCount(),
                        player.slot,
                        fan.weapon,
                        fan.target,
                        fan.angles,
                        fan.origin
                    ),
                );
            }
        }
        if let Err(error) = self.projectiles.action_finished(action, result, accept) {
            self.handle_fault(error);
        }
    }

    fn trace_knife_fire(&self, slot: i32, event_weapon: &str, knife: bool) {
        let player = LivePlayer::resolve(slot);
        let weapon = player
            .map(|player| s2sdk::GetClientActiveWeapon(player.slot))
            .filter(|handle| s2sdk::IsValidEntHandle(*handle));
        let classname = weapon.map(s2sdk::GetEntityClassname);
        let definition = weapon.and_then(|handle| {
            let read = unsafe { std::ptr::addr_of!(crate::effects::__s2sdk_GetWeaponItemDefinition).read() }?;
            Some(unsafe { read(handle) })
        });
        let task = self.players.identity(slot).map(|player| PlayerTask {
            player,
            round: self.controller.generation(),
        });
        logging::event(
            LogLevel::Debug,
            "knife",
            &format!(
                "event=knife_fire tick={} slot={slot} task={task:?} live={player:?} event_weapon={event_weapon:?} active_handle={weapon:?} \
             active_class={:?} active_itemdef={definition:?} matched={knife}",
                s2sdk::GetGameTickCount(),
                classname.as_ref().map(|name| name.as_str()),
            ),
        );
    }

    pub fn diagnostics(&self) -> bool {
        logging::debug_enabled()
    }

    fn queue_ground_knives(&mut self, task: PlayerTask, player: LivePlayer, origin: plugify::Vec3) {
        let Some(knives) = self
            .controller
            .current_mode()
            .map(|mode| mode.give_knife)
            .filter(|knives| knives.has_extras())
        else {
            return;
        };
        let team = s2sdk::GetClientTeam(player.slot) as i32;
        let extra = knives.extras_for(team);
        if extra == 0 {
            return;
        }
        self.engine_actions.push(EngineAction::GroundKnives(equipment::GroundKnives {
            map_epoch: self.world_item_epoch(),
            task,
            player,
            definition: if team == 2 {
                equipment::T_KNIFE_DEFINITION
            } else {
                equipment::CT_KNIFE_DEFINITION
            },
            origin,
            extra,
        }));
    }

    pub(crate) fn begin_ground_knives(&mut self, batch: equipment::GroundKnives) -> bool {
        self.action_valid(&EngineAction::GroundKnives(batch)) && self.equipment_lifecycle.claim_ground_knife_spawn(batch.player.slot)
    }

    pub(crate) fn world_item_epoch(&self) -> u64 {
        self.equipment_lifecycle.map_epoch()
    }

    pub(crate) fn finish_world_item(&mut self, map_epoch: u64, round: RoundGeneration, handle: i32) {
        if handle != -1 {
            let current = matches!(self.controller.phase(), Phase::Preparing | Phase::Running) && self.controller.generation() == round;
            self.equipment_lifecycle.record_world_drop(map_epoch, handle, current);
        }
    }

    pub fn classic_enabled(&self) -> bool {
        self.effects_ready && self.controller.enabled()
    }

    fn player_overlay(&self, player: LivePlayer) -> funrounds_core::PlayerCapabilities {
        let Some(task) = self.combat_task(player) else {
            return Default::default();
        };
        self.effects
            .get(&player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
            .map_or_else(Default::default, |effect| effect.overlay)
    }

    fn throwing_knives_active(&self) -> bool {
        active_combat_phase(self.controller.phase())
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.throwing_knives || mode.grants(|group| group.throwing_knives))
    }

    fn throwing_knives_allowed(&self, player: LivePlayer) -> bool {
        self.controller.current_mode().is_some_and(|mode| mode.throwing_knives) || self.player_overlay(player).throwing_knives
    }

    fn knife_modes(&self) -> crate::projectiles::KnifeModes {
        crate::projectiles::KnifeModes {
            throwing: self.throwing_knives_active(),
            fan: active_combat_phase(self.controller.phase()) && self.controller.current_mode().is_some_and(|mode| mode.knife_fan.is_some()),
        }
    }

    fn launched_knife_allowed(&self, projectile: i32, owner: LivePlayer) -> bool {
        self.projectiles.knife_is_fan(projectile).is_some_and(|fan| {
            if fan {
                self.controller.current_mode().is_some_and(|mode| mode.knife_fan.is_some())
            } else {
                self.throwing_knives_allowed(owner)
            }
        })
    }

    fn air_strafe_active(&self) -> bool {
        self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.autostrafe || mode.grants(|group| group.autostrafe))
    }

    pub(crate) fn air_strafe_allowed(&self, slot: i32, pawn: i32, controller: i32) -> bool {
        if !self.on_game_thread() || !self.air_strafe_active() {
            return false;
        }
        let player = LivePlayer {
            slot,
            controller_handle: controller,
            pawn_handle: pawn,
        };
        let Some(task) = self.combat_task(player) else { return false };
        (self.controller.current_mode().is_some_and(|mode| mode.autostrafe) || self.player_overlay(player).autostrafe)
            && !self.effects.get(&slot).is_some_and(|effect| {
                effect.identity == task.player
                    && effect.round == task.round
                    && (effect.temporary_movement_owner().is_some() || self.zero_speed_input(effect, player))
            })
    }

    fn chicken_motion_active(&self) -> bool {
        self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.chicken_pose || mode.uses_target_chicken())
    }

    fn player_bunnyhop_active(&self) -> bool {
        self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.bunnyhop != Some(true) && mode.grants(|group| group.bunnyhop))
    }

    pub(crate) fn player_bunnyhop_allowed(&self, slot: i32, pawn: i32, controller: i32) -> bool {
        self.on_game_thread()
            && self.player_bunnyhop_active()
            && self
                .player_overlay(LivePlayer {
                    slot,
                    pawn_handle: pawn,
                    controller_handle: controller,
                })
                .bunnyhop
    }

    pub(crate) fn pose_motion_for(&self, slot: i32, pawn: i32, controller: i32) -> Option<(bool, bool)> {
        if !self.on_game_thread() || !self.classic_enabled() || !active_combat_phase(self.controller.phase()) {
            return None;
        }
        let player = LivePlayer {
            slot,
            pawn_handle: pawn,
            controller_handle: controller,
        };
        let task = self.combat_task(player)?;
        let effect = self
            .effects
            .get(&slot)
            .filter(|e| e.identity == task.player && e.round == task.round && !e.has_pending_loadout())?;
        Some((effect.is_chicken(), self.zero_speed_input(effect, player)))
    }

    fn zero_speed_input(&self, effect: &Effect, player: LivePlayer) -> bool {
        effect.blocks_move_input && !self.suicides.active(player) && !self.chrono.stasis.owns_speed(player)
    }

    pub fn chat_commands_enabled(&self) -> bool {
        self.controller.enabled()
    }

    pub fn legacy_textmsg_enabled(&self) -> bool {
        self.controller.enabled() && self.faults.recovery != Recovery::Stopped
    }

    pub fn classic_round(&self) -> bool {
        self.classic_enabled() && self.controller.phase() != Phase::Idle
    }

    pub fn hostage_rescue_touch_enabled(&self) -> bool {
        !crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES)
            && self.hostage_rescue.available()
            && self.classic_round()
            && self.controller.hostage_rescue_compat_enabled()
    }

    pub fn hostage_rescue_zones(&self) -> Option<Result<Vec<i32>, String>> {
        self.hostage_rescue_touch_enabled().then(|| self.hostage_rescue.enabled_rescue_zones())
    }

    pub fn hostage_rescue_touch(&mut self, entity: i32, other: i32) -> Option<crate::compat::hostage_rescue::ForwardAction> {
        use crate::compat::hostage_rescue::{ForwardAction, is_playing_team};

        if !self.hostage_rescue_touch_enabled() || self.controller.phase() != Phase::Running {
            return None;
        }
        let trigger = if crate::touch::owns_rescue_zone(entity) {
            entity
        } else if crate::touch::owns_rescue_zone(other) {
            other
        } else {
            return None;
        };
        let pawn_handle = if trigger == entity { other } else { entity };
        let player = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .find(|player| player.pawn_handle == pawn_handle)?;
        if !is_playing_team(s2sdk::GetClientTeam(player.slot) as i32) || self.controllers.get(&player.slot) != Some(&player.controller_handle) {
            return None;
        }
        let identity = self.players.identity(player.slot)?;
        let task = PlayerTask {
            player: identity,
            round: self.controller.generation(),
        };
        if !self.players.validates(task, self.controller.generation(), player.pawn_handle as u32) {
            return None;
        }
        let hostage = self.hostage_rescue.eligible_hostage(trigger, player)?;
        let action = ForwardAction {
            task,
            player,
            trigger,
            hostage,
        };
        if !self.action_valid(&EngineAction::HostageRescue(action)) || !self.hostage_rescue.reserve(action) {
            return None;
        }
        Some(action)
    }

    pub fn hostage_rescue_hook_failure(&mut self, reason: impl Into<String>) {
        self.hostage_rescue.set_failure(reason);
    }

    pub fn hostage_rescue_hook_ready(&mut self) {
        self.hostage_rescue.clear_failure();
    }

    fn hostage_rescue_status(&self) -> (bool, String) {
        if crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES) {
            return (
                false,
                "owner=imomoe_server_fixes; availability=external, query sf_status; configure sf_hostage_compat; no process-local fallback".into(),
            );
        }
        self.hostage_rescue
            .status(self.controller.hostage_rescue_compat_enabled(), self.classic_round())
    }

    fn combat_task(&self, player: LivePlayer) -> Option<PlayerTask> {
        let identity = self.players.identity(player.slot)?;
        (identity.pawn_handle == player.pawn_handle as u32 && self.controllers.get(&player.slot) == Some(&player.controller_handle)).then_some(
            PlayerTask {
                round: self.controller.generation(),
                player: identity,
            },
        )
    }

    fn clear_chicken_life(&mut self, identity: PlayerIdentity) {
        if self.effects.get(&identity.slot).is_some_and(|effect| effect.identity == identity) {
            self.cancel_fire_rate(identity.slot);
        }
        self.public_properties.release_body_scale(identity);
        self.rewind.forget(identity.slot);
        self.recipes.forget(identity.slot);
        self.recipe_hurt.forget(identity.slot);
        if let Err(fault) = self.weapon_charge.release_life(identity) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.release_chrono_render_pawn(identity.pawn_handle as i32) {
            self.record_fault(fault);
        }
        self.clear_region_player_life(identity.slot);
        self.clear_composed_life(identity);
        self.ordinary_chickens.clear_pending_chicken_blast_for_life(identity);
        self.chickens.clear_life(PlayerTask {
            round: self.controller.generation(),
            player: identity,
        });
        self.afterburns.clear_life(PlayerTask {
            round: self.controller.generation(),
            player: identity,
        });
    }

    fn followup_life_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.controller.phase() == Phase::Running && self.combat_life_current(task, player)
    }

    fn combat_life_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.effects_ready
            && self.controller.enabled()
            && active_combat_phase(self.controller.phase())
            && self.combat_task(player) == Some(task)
            && LivePlayer::resolve(player.slot) == Some(player)
            && player.pawn_controller().is_some()
    }

    fn register_fire_rate(&mut self, slot: i32, name: &str) {
        let Some(rate) = self.fire_rate_factor() else { return };
        let Some(player) = LivePlayer::resolve(slot) else { return };
        let Some(task) = self.combat_task(player) else { return };
        if !self.visual_effect_ready(task, player) {
            return;
        }
        let Some(weapon) = fired_weapon(player, name) else { return };
        if self.primary_occupied(slot, weapon.handle) {
            return;
        }
        let mode = self.controller.current_mode().expect("fire rate requires a mode");
        let effect = self.effects.get_mut(&slot).expect("matched effect");
        if let Some(shot) = fire_rate::Shot::capture(task, player, weapon.handle, rate, effect.effective_ammo(mode)) {
            effect.fire_rate().pending = Some(shot);
        }
    }

    fn fire_rate_factor(&self) -> Option<f64> {
        if self.fire_rate_cycle_offset.is_none() || !self.classic_enabled() || !self.effects_ready || !active_combat_phase(self.controller.phase()) {
            return None;
        }
        let mode = self.controller.current_mode()?;
        mode.fire_rate
    }

    fn primary_occupied(&self, slot: i32, weapon: i32) -> bool {
        self.weapon_charge.owns_weapon(weapon)
            || self
                .effects
                .get(&slot)
                .is_some_and(|effect| effect.holds_primary_attack(weapon) || effect.launcher.is_armed())
    }

    fn cancel_fire_rate(&mut self, slot: i32) {
        if let Some(effect) = self.effects.get_mut(&slot) {
            effect.fire_rate().cancel();
        }
    }

    fn yield_fire_rate_weapon(&mut self, handle: i32) {
        for effect in self.effects.values_mut() {
            if effect.fire_rate().targets(handle) {
                effect.fire_rate().cancel();
            }
        }
    }

    pub(crate) fn settle_fire_rates(&mut self) {
        let Some(cycle_offset) = self.fire_rate_cycle_offset else { return };
        let tick = s2sdk::GetGameTickCount();
        let enabled = self.fire_rate_factor().is_some();
        let diagnostics = self.diagnostics();
        let mut pending = Vec::new();
        for (&slot, effect) in &mut self.effects {
            let state = effect.fire_rate();
            if !state.active() {
                continue;
            }
            let player = enabled.then(|| LivePlayer::resolve(slot)).flatten();
            if let Some(player) = player {
                state.maintain(player);
            } else {
                state.cancel();
            }
            pending.extend(state.pending.take());
        }
        for shot in pending {
            let slot = shot.player.slot;
            if !(shot.tick..=shot.tick.saturating_add(1)).contains(&tick)
                || !self.combat_life_current(shot.task, shot.player)
                || !self.visual_effect_ready(shot.task, shot.player)
                || self.primary_occupied(slot, shot.weapon)
                || s2sdk::GetClientActiveWeapon(slot) != shot.weapon
                || s2sdk::GetEntityOwner(shot.weapon) != shot.player.pawn_handle
            {
                continue;
            }
            self.effects
                .get_mut(&slot)
                .expect("matched effect")
                .fire_rate()
                .apply(shot, cycle_offset, diagnostics);
        }
    }

    fn retry_ammo_restores(&mut self) {
        for error in self.equipment_lifecycle.ammo_recovery.retry() {
            self.record_fault(error);
        }
    }

    fn ammo_settlement_active(&self) -> bool {
        self.classic_enabled() && matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
    }

    pub(crate) fn settle_ammo(&mut self) {
        if !self.ammo_settlement_active() {
            return;
        }
        let Some(mode) = self.controller.current_mode() else { return };
        let generation = self.controller.generation();
        let recovery = &mut self.equipment_lifecycle.ammo_recovery;
        let mut current = Vec::new();
        for (&slot, effect) in &mut self.effects {
            if !effect.weapon_rules().needs_ammo_settlement(mode.ammo)
                || effect.round != generation
                || effect.has_pending_loadout()
                || self.players.identity(slot) != Some(effect.identity)
            {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot)
                .filter(|p| self.controllers.get(&slot) == Some(&p.controller_handle) && effect.identity.pawn_handle == p.pawn_handle as u32)
            else {
                continue;
            };
            if let Some(inventory) = effect.weapon_rules().prepare_ammo(player, mode.ammo, recovery) {
                current.push((player, inventory));
            }
        }
        // Retire all previous owners before the receiving player may claim a picked-up weapon.
        let mut faults = recovery.retry();
        for (player, inventory) in current {
            let effect = self.effects.get_mut(&player.slot).expect("matched effect");
            if let Err(error) = effect.weapon_rules().update_ammo(player, &inventory, recovery) {
                faults.push(error.into_fault(effect.identity));
            }
        }
        for error in faults {
            self.record_fault(error);
        }
    }

    fn visual_effect_ready(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.effects
            .get(&player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
    }

    fn mine_rooted(&self, task: PlayerTask) -> bool {
        self.effects
            .get(&task.player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && effect.mine_rooted())
    }

    fn ice_frozen(&self, task: PlayerTask) -> bool {
        self.effects
            .get(&task.player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && effect.ice_frozen())
    }

    pub(crate) fn blocks_target_attack(&self, pawn: i32) -> bool {
        let candidate = self.effects.values().find(|effect| effect.identity.pawn_handle == pawn as u32);
        let Some(effect) = candidate.filter(|effect| effect.mine_rooted() || effect.attack_hold(s2sdk::GetGameTime())) else {
            return false;
        };
        let task = PlayerTask {
            player: effect.identity,
            round: effect.round,
        };
        LivePlayer::resolve(task.player.slot).is_some_and(|player| player.pawn_handle == pawn && self.combat_life_current(task, player))
    }

    fn sync_stasis_render(&mut self) -> Result<(), Fault> {
        let Some(mode) = self.controller.current_mode() else { return Ok(()) };
        let round = self.controller.generation();
        let now = s2sdk::GetGameTime();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.round != round || self.players.identity(slot) != Some(effect.identity) || effect.has_pending_loadout() {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot).filter(|player| {
                player.pawn_handle as u32 == effect.identity.pawn_handle && self.controllers.get(&slot) == Some(&player.controller_handle)
            }) else {
                continue;
            };
            if effect.set_stasis_tint(self.chrono.stasis.tints(
                PlayerTask {
                    player: effect.identity,
                    round,
                },
                player,
            )) {
                effect.update_translucent(mode, now, round)?;
            }
        }
        Ok(())
    }

    fn release_stasis_render_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        let release = self.chrono.release_stasis_pawn(pawn);
        let render = self.sync_stasis_render();
        release.and(render)
    }

    fn release_chrono_render_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        let release = self.chrono.release_pawn(pawn);
        let render = self.sync_stasis_render();
        release.and(render)
    }

    fn refresh_translucent(&mut self) {
        let generation = self.controller.generation();
        let mut failure = None;
        for effect in self.effects.values_mut().chain(self.retired_effects.iter_mut()) {
            if let Err(error) = effect.release_unowned_translucent_renderables(generation) {
                failure = Some(error);
                break;
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        let Some(mode) = self.controller.current_mode() else {
            if let Err(error) = self.ghost.clear().and_then(|()| self.identification.sync_opponents(&[])) {
                self.handle_fault(error);
            }
            return;
        };
        let now = s2sdk::GetGameTime();
        let mut ghost_targets = Vec::new();
        let mut breath_sources = Vec::new();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout() || effect.round != generation || Some(effect.identity) != self.players.identity(slot) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            effect.set_stasis_tint(self.chrono.stasis.tints(
                PlayerTask {
                    player: effect.identity,
                    round: generation,
                },
                player,
            ));
            if let Err(error) = effect.update_translucent(mode, now, generation) {
                failure = Some(error);
                break;
            }
            if let Some(settings) = effect.active_ghost(mode) {
                if effect.is_fully_invisible_ghost() && player.pawn_handle != -1 {
                    ghost_targets.push((slot, player.pawn_handle));
                }
                breath_sources.push(crate::effects::GhostBreathSource {
                    identity: effect.identity,
                    round: generation,
                    player,
                    settings,
                });
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.ghost.publish_targets(&ghost_targets) {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.ghost.sync_radar(&breath_sources) {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.ghost.sync_breaths(&breath_sources, now) {
            self.handle_fault(error);
            return;
        }
        let identified = breath_sources.iter().map(|source| source.player).collect::<Vec<_>>();
        if let Err(error) = self.identification.sync_opponents(&identified) {
            self.handle_fault(error);
        }
    }

    fn refresh_classic(&mut self, slots: Option<&[i32]>) {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return;
        }
        let Some(mode) = self.controller.current_mode() else { return };
        let now = s2sdk::GetGameTime();
        let mut failure = None;
        let mut warnings = Vec::new();
        let mut notices = Vec::new();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout()
                || slots.is_some_and(|slots| !slots.contains(&slot))
                || Some(effect.identity) != self.players.identity(slot)
            {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            if let Err(error) = effect.update_classic(player, mode, now, self.suicides.active(player) || self.chrono.stasis.owns_speed(player)) {
                if matches!(error.scope, Scope::Operation(_)) {
                    warnings.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
            if let Some(state) = &mut self.mutators {
                state.applied_notices(effect, mode, &mut notices);
            }
        }
        for notice in notices {
            self.announce_mutator(notice);
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    fn refresh_view(&mut self) {
        if !self.classic_round() {
            return;
        }
        let mode = self.controller.current_mode();
        let generation = self.controller.generation();
        let now = s2sdk::GetGameTime();
        let mut failure = None;
        let mut operation_faults = Vec::new();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout() || Some(effect.identity) != self.players.identity(slot) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            if let Err(error) = effect.release_inactive_weapon_gates(mode, generation, now)
                && error.scope != Scope::Cancelled
            {
                if matches!(error.scope, Scope::Operation(_)) {
                    operation_faults.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        let Some(mode) = mode else { return };
        let mut fan_presses = Vec::new();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout() || Some(effect.identity) != self.players.identity(slot) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            let update = (|| {
                if mode.fast_switch && effect.round == generation {
                    effect.update_fast_switch(player, |weapon| {
                        let [wood_primary, wood_secondary] = self.wood_build.deadlines(slot, weapon);
                        let [charge_primary, charge_secondary] = self.weapon_charge.deadlines(slot, weapon);
                        [charge_primary.or(wood_primary), charge_secondary.or(wood_secondary)]
                    })?;
                }
                effect.update_view(mode, now, generation)
            })();
            match update {
                Ok(Some(weapon)) => fan_presses.push((
                    PlayerTask {
                        player: effect.identity,
                        round: generation,
                    },
                    player,
                    weapon,
                )),
                Ok(None) => {}
                Err(error) if error.scope == Scope::Cancelled => {}
                Err(error) if matches!(error.scope, Scope::Operation(_)) => operation_faults.push(error),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            if effect.presentation_needs_update(mode, now) {
                self.engine_actions.push(EngineAction::Presentation(
                    PlayerTask {
                        player: effect.identity,
                        round: generation,
                    },
                    player,
                ));
            }
        }
        let fan = mode.knife_fan.filter(|_| active_combat_phase(self.controller.phase()));
        if let Some(error) = failure {
            self.handle_fault(error);
        }
        for error in operation_faults {
            self.handle_fault(error);
        }
        if let Some(settings) = fan {
            for (task, player, weapon) in fan_presses {
                match knife_fan::launches(player, weapon, settings, self.diagnostics()) {
                    Ok(launches) => self.engine_actions.extend(
                        self.projectiles
                            .queue_fan(task, player, launches)
                            .into_iter()
                            .map(EngineAction::Projectile),
                    ),
                    Err(error) => self.handle_fault(error),
                }
            }
        }
    }

    fn refresh_periodic_movement(&mut self) {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return;
        }
        let generation = self.controller.generation();
        let scale = self
            .periodic_movement
            .as_mut()
            .filter(|(round, _)| *round == generation)
            .and_then(|(_, movement)| {
                movement.update(s2sdk::GetGameTime(), &mut self.rng);
                movement.current()
            });
        let Some(scale) = scale else { return };
        let mut failure = None;
        let mut warnings = Vec::new();
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout() || Some(effect.identity) != self.players.identity(slot) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            if let Err(error) = effect.update_periodic_movement(
                scale,
                self.controller.current_mode().expect("active mode"),
                self.suicides.active(player) || self.chrono.stasis.owns_speed(player),
            ) {
                match error.scope {
                    Scope::Operation(_) => warnings.push(error),
                    Scope::Cancelled => {}
                    _ => {
                        failure = Some(error);
                        break;
                    }
                }
            }
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    fn announce_movement_controls(&self) {
        let Some(mode) = self.controller.current_mode() else { return };
        if mode.grapple.is_some() {
            self.broadcast("movement.grapple_help", &[]);
        }
        if mode.wall_hang {
            self.broadcast("movement.wall_hang_help", &[]);
        }
    }

    fn wall_hang_active(&self) -> bool {
        active_combat_phase(self.controller.phase())
            && self.faults.capabilities().wall_hang
            && self.controller.current_mode().is_some_and(|mode| mode.wall_hang)
    }

    fn refresh_movement(&mut self) {
        let enabled = self.wall_hang_active();
        let movement_requested = enabled || self.grapple_mode_active();
        let generation = self.controller.generation();
        let mut warnings = Vec::new();
        let mut failure = None;
        for effect in self.effects.values_mut() {
            let slot = effect.identity.slot;
            if effect.has_pending_loadout() || Some(effect.identity) != self.players.identity(slot) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.controllers.get(&slot) != Some(&player.controller_handle) || effect.identity.pawn_handle != player.pawn_handle as u32 {
                continue;
            }
            let result = if self.suicides.active(player) && (movement_requested || effect.temporary_movement_owner().is_some()) {
                effect.interrupt_temporary_movement()
            } else {
                effect.update_wall_hang(enabled)
            };
            if let Err(error) = result
                && error.scope != Scope::Cancelled
            {
                let error = error.context(format!("wall hang slot={slot} round={generation:?}"));
                if matches!(error.scope, Scope::Operation(_)) {
                    warnings.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    fn refresh_wall_hang_capability(&mut self) {
        if self.faults.capabilities().wall_hang || self.faults.recovery == Recovery::Stopped {
            return;
        }
        let mut reasons = Vec::new();
        if !wall_hang_capability(&mut reasons) || !self.faults.enable_wall_hang() {
            return;
        }
        self.capability_reasons.retain(|reason| !reason.starts_with("wall_hang:"));
        self.publish_capabilities();
        logging::event(
            LogLevel::Info,
            "capabilities",
            "event=capability_ready capability=wall_hang Wall hang is available after initializing the map movement receiver",
        );
    }

    pub(crate) fn interrupt_movement_for_impulse(&mut self, player: LivePlayer) -> Result<(), Fault> {
        if let Some(identity) = self
            .players
            .identity(player.slot)
            .filter(|identity| identity.pawn_handle == player.pawn_handle as u32)
        {
            self.cancel_grapple(identity, grapple::StopReason::Impulse);
        }
        let movement_requested = self.wall_hang_active() || self.grapple_mode_active();
        let Some(effect) = self.effects.get_mut(&player.slot).filter(|effect| {
            !effect.has_pending_loadout()
                && effect.identity.pawn_handle == player.pawn_handle as u32
                && Some(effect.identity) == self.players.identity(player.slot)
                && self.controllers.get(&player.slot) == Some(&player.controller_handle)
                && effect.round == self.controller.generation()
        }) else {
            return Ok(());
        };
        if effect.temporary_movement_owner().is_none() && !movement_requested {
            return Ok(());
        }
        effect.interrupt_temporary_movement()
    }

    fn send_welcomes(&mut self) {
        if !self.classic_enabled() {
            self.welcomes.clear();
            return;
        }
        let now = s2sdk::GetGameTime();
        for (identity, due) in std::mem::take(&mut self.welcomes) {
            if !self.players.validates_connection(identity)
                || !s2sdk::IsClientInGame(identity.slot)
                || self.controllers.get(&identity.slot) != Some(&s2sdk::PlayerSlotToEntHandle(identity.slot))
            {
                continue;
            }
            if now < due {
                self.welcomes.push((identity, due));
                continue;
            }
            if !s2sdk::IsFakeClient(identity.slot) {
                self.say(identity.slot, "welcome", &[("version", funrounds_core::VERSION)]);
            }
        }
    }

    pub fn action_valid(&self, action: &EngineAction) -> bool {
        match action {
            EngineAction::GroundKnives(batch) => {
                self.effects_ready
                    && self.world_item_epoch() == batch.map_epoch
                    && matches!(self.controller.phase(), Phase::Preparing | Phase::Running)
                    && self
                        .players
                        .validates(batch.task, self.controller.generation(), batch.player.pawn_handle as u32)
                    && self.controllers.get(&batch.player.slot) == Some(&batch.player.controller_handle)
                    && LivePlayer::resolve(batch.player.slot) == Some(batch.player)
            }
            EngineAction::RandomGrenadeFuse(action) => self.random_grenade_fuse_action_valid(*action),
            EngineAction::RandomFuseRelease(action) => self.random_fuse_release_current(*action),
            EngineAction::GrenadeRain(action) => self.grenade_rain_action_valid(*action),
            EngineAction::WoodBuild(round, _) => *round == self.controller.generation() && self.wood_settings().is_some(),
            EngineAction::Composed(action) => self.composed_action_valid(action),
            EngineAction::Shooting(action) => self.shooting_action_valid(action),
            EngineAction::Stasis(finish) => self.stasis_finish_current(*finish),
            EngineAction::KnifeParry(action) => self.knife_parry_action_current(action),
            EngineAction::Recipe(context) => context.current(self),
            EngineAction::LethalRecipe(work) => work.current(self),
            EngineAction::Proximity(action) => self.proximity_action_valid(*action),
            EngineAction::GrenadeGuidance(action) => self.grenade_guidance_action_valid(*action),
            EngineAction::GrenadeGuidanceFuseRestore(action) => self.grenade_guidance_fuse_restore_action_valid(*action),
            EngineAction::Grapple(action) => self.grapple_action_valid(action),
            EngineAction::Shockwave(action) => self.shockwave_action_valid(*action),
            EngineAction::Teamkill(action) => self.teamkill_action_valid(*action),
            EngineAction::PotatoMine(blast) => self.potato_blast_current(*blast),
            EngineAction::GrenadeLauncher(shot) => self.launcher_current(*shot),
            EngineAction::Rollback(task, player) => {
                self.players.identity(player.slot) == Some(task.player)
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && task.player.pawn_handle == player.pawn_handle as u32
                    && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            }
            EngineAction::SettleLoadout(task, player, handle) => {
                let expected_team = self
                    .effects
                    .get(&player.slot)
                    .filter(|effect| effect.identity == task.player && effect.round == task.round && effect.has_pending_loadout())
                    .and_then(Effect::pending_loadout_confirmation)
                    .filter(|pending| pending.handle == *handle)
                    .map(|pending| pending.team)
                    .or_else(|| {
                        self.settling_loadouts
                            .iter()
                            .find(|(queued, queued_handle, _)| queued == task && queued_handle == handle)
                            .map(|(_, _, team)| *team)
                    });
                self.classic_round()
                    && self.players.validates(*task, self.controller.generation(), player.pawn_handle as u32)
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && self.controllers.get(&player.slot) == Some(&player.controller_handle)
                    && expected_team == Some(s2sdk::GetClientTeam(player.slot) as i32)
            }
            EngineAction::Loadout(task, player, _) | EngineAction::Upgrade(task, player, _) | EngineAction::Presentation(task, player) => {
                self.classic_round()
                    && self.players.validates(*task, self.controller.generation(), player.pawn_handle as u32)
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            }
            EngineAction::Suicide(action) => self.suicide_action_current(action),
            EngineAction::WeaponChargeFeedback(action) => self.charge_feedback_current(action),
            EngineAction::Combat(action) => self.combat_action_current(action),
            EngineAction::Hud(generation) => *generation == self.controller.generation(),
            EngineAction::Projectile(action) => {
                self.projectiles.action_current(*action)
                    && match action.kind {
                        crate::projectiles::ActionKind::SpawnKnife { task, player, fan } => {
                            self.effects_ready
                                && active_combat_phase(self.controller.phase())
                                && match fan {
                                    Some(fan) => {
                                        self.controller.current_mode().is_some_and(|mode| mode.knife_fan.is_some())
                                            && s2sdk::GetClientActiveWeapon(player.slot) == fan.weapon
                                            && s2sdk::IsValidEntHandle(fan.weapon)
                                            && s2sdk::GetEntityOwner(fan.weapon) == player.pawn_handle
                                    }
                                    None => self.throwing_knives_allowed(player),
                                }
                                && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
                                && LivePlayer::resolve(player.slot) == Some(player)
                        }
                        crate::projectiles::ActionKind::Remove { .. } => true,
                    }
            }
            EngineAction::HostageRescue(action) => {
                self.hostage_rescue_touch_enabled()
                    && self.controller.phase() == Phase::Running
                    && self
                        .players
                        .validates(action.task, self.controller.generation(), action.player.pawn_handle as u32)
                    && self.controllers.get(&action.player.slot) == Some(&action.player.controller_handle)
                    && LivePlayer::resolve(action.player.slot) == Some(action.player)
                    && crate::touch::owns_rescue_zone(action.trigger)
                    && matches!(s2sdk::GetClientTeam(action.player.slot) as i32, 2 | 3)
                    && self.hostage_rescue.eligible_hostage(action.trigger, action.player) == Some(action.hostage)
            }
            EngineAction::Bomb(action) => self.bombs.action_valid(*action, self.controller.generation(), &self.players),
            EngineAction::Chicken(action) => self.chickens_action_current(action),
            EngineAction::Afterburn(action) => self.afterburn_action_current(action),
            EngineAction::Healthshot(action) => self.healthshot_action_current(action),
            EngineAction::Equipment(action) => {
                self.equipment_lifecycle.current(*action)
                    && match action {
                        equipment::Action::Refill(refill) => {
                            self.effects_ready
                                && self.controller.phase() != Phase::Idle
                                && self.controller.current_mode().is_some_and(|mode| mode.replenish.contains(&refill.kind))
                                && self
                                    .players
                                    .validates(refill.task, self.controller.generation(), refill.player.pawn_handle as u32)
                                && self.controllers.get(&refill.player.slot) == Some(&refill.player.controller_handle)
                                && self
                                    .effects
                                    .get(&refill.player.slot)
                                    .is_some_and(|effect| effect.identity == refill.task.player)
                                && LivePlayer::resolve(refill.player.slot) == Some(refill.player)
                        }
                        equipment::Action::Remove { .. } => true,
                    }
            }
            EngineAction::ProjectileImpact(_) => true,
            EngineAction::Respawn(action) => self.respawn_action_current(action),
            EngineAction::Football(action) => {
                self.football.action_current(
                    *action,
                    self.controller.generation(),
                    self.classic_enabled() && self.controller.phase() == Phase::Running,
                ) && match action {
                    football::Action::Carry { motion, .. } => motion.holder().is_none_or(|holder| {
                        self.combat_task(holder.player) == Some(holder.task) && LivePlayer::resolve(holder.player.slot) == Some(holder.player)
                    }),
                    _ => true,
                }
            }
            EngineAction::FootballGoal(round, _) => {
                self.classic_enabled()
                    && self.controller.phase() == Phase::Running
                    && self.controller.generation() == *round
                    && self.football.goal_claimed(*round)
            }
            EngineAction::EndRound(round, _) => {
                self.controller.phase() == Phase::Running && self.controller.generation() == *round && self.team_match.is_some()
            }
        }
    }

    pub(crate) fn cancel_football_action(&mut self, action: football::Action) {
        self.football.cancel(action);
    }

    pub(crate) fn finish_football_action(&mut self, action: football::Action, result: Result<football::Outcome, String>) {
        if let Err(error) = self.football.finish(action, result) {
            self.handle_fault(Fault::mechanism(Mechanism::Football, error));
        }
    }

    pub(crate) fn take_football_cleanup(&mut self) -> Option<football::Action> {
        self.football.cleanup_action()
    }

    fn c4_defuse_wanted(&self) -> bool {
        self.controller.enabled() && self.faults.capabilities().c4_defuse_access
    }

    fn restore_c4_defuse(&mut self) {
        if let Err(fault) = self.c4_access.defuse(false) {
            self.record_fault(fault);
        }
    }

    fn sync_c4_access(&mut self) {
        if self.c4_defuse_wanted()
            && let Err(fault) = self.c4_access.defuse(true)
        {
            self.handle_fault(fault);
        }
        let block = self.classic_enabled()
            && self.faults.capabilities().block_c4_plant
            && self.controller.current_mode().is_some_and(|mode| mode.block_c4_plant);
        if let Err(fault) = self.c4_access.plant(block) {
            self.handle_fault(fault);
        }
    }

    fn update_football(&mut self, now: f64) -> Option<EngineAction> {
        let round = self.controller.generation();
        if self.classic_enabled()
            && self.controller.phase() == Phase::Running
            && let Some(settings) = self.controller.current_mode().and_then(|mode| mode.football.as_ref())
        {
            match self
                .football
                .update(round, settings, self.controller.map_name(), now, &self.players, &mut self.rng)
            {
                Ok(Some(football::Event::Action(action))) => return Some(EngineAction::Football(action)),
                Ok(Some(football::Event::Goal(team))) => {
                    let reason = if team == 2 {
                        s2sdk::CSRoundEndReason::TerroristWin
                    } else {
                        s2sdk::CSRoundEndReason::CTWin
                    };
                    return Some(EngineAction::FootballGoal(round, reason));
                }
                Ok(None) => return None,
                Err(error) => self.handle_fault(Fault::mechanism(Mechanism::Football, error)),
            }
        }
        self.take_football_cleanup().map(EngineAction::Football)
    }

    pub fn cancel_bomb_action(&mut self, action: crate::bombs::Action) {
        self.bombs.action_cancelled(action);
    }

    pub fn finish_equipment_action(&mut self, action: equipment::Action, result: equipment::ActionResult) {
        let removed_entity = matches!(&action, equipment::Action::Remove { .. });
        if !self.action_valid(&EngineAction::Equipment(action)) {
            self.equipment_lifecycle.cancel_action(action);
        }
        match self.equipment_lifecycle.finish(action, result) {
            Ok(completion) => {
                if let Some((task, kind)) = completion.applied_refill {
                    self.player_operation_recovered(task.player, "grenade_refill", Some(kind));
                }
                if let Some((task, id)) = completion.next_tick {
                    self.queue(task.player, s2sdk::GetGameTickCount(), PendingAction::Grenade(id));
                }
                if let Some(diagnostic) = completion.diagnostic {
                    logging::event(LogLevel::Debug, "equipment", &diagnostic);
                }
            }
            Err(error) => self.handle_fault(error),
        }
        if removed_entity {
            for effect in self.effects.values_mut() {
                effect.advance_loadout_rollback(&self.equipment_lifecycle);
            }
            self.retry_retired_effects();
        }
    }

    pub fn take_equipment_cleanup(&mut self) -> Vec<equipment::Action> {
        let actions = self.equipment_lifecycle.cleanup_actions();
        for effect in self.effects.values_mut() {
            effect.advance_loadout_rollback(&self.equipment_lifecycle);
        }
        actions
    }

    pub fn finish_bomb_action(&mut self, action: crate::bombs::Action, result: Result<crate::bombs::ActionResult, Fault>) {
        let accept = self.action_valid(&EngineAction::Bomb(action));
        if let Err(error) = self.bombs.action_finished(action, result, accept) {
            self.handle_fault(error);
        }
        self.restore_completed_native_bomb_scales();
        if let Some((bomb, chicken, scale)) = self.bombs.take_chicken_model_scale_candidate()
            && self.controller.enabled()
            && let Err(error) = self.public_properties.scale_chicken_bomb(bomb, chicken, scale, &mut self.rng)
        {
            self.record_fault(Fault::operation("bombs.model_scale", error.to_string()));
        }
    }

    pub(crate) fn prepare_bomb_action_scales(&mut self, action: crate::bombs::Action) -> bool {
        // Detaching preserves world scale; restore the parent while the C4 is still attached.
        action
            .cleanup_chicken()
            .is_none_or(|chicken| self.public_properties.restore_model_scale(chicken))
    }

    pub fn prepare_carrier_disconnect(&mut self, slot: i32) -> Option<crate::bombs::Action> {
        let player = LivePlayer::resolve_present(slot)?;
        // Death retires the effect life, but cleanup must still release that connection's native pawn.
        self.players.connection_identity(slot)?;
        if self.controllers.get(&slot) != Some(&player.controller_handle) {
            return None;
        }
        self.bombs.prepare_carrier_disconnect(self.controller.generation(), player)
    }

    pub fn take_bomb_actions(&mut self) -> Vec<crate::bombs::Action> {
        self.bombs.take_actions()
    }

    pub fn take_prestart_context(&mut self) -> Option<(i32, bool)> {
        self.prestart_context.take()
    }

    pub fn finish_round_prestart(&mut self, (tick, warmup): (i32, bool)) {
        if let Err(fault) = self.bombs.refresh_prestart_retirements() {
            self.handle_fault(fault);
        }
        self.bombs.finish_round_prestart_cleanup();
        if warmup && self.controller.phase() == Phase::Warmup {
            self.cleanup_effects(false);
            self.restore_team_names();
            self.controller.stop_warmup();
            self.round = None;
            self.prestarted_round = None;
            self.warmup_activation_pending = self.warmup_active;
        }
        self.finish_round_transition_recovery();
        if tick < 0 || warmup {
            self.prestarted_round = None;
            return;
        }
        self.refresh_wall_hang_capability();
        self.refresh_grapple_capability();
        let key = self.controller.round_key(tick as u64);
        let ready_for_prestart_selection = self.effects_ready
            || (self.faults.recovery == Recovery::Ready
                && self.cleanup_complete_for_round_transition_without_bombs()
                && self.bombs.prestart_removals_ready());
        if self.select_round(key, warmup, ready_for_prestart_selection) {
            self.prestarted_round = Some(key);
            if let Err(error) = self.parameters.apply_prestart_purchase(self.controller.current_mode()) {
                self.handle_fault(error);
            }
        }
    }

    fn confirm_prestarted_round_reset(&mut self) -> bool {
        if let Err(fault) = self.bombs.confirm_prestart_removals_after_round_reset() {
            self.handle_fault(fault);
        }
        self.effects_ready = self.faults.recovery == Recovery::Ready
            && self.cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs()
            && self.bombs.is_clean();
        self.effects_ready
    }

    pub fn take_bomb_explosion(&mut self) -> Option<crate::bombs::Explosion> {
        self.bombs.take_explosion(self.controller.generation())
    }

    fn restore_completed_native_bomb_scales(&mut self) {
        for handle in self.bombs.take_native_model_scale_restores() {
            self.public_properties.restore_model_scale(handle);
        }
    }

    fn warmup_activation_available(&self) -> bool {
        self.controller.warmup_available()
    }

    pub fn finish_bomb_explosion(&mut self, explosion: crate::bombs::Explosion, temporary: i32, result: Result<(), Fault>) {
        if self.bombs.finish_explosion(explosion, temporary)
            && let Err(error) = result
        {
            self.handle_fault(error);
        }
    }

    pub fn blocks_native_bomb_damage(&self, inflictor: i32) -> bool {
        self.bombs.blocks_native_explosion(inflictor)
    }

    fn sync_player_ground_support(&mut self, tick: i32) {
        let active = tick >= 0
            && self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self.controller.current_mode().is_some_and(|mode| mode.player_ground_as_world);
        if let Err(error) = self.player_ground_support.apply_player_ground_support(active) {
            self.handle_fault(error);
        }
    }

    #[cfg(test)]
    pub fn update(&mut self) -> Vec<EngineAction> {
        self.update_with_spawned_entities(Vec::new())
    }

    pub(crate) fn update_with_spawned_entities(&mut self, spawned_entities: Vec<proximity::SpawnObservation>) -> Vec<EngineAction> {
        self.update_healthshot();
        if let Some(feedback) = self.preferences.as_mut().map(crate::preferences::Preferences::check_worker) {
            use crate::preferences::{WorkerFeedback, authenticated_id};
            for event in feedback {
                match event {
                    WorkerFeedback::Cycle { slot, id, result } => {
                        if authenticated_id(slot) == Some(id) && self.controllers.get(&slot) == Some(&s2sdk::PlayerSlotToEntHandle(slot)) {
                            crate::i18n::send_chat(slot, &self.knock_feedback(slot, result));
                        }
                    }
                    WorkerFeedback::Failure { id: Some(id), error } => {
                        if let Some(slot) = (0..s2sdk::GetMaxClients()).find(|slot| authenticated_id(*slot) == Some(id)) {
                            self.record_fault(Fault::operation_for_slot(
                                "preferences.save",
                                slot,
                                format!("Latest choice retained for retry: {error}"),
                            ));
                            self.say(slot, "preference.save_failed", &[("error", &error)]);
                        } else {
                            self.record_fault(Fault::operation("preferences.save", format!("Latest choice retained for retry: {error}")));
                        }
                    }
                    WorkerFeedback::Failure { id: None, error } => {
                        self.record_fault(Fault::operation("preferences.load", error));
                    }
                }
            }
        }
        let tick = self.observe_tick(None, None);
        if self
            .controller
            .current_mode()
            .is_some_and(|mode| mode.grenade_launcher.is_some() || mode.triggers.recipe_ids().next().is_some())
        {
            let now = s2sdk::GetGameTime();
            let faults: Vec<_> = self
                .effects
                .values_mut()
                .filter_map(|effect| effect.expire_recipe_holds(now).err())
                .collect();
            for fault in faults {
                self.handle_fault(fault);
            }
        }
        self.restore_death_ragdoll_gates();
        self.night_vision.update();
        if tick >= 0 {
            self.sync_c4_access();
        }
        let reverse = (tick >= 0 && self.classic_enabled() && active_combat_phase(self.controller.phase()))
            .then(|| self.controller.current_mode().and_then(|mode| mode.ground_reverse))
            .flatten();
        if let Err(error) = self.ground_reverse.apply(reverse) {
            self.handle_fault(error);
        }
        self.sync_player_ground_support(tick);
        self.apply_pending_takeovers(tick);
        let air_strafe = tick >= 0 && self.air_strafe_active();
        if let Err(error) = self.air_strafe.apply(air_strafe) {
            self.handle_fault(error);
        }
        let pose_motion = tick >= 0 && (self.chicken_motion_active() || self.mutators.as_ref().is_some_and(|state| state.needs_input_gate));
        if let Err(error) = self.pose_motion.apply_pose(pose_motion) {
            self.handle_fault(error);
        }
        let player_bunnyhop = tick >= 0 && self.player_bunnyhop_active();
        if let Err(error) = self.player_bunnyhop.apply_player_bunnyhop(player_bunnyhop) {
            self.handle_fault(error);
        }
        self.release_chicken_use_buttons();
        self.combat.expire_combat_receipts(tick, &self.players);
        self.ordinary_chickens
            .expire_chicken_blast_kills(tick, self.controller.generation(), &self.players);
        self.recover_incomplete_effects();
        if self.effects_ready {
            self.retry_retired_effects();
        }
        if !self.ammo_settlement_active() {
            self.retry_ammo_restores();
        }
        let warmup = game::warmup();
        self.sync_warmup(warmup, tick, None);
        if let Err(fault) = self.sync_recoil_impulse() {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.sync_team_flash() {
            self.handle_fault(fault);
        }
        self.arm_death_explosives();
        let world_scale = self
            .controller
            .current_mode()
            .map_or_else(funrounds_core::WorldScale::default, |mode| mode.world_scale);
        let now = s2sdk::GetGameTime();
        self.public_properties.configure_world_scale(world_scale);
        self.public_properties
            .expire_body_scales(now, &self.players, self.controller.generation(), self.recipe_mode().is_some());
        self.public_properties
            .update(self.controller.enabled(), &self.players, self.controller.generation(), &mut self.rng);
        if self.warmup_active && self.controller.phase() == Phase::Warmup && !self.warmup_activation_pending && self.effects_ready && tick >= 0 {
            self.reconcile_warmup_players(tick);
        }
        self.update_proximity_with_spawned_entities(tick, &spawned_entities);
        self.update_teamkills();
        self.settle_shooting(tick);
        self.update_composed(f64::from(now), tick);
        self.update_afterburns(f64::from(now));
        self.update_grenade_rain(f64::from(now));
        let reload_policy = if self.classic_enabled() && active_combat_phase(self.controller.phase()) {
            self.controller
                .current_mode()
                .map_or(reload_sync::Policy::OFF, |mode| reload_sync::Policy {
                    synchronize: mode.reload_sync,
                    allow_full_magazine: mode.allow_full_magazine_reload,
                })
        } else {
            reload_sync::Policy::OFF
        };
        if let Err(fault) = self.reload_sync.apply(reload_policy) {
            self.handle_fault(fault);
        }
        let states = self.hud_running();
        let hud = self.hud.due(now, states).then(|| EngineAction::Hud(self.controller.generation()));
        let mut actions = self
            .take_afterburn_cleanup()
            .into_iter()
            .map(|handle| EngineAction::Afterburn(afterburn::Action::Remove(handle)))
            .collect::<Vec<_>>();
        self.suicides.feedback.expire(now);
        actions.extend(
            self.take_suicide_feedback_cleanup()
                .into_iter()
                .map(|handle| EngineAction::Suicide(suicide::Action::RemoveFeedback(handle))),
        );
        self.leave_chicken.expire(now);
        actions.extend(
            self.take_chicken_cleanup()
                .into_iter()
                .map(|handle| EngineAction::Chicken(chickens::Action::Remove(handle))),
        );
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.poll_chickens());
        self.collect_knife_parry(now, tick, &mut actions);
        self.queue_chicken_population();
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.take_rollbacks());
        actions.extend(self.apply_pending(tick));
        actions.extend(self.pending_loadout_settlement_actions(tick));
        self.queue_c4_assignment();
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.update_suicides(tick));
        if let Err(fault) = self.update_boss_evolution(now) {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_boss_battle(now) {
            self.handle_fault(fault);
        }
        self.refresh_translucent();
        self.refresh_combat();
        self.refresh_classic(None);
        self.refresh_view();
        if self.wood_settings().is_some() {
            actions.push(EngineAction::WoodBuild(self.controller.generation(), now));
        } else if !self.wood_build.is_clean() {
            self.wood_build.clear();
        }
        actions.extend(self.update_potato_mines(tick, now));
        actions.extend(self.update_launcher(now, tick));
        self.refresh_periodic_movement();
        self.refresh_movement();
        self.observe_grapple_buttons(tick);
        actions.extend(std::mem::take(&mut self.engine_actions));
        self.update_money_income();
        self.send_welcomes();
        let bomb_settings = self.controller.current_mode().and_then(|mode| mode.bomb.as_ref());
        let bounce_available = self.controller.enabled() && self.faults.capabilities().bomb_bounce;
        let bomb_update = self.bombs.update(
            bomb_settings,
            bounce_available,
            self.controller.generation(),
            &self.players,
            &mut self.rng,
        );
        self.restore_completed_native_bomb_scales();
        if let Some(handle) = self.bombs.take_native_model_scale_candidate()
            && bomb_update.is_ok()
            && self.controller.enabled()
        {
            self.public_properties
                .scale_model(handle, public_properties::ScaleKind::PlantedC4, world_scale.planted_c4, &mut self.rng);
        }
        if let Err(error) = bomb_update {
            self.handle_fault(error);
        }
        actions.extend(hud);
        actions.extend(self.take_equipment_cleanup().into_iter().map(EngineAction::Equipment));
        actions.extend(std::mem::take(&mut self.impacts).into_iter().map(EngineAction::ProjectileImpact));
        actions.extend(self.bombs.take_actions().into_iter().map(EngineAction::Bomb));
        self.combat.collect_reflections(tick, &mut actions);
        self.update_chicken_digestion(f64::from(now));
        self.combat.collect_delayed_damage(now, &mut actions);
        if active_combat_phase(self.controller.phase()) {
            if self.controller.current_mode().is_some_and(|mode| mode.dodgeball) {
                let touches = self.projectiles.discover_decoys(now, self.controller.generation(), &self.players);
                for handle in touches {
                    if let Err(error) = self.projectiles.register_dodgeball_touch(handle) {
                        self.handle_fault(Fault::mechanism(Mechanism::Dodgeball, error));
                        break;
                    }
                }
            }
            if self.throwing_knives_active() {
                actions.extend(
                    self.projectiles
                        .take_due_knives(tick, self.controller.generation(), &self.players)
                        .into_iter()
                        .map(EngineAction::Projectile),
                );
            }
            self.projectiles.sweep(now, self.controller.generation(), &self.players);
            self.projectiles.update_trails();
        }
        actions.extend(self.take_projectile_cleanup().into_iter().map(EngineAction::Projectile));
        if let Some(result) = self.team_match.as_mut().and_then(|game| game.finish(now)) {
            let reason = match result.winner {
                Some(2) => s2sdk::CSRoundEndReason::TerroristWin,
                Some(3) => s2sdk::CSRoundEndReason::CTWin,
                _ => s2sdk::CSRoundEndReason::Draw,
            };
            let t = result.scores[0].to_string();
            let ct = result.scores[1].to_string();
            self.broadcast("team.finished", &[("t", &t), ("ct", &ct)]);
            self.respawning.clear_respawns();
            actions.push(EngineAction::EndRound(self.controller.generation(), reason));
        }
        actions.extend(self.update_football(f64::from(now)));
        if let Err(fault) = self.update_chrono(now) {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_stasis(now, &mut actions) {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.sync_stasis_render() {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_weapon_charge(now, tick) {
            self.handle_fault(fault);
        }
        self.weapon_charge.collect_feedback_actions(&mut actions);
        self.update_recipes(now, tick, &mut actions);
        self.collect_respawn_actions(now, &mut actions);
        actions
    }

    pub fn take_weapon_charge_feedback_cleanup(&mut self) -> Vec<i32> {
        self.weapon_charge.take_feedback_cleanup()
    }

    fn update_money_income(&mut self) {
        let Some((generation, income, due)) = self.money_income else { return };
        if !active_combat_phase(self.controller.phase()) || self.controller.generation() != generation {
            self.money_income = None;
            return;
        }
        let now = s2sdk::GetGameTime();
        if !now.is_finite() {
            self.handle_fault(Fault::mechanism(Mechanism::Money, "game time is not finite during money income"));
            return;
        }
        if now < due {
            return;
        }
        let Some(next_due) = funrounds_core::next_money_income_due(income.interval, due, now) else {
            self.handle_fault(Fault::mechanism(Mechanism::Money, "money income schedule could not advance"));
            return;
        };
        self.money_income = Some((generation, income, next_due));
        let mut players = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|player| matches!(s2sdk::GetClientTeam(player.slot) as i32, 2 | 3))
            .peekable();
        if players.peek().is_none() {
            return;
        }
        let limit = match crate::cash::reward_limit() {
            Ok(limit) => limit,
            Err(error) => {
                self.handle_fault(error);
                return;
            }
        };
        for player in players {
            if let Err(error) = crate::cash::grant_income(player, income.amount, limit) {
                self.record_fault(error);
            }
        }
    }

    fn apply_money_floor(&mut self, floor: u32) -> Result<(), Fault> {
        let mut slots = (0..s2sdk::GetMaxClients())
            .filter(|&slot| s2sdk::IsClientInGame(slot) && matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3))
            .peekable();
        if slots.peek().is_none() {
            return Ok(());
        }
        let limit = crate::cash::reward_limit()?;
        for slot in slots {
            if let Err(error) = crate::cash::raise_to_floor(slot, floor, limit) {
                self.record_fault(error);
            }
        }
        Ok(())
    }

    fn start_money_income(&mut self) {
        self.money_income = None;
        let Some(income) = self.controller.current_mode().and_then(|mode| mode.money_income) else {
            return;
        };
        let now = s2sdk::GetGameTime();
        let due = now + income.interval;
        if now.is_finite() && due.is_finite() {
            self.money_income = Some((self.controller.generation(), income, due));
        } else {
            self.handle_fault(Fault::mechanism(Mechanism::Money, "money income schedule is not finite"));
        }
    }

    fn start_periodic_movement(&mut self) {
        self.periodic_movement = None;
        let Some((speed, gravity)) = self
            .controller
            .current_mode()
            .map(|mode| (mode.periodic_speed.clone(), mode.periodic_gravity.clone()))
        else {
            return;
        };
        if speed.is_none() && gravity.is_none() {
            return;
        }
        match funrounds_core::PeriodicMovement::start(s2sdk::GetGameTime(), speed, gravity) {
            Ok(movement) => self.periodic_movement = Some((self.controller.generation(), movement)),
            Err(error) => self.handle_fault(Fault::mechanism(Mechanism::PeriodicMovement, error)),
        }
    }

    fn observe_tick(&mut self, event: Option<&str>, spawn_slot: Option<i32>) -> i32 {
        let tick = s2sdk::GetGameTickCount();
        let previous = self.last_tick;
        if observe_lifecycle_tick(&mut self.last_tick, tick, event) {
            self.finish_round_log("map_changed");
            self.round_log.last_start = None;
            logging::event(
                LogLevel::Info,
                "lifecycle",
                &format!("game lifecycle tick moved backwards previous={previous:?} current={tick}; discarding map state"),
            );
            // The new map may reuse old handles; old pawn properties no longer belong to us.
            self.third_person_map_detach_pending = true;
            if let Err(error) = self.retry_third_person_map_detach() {
                // Old-map native targets may still point at entities that will be reused.
                self.record_fault(Fault::global(error));
            }
            discard_map_effects(&mut self.effects, &mut self.retired_effects);
            self.death_presentation.discard_map();
            self.public_properties.discard_map_state();
            self.ordinary_chickens.discard_map_state();
            if let Err(fault) = self.bombs.discard_map_state() {
                self.record_fault(fault);
            }
            self.restore_c4_defuse();
            self.football.discard_map();
            self.chrono.discard_map();
            self.rewind.clear();
            self.recipe_hurt.clear();
            self.recipes.clear();
            self.leave_chicken = leave_chicken::State::default();
            self.weapon_charge.discard_map();
            self.projectiles.discard_map_state();
            self.clear_regions_round();
            self.regions.reset_trampoline_layout();
            self.wood_build = Default::default();
            self.afterburns.discard_map_state();
            self.composed = composed::State::default();
            self.night_vision.discard_map_state();
            self.ghost.discard_map_state();
            self.identification.discard_map_state();
            self.suicides.discard_map_state();

            self.equipment_lifecycle.discard_map_state();
            self.proximity = proximity::State::default();
            self.impacts.clear();
            self.pending_takeovers.clear();
            self.players.clear();
            self.controllers.clear();
            self.discard_grapple_map_state();
            self.welcomes.clear();
            self.preferences.as_mut().expect("preferences active").clear_sessions();
            self.last_name = None;
            self.restore_team_names();
            self.cleanup_effects(false);
            self.round_transition_waiting = false;
            self.controller.reset();
            self.round = None;
            self.prestarted_round = None;
            self.warmup_active = false;
            self.warmup_activation_pending = false;
            self.warmup_round_faulted = false;
        }
        self.sync_warmup(game::warmup(), tick, spawn_slot);
        tick
    }

    fn sync_warmup(&mut self, state: Option<bool>, tick: i32, spawn_slot: Option<i32>) {
        if state != Some(true) {
            if state == Some(false) {
                self.warmup_round_faulted = false;
            }
            if self.warmup_active {
                self.warmup_active = false;
                self.warmup_activation_pending = false;
                if self.controller.phase() == Phase::Warmup {
                    self.cleanup_effects(false);
                    self.restore_team_names();
                    self.controller.stop_warmup();
                    self.round = None;
                    self.prestarted_round = None;
                    self.finish_recovery();
                }
            } else if state.is_none() && self.controller.phase() != Phase::Idle && self.controller.phase() != Phase::Warmup {
                self.cleanup_effects(false);
                self.restore_team_names();
                self.controller.clear_active_round();
                self.round = None;
                self.prestarted_round = None;
                self.finish_recovery();
            }
            return;
        }

        if self.warmup_round_faulted {
            return;
        }

        if self.controller.phase() == Phase::Idle && self.controller.enabled() && self.effects_ready && tick >= 0 {
            let warmup = self
                .controller
                .config()
                .and_then(|config| config.warmup.as_ref())
                .filter(|warmup| warmup.enabled);
            let wall_hang = warmup.is_some_and(|warmup| warmup.mode.wall_hang);
            let grapple = warmup.is_some_and(|warmup| warmup.mode.grapple.is_some());
            let weapon_charge = warmup.is_some_and(|warmup| warmup.mode.weapon_charge.is_some());
            if wall_hang {
                self.refresh_wall_hang_capability();
            }
            if grapple {
                self.refresh_grapple_capability();
            }
            if weapon_charge {
                self.refresh_weapon_charge_capability();
            }
        }

        if !self.warmup_active {
            self.warmup_active = true;
            self.warmup_activation_pending = true;
        } else if warmup_reactivation_needed(
            state,
            self.warmup_active,
            self.controller.phase(),
            self.warmup_activation_pending,
            self.warmup_activation_available(),
        ) {
            logging::event(
                LogLevel::Debug,
                "round",
                "event=warmup_reactivated Reactivating after a gameplay state reset",
            );
            self.warmup_activation_pending = true;
        }
        if self.controller.phase() == Phase::Warmup {
            if self.warmup_activation_pending && self.effects_ready && tick >= 0 {
                self.activate_warmup(tick, spawn_slot);
                self.warmup_activation_pending = false;
            }
            return;
        }
        if !self.warmup_activation_pending {
            return;
        }

        if self.controller.phase() != Phase::Idle || self.round.is_some() || self.prestarted_round.is_some() {
            self.cleanup_effects(false);
            self.restore_team_names();
            self.controller.clear_active_round();
            self.round = None;
            self.prestarted_round = None;
            self.finish_recovery();
        }
        if !self.effects_ready || tick < 0 {
            return;
        }
        if !self.controller.start_warmup() {
            self.warmup_activation_pending = false;
            return;
        }
        if self.effects_ready && tick >= 0 {
            self.activate_warmup(tick, spawn_slot);
            self.warmup_activation_pending = false;
        }
    }

    fn activate_warmup(&mut self, tick: i32, skip_spawn: Option<i32>) {
        let Some(mode) = self.controller.current_mode().cloned() else { return };
        self.equipment = roll_round_equipment(&mode, &mut self.rng);
        if self.diagnostics() {
            logging::event(
                LogLevel::Debug,
                "equipment",
                &format!("event=warmup_equipment equipment={:?}", self.equipment),
            );
        }
        if let Err(error) = self
            .parameters
            .apply(&mode)
            .and_then(|()| self.identification.apply(mode.hide_player_identification))
        {
            self.handle_fault(error);
            return;
        }
        if let Err(fault) = self.sync_team_flash() {
            self.handle_fault(fault);
            return;
        }
        if let Err(fault) = self.sync_weapon_charge_hook() {
            self.handle_fault(fault);
            return;
        }
        self.respawning.start_wave(mode.respawn);
        if mode.dodgeball {
            self.projectiles.baseline_decoys();
        }
        if let Some(floor) = mode.round_money_floor
            && let Err(error) = self.apply_money_floor(floor)
        {
            self.handle_fault(error);
            return;
        }
        self.start_money_income();
        self.start_periodic_movement();
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) || !matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3) {
                continue;
            }
            if LivePlayer::resolve(slot).is_some() {
                if Some(slot) != skip_spawn {
                    self.spawn(slot, tick, true);
                }
            } else if let Some(respawn) = mode.respawn {
                self.queue_respawn(slot, respawn);
            }
        }
        self.queue_c4_assignment();
        self.announce_movement_controls();
    }

    fn reconcile_warmup_players(&mut self, tick: i32) {
        let respawn = self.controller.current_mode().and_then(|mode| mode.respawn);
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) {
                continue;
            }
            let team = s2sdk::GetClientTeam(slot) as i32;
            if !matches!(team, 2 | 3) {
                continue;
            }
            self.connect(slot);
            if let Some(player) = LivePlayer::resolve(slot) {
                if self.warmup_loadout_needed(player) {
                    self.spawn(slot, tick, true);
                }
            } else if let Some(respawn) = respawn {
                self.queue_respawn(slot, respawn);
            }
        }
    }

    fn warmup_loadout_needed(&self, player: LivePlayer) -> bool {
        let identity = self.players.identity(player.slot);
        let generation = self.controller.generation();
        let effect_applied = identity.is_some_and(|identity| {
            self.equipment_lifecycle.birth_aborted(PlayerTask {
                player: identity,
                round: generation,
            }) || self
                .effects
                .get(&player.slot)
                .is_some_and(|effect| effect.identity == identity && effect.round == generation)
        });
        let loadout_pending = identity.is_some_and(|identity| {
            let task = PlayerTask {
                player: identity,
                round: generation,
            };
            self.pending
                .iter()
                .any(|(pending, _, action)| *pending == task && *action == PendingAction::Loadout)
        });
        warmup_spawn_needed(identity, player, effect_applied, loadout_pending)
    }

    fn bind_pending_spawn(&mut self, task: PlayerTask, player: LivePlayer) -> Option<PlayerIdentity> {
        let identity = self.players.bind_spawn(task.player, player.pawn_handle as u32)?;
        self.restore_chicken_body_on_spawn(player.pawn_handle)?;
        let base_health = self.chickens.base_health(task).ok();
        self.chickens.clear_life(task);
        if let Some((combat_task, _)) = self.combat.lives.get_mut(&player.slot)
            && *combat_task == task
        {
            combat_task.player = identity;
        }
        if let Some(base_health) = base_health {
            self.chickens.observe_life(PlayerTask { player: identity, ..task }, base_health);
        }
        self.death_explosives.bind_candidate(task.player, identity);
        Some(identity)
    }

    fn apply_pending(&mut self, tick: i32) -> Vec<EngineAction> {
        let mut actions = Vec::new();
        let pending = std::mem::take(&mut self.pending);
        for (mut task, scheduled, action) in pending {
            if task.round != self.controller.generation() || self.controller.phase() == Phase::Idle {
                self.cancel_pending(action);
                continue;
            }
            if tick <= scheduled
                || (action == PendingAction::Loadout && self.controller.phase() == Phase::Preparing && self.prestarted_round.is_some())
            {
                self.pending.push((task, scheduled, action));
                continue;
            }
            let slot = task.player.slot;
            if self.players.identity(slot).or_else(|| self.players.pending_identity(slot)) != Some(task.player) {
                self.cancel_pending(action);
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else {
                self.pending.push((task, scheduled, action));
                continue;
            };
            if self.controllers.get(&player.slot) != Some(&player.controller_handle) {
                self.cancel_pending(action);
                continue;
            }
            if task.player.pawn_handle != u32::MAX && task.player.pawn_handle != player.pawn_handle as u32 {
                self.cancel_pending(action);
                continue;
            }
            if (action == PendingAction::Loadout || task.player.pawn_handle == u32::MAX) && player.pawn_controller() != Some(player.controller_handle)
            {
                self.pending.push((task, scheduled, action));
                continue;
            }
            let reported_birth = task;
            if task.player.pawn_handle == u32::MAX {
                let Some(identity) = self.bind_pending_spawn(task, player) else {
                    continue;
                };
                task.player = identity;
            }
            if !self.players.validates(task, self.controller.generation(), player.pawn_handle as u32) {
                self.cancel_pending(action);
                continue;
            }
            if action == PendingAction::Loadout
                && let Err(fault) = self.boss_battle_birth_ready(reported_birth, task.player)
            {
                self.handle_fault(fault);
                continue;
            }
            if let PendingAction::AmmoObservation(handle) = action {
                if self.diagnostics()
                    && let Some(effect) = self.effects.get(&player.slot).filter(|effect| effect.identity == task.player)
                    && self
                        .controller
                        .current_mode()
                        .is_some_and(|mode| matches!(effect.effective_ammo(mode), Ammo::Clip | Ammo::Reserve))
                {
                    match effect.observe_ammo(handle) {
                        Ok(diagnostic) => logging::event(LogLevel::Debug, "equipment", &diagnostic),
                        Err(error) => logging::event(
                            LogLevel::Debug,
                            "equipment",
                            &format!("event=ammo_observation_unavailable Post-shot ammo unavailable: {error}"),
                        ),
                    }
                }
                continue;
            }
            if let PendingAction::Grenade(id) = action {
                if let Some(action) = self.equipment_lifecycle.start(id) {
                    actions.push(EngineAction::Equipment(action));
                }
                continue;
            }
            if self.effects.get(&player.slot).is_some_and(|effect| effect.identity == task.player) {
                continue;
            }
            let Some(mode) = self.controller.current_mode() else { continue };
            let equipment = if mode.weapons.per_spawn {
                mode.select_equipment(&mut self.rng).into_iter().map(str::to_owned).collect()
            } else {
                self.equipment.clone()
            };
            actions.push(EngineAction::Loadout(task, player, equipment));
        }
        actions
    }

    fn cleanup_before_new_round(&mut self, key: RoundKey) {
        if self.controller.is_new_round(key) {
            self.hostage_rescue.clear_attempts();
            if let Some(previous) = self.round {
                self.controller.end_round(previous);
            }
            self.round = None;
            self.cleanup_round_effects(false);
            self.restore_team_names();
        }
    }

    fn quickdefuse_wire(&mut self, slot: i32, wire: crate::bombs::WireColor) -> Result<String, String> {
        if !self.classic_enabled() || !active_combat_phase(self.controller.phase()) || self.controller.current_mode().is_none() {
            return Err("QuickDefuse is available only during enabled combat".into());
        }
        if !self.controller.capabilities().bomb_timing {
            return Err("QuickDefuse's native C4 schema capability is unavailable".into());
        }
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) || !s2sdk::IsClientAlive(slot) {
            return Err("QuickDefuse requires a live in-game human player".into());
        }
        if s2sdk::IsFakeClient(slot) {
            return Err("QuickDefuse wire commands are for human players".into());
        }
        let round = self.controller.generation();
        let task = self
            .players
            .identity(slot)
            .map(|player| PlayerTask { player, round })
            .ok_or_else(|| "QuickDefuse requires the current player life".to_owned())?;
        let live = LivePlayer::resolve(slot).ok_or_else(|| "QuickDefuse requires a live player pawn".to_owned())?;
        if live.pawn_handle as u32 != task.player.pawn_handle {
            return Err("QuickDefuse player identity changed; start again with the current pawn".into());
        }
        let team = s2sdk::GetClientTeam(slot) as i32;
        if self.bombs.is_planting_wire_window(round, task) {
            self.bombs.select_plant_wire(round, task, wire).map_err(str::to_owned)?;
            return Ok(self.text(slot, "wire.plant_selected", &[("wire", wire.name())]));
        }
        if self.bombs.quick_defuser_slot() != Some(slot) {
            return Err(self.text(slot, "wire.no_defuse", &[]));
        }
        if team != 3 {
            return Err(self.text(slot, "wire.ct_required", &[]));
        }
        match self.bombs.quick_cut(
            crate::bombs::QuickCutRequest::new(round, live, task, team, wire),
            &self.players,
            &mut self.rng,
        ) {
            Ok(crate::bombs::QuickCutOutcome::Defused) => Ok(self.text(slot, "wire.defused", &[("wire", wire.name())])),
            Ok(crate::bombs::QuickCutOutcome::Exploded) => Ok(self.text(slot, "wire.exploded", &[("wire", wire.name())])),
            Err(crate::bombs::WireCommandError::Rejected(error)) => Err(error.into()),
            Err(crate::bombs::WireCommandError::Fault(fault)) => {
                let message = fault.to_string();
                self.handle_fault(fault);
                Err(message)
            }
        }
    }

    fn refresh_map_name(&mut self) {
        if let Some(get_map) = unsafe { s2sdk::__s2sdk_GetCurrentMap } {
            let map = unsafe { get_map() };
            if self.controller.map_name() != map.as_str() {
                if !self.controller.map_name().is_empty() {
                    self.football.discard_map();
                }
                self.controller.set_map_name(map.as_str());
            }
        }
    }

    fn query_football_layouts(&mut self, query: football::LayoutQuery<'_>) {
        let map = self.controller.map_name();
        if !map.is_empty()
            && self.controller.capabilities().football
            && let Some(config) = self.controller.next_config()
        {
            let ready = self.football.query_layouts(map, &config.modes, query);
            self.controller.set_football_sites(ready);
        }
    }

    fn refresh_next_mode_capabilities(&mut self) {
        self.refresh_chrono_capability();
        self.refresh_rewind_capability();
        self.refresh_recipe_capabilities();
        if self
            .controller
            .next_config()
            .is_some_and(|config| config.modes.iter().any(|mode| mode.enabled && mode.weapon_charge.is_some()))
        {
            self.refresh_weapon_charge_capability();
        }
    }

    fn refresh_next_mode_eligibility(&mut self, query: football::LayoutQuery<'_>) {
        self.refresh_next_mode_capabilities();
        self.refresh_map_name();
        if !matches!(query, football::LayoutQuery::Preview) || self.round.is_some() {
            self.query_football_layouts(query);
        }
    }

    fn select_round(&mut self, key: RoundKey, warmup: bool, effects_ready: bool) -> bool {
        self.refresh_map_name();
        if !warmup {
            if self.controller.is_new_round(key) {
                self.begin_round_log(key);
            }
            self.refresh_next_mode_capabilities();
            if effects_ready && self.controller.enabled() && self.controller.is_new_round(key) {
                self.query_football_layouts(football::LayoutQuery::Round);
            }
        }
        let had_pending = self.controller.pending_config().is_some();
        let selected = self
            .controller
            .start_round(key, round_selection_waits(warmup, effects_ready), &mut self.rng);
        if had_pending && self.controller.pending_config().is_none() {
            self.listener_demand = ModeListenerDemand::from_config(self.controller.config());
            self.texts = self.pending_texts.take().expect("queued configuration and text catalog are paired");
            logging::event(LogLevel::Info, "config", "event=config_applied Gameplay configuration applied");
            if self.controller.config().is_some_and(|config| config.night_vision.is_none()) {
                self.night_vision.cleanup_all();
            }
        }
        if let Some(mode) = self.controller.current_mode() {
            self.public_properties.configure_world_scale(mode.world_scale);
        } else if selected && !warmup && self.round_log.key == Some(key) {
            self.round_log.ordinary_reason = Some(self.ordinary_round_reason(!effects_ready));
        }
        if selected && !warmup {
            // RoundController advances the player-action generation once more when selecting
            // the round after prestart cleanup. Retag preserved live entities to that identity.
            self.advance_chicken_round(self.controller.generation());
            if self.controller.config().is_none_or(|config| config.chicken.is_none())
                || self.controller.current_mode().is_some_and(|mode| !mode.ordinary_chickens)
            {
                self.cleanup_ordinary_chickens();
            }
        }
        selected
    }

    fn prepare_round(&mut self, key: RoundKey, warmup: bool) -> bool {
        if self.controller.is_new_round(key) {
            self.cleanup_before_new_round(key);
            self.finish_round_transition_recovery();
        }
        self.select_round(key, warmup, self.effects_ready)
    }

    fn cancel_pending(&mut self, action: PendingAction) {
        if let PendingAction::Grenade(id) = action {
            self.equipment_lifecycle.cancel(id);
        }
    }

    pub(crate) fn suppress_chicken_ragdoll(&mut self, pawn: i32) {
        if let Err(fault) = self.death_presentation.suppress_ragdoll(pawn, Mechanism::ChickenPose) {
            self.handle_fault(fault);
        }
    }

    fn restore_death_ragdoll_gates(&mut self) {
        if let Err(fault) = self.death_presentation.restore_ragdoll_gates() {
            self.handle_fault(fault);
        }
    }

    pub(crate) fn chicken_death_pose(&mut self, event: usize) -> Option<(i32, plugify::Vec3)> {
        if !self.classic_round()
            || !self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.chicken_pose || mode.uses_target_chicken())
        {
            return None;
        }
        let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
        let effect = self.effects.get_mut(&slot)?;
        if !effect.is_chicken() || effect.round != self.controller.generation() || self.players.identity(slot) != Some(effect.identity) {
            return None;
        }
        let pawn = s2sdk::GetClientPawn(slot);
        if pawn == 0 {
            return None;
        }
        let handle = s2sdk::EntPointerToEntHandle(pawn);
        if handle as u32 != effect.identity.pawn_handle {
            return None;
        }
        effect.retain_chicken_death_render(&mut self.death_presentation);
        Some((handle, s2sdk::GetEntityAbsOrigin(handle)))
    }

    pub fn event(&mut self, name: &str, event: usize) {
        if name == "weapon_reload" {
            self.cancel_fire_rate(s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")));
            return;
        }
        let spawn_slot = (name == "player_spawn").then(|| s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")));
        self.observe_tick(Some(name), spawn_slot);
        if matches!(name, "smokegrenade_detonate" | "smokegrenade_expired") {
            self.on_region_event(name, event);
        }
        match name {
            "item_equip" | "item_pickup" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.public_properties.observe_weapon_event(
                    slot,
                    self.controller.enabled(),
                    &self.players,
                    self.controller.generation(),
                    &mut self.rng,
                );
                if name == "item_equip" {
                    self.cancel_fire_rate(slot);
                    self.parry_item_equip(slot);
                }
            }
            "round_prestart" => {
                self.close_ended_chickens();
                self.recipe_hurt.clear();
                self.recipes.clear();
                self.prestart_context = None;
                self.prestarted_round = None;
                self.bombs.begin_round_prestart_cleanup();
                self.pending_takeovers.clear();
                self.suicides.cancel_round_end_finishes();
                // Native C4 allocation precedes round_start, even when a restart omits round_end.
                if let Err(error) = self.parameters.restore_c4_assignment() {
                    self.handle_fault(Fault::round(error));
                }
                let tick = s2sdk::GetGameTickCount();
                if tick < 0 {
                    self.prestarted_round = None;
                    self.prestart_context = None;
                    if let Err(error) = self.bombs.cleanup() {
                        self.handle_fault(Fault::round(error).context("bomb prestart cleanup"));
                    }
                    self.bombs.finish_round_prestart_cleanup();
                    return;
                }
                let key = self.controller.round_key(tick as u64);
                if game::warmup() != Some(true) {
                    if self.controller.is_new_round(key) {
                        self.cleanup_before_new_round(key);
                    } else if let Err(error) = self.bombs.cleanup() {
                        self.handle_fault(Fault::round(error).context("bomb prestart cleanup"));
                    }
                }
                self.prestart_context = Some((tick, game::warmup() != Some(false)));
            }
            "bomb_exploded" => self.bombs.capture_explosion(self.controller.generation()),
            "bomb_beginplant" | "bomb_begindefuse" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.stop_grapple_for_bomb_use(slot, name == "bomb_begindefuse");
                let Some(mode) = self.controller.current_mode() else { return };
                if !active_combat_phase(self.controller.phase()) {
                    return;
                }
                let has_bomb_timing = mode.bomb.is_some();
                let quick_defuse_available = self.controller.capabilities().bomb_timing;
                let round = self.controller.generation();
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let task = self.players.identity(slot).map(|player| PlayerTask { player, round });
                let current_human = task.is_some_and(|task| {
                    slot >= 0
                        && s2sdk::IsClientInGame(slot)
                        && s2sdk::IsClientAlive(slot)
                        && !s2sdk::IsFakeClient(slot)
                        && LivePlayer::resolve(slot).is_some_and(|live| live.pawn_handle as u32 == task.player.pawn_handle)
                });
                if name == "bomb_beginplant" {
                    self.bombs.begin_plant(round, task);
                    if quick_defuse_available && current_human && self.bombs.is_planting_wire_window(round, task.expect("plant task checked")) {
                        self.say(slot, "wire.plant_help", &[]);
                    }
                } else if let Some(task) = task {
                    if has_bomb_timing && let Err(error) = self.bombs.begin_defuse(task, s2sdk::GetEventBool(event, &Str::from_str("haskit"))) {
                        self.handle_fault(Fault::mechanism(Mechanism::BombTiming, error));
                        return;
                    }
                    if quick_defuse_available
                        && current_human
                        && s2sdk::GetClientTeam(slot) as i32 == 3
                        && self
                            .bombs
                            .begin_quick_defuse(round, task, s2sdk::GetEventBool(event, &Str::from_str("haskit")))
                    {
                        self.say(slot, "wire.defuse_help", &[]);
                    }
                }
            }
            "bomb_abortplant" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.finish_grapple_bomb_use(slot);
                if let Err(error) = self.bombs.abort_plant() {
                    self.handle_fault(Fault::mechanism(Mechanism::BombTiming, error));
                }
            }
            "bomb_abortdefuse" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.finish_grapple_bomb_use(slot);
                self.bombs.abort_quick_defuse();
                if let Err(error) = self.bombs.abort_defuse() {
                    self.handle_fault(Fault::mechanism(Mechanism::BombTiming, error));
                }
            }
            "bomb_defused" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.finish_grapple_bomb_use(slot);
            }
            "bomb_planted" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.finish_grapple_bomb_use(slot);
                if active_combat_phase(self.controller.phase())
                    && let Some(mode) = self.controller.current_mode()
                {
                    let kind = mode.bomb.as_ref().map_or(funrounds_core::BombKind::Native, |settings| settings.kind);
                    let round = self.controller.generation();
                    let task = self.players.identity(slot).map(|player| PlayerTask { player, round });
                    let team = if slot >= 0 && s2sdk::IsClientInGame(slot) {
                        s2sdk::GetClientTeam(slot) as i32
                    } else {
                        -1
                    };
                    if let Err(error) = self.bombs.planted(
                        round,
                        task,
                        team,
                        s2sdk::GetGameTickCount(),
                        (kind, mode.world_scale.c4_chicken),
                        &mut self.rng,
                    ) {
                        self.handle_fault(Fault::round(error));
                    }
                }
            }
            "round_start" => {
                let tick = s2sdk::GetGameTickCount();
                // The prestart key can precede the actual start by a tick. A duplicate
                // callback after consuming that key must not start a second round.
                if tick < 0 || (self.prestarted_round.is_none() && self.round_log.last_start.is_some_and(|(_, previous)| previous == tick)) {
                    return;
                }
                self.close_ended_chickens();
                self.pending_round_bgm = None;
                let (key, purchase_prepared) = self
                    .prestarted_round
                    .take()
                    .map_or((self.controller.round_key(tick as u64), false), |key| (key, true));
                let new_round = purchase_prepared || self.controller.is_new_round(key);
                let selected_before_reset = if purchase_prepared {
                    self.controller.current_mode().map(|mode| mode.id.clone())
                } else {
                    None
                };
                let started = if purchase_prepared {
                    if self.confirm_prestarted_round_reset() {
                        self.round_transition_waiting = false;
                        true
                    } else {
                        self.round_log.ordinary_reason = Some(self.ordinary_round_reason(true));
                        self.controller.end_round(key);
                        let waiting = self.cleanup_after_round_start_wait();
                        self.restore_team_names();
                        if waiting {
                            self.finish_round_transition_recovery();
                        } else {
                            self.finish_recovery();
                        }
                        false
                    }
                } else {
                    self.prepare_round(key, game::warmup() != Some(false))
                };
                let report = new_round && self.round_log.key == Some(key);
                let selected = if report {
                    self.round_log.last_start = Some((key, tick));
                    selected_before_reset.or_else(|| self.controller.current_mode().map(|mode| mode.id.clone()))
                } else {
                    None
                };
                let mut failure = None;
                if started && let Err(fault) = self.activate_round(key, tick, purchase_prepared) {
                    failure = report.then(|| fault.to_string());
                    self.handle_fault(fault);
                }
                if report {
                    self.report_round_outcome(started, selected.as_deref(), failure.as_deref());
                }
            }
            "round_freeze_end" => {
                if let Some(round) = self.round {
                    let started = self.controller.freeze_end(round);
                    if started {
                        logging::event(LogLevel::Debug, "round", "event=round_freeze_ended Freeze time ended");
                        if let Err(fault) = self.boss_battle_end_freeze() {
                            self.handle_fault(fault);
                            return;
                        }
                        if self.chrono_enabled()
                            && let Err(fault) = self.update_chrono(s2sdk::GetGameTime())
                        {
                            self.handle_fault(fault);
                            return;
                        }
                        if let Err(fault) = self.sync_recoil_impulse() {
                            self.handle_fault(fault);
                            return;
                        }
                        if let Err(fault) = self.sync_team_flash() {
                            self.handle_fault(fault);
                            return;
                        }
                        self.announce_movement_controls();
                        self.start_death_explosives();
                        self.queue_c4_assignment();
                        self.start_money_income();
                        self.start_periodic_movement();
                    }
                    if started
                        && self
                            .controller
                            .current_mode()
                            .is_some_and(|mode| mode.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
                    {
                        match game::round_duration().and_then(|duration| TeamDeathmatch::start(s2sdk::GetGameTime(), duration)) {
                            Ok(game) => {
                                logging::event(
                                    LogLevel::Info,
                                    "team_match",
                                    &format!("event=team_match_started duration={}", game.remaining(s2sdk::GetGameTime())),
                                );
                                self.team_match = Some(game);
                            }
                            Err(error) => self.handle_fault(Fault::mechanism(Mechanism::TeamDeathmatch, error)),
                        }
                    }
                }
            }
            "round_end" => {
                let chickens = self.chicken_blast_context();
                if let Some(round) = self.round
                    && self.controller.end_round(round)
                {
                    self.retain_ended_chickens(chickens);
                    self.cleanup_round_effects(true);
                }
                self.finish_round_log("round_end");
            }
            "player_spawn" => self.spawn(
                s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")),
                s2sdk::GetGameTickCount(),
                true,
            ),
            "grenade_thrown" => {
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let kind = match weapon.strip_prefix("weapon_").unwrap_or(&weapon) {
                    "hegrenade" => Some(equipment::GrenadeKind::He),
                    "flashbang" => Some(equipment::GrenadeKind::Flash),
                    "smokegrenade" => Some(equipment::GrenadeKind::Smoke),
                    "decoy" => Some(equipment::GrenadeKind::Decoy),
                    "molotov" => Some(equipment::GrenadeKind::Molotov),
                    "incgrenade" => Some(equipment::GrenadeKind::Incendiary),
                    _ => None,
                };
                let route = grenade_thrown_route(self.controller.current_mode(), kind);
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                if kind == Some(equipment::GrenadeKind::Smoke) {
                    self.record_smoke_throw(slot);
                }
                if matches!(
                    kind,
                    Some(
                        equipment::GrenadeKind::He
                            | equipment::GrenadeKind::Molotov
                            | equipment::GrenadeKind::Incendiary
                            | equipment::GrenadeKind::Decoy
                    )
                ) {
                    self.record_regeneration_combat(slot);
                }
                self.observe_proximity_throw(slot, kind);
                if route.track_dodgeball_decoy
                    && let Some(identity) = self.players.identity(slot)
                {
                    let touches = self.projectiles.observe_decoy_throw(
                        PlayerTask {
                            player: identity,
                            round: self.controller.generation(),
                        },
                        s2sdk::GetGameTime(),
                    );
                    for handle in touches {
                        if let Err(error) = self.projectiles.register_dodgeball_touch(handle) {
                            self.handle_fault(Fault::mechanism(Mechanism::Dodgeball, error));
                            break;
                        }
                    }
                }
                if route.replenish
                    && let Some(kind) = kind
                    && let Some(identity) = self.players.identity(slot)
                    && let Some(player) = LivePlayer::resolve(slot)
                    && player.pawn_handle as u32 == identity.pawn_handle
                    && self.controllers.get(&slot) == Some(&player.controller_handle)
                {
                    let task = PlayerTask {
                        player: identity,
                        round: self.controller.generation(),
                    };
                    let (id, spent) = self.equipment_lifecycle.queue(task, player, kind);
                    // The native throw continues to use the spent entity after dispatching this event.
                    self.queue(identity, s2sdk::GetGameTickCount(), PendingAction::Grenade(id));
                    if self.diagnostics() {
                        logging::event(
                            LogLevel::Debug,
                            "equipment",
                            &format!("event=grenade_refill_queued slot={slot} weapon={weapon} spent_handle={spent:?} transaction={id}"),
                        );
                    }
                }
            }
            "bullet_impact" => self.bullet_impact(event),
            "weapon_fire" => {
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.register_fire_rate(slot, &weapon);
                self.capture_fire_recipe(slot, &weapon);
                self.observe_charged_fire(slot, &weapon);
                // Empty clicks use weapon_fire_on_empty, not this native event.
                let firearm = crate::effects::firearm_event(&weapon);
                let knife = crate::projectiles::knife_fire_event(&weapon);
                if knife {
                    self.record_primary_knife_swing(slot);
                }
                let knife_mode = self.throwing_knives_active()
                    && (self.controller.current_mode().is_some_and(|mode| mode.throwing_knives)
                        || LivePlayer::resolve(slot).is_some_and(|player| self.throwing_knives_allowed(player)));
                if knife_mode && self.diagnostics() {
                    self.trace_knife_fire(slot, &weapon, knife);
                }
                if firearm || knife {
                    self.record_regeneration_combat(slot);
                }
                self.capture_shot(slot, &weapon);
                if knife && knife_mode {
                    self.combat.native_self_damage_shots.remove(&slot);
                    if let Some(player) = self.players.identity(slot) {
                        self.projectiles.schedule_knife(
                            PlayerTask {
                                player,
                                round: self.controller.generation(),
                            },
                            s2sdk::GetGameTickCount(),
                        );
                    }
                    return;
                }
                if !firearm {
                    self.combat.native_self_damage_shots.remove(&slot);
                    return;
                }
                let Some(player) = LivePlayer::resolve(slot) else {
                    self.combat.native_self_damage_shots.remove(&slot);
                    return;
                };
                self.queue_weapon_on_fire(player, &weapon);
                self.capture_native_self_damage_shot(player, &weapon);
                let Some(mode) = self.controller.current_mode() else { return };
                let identity = self.players.identity(slot);
                let forced = mode.self_push == funrounds_core::SelfPush::Forced || self.mutator_self_push(player, identity);
                let self_push = (mode.self_push.enabled() || forced)
                    && self.classic_round()
                    && matches!(self.controller.phase(), Phase::Running | Phase::Warmup)
                    && self.controllers.get(&slot) == Some(&player.controller_handle);
                if self_push
                    && let Some(effect) = self.effects.get_mut(&slot).filter(|effect| {
                        Some(effect.identity) == identity && effect.identity.pawn_handle == player.pawn_handle as u32 && !effect.has_pending_loadout()
                    })
                    && (forced
                        || self
                            .preferences
                            .as_mut()
                            .expect("preferences active")
                            .value(slot, crate::preferences::authenticated_id(slot))
                            .permits(s2sdk::GetClientFlags(slot) & 1 != 0))
                    && let Err(error) = effect.self_push(player, &weapon)
                {
                    self.handle_fault(error);
                    return;
                }
                if matches!(mode.self_damage, Some(SelfDamage::MissPenalty))
                    && funrounds_core::low_health_finish(s2sdk::GetClientHealth(slot))
                    && let Some(player) = identity
                {
                    let task = PlayerTask {
                        player,
                        round: self.controller.generation(),
                    };
                    self.respawning.queue_finish(task);
                }
                let diagnostics = self.diagnostics();
                let recoil_effect = mode.recoil_view.is_some();
                if !diagnostics && !recoil_effect {
                    return;
                }
                let Some(effect) = self
                    .effects
                    .get_mut(&slot)
                    .filter(|effect| Some(effect.identity) == identity && !effect.has_pending_loadout())
                else {
                    return;
                };
                match effect.weapon_fire(player, mode) {
                    Ok(diagnostic) => {
                        if let Some(diagnostic) = diagnostic {
                            logging::event(LogLevel::Debug, "shooting", &diagnostic);
                        }
                        if diagnostics
                            && matches!(effect.effective_ammo(mode), Ammo::Clip | Ammo::Reserve)
                            && let Some(identity) = identity
                        {
                            self.queue(
                                identity,
                                s2sdk::GetGameTickCount(),
                                PendingAction::AmmoObservation(s2sdk::GetClientActiveWeapon(player.slot)),
                            );
                        }
                    }
                    Err(error) => {
                        if !recoil_effect {
                            logging::event(
                                LogLevel::Debug,
                                "shooting",
                                &format!("event=shot_observation_unavailable Shooting diagnostic unavailable: {error}"),
                            );
                            return;
                        }
                        self.handle_fault(error.context("shooting effect failed"));
                    }
                }
            }
            "player_disconnect" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.hud.forget(slot);
                self.bombs.abandon_quick_defuse_player(slot);
                self.identification.on_disconnect(slot);
                self.forget_player(slot);
            }
            "player_death" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.public_properties.observe_weapon_event(
                    slot,
                    self.controller.enabled(),
                    &self.players,
                    self.controller.generation(),
                    &mut self.rng,
                );
                self.forget_boss_battle_entrant(slot);
                self.record_carrier_chicken_death(slot);
                let attacker = s2sdk::GetEventPlayerSlot(event, &Str::from_str("attacker"));
                let parry_return = crate::damage::parry_return_frame(slot, attacker);
                self.observe_c4_revenge_death(slot, attacker);
                self.observe_chicken_death(slot, attacker);
                self.stasis_death_event(slot, attacker);
                let punishment = self.is_teamkill_punishment(slot);
                if let Some(identity) = self.players.identity(slot) {
                    self.retire_boss_evolution(identity);
                    self.boss_battle_eliminate(identity);
                }
                if !punishment && !parry_return {
                    self.boss_evolution_kill(slot, attacker);
                }
                if !punishment {
                    self.count_teamkill(slot, attacker);
                }
                self.forget_teamkill(slot);
                let chicken_weapon_source = self.take_chicken_blast_kill_weapon(slot, attacker);
                self.bombs.abandon_quick_defuse_player(slot);
                if let Some(identity) = self.players.identity(slot) {
                    self.clear_chicken_life(identity);
                }
                self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
                self.combat.native_self_damage_shots.remove(&slot);
                self.projectiles
                    .retire_player(slot, self.players.identity(slot).map(|player| player.pawn_handle));
                if self.diagnostics() && self.controller.current_mode().is_some_and(|mode| mode.headshots == Headshots::Only) {
                    logging::event(
                        LogLevel::Debug,
                        "damage",
                        &format!(
                            "event=headshot_death victim={slot} attacker={attacker} weapon={} headshot={}",
                            s2sdk::GetEventString(event, &Str::from_str("weapon")),
                            s2sdk::GetEventBool(event, &Str::from_str("headshot"))
                        ),
                    );
                }
                if !punishment && active_combat_phase(self.controller.phase()) {
                    if self.controller.current_mode().is_some_and(|mode| mode.kill_protection)
                        && let Some(player) = LivePlayer::resolve(attacker)
                        && !s2sdk::IsFakeClient(attacker)
                        && let Some(task) = self.combat_task(player)
                        && let Some((expected, life)) = self.combat.lives.get_mut(&attacker)
                        && *expected == task
                    {
                        life.protect(s2sdk::GetGameTime());
                    }
                    if !parry_return {
                        self.kill_loadout(
                            attacker,
                            slot,
                            &s2sdk::GetEventString(event, &Str::from_str("weapon")),
                            chicken_weapon_source,
                        );
                    }
                }
                if !punishment
                    && self.controller.phase() == Phase::Running
                    && let Some(game) = self.team_match.as_mut()
                    && attacker >= 0
                    && slot >= 0
                    && s2sdk::IsClientInGame(attacker)
                    && s2sdk::IsClientInGame(slot)
                    && game.record_kill(
                        s2sdk::GetGameTime(),
                        s2sdk::GetClientTeam(attacker) as i32,
                        s2sdk::GetClientTeam(slot) as i32,
                        attacker != slot,
                    )
                {
                    logging::event(
                        LogLevel::Debug,
                        "team_match",
                        &format!("event=team_score t={} ct={}", game.scores()[0], game.scores()[1]),
                    );
                }
                self.announce_suicide_interruption(slot);
                if let Err(error) = self.suicides.forget(slot) {
                    self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide death cleanup"));
                }
                self.track_player_death(slot);
                self.team_conversion_player_died(slot);
                self.pending_takeovers.retain(|pending| pending.slot != slot);
                self.respawning.cancel_round_respawn(slot);
                self.combat.remove_life(slot);
                self.equipment_lifecycle.cancel_player(slot);
                self.retire_effect(slot);
                self.pending.retain(|(task, _, _)| task.player.slot != slot);
                if let Some(respawn) = self.controller.current_mode().and_then(|mode| mode.respawn) {
                    self.queue_respawn(slot, respawn);
                }
            }
            "player_blind" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                crate::sounds::play("funrounds.flavor.player_blind", slot);
                self.queue_long_flash(slot, event);
            }
            "player_hurt" => {
                let victim = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let attacker = s2sdk::GetEventPlayerSlot(event, &Str::from_str("attacker"));
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let health_damage = s2sdk::GetEventInt(event, &Str::from_str("dmg_health"));
                let armor_damage = s2sdk::GetEventInt(event, &Str::from_str("dmg_armor"));
                self.settle_recipe_hurt(event, victim, attacker);
                if (health_damage > 0 || armor_damage > 0)
                    && let Some(player) = LivePlayer::resolve(victim)
                    && self.controllers.get(&victim) == Some(&player.controller_handle)
                    && let Err(error) = self.interrupt_movement_for_impulse(player)
                {
                    self.handle_fault(error.context("received damage interrupted temporary movement"));
                }
                if health_damage > 0 || armor_damage > 0 {
                    self.stasis_hurt(victim);
                    self.record_regeneration_combat(victim);
                }
                if self.diagnostics()
                    && self.controller.current_mode().is_some_and(|mode| {
                        mode.lifesteal
                            || matches!(mode.self_damage, Some(SelfDamage::MissPenalty))
                            || mode.headshots == Headshots::Only
                            || (mode.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
                    })
                {
                    logging::event(
                        LogLevel::Debug,
                        "damage",
                        &format!(
                            "event=headshot_hurt victim={victim} attacker={attacker} weapon={} dmg_health={} dmg_armor={} health={} armor={} hitgroup={}",
                            weapon,
                            s2sdk::GetEventInt(event, &Str::from_str("dmg_health")),
                            s2sdk::GetEventInt(event, &Str::from_str("dmg_armor")),
                            s2sdk::GetEventInt(event, &Str::from_str("health")),
                            s2sdk::GetEventInt(event, &Str::from_str("armor")),
                            s2sdk::GetEventInt(event, &Str::from_str("hitgroup"))
                        ),
                    );
                }
                self.suicide_hurt(event, victim, attacker);
                let healed = match crate::damage::internal_damage_hurt(victim, attacker) {
                    Ok(true) => None,
                    Ok(false) => self.lifesteal(event, attacker, victim),
                    Err(error) => {
                        self.handle_fault(error);
                        None
                    }
                };
                let random_healed = self.settle_random_heal(victim, attacker, event);
                self.refresh_classic(Some(&[victim, random_healed.or(healed).unwrap_or(-1)]));
            }
            "player_connect_full" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.connect(slot);
                if self.controller.phase() == Phase::Warmup {
                    if let Some(player) = LivePlayer::resolve(slot) {
                        if self.warmup_loadout_needed(player) {
                            self.spawn(slot, s2sdk::GetGameTickCount(), true);
                        }
                    } else if let Some(respawn) = self.controller.current_mode().and_then(|mode| mode.respawn) {
                        self.queue_respawn(slot, respawn);
                    }
                }
            }
            "bot_takeover" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.cancel_fire_rate(slot);
                if self.fire_rate_factor().is_some()
                    && let Some(player) = LivePlayer::resolve_present(slot)
                {
                    self.yield_fire_rate_weapon(s2sdk::GetClientActiveWeapon(player.slot));
                }
                if self.chrono.has_stasis_state()
                    && let Some(player) = LivePlayer::resolve_present(slot).filter(|player| player.pawn_controller().is_some())
                    && let Err(fault) = self.release_stasis_render_pawn(player.pawn_handle)
                {
                    self.record_fault(fault);
                }
                self.queue_bot_takeover(slot);
            }
            "player_team" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let previous = s2sdk::GetEventInt(event, &Str::from_str("oldteam"));
                let next = s2sdk::GetEventInt(event, &Str::from_str("team"));
                if self.owns_team_conversion_event(slot, previous, next) {
                    return;
                }
                if previous != next {
                    self.team_conversions.relinquish(slot);
                }
                if previous != next {
                    self.rewind.forget(slot);
                    self.recipes.forget(slot);
                    self.recipe_hurt.forget(slot);
                }
                if self.owns_boss_team_event(slot, previous, next) {
                    return;
                }
                self.forget_boss_battle_entrant(slot);
                self.relinquish_boss_team(slot);
                self.death_explosives.forget(slot);
                self.forget_teamkill(slot);
                self.bombs.abandon_quick_defuse_player(slot);
                if let Some(identity) = self.players.identity(slot) {
                    self.retire_boss_evolution(identity);
                    self.boss_battle_eliminate(identity);
                    self.clear_chicken_life(identity);
                }
                self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
                self.combat.forget_player(slot);
                self.pending_takeovers.retain(|pending| pending.slot != slot);
                if let Err(error) = self.suicides.forget(slot) {
                    self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide team-change cleanup"));
                }
                self.players.death(slot);
                self.equipment_lifecycle.cancel_player(slot);
                self.pending.retain(|(task, ..)| task.player.slot != slot);
                self.retire_effect(slot);
                self.respawning.cancel_player_respawns(slot);
            }
            _ => {}
        }
    }

    fn activate_round(&mut self, key: RoundKey, tick: i32, purchase_prepared: bool) -> Result<(), Fault> {
        if self.controller.phase() != Phase::Idle {
            self.round_transition_waiting = false;
        }
        self.round = Some(key);
        self.sync_c4_access();
        self.sync_weapon_charge_hook()?;
        if !self.classic_enabled() {
            self.restore_team_names();
            self.welcomes.clear();
        }
        if let Some(mode) = self.controller.current_mode() {
            self.equipment = roll_round_equipment(mode, &mut self.rng);
            if self.diagnostics() {
                logging::event(
                    LogLevel::Debug,
                    "equipment",
                    &format!("event=round_equipment equipment={:?} headshots={:?}", self.equipment, mode.headshots),
                );
            }
            let apply = if purchase_prepared {
                self.parameters.apply_after_prestart(mode)
            } else {
                self.parameters.apply(mode)
            };
            apply.and_then(|()| self.identification.apply(mode.hide_player_identification))?;
            if !mode.block_c4_plant
                && mode
                    .bomb
                    .as_ref()
                    .is_some_and(|bomb| bomb.plant_time == funrounds_core::PlantTime::Random)
            {
                self.bombs.seed_random_plant_times(
                    self.controller.generation(),
                    (0..s2sdk::GetMaxClients()).filter_map(|slot| self.players.connection_identity(slot)),
                    &mut self.rng,
                );
            }
            self.respawning.start_wave(mode.respawn);
            if self.diagnostics()
                && let Some(settings) = mode.ghost
            {
                logging::event(
                    LogLevel::Debug,
                    "ghost",
                    &format!("event=ghost_policy mode_id={} settings={settings:?}", mode.id),
                );
            }
            if mode.dodgeball {
                self.projectiles.baseline_decoys();
            }
            if parameters::has_convar("mp_teamname_1") && parameters::has_convar("mp_teamname_2") {
                let ghost_names = mode.ghost.map(crate::effects::ghost_team_names).transpose()?.flatten();
                let ct_name = ghost_names.map_or_else(
                    || {
                        mode.localized_name(&self.texts, self.texts.default_language())
                            .expect("validated team name")
                    },
                    |(ct, _)| ct.to_owned(),
                );
                let t_name = ghost_names.map_or_else(
                    || {
                        self.last_name
                            .as_ref()
                            .map_or("", |names| names.for_default(self.texts.default_language()))
                    },
                    |(_, t)| t,
                );
                self.team_names
                    .set_string("mp_teamname_1", &ct_name)
                    .and_then(|()| self.team_names.set_string("mp_teamname_2", t_name))?;
            }
            let round_respawn = mode.round_respawn;
            for slot in 0..s2sdk::GetMaxClients() {
                if round_respawn == RoundRespawn::All {
                    self.queue_round_respawn(slot, tick, 0.1);
                } else if purchase_prepared
                    && self.pending.iter().any(|(task, _, action)| {
                        task.player.slot == slot && task.round == self.controller.generation() && *action == PendingAction::Loadout
                    })
                {
                    // A prestart birth already has a task, even if its pawn is still binding.
                    continue;
                } else if LivePlayer::resolve(slot).is_some() {
                    self.spawn(slot, tick, true);
                } else if round_respawn == RoundRespawn::Dead {
                    self.queue_respawn(
                        slot,
                        funrounds_core::RespawnSettings {
                            team: funrounds_core::TeamFilter::All,
                            timing: funrounds_core::RespawnTiming::Delay(0.1),
                        },
                    );
                }
            }
        }
        // Births above can bind a solo candidate. Settle shared writes before announcing the mode.
        let mutators = self.prepare_mutators()?;
        if let Some(floor) = self.controller.current_mode().and_then(|mode| mode.round_money_floor) {
            self.apply_money_floor(floor)?;
        }
        if let Some(mode) = self.controller.current_mode() {
            for slot in 0..s2sdk::GetMaxClients() {
                if !s2sdk::IsClientInGame(slot) {
                    continue;
                }
                let language = crate::i18n::language(slot, &self.texts);
                for line in mode.localized_chat(&self.texts, &language).expect("validated mode announcement") {
                    crate::i18n::send_chat_unmodified(slot, &line);
                }
                let console = separate_console_output(crate::i18n::plain_text(
                    &mode.localized_console(&self.texts, &language).expect("validated console announcement"),
                ));
                for part in crate::i18n::console_parts(&console) {
                    s2sdk::PrintToConsole(slot, &Str::from_str(part));
                }
            }
            self.last_name = Some(crate::i18n::ModeNames::capture(mode, &self.texts).expect("validated previous team name"));
            self.pending_round_bgm = mode.round_bgm_cue.clone();
            let boss_battle = mode.boss_battle.is_some();
            self.start_boss_evolution();
            if boss_battle && let Err(fault) = self.start_boss_battle() {
                self.handle_fault(fault);
            }
        }
        if let Some(state) = mutators
            && self.controller.current_mode().is_some()
        {
            self.publish_mutators(state);
        }
        Ok(())
    }

    fn begin_round_log(&mut self, key: RoundKey) {
        self.finish_round_log("next_round");
        self.round_log.sequence += 1;
        self.round_log.key = Some(key);
        self.round_log.ordinary_reason = None;
        logging::set_round(Some(self.round_log.sequence));
    }

    fn finish_round_log(&mut self, reason: &str) {
        self.summarize_round_warnings();
        if let Some(key) = self.round_log.key.take() {
            if self.round_log.last_start.is_some_and(|(started, _)| started == key) {
                logging::event(LogLevel::Info, "round", &format!("event=round_ended reason={reason} Round ended"));
            }
            logging::set_round(None);
        }
    }

    fn ordinary_round_reason(&self, selection_blocked: bool) -> (LogLevel, String) {
        if !self.controller.enabled() {
            (LogLevel::Info, "disabled".into())
        } else if selection_blocked || self.faults.recovery != Recovery::Ready {
            (LogLevel::Warn, format!("cleanup_or_recovery_pending recovery={:?}", self.faults.recovery))
        } else if let Some(config) = self.controller.config() {
            let excluded = self.excluded_mode_reasons(config);
            if excluded.is_empty() && !config.modes.iter().any(|mode| mode.enabled) {
                (LogLevel::Info, "no_enabled_modes".into())
            } else {
                (LogLevel::Warn, format!("no_eligible_modes excluded={excluded}"))
            }
        } else {
            (LogLevel::Warn, "config_unavailable".into())
        }
    }

    fn report_round_outcome(&mut self, attempted_activation: bool, selected: Option<&str>, failure: Option<&str>) {
        if attempted_activation
            && failure.is_none()
            && let Some(mode) = self.controller.current_mode()
        {
            let name = mode
                .localized_name(&self.texts, self.texts.default_language())
                .expect("validated mode name");
            logging::round_start(&format!(
                "event=round_started mode_id={} mode_name={name:?} map={:?} Mode started",
                mode.id,
                self.controller.map_name()
            ));
            return;
        }

        // Report the selection-time eligibility, not the possibly newer readiness at round_start.
        let (level, reason) = if attempted_activation && selected.is_some() {
            let detail = failure.map(|fault| format!(" fault={fault:?}")).unwrap_or_default();
            (LogLevel::Warn, format!("activation_failed recovery={:?}{detail}", self.faults.recovery))
        } else {
            self.round_log.ordinary_reason.take().unwrap_or_else(|| self.ordinary_round_reason(false))
        };
        let selected = selected.map(|id| format!(" selected_mode_id={id}")).unwrap_or_default();
        logging::event(
            level,
            "round",
            &format!("event=ordinary_round mode_id=ordinary reason={reason}{selected} No FunRounds mode started"),
        );
    }

    fn excluded_mode_reasons(&self, config: &Config) -> String {
        config
            .modes
            .iter()
            .filter(|mode| mode.enabled)
            .filter_map(|mode| {
                let missing = self.controller.missing_for_mode(mode, config.chicken.is_some());
                (!missing.is_empty()).then(|| format!("{}:[{}]", mode.id, missing.join(",")))
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    fn summarize_round_warnings(&mut self) {
        self.faults
            .finish_operation_round()
            .for_each(|warning| Self::log_operation_summary(warning, "boundary"));
        logging::summarize_warnings();
    }

    fn player_operation_recovered(&mut self, player: PlayerIdentity, operation: &'static str, grenade: Option<equipment::GrenadeKind>) {
        self.faults
            .finish_player_operation(player, operation, grenade)
            .for_each(|warning| Self::log_operation_summary(warning, "recovered"));
    }

    fn log_operation_summary(warning: crate::fault::OperationWarning, outcome: &str) {
        let Scope::Operation(name) = warning.fault.scope else { return };
        let fields = operation_log_fields(&warning.fault, warning.fault.connection_id);
        logging::event(
            LogLevel::Warn,
            operation_category(name),
            &format!(
                "event=operation_failures_summary operation={name}{fields} occurrences={} outcome={outcome}: {}",
                warning.occurrences, warning.fault
            ),
        );
    }

    pub(crate) fn handle_fault(&mut self, fault: Fault) {
        if fault.scope == Scope::Cancelled {
            if self.diagnostics() {
                logging::event(LogLevel::Debug, "runtime", &format!("event=action_cancelled {fault}"));
            }
            return;
        }
        let requires_recovery = fault.requires_recovery();
        self.record_fault(fault);
        if requires_recovery {
            self.cleanup_effects(false);
            self.restore_team_names();
        }
    }

    pub(crate) fn record_fault(&mut self, fault: Fault) {
        if let Scope::Operation(name) = fault.scope {
            let connection_id = fault
                .connection_id
                .or_else(|| fault.slot.and_then(|slot| self.command_connection_id(slot)));
            if self.faults.record_operation(&fault, connection_id) {
                let fields = operation_log_fields(&fault, connection_id);
                logging::event(
                    LogLevel::Warn,
                    operation_category(name),
                    &format!("event=operation_failed operation={name}{fields}: {fault}"),
                );
            }
            return;
        }
        if fault.scope == Scope::Cancelled {
            return;
        }
        self.round_transition_waiting = false;
        if fault.scope == Scope::Global {
            crate::legacy_textmsg::set_enabled(false);
        }
        let recovery_before = self.faults.recovery;
        let changed = self.faults.record(&fault);
        if fault.scope != Scope::Round {
            self.prestarted_round = None;
        }
        self.controller.set_capabilities(self.faults.capabilities());
        if self.warmup_active {
            self.warmup_round_faulted = true;
            self.warmup_activation_pending = false;
        }
        if fault.scope == Scope::Round || self.controller.phase() != Phase::Idle {
            self.controller.clear_active_round();
        }
        self.effects_ready = false;
        self.welcomes.clear();
        if changed || recovery_before != self.faults.recovery {
            let level = if fault.scope == Scope::Global {
                LogLevel::Critical
            } else {
                LogLevel::Error
            };
            logging::event(
                level,
                "recovery",
                &format!("event=runtime_fault scope={:?} recovery={:?}: {fault}", fault.scope, self.faults.recovery),
            );
        }
    }

    fn cleanup_complete(&self) -> bool {
        self.cleanup_complete_without_bombs()
            && self.equipment_lifecycle.ammo_recovery.is_clean()
            && self.bombs.is_clean()
            && !crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(std::sync::atomic::Ordering::Acquire)
    }

    fn cleanup_complete_without_bombs(&self) -> bool {
        self.cleanup_complete_except_prestart_parameters_and_bombs()
            && self.parameters.is_restored()
            && self.healthshot.settled(self.healthshot_active())
    }

    fn cleanup_complete_for_round_transition_without_bombs(&self) -> bool {
        self.cleanup_complete_for_round_transition_except_prestart_parameters_and_bombs()
            && self.parameters.is_restored()
            && self.healthshot.settled(self.healthshot_active())
    }

    fn cleanup_complete_except_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs() && self.pending.is_empty()
    }

    fn cleanup_complete_for_round_transition_except_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs() && self.pending.is_empty()
    }

    fn cleanup_complete_except_pending_and_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(false)
    }

    fn cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(true)
    }

    fn cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(&self, round_transition: bool) -> bool {
        !self.third_person_map_detach_pending
            && self.grapple.is_clean()
            && self.ground_reverse.is_clean()
            && self.player_ground_support.is_clean()
            && self.football.cleanup_complete()
            && self.wood_build.is_clean()
            && self.chrono.is_clean()
            && self.rewind.is_clean()
            && self.recipes.is_clean()
            && self.leave_chicken.is_clean()
            && self.weapon_charge.is_clean()
            && self.c4_access.plant_clean()
            && self.c4_access.defuse_settled(self.c4_defuse_wanted())
            && self.reload_sync.is_clean()
            && self.recoil_impulse.is_clean()
            && self.team_flash.is_clean()
            && self.air_strafe.is_clean()
            && self.pose_motion.is_clean()
            && self.player_bunnyhop.is_clean()
            && self.boss.battle.is_none()
            && self.team_conversions.is_clean()
            && self.ghost.is_clean()
            && self.identification.is_clean()
            && self.public_properties.cleanup_complete(self.controller.enabled())
            && self.equipment_in_flight == 0
            && self.suicides.cleanup_complete(round_transition, s2sdk::GetGameTime())
            && !self.has_guidance_fuse_recovery()
            && self.ordinary_chickens.cleanup_complete(round_transition)
            && self.composed.is_clean()
            && self.afterburns.is_clean()
            && self.effects.is_empty()
            && self.retired_effects.iter().all(|effect| round_transition && effect.can_leave_round())
            && self.death_presentation.is_clean(round_transition)
            && self.team_names.is_restored()
            && self.equipment_lifecycle.is_clean()
            && self.projectiles.is_clean()
            && self.impacts.is_empty()
    }

    fn finish_recovery(&mut self) {
        self.finish_owned_cleanup(self.cleanup_complete());
    }

    fn finish_round_transition_recovery(&mut self) {
        let complete = self.cleanup_complete_for_round_transition_without_bombs()
            && self.bombs.is_clean()
            && !crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(std::sync::atomic::Ordering::Acquire);
        self.finish_owned_cleanup(complete);
    }

    fn finish_owned_cleanup(&mut self, complete: bool) {
        if self.faults.finish_cleanup(complete) {
            self.summarize_round_warnings();
            logging::event(
                LogLevel::Info,
                "recovery",
                "event=runtime_recovered Owned cleanup complete; waiting for the next round with available capabilities",
            );
        }
        self.effects_ready = complete && self.faults.recovery == Recovery::Ready;
    }

    fn recover_incomplete_effects(&mut self) {
        if !self.effects_ready && self.prestarted_round.is_none() {
            let waiting = self.cleanup_after_round_start_wait();
            self.restore_team_names();
            if !self.c4_defuse_wanted() {
                self.restore_c4_defuse();
            }
            if !self.controller.enabled() {
                self.public_properties.restore_all();
            }
            if waiting {
                self.finish_round_transition_recovery();
            } else {
                self.finish_recovery();
            }
        }
    }

    fn kill_loadout(&mut self, attacker: i32, victim: i32, event_weapon: &str, chicken_source: Option<crate::chicken_entities::KillWeaponSource>) {
        if attacker == victim || victim < 0 {
            return;
        }
        let Some(player) = LivePlayer::resolve(attacker) else { return };
        if self.controllers.get(&attacker) != Some(&player.controller_handle) {
            return;
        }
        if !self.controller.current_mode().is_some_and(|mode| mode.kill_loadout.is_some()) {
            return;
        }
        let Some(effect) = self
            .effects
            .get(&attacker)
            .filter(|effect| Some(effect.identity) == self.players.identity(attacker))
        else {
            return;
        };
        if effect.identity.pawn_handle != player.pawn_handle as u32 {
            return;
        }
        if effect.round != self.controller.generation() {
            return;
        }
        let tracked = tracked_upgrade_weapon(effect, player).map(|target| target.handle);
        let chicken_fallback = chicken_source
            .filter(|source| source.attacker.slot == attacker && self.players.identity(attacker) == Some(source.attacker))
            .filter(|source| chickens::chicken_weapon_source_is_current(source, &self.players, &self.controllers))
            .filter(|source| crate::effects::equipment::kill_loadout_source_weapon(&source.classname))
            .map(|source| KillWeaponTarget {
                attacker: source.attacker,
                handle: source.handle,
                classname: source.classname,
                item_definition: source.item_definition,
            });
        let fallback = chicken_fallback.or_else(|| event_weapon_snapshot(player, effect.identity, event_weapon));
        if tracked.is_none() && fallback.is_none() {
            return;
        }
        let task = PlayerTask {
            player: effect.identity,
            round: effect.round,
        };
        self.engine_actions.push(EngineAction::Upgrade(task, player, fallback));
    }

    fn restore_chicken_body_on_spawn(&mut self, pawn: i32) -> Option<()> {
        if let Err(fault) = self.death_presentation.restore_bodies(|handle| handle == pawn) {
            self.handle_fault(fault);
            None
        } else {
            Some(())
        }
    }

    fn spawn(&mut self, slot: i32, tick: i32, apply_effects: bool) {
        self.bombs.abandon_quick_defuse_player(slot);
        if slot < 0 || tick < 0 || !s2sdk::IsClientInGame(slot) {
            return;
        }
        self.connect(slot);
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) {
            return;
        }
        let previous = self.players.identity(slot).or_else(|| self.players.pending_identity(slot));
        let pawn = if let Some(player) = LivePlayer::resolve(slot) {
            if self.restore_chicken_body_on_spawn(player.pawn_handle).is_none() {
                return;
            }
            player.pawn_handle as u32
        } else {
            u32::MAX
        };
        self.players.spawn(slot, tick as u64, pawn);
        let identity = self.players.identity(slot).or_else(|| self.players.pending_identity(slot));
        if previous != identity {
            self.forget_boss_battle_entrant(slot);
            self.death_explosives.spawned(slot, identity, &self.players);
            if let Some(previous) = previous {
                self.clear_chicken_life(previous);
            }
            self.ordinary_chickens.forget_input(slot);
            self.healthshot.cancel_purchase(slot, &mut self.engine_actions);
            self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
            self.respawning.cancel_round_respawn(slot);
            self.combat.cancel_spawn_work(slot);
            self.suicides.discard_life(slot);
            self.equipment_lifecycle.cancel_player(slot);
            self.retire_effect(slot);
            self.pending.retain(|(task, _, _)| task.player.slot != slot);
        }
        if apply_effects
            && self.controller.phase() != Phase::Idle
            && let Some(identity) = identity
        {
            if let Some(mode) = self.controller.current_mode() {
                let task = PlayerTask {
                    player: identity,
                    round: self.controller.generation(),
                };
                if !self.combat.lives.get(&slot).is_some_and(|(expected, _)| *expected == task) {
                    self.combat
                        .lives
                        .insert(slot, (task, funrounds_core::CombatLife::new(mode, s2sdk::GetGameTime(), &mut self.rng)));
                }
            }
            self.queue(identity, tick, PendingAction::Loadout);
        }
        if let Some(identity) = identity.filter(|_| {
            (tracks_chicken_life(self.controller.phase()) && self.controller.config().is_some_and(|config| config.chicken.is_some()))
                || self.controller.config().is_some_and(|config| config.healthshot.is_some())
        }) {
            let task = PlayerTask {
                player: identity,
                round: self.controller.generation(),
            };
            // Loadout writes happen on a later tick; the engine may still report the old HP.
            let base_health = self
                .combat
                .lives
                .get(&slot)
                .filter(|(expected, _)| *expected == task)
                .map_or_else(|| s2sdk::GetClientHealth(slot), |(_, life)| life.attributes().health);
            if base_health > 0 {
                self.chickens.observe_life(task, base_health);
            } else {
                self.chickens.clear_slot(slot);
            }
        } else {
            self.chickens.clear_slot(slot);
        }
    }

    fn connect(&mut self, slot: i32) {
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) {
            return;
        }
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) || self.controllers.get(&slot) == Some(&controller) {
            return;
        }
        self.forget_player(slot);
        self.controllers.insert(slot, controller);
        self.players.connect(slot);
        if self.classic_enabled()
            && !s2sdk::IsFakeClient(slot)
            && let Some(identity) = self.players.connection_identity(slot)
        {
            self.welcomes.push((identity, s2sdk::GetGameTime() + 15.0));
        }
    }

    fn queue_bot_takeover(&mut self, slot: i32) {
        if !self.team_conversions.is_clean() {
            let pawn = LivePlayer::resolve_present(slot).map(|player| player.pawn_handle);
            self.team_conversions.takeover(slot, pawn);
        }
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) {
            return;
        }
        self.connect(slot);
        let controller_handle = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller_handle) || self.controllers.get(&slot) != Some(&controller_handle) {
            return;
        }
        let Some(expected) = self.players.connection_identity(slot) else {
            return;
        };
        let event_tick = s2sdk::GetGameTickCount();
        if event_tick < 0 {
            return;
        }
        self.pending_takeovers.retain(|pending| pending.slot != slot);
        self.pending_takeovers.push(PendingTakeover {
            slot,
            controller_handle,
            expected,
            round: self.controller.generation(),
            event_tick,
        });
    }

    fn takeover_current(&self, takeover: PendingTakeover) -> bool {
        takeover.round == self.controller.generation()
            && self.controllers.get(&takeover.slot) == Some(&takeover.controller_handle)
            && s2sdk::PlayerSlotToEntHandle(takeover.slot) == takeover.controller_handle
            && self.players.connection_identity(takeover.slot) == Some(takeover.expected)
    }

    fn apply_pending_takeovers(&mut self, tick: i32) {
        let pending = std::mem::take(&mut self.pending_takeovers);
        for takeover in pending {
            if !self.takeover_current(takeover) {
                continue;
            }
            if tick <= takeover.event_tick {
                self.pending_takeovers.push(takeover);
                continue;
            }
            let player = LivePlayer::resolve(takeover.slot).filter(|player| {
                player.controller_handle == takeover.controller_handle && player.pawn_controller() == Some(takeover.controller_handle)
            });
            let Some(player) = player else {
                self.pending_takeovers.push(takeover);
                continue;
            };
            let Some(identity) = self.players.takeover_identity(takeover.expected, player.pawn_handle as u32) else {
                continue;
            };
            self.cancel_grapple_player(takeover.slot);
            let task = PlayerTask {
                player: identity,
                round: takeover.round,
            };
            let mut owners = self.tracked_pawn_owners(player.pawn_handle as u32);
            owners.sort_unstable();
            let effect_sources = owners
                .iter()
                .copied()
                .filter(|slot| {
                    self.effects.get(slot).is_some_and(|effect| {
                        effect.round == takeover.round
                            && effect.identity.pawn_handle == player.pawn_handle as u32
                            && self.players.identity(effect.identity.slot) == Some(effect.identity)
                    })
                })
                .collect::<Vec<_>>();
            let suicide_sources = owners
                .iter()
                .copied()
                .filter(|slot| {
                    let entry_owns_pawn = self.suicides.entries.get(slot).is_some_and(|entry| {
                        entry.task.round == takeover.round
                            && entry.task.player.pawn_handle == player.pawn_handle as u32
                            && entry.player.pawn_handle as u32 == player.pawn_handle as u32
                            && self.players.identity(entry.task.player.slot) == Some(entry.task.player)
                    });
                    let pending_finish_owns_pawn = self.suicides.pending.iter().any(|action| {
                        matches!(
                            action,
                            crate::suicide::Action::Finish {
                                task: queued,
                                player: queued_player,
                                after_round_end: true,
                                ..
                            } if queued.player.slot == *slot
                                && queued.player.pawn_handle == player.pawn_handle as u32
                                && queued_player.slot == *slot
                                && queued_player.pawn_handle == player.pawn_handle
                                && self.players.identity(queued.player.slot) == Some(queued.player)
                        )
                    });
                    entry_owns_pawn || pending_finish_owns_pawn
                })
                .collect::<Vec<_>>();
            let previous_target_pawn = self.players.identity(takeover.slot).map(|current| current.pawn_handle);
            let mut failures = Vec::new();
            let mut retired = Vec::new();
            let takeover_context = format!(
                "slot={} pawn={} controller={}",
                takeover.slot, player.pawn_handle, player.controller_handle
            );
            let suicide_source = match self.suicides.takeover(&suicide_sources, player, task) {
                Ok(source) => source,
                Err(error) => {
                    failures.push(Fault::operation("bot_takeover.suicide", error).context(&takeover_context));
                    failures.extend(
                        self.suicides
                            .retire_takeover(&suicide_sources, player, takeover.round)
                            .into_iter()
                            .map(|error| Fault::mechanism(Mechanism::Suicide, error).context("bot takeover cleanup")),
                    );
                    None
                }
            };
            self.cancel_takeover_work(&owners, previous_target_pawn, task, player, suicide_source);
            if self.effects.get(&takeover.slot).is_some_and(|effect| {
                effect.identity.pawn_handle != player.pawn_handle as u32 || self.players.identity(effect.identity.slot) != Some(effect.identity)
            }) && let Some(mut effect) = self.effects.remove(&takeover.slot)
            {
                if let Err(error) = effect.restore_retired_state(&mut self.equipment_lifecycle) {
                    failures.push(error.context(format!("effect restoration deferred for slot={}", takeover.slot)));
                    retired.push((takeover.slot, effect));
                } else if !effect.recovery_complete() {
                    retired.push((takeover.slot, effect));
                }
            }

            let effect_source = effect_sources
                .iter()
                .copied()
                .find(|slot| *slot == takeover.slot)
                .or_else(|| effect_sources.first().copied());
            if let Some(source) = effect_source
                && let Some(mut effect) = self.effects.remove(&source)
            {
                let transfer = self.controller.current_mode().map_or_else(
                    || Err(Fault::operation("bot_takeover.effect", "active pawn effect has no current mode")),
                    |mode| effect.takeover(player, identity, takeover.round, mode),
                );
                match transfer {
                    Ok(()) => {
                        self.effects.insert(takeover.slot, effect);
                    }
                    Err(error) => {
                        let error = if error.scope == Scope::Global {
                            error
                        } else {
                            Fault::operation("bot_takeover.effect", error.to_string())
                        };
                        failures.push(error.context(format!("{takeover_context} source_slot={source}")));
                        retired.push((source, effect));
                    }
                }
            }
            for source in effect_sources.into_iter().filter(|source| Some(*source) != effect_source) {
                failures.push(Fault::operation(
                    "bot_takeover.effect",
                    format!("{takeover_context} source_slot={source}: duplicate effect owner was retired"),
                ));
                if let Some(effect) = self.effects.remove(&source) {
                    retired.push((source, effect));
                }
            }

            self.combat.takeover(&owners, task, &self.players);
            let armed = self.death_explosives.takeover(&owners, task, &self.players);

            if self.players.takeover(takeover.expected, player.pawn_handle as u32) != Some(identity) {
                failures
                    .push(Fault::operation("bot_takeover.identity", "player identity changed while applying takeover").context(&takeover_context));
                if let Some(effect) = self.effects.remove(&takeover.slot) {
                    retired.push((takeover.slot, effect));
                }
                self.engine_actions.retain_mut(|action| match action {
                    EngineAction::Suicide(action) => !matches!(action, suicide::Action::SelfDestruct(action) if action.task() == task),
                    _ => true,
                });
                failures.extend(
                    self.suicides
                        .retire_takeover(&suicide_sources, player, takeover.round)
                        .into_iter()
                        .map(|error| Fault::mechanism(Mechanism::Suicide, error).context("bot takeover cleanup")),
                );
            } else {
                if self.boss_overlay_owned_on_takeover() {
                    let now = s2sdk::GetGameTime();
                    if let Err(fault) = self
                        .retire_boss_evolution_for_takeover(task, now)
                        .and_then(|()| self.renew_boss_battle_skill_for_takeover(task, now))
                    {
                        failures.push(fault);
                    }
                }
                self.sync_movement_mutators(takeover.slot);
                if armed {
                    self.say(takeover.slot, "death_explosion.armed", &[]);
                }
                self.chickens.takeover_pawn(task);
                self.afterburns.takeover_pawn(task, player);
                self.takeover_composed(task, player);
                self.takeover_trampoline(&owners, task.player);
                self.chrono.takeover(task, player);
            }
            for (slot, mut effect) in retired {
                match effect.restore_retired_state(&mut self.equipment_lifecycle) {
                    Ok(()) if !effect.recovery_complete() => self.retired_effects.push(effect),
                    Ok(()) => {}
                    Err(error) => {
                        self.retired_effects.push(effect);
                        failures.push(error.context(format!("effect restoration deferred for slot={slot}")));
                    }
                }
            }
            for error in failures {
                self.handle_fault(error);
            }
        }
    }

    fn tracked_pawn_owners(&self, pawn_handle: u32) -> Vec<i32> {
        self.players.pawn_owners(pawn_handle)
    }

    fn cancel_takeover_work(
        &mut self,
        owners: &[i32],
        previous_target_pawn: Option<u32>,
        takeover_task: PlayerTask,
        takeover_player: LivePlayer,
        suicide_source: Option<i32>,
    ) {
        let target = takeover_task.player.slot;
        let pawn = takeover_task.player.pawn_handle;
        if let Err(fault) = self.weapon_charge.release_pawn(pawn as i32) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.weapon_charge.release_slot(target) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.release_stasis_render_pawn(pawn as i32) {
            self.record_fault(fault);
        }
        if let Some(previous) = previous_target_pawn.filter(|previous| *previous != pawn)
            && let Err(fault) = self.release_stasis_render_pawn(previous as i32)
        {
            self.record_fault(fault);
        }
        let mut slots = owners.to_vec();
        slots.push(target);
        slots.sort_unstable();
        slots.dedup();
        for &slot in &slots {
            self.cancel_fire_rate(slot);
            self.rewind.forget(slot);
            self.recipes.forget(slot);
            self.recipe_hurt.forget(slot);
        }
        self.knife_strikes.retain(|_, lease| !slots.iter().any(|slot| lease.involves(*slot)));
        self.takeover_teamkills(&slots, takeover_task, takeover_player);
        self.takeover_shockwave_targets(&slots, takeover_task);
        self.combat.cancel_actions_for(&slots);
        let mut pending = std::mem::take(&mut self.pending);
        pending.retain(|(task, _, action)| {
            if slots.contains(&task.player.slot) {
                self.cancel_pending(*action);
                false
            } else {
                true
            }
        });
        self.pending = pending;
        self.impacts
            .retain(|impact| !slots.contains(&impact.task.player.slot) && !slots.contains(&impact.victim_task.player.slot));
        self.respawning.cancel_slots(&slots);
        self.ordinary_chickens.cancel_purchases_for_slots(&slots);
        self.healthshot.cancel_purchases_for_slots(&slots);
        self.engine_actions.retain_mut(|action| match action {
            EngineAction::Composed(action) => !slots.contains(&action.task().player.slot),
            EngineAction::Shooting(action) => !action.involves(&slots),
            EngineAction::Stasis(finish) => !finish.involves(&slots),
            EngineAction::Recipe(context) => !context.involves(&slots),
            // The executor releases the prepared leases if this life changed.
            EngineAction::LethalRecipe(_) => true,
            EngineAction::Proximity(action) => !action.involves(&slots),
            EngineAction::GrenadeGuidance(action) => !action.involves(&slots),
            EngineAction::GrenadeGuidanceFuseRestore(..) => true,
            EngineAction::Grapple(grapple::Action::Acquire { task, .. } | grapple::Action::Pull { task, .. }) => !slots.contains(&task.player.slot),
            EngineAction::Grapple(grapple::Action::RemoveBeam { .. }) => true,
            EngineAction::Shockwave(action) => !action.involves(&slots),
            EngineAction::RandomGrenadeFuse(_) | EngineAction::RandomFuseRelease(_) => true,
            EngineAction::Teamkill(action) => !action.involves(&slots),
            EngineAction::Rollback(task, _)
            | EngineAction::Loadout(task, _, _)
            | EngineAction::SettleLoadout(task, _, _)
            | EngineAction::Upgrade(task, _, _)
            | EngineAction::Presentation(task, _) => !slots.contains(&task.player.slot),
            EngineAction::Chicken(action) => !action.involves(&slots),
            EngineAction::Healthshot(action) => !action.involves(&slots),
            EngineAction::Afterburn(action) => !action.involves(&slots),
            EngineAction::Respawn(action) => !action.involves(&slots),
            EngineAction::Suicide(action) => action.retain_for_takeover(&slots, suicide_source, takeover_task, takeover_player),
            EngineAction::PotatoMine(blast) => !slots.contains(&blast.source.slot),
            EngineAction::GrenadeLauncher(shot) => !slots.contains(&shot.task.player.slot),
            EngineAction::WeaponChargeFeedback(action) => !action.involves(&slots),
            EngineAction::KnifeParry(action) => !action.involves(&slots),
            EngineAction::Combat(action) => !action.involves(&slots),
            EngineAction::ProjectileImpact(impact) => !slots.contains(&impact.task.player.slot) && !slots.contains(&impact.victim_task.player.slot),
            EngineAction::Projectile(action) => match action.kind {
                crate::projectiles::ActionKind::SpawnKnife { task, .. } => !slots.contains(&task.player.slot),
                crate::projectiles::ActionKind::Remove { .. } => true,
            },
            EngineAction::HostageRescue(action) => !slots.contains(&action.task.player.slot),
            EngineAction::Equipment(equipment::Action::Refill(refill)) => !slots.contains(&refill.task.player.slot),
            EngineAction::GroundKnives(batch) => !slots.contains(&batch.task.player.slot),
            EngineAction::GrenadeRain(action) => !slots.contains(&action.task.player.slot),
            EngineAction::Equipment(equipment::Action::Remove { .. })
            | EngineAction::Bomb(_)
            | EngineAction::EndRound(_, _)
            | EngineAction::FootballGoal(_, _)
            | EngineAction::Football(_)
            | EngineAction::WoodBuild(..)
            | EngineAction::Hud(_) => true,
        });
        for slot in slots {
            self.equipment_lifecycle.cancel_player(slot);
            let owned_pawn = if slot == target {
                previous_target_pawn.or(Some(pawn))
            } else {
                Some(pawn)
            };
            self.projectiles.retire_player(slot, owned_pawn);
        }
    }

    fn queue(&mut self, player: PlayerIdentity, tick: i32, action: PendingAction) {
        let task = PlayerTask {
            player,
            round: self.controller.generation(),
        };
        if !self.pending.iter().any(|(pending, _, queued)| *pending == task && *queued == action) {
            self.pending.push((task, tick, action));
        }
    }

    fn forget_player(&mut self, slot: i32) {
        self.forget_boss_battle_entrant(slot);
        self.team_conversions.relinquish(slot);
        self.team_conversions.changed_life(slot);
        self.rewind.forget(slot);
        self.recipes.forget(slot);
        self.recipe_hurt.forget(slot);
        if let Err(fault) = self.weapon_charge.release_slot(slot) {
            self.record_fault(fault);
        }
        if let Some(identity) = self.players.identity(slot) {
            if let Err(fault) = self.release_stasis_render_pawn(identity.pawn_handle as i32) {
                self.record_fault(fault);
            }
            self.retire_boss_evolution(identity);
            self.boss_battle_eliminate(identity);
        }
        self.death_explosives.forget(slot);
        self.clear_region_player_life(slot);
        self.forget_teamkill(slot);
        self.ordinary_chickens.clear_pending_chicken_blast_for_slot(slot);
        if let Some(identity) = self.players.identity(slot) {
            self.clear_composed_life(identity);
            self.afterburns.clear_life(PlayerTask {
                round: self.controller.generation(),
                player: identity,
            });
        }
        self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
        self.healthshot.cancel_purchase(slot, &mut self.engine_actions);
        self.chickens.clear_slot(slot);
        self.ordinary_chickens.forget_input(slot);
        self.combat.forget_player(slot);
        self.pending_takeovers.retain(|pending| pending.slot != slot);
        if let Err(error) = self.suicides.forget(slot) {
            self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide disconnect cleanup"));
        }
        self.equipment_lifecycle.cancel_player(slot);
        self.projectiles
            .retire_player(slot, self.players.identity(slot).map(|player| player.pawn_handle));
        self.retire_effect(slot);
        self.players.disconnect(slot);
        self.controllers.remove(&slot);
        if let Some(preferences) = self.preferences.as_mut() {
            preferences.forget(slot);
        }
        self.welcomes.retain(|(identity, _)| identity.slot != slot);
        self.pending.retain(|(task, _, _)| task.player.slot != slot);
        self.respawning.cancel_player_respawns(slot);
    }

    fn retire_effect(&mut self, slot: i32) {
        self.knife_strikes.retain(|_, lease| !lease.involves(slot));
        self.cancel_grapple_player(slot);
        self.night_vision.remove_player(slot);
        if let Err(error) = self.identification.remove_player(slot) {
            self.record_fault(error);
        }
        if let Err(error) = self.ghost.remove_player(slot) {
            self.handle_fault(error);
        }
        let has_pending_loadout = self.effects.get(&slot).is_some_and(Effect::has_pending_loadout);
        if has_pending_loadout && self.controller.current_mode().is_some_and(|mode| mode.c4_count.is_some()) {
            self.suicides.c4_assigned = false;
            self.engine_actions
                .retain(|action| !matches!(action, EngineAction::Suicide(suicide::Action::GrantC4(task, _)) if task.player.slot == slot));
        }
        let Some(effect) = self.effects.remove(&slot) else { return };
        let index = self.retired_effects.len();
        self.retired_effects.push(effect);
        if let Err(error) = restore_or_retain(&mut self.retired_effects, index, |effect| {
            effect.restore_retired_state(&mut self.equipment_lifecycle)?;
            Ok(effect.recovery_complete())
        }) {
            self.handle_fault(error.context(format!("effect restoration deferred for slot={slot}")));
        }
    }

    fn retry_third_person_map_detach(&mut self) -> Result<(), String> {
        if self.third_person_map_detach_pending {
            crate::effects::discard_third_person_map_targets()?;
            self.third_person_map_detach_pending = false;
        }
        Ok(())
    }

    fn cleanup_effects(&mut self, round_end: bool) {
        self.round_transition_waiting = false;
        self.cleanup_effects_with_round_lifetime(round_end, false);
    }

    fn cleanup_after_round_start_wait(&mut self) -> bool {
        let waiting_for_selection = self.round_transition_waiting
            && self.faults.recovery == Recovery::Ready
            && self.controller.enabled()
            && self.controller.phase() == Phase::Idle
            && self.controller.current_mode().is_none();
        if waiting_for_selection {
            self.cleanup_round_effects(false);
        } else {
            self.cleanup_effects(false);
        }
        waiting_for_selection
    }

    fn cleanup_round_effects(&mut self, round_end: bool) {
        self.round_transition_waiting = true;
        self.cleanup_effects_with_round_lifetime(round_end, true);
    }

    fn cleanup_effects_with_round_lifetime(&mut self, round_end: bool, round_transition: bool) {
        self.wood_build.clear();
        self.launcher_flights.clear();
        self.knife_strikes.clear();
        self.team_conversions.release_all();
        self.begin_boss_cleanup();
        // On the terminal kill, retain corpse masking through the round-end
        // presentation; prestart restores it before the engine reuses the Pawn.
        if !round_end && let Err(fault) = self.death_presentation.restore_bodies(|_| true) {
            self.record_fault(fault);
        }
        self.cancel_all_grapples(grapple::StopReason::RoundEnded);
        self.settling_loadouts.clear();
        if let Err(error) = self.retry_third_person_map_detach() {
            // Do not resume with old-map native targets still published.
            self.record_fault(Fault::global(error));
        }
        self.public_properties.clear_round_inventory();
        self.night_vision.cleanup_all();
        if round_transition {
            self.clear_chicken_round_work();
            if !self.has_ended_chickens() {
                self.advance_chicken_round(self.controller.generation());
            }
            self.suicides.feedback.expire(s2sdk::GetGameTime());
        } else {
            self.cleanup_ordinary_chickens();
        }
        self.healthshot.clear_round();
        self.clear_regions_round();
        self.mutators = None;
        self.cleanup_composed();
        self.shooting = shooting::State::default();
        self.stop_grenade_guidance_for_cleanup();
        self.teamkills = teamkill::State::default();
        self.afterburns.clear_all();

        if let Err(error) = self.air_strafe.apply(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.pose_motion.apply_pose(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.player_bunnyhop.apply_player_bunnyhop(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.ground_reverse.apply(None) {
            self.record_fault(error);
        }
        if let Err(error) = self.player_ground_support.apply_player_ground_support(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.ghost.clear() {
            self.record_fault(error);
        }
        if let Err(error) = self.identification.clear() {
            self.record_fault(error);
        }
        self.pending_takeovers.clear();
        let suicide_cleanup = if round_end {
            self.suicides.cleanup_after_round_end()
        } else {
            self.suicides.cleanup()
        };
        if let Err(error) = suicide_cleanup {
            self.record_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide round cleanup"));
        }
        if !round_transition {
            self.suicides.feedback.clear();
        }
        self.combat.clear();
        self.equipment_lifecycle.cancel_all();
        self.clear_grenade_rain();
        if let Err(fault) = self.recoil_impulse.apply(false) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.team_flash.apply(false) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.reload_sync.apply(reload_sync::Policy::OFF) {
            self.record_fault(fault);
        }
        self.impacts.clear();
        self.chicken_impacts.clear();
        self.projectiles.clear();
        self.pending.clear();
        self.team_match = None;
        self.football.clear_round();
        self.rewind.clear();
        self.recipe_hurt.clear();
        self.recipes.clear();
        self.leave_chicken.retire();
        if let Err(fault) = self.chrono.cleanup() {
            self.record_fault(fault);
        }
        if let Err(fault) = self.weapon_charge.cleanup() {
            self.record_fault(fault);
        }
        if let Err(fault) = self.c4_access.plant(false) {
            self.record_fault(fault);
        }
        self.periodic_movement = None;
        self.money_income = None;
        self.suicides.c4_assigned = false;
        self.death_explosives = suicide::DeathExplosions::default();
        self.potato_mines = potato_mine::Samples::default();
        self.engine_actions.retain(|action| {
            matches!(action, EngineAction::GrenadeGuidanceFuseRestore(_) | EngineAction::RandomFuseRelease(_))
                || (round_end && matches!(action, EngineAction::Suicide(suicide::Action::DeathBlast(_))))
        });
        self.respawning.clear();
        let bomb_cleanup = if round_end {
            self.bombs.cleanup_after_round_end(self.controller.generation())
        } else {
            self.bombs.cleanup()
        };
        self.restore_completed_native_bomb_scales();
        if let Err(error) = bomb_cleanup {
            self.record_fault(Fault::round(error).context("bomb round cleanup"));
        }
        let previously_retired = self.retired_effects.len();
        let slots = self.effects.keys().copied().collect::<Vec<_>>();
        for slot in slots {
            let effect = self.effects.get_mut(&slot).expect("effect slot exists");
            let result = if self.players.identity(effect.identity.slot) == Some(effect.identity) {
                effect.restore(&mut self.equipment_lifecycle, round_transition)
            } else {
                effect.restore_retired_state(&mut self.equipment_lifecycle)
            };
            match result {
                Ok(()) if effect.recovery_complete() => {
                    self.effects.remove(&slot);
                }
                Ok(()) => {}
                Err(error) => {
                    if effect.pawn_properties_retired() {
                        let retired = self.effects.remove(&slot).expect("restoring this effect");
                        if retired.pawn_retry_pending() {
                            self.retired_effects.push(retired);
                        }
                    }
                    self.record_fault(error);
                }
            }
        }
        for index in (0..previously_retired).rev() {
            if let Err(error) = self.restore_retired_equipment(index, round_transition) {
                self.record_fault(error);
            }
        }
        self.retry_ammo_restores();
        if let Err(error) = self.parameters.restore() {
            self.record_fault(Fault::round(error));
        }
    }
    pub fn shutdown(&mut self) -> Result<(), String> {
        // Native hook cleanup runs before Runtime shutdown, so a configured healthshot override is no longer wanted.
        self.healthshot.stop_hooks();
        self.ground_reverse.retry_cleanup();
        self.player_ground_support.retry_cleanup();
        if let Err(error) = self.reload_sync.shutdown() {
            self.record_fault(error);
        }
        self.air_strafe.retry_cleanup();
        self.pose_motion.retry_cleanup();
        self.player_bunnyhop.retry_cleanup();
        self.restore_death_ragdoll_gates();
        self.public_properties.restore_all();
        self.welcomes.clear();
        if let Err(fault) = self.bombs.acknowledge_shutdown_removals() {
            self.record_fault(fault);
        }
        self.restore_c4_defuse();
        self.cleanup_effects(false);
        self.restore_team_names();
        if let Err(error) = self.healthshot.restore() {
            self.record_fault(error);
        }
        self.finish_round_log("unload");
        if self.target_attack_callback_attempted {
            if !set_target_attack_callback(false) {
                return Err("could not release attack command callback".into());
            }
            self.target_attack_callback_attempted = false;
        }
        if self.cleanup_complete() && self.public_properties.is_restored() && self.c4_access.is_clean() {
            Ok(())
        } else {
            Err("owned properties or ConVars remain unrestored; snapshots retained for shutdown retry".into())
        }
    }

    fn restore_team_names(&mut self) {
        if let Err(error) = self.team_names.restore() {
            // Keep the owned global names in the cleanup gate until restored.
            self.record_fault(Fault::round(error).context("team names"));
        }
    }

    pub(crate) fn text(&self, slot: i32, key: &'static str, args: &[(&str, &str)]) -> String {
        self.texts
            .render_marked(&crate::i18n::language(slot, &self.texts), key, args)
            .expect("validated message template and arguments")
    }

    pub(crate) fn message(&self, slot: i32, message: crate::i18n::Message) -> String {
        message.render(&self.texts, &crate::i18n::language(slot, &self.texts))
    }

    pub(crate) fn say(&self, slot: i32, key: &'static str, args: &[(&str, &str)]) {
        crate::i18n::send_chat(slot, &self.text(slot, key, args));
    }

    pub(crate) fn say_message(&self, slot: i32, message: crate::i18n::Message) {
        crate::i18n::send_chat(slot, &self.message(slot, message));
    }

    pub(crate) fn broadcast(&self, key: &'static str, args: &[(&str, &str)]) {
        // Render each player's language, but share the first prefix draw for this broadcast.
        let prefix = crate::i18n::ChatPrefix::default();
        for slot in 0..s2sdk::GetMaxClients() {
            if s2sdk::IsClientInGame(slot) {
                let text = self.text(slot, key, args);
                crate::i18n::send_chat_with_prefix(slot, &text, &prefix);
            }
        }
    }

    fn team_match_text(&self, slot: i32) -> String {
        self.team_match.as_ref().map_or_else(
            || self.text(slot, "team.waiting", &[]),
            |game| {
                self.text(
                    slot,
                    "team.info",
                    &[
                        ("t", &game.scores()[0].to_string()),
                        ("ct", &game.scores()[1].to_string()),
                        ("seconds", &format!("{:.0}", game.remaining(s2sdk::GetGameTime()))),
                    ],
                )
            },
        )
    }

    pub(crate) fn purchase_error(&self, slot: i32, error: crate::cash::PurchaseError) -> crate::i18n::Message {
        use crate::{
            cash::{PurchaseError, RefundStatus},
            i18n::Message,
        };
        match error {
            PurchaseError::Insufficient { item, price } => Message::new("purchase.insufficient")
                .arg("item", self.text(slot, item.key(), &[]))
                .arg("price", price),
            PurchaseError::Debit(error) => Message::new("purchase.debit").arg("error", error),
            PurchaseError::Rejected(key) => Message::new(key),
            PurchaseError::Delivery { detail, refund } => match refund {
                RefundStatus::Refunded => Message::new("purchase.refunded").arg("error", detail),
                RefundStatus::OwnershipChanged => Message::new("purchase.ownership_changed").arg("error", detail),
                RefundStatus::RefundFailed(error) => Message::new("purchase.refund_failed").arg("error", format!("{detail}; {error}")),
            },
        }
    }

    pub(crate) fn command_connection_id(&self, slot: i32) -> Option<u64> {
        self.players.connection_identity(slot).map(PlayerIdentity::connection_generation)
    }

    pub fn command(&mut self, command: Command, slot: i32) -> Result<String, String> {
        match command {
            Command::Status => {
                let logging = logging::settings();
                let summary = format!(
                    "[FunRounds] {} enabled={} phase={:?} current={} next={} pending_reload={} effects_ready={} log_file_level={} log_console_level={}",
                    funrounds_core::VERSION,
                    self.controller.enabled(),
                    self.controller.phase(),
                    self.controller.current_mode().map_or("ordinary", |mode| mode.id.as_str()),
                    self.controller.forced_next().unwrap_or("random"),
                    self.controller.pending_config().is_some(),
                    self.effects_ready,
                    logging.file_level,
                    logging.console_level,
                );
                let (hostage_rescue_available, hostage_rescue_reason) = self.hostage_rescue_status();
                let details = format!(
                    "config={}\n{}\ncommand_permissions_api={}\ncapabilities={:?}\nexcluded={}\nfootball_auto={}\ncapability_reasons={}\nhostage_rescue_compat_enabled={}\nhostage_rescue_compat_available={}\nhostage_rescue_compat_reason={}\nhostage_rescue_compat_owner={}",
                    self.config_path.display(),
                    self.mutator_status(),
                    crate::permissions::available(),
                    self.controller.capabilities(),
                    self.controller
                        .config()
                        .map(|config| self.excluded_mode_reasons(config))
                        .unwrap_or_default(),
                    self.football.discovery_status(),
                    self.capability_reasons.join(";"),
                    self.controller.hostage_rescue_compat_enabled()
                        && !crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES),
                    hostage_rescue_available,
                    hostage_rescue_reason,
                    if crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES) {
                        "imomoe_server_fixes"
                    } else {
                        "funrounds"
                    },
                );
                Ok(format_status(
                    &summary,
                    &self.faults,
                    !self.effects_ready && !self.cleanup_complete(),
                    &details,
                ))
            }
            Command::List => Ok(self.controller.config().map_or_else(
                || self.text(slot, "command.no_config", &[]),
                |config| {
                    config
                        .modes
                        .iter()
                        .map(|mode| {
                            format!(
                                "{} enabled={} {}",
                                mode.id,
                                mode.enabled,
                                mode.localized_name(&self.texts, self.texts.default_language())
                                    .expect("validated mode name")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            )),
            Command::ListNext => {
                use funrounds_core::ModeEligibility;
                self.refresh_next_mode_eligibility(football::LayoutQuery::Preview);
                let Some(config) = self.controller.next_config() else {
                    return Ok(self.text(slot, "command.no_config", &[]));
                };
                let texts = self.pending_texts.as_ref().unwrap_or(&self.texts);
                Ok(config
                    .modes
                    .iter()
                    .map(|mode| {
                        let name = mode.localized_name(texts, texts.default_language()).expect("validated mode name");
                        let eligibility = match self.controller.mode_eligibility(mode, config.chicken.is_some()) {
                            ModeEligibility::Eligible => "eligibility=eligible".into(),
                            ModeEligibility::Disabled => "eligibility=disabled".into(),
                            ModeEligibility::Missing(missing) => format!("eligibility=missing missing={}", missing.join(",")),
                        };
                        format!("{} {eligibility} {name}", mode.id)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            Command::Next(next) => {
                if let funrounds_core::NextMode::Id(id) = &next {
                    self.refresh_next_mode_eligibility(football::LayoutQuery::Named(id));
                } else {
                    self.refresh_map_name();
                }
                self.controller.force_next(next)?;
                Ok(self.text(slot, "command.next", &[("mode", self.controller.forced_next().unwrap_or("random"))]))
            }
            Command::Reload => {
                let candidate = (|| {
                    let config = Config::load(&self.config_path)?;
                    let texts = crate::i18n::load(&self.i18n_path, &config.default_language, true, Some(&config))?;
                    texts.validate_config(&config)?;
                    Ok::<_, String>((config, texts))
                })();
                let (candidate, texts) = candidate.inspect_err(|error| {
                    logging::event(
                        LogLevel::Error,
                        "config",
                        &format!("event=reload_rejected Configuration reload rejected: {error}"),
                    );
                })?;
                weapon_charge::set_pending_particles(Some(&candidate), true);
                let settings = candidate.logging;
                logging::configure(settings);
                report_config_warnings(&candidate);
                self.controller.queue_config(candidate);
                self.pending_texts = Some(texts);
                logging::event(
                    LogLevel::Info,
                    "config",
                    &format!(
                        "event=reload_queued file_level={} console_level={} retention_days={} Logging settings applied; gameplay reload queued",
                        settings.file_level, settings.console_level, settings.retention_days
                    ),
                );
                Ok(self.text(slot, "command.reload", &[]))
            }
            Command::Enable(enabled) => {
                let was_enabled = self.controller.enabled();
                if was_enabled != enabled {
                    logging::event(
                        LogLevel::Info,
                        "lifecycle",
                        &format!("event=plugin_enabled_changed enabled={enabled} Administrator changed gameplay activation"),
                    );
                    self.prestarted_round = None;
                    self.warmup_activation_pending = enabled && self.warmup_active;
                }
                if !enabled {
                    self.ground_reverse.retry_cleanup();
                    self.player_ground_support.retry_cleanup();
                    self.reload_sync.retry_cleanup();
                    self.air_strafe.retry_cleanup();
                    self.pose_motion.retry_cleanup();
                    self.player_bunnyhop.retry_cleanup();
                    self.cleanup_effects(false);
                    self.restore_team_names();
                    self.welcomes.clear();
                    self.hostage_rescue.clear_attempts();
                }
                if enabled && !was_enabled {
                    self.public_properties.restore_all();
                }
                self.controller.set_enabled(enabled);
                if !enabled {
                    self.restore_c4_defuse();
                    self.public_properties.restore_all();
                    self.finish_recovery();
                    self.summarize_round_warnings();
                }
                Ok(self.text(slot, "command.enabled", &[("enabled", &enabled.to_string())]))
            }
            Command::Info => {
                let mut information = format!("FunRounds {}\n", funrounds_core::VERSION);
                let language = crate::i18n::language(slot, &self.texts);
                if let Some(mode) = self.controller.current_mode() {
                    let phase = self.text(
                        slot,
                        match self.controller.phase() {
                            Phase::Preparing => "phase.preparing",
                            Phase::Running => "phase.running",
                            Phase::Warmup => "phase.warmup",
                            Phase::Idle => "phase.ordinary",
                        },
                        &[],
                    );
                    let name = mode.localized_name(&self.texts, &language)?;
                    let description = mode.localized_description(&self.texts, &language)?;
                    information += &self.text(
                        slot,
                        "info.mode",
                        &[("phase", &phase), ("id", &mode.id), ("name", &name), ("description", &description)],
                    );
                    if let Some(effect) = self.effects.get(&slot).filter(|e| {
                        Some(e.identity) == self.players.identity(slot)
                            && LivePlayer::resolve(slot).is_some_and(|p| p.pawn_handle as u32 == e.identity.pawn_handle)
                    }) {
                        let movement = effect.personal_movement();
                        for (key, value) in [("mutator.info.speed", movement.speed), ("mutator.info.gravity", movement.gravity)] {
                            if let Some(value) = value {
                                information.push('\n');
                                information += &self.text(slot, key, &[("value", &value.to_string())]);
                            }
                        }
                    }
                } else {
                    information += &self.text(slot, "info.ordinary", &[]);
                }
                if self
                    .controller
                    .current_mode()
                    .is_some_and(|mode| mode.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
                {
                    information += &self.team_match_text(slot);
                }
                Ok(information)
            }
            Command::C4 => self.request_suicide(slot, false),
            Command::Suicide => self.request_suicide(slot, true),
            Command::Chicken => self.request_chicken(slot),
            Command::Healthshot => self.request_healthshot(slot),
            Command::NightVision => {
                if self.controller.enabled() && self.faults.recovery == Recovery::Ready {
                    let default_settings;
                    let settings = if let Some(config) = self.controller.config() {
                        config.night_vision.as_ref()
                    } else {
                        default_settings = funrounds_core::NightVisionSettings::default();
                        Some(&default_settings)
                    };
                    if let Some(settings) = settings
                        && let Some(enabled) = self.night_vision.toggle(slot, settings)
                        && let Some(cue) = if enabled { &settings.cue_on } else { &settings.cue_off }
                    {
                        crate::sounds::play(cue, slot);
                    }
                }
                Ok(String::new())
            }
            Command::Wire(wire) => self.quickdefuse_wire(slot, wire),
            Command::Help => Ok(self.text(slot, "help.body", &[])),
            Command::Knock(enabled) => {
                if !self.classic_enabled() {
                    return Err(self.text(slot, "public.unavailable", &[]));
                }
                self.connect(slot);
                if self.players.connection_identity(slot).is_none() {
                    return Err("fr_knock requires an in-game player".into());
                }
                let feedback = self.preferences.as_mut().ok_or_else(|| "player preferences are closing".to_owned())?.set(
                    slot,
                    crate::preferences::authenticated_id(slot),
                    enabled,
                );
                Ok(match feedback {
                    Some(result) => self.knock_feedback(slot, result),
                    None => self.text(slot, "preference.loading", &[]),
                })
            }
        }
    }

    fn knock_feedback(&mut self, slot: i32, feedback: Result<crate::preferences::PreferenceFeedback, String>) -> String {
        use crate::preferences::PreferencePersistence;
        match feedback {
            Ok(feedback) => {
                let value = self.text(slot, feedback.value.key(), &[]);
                match feedback.persistence {
                    PreferencePersistence::SessionOnly => self.text(slot, "preference.session", &[("value", &value)]),
                    PreferencePersistence::Unchanged => self.text(slot, "preference.unchanged", &[("value", &value)]),
                    PreferencePersistence::Queued => self.text(slot, "preference.queued", &[("value", &value)]),
                    PreferencePersistence::Failed(error) => {
                        self.record_fault(Fault::operation_for_slot("preferences.save", slot, error.clone()));
                        self.text(slot, "preference.failed", &[("value", &value), ("error", &error)])
                    }
                }
            }
            Err(error) => {
                self.record_fault(Fault::operation_for_slot("preferences.load", slot, error.clone()));
                self.text(slot, "preference.load_failed", &[("error", &error)])
            }
        }
    }
}

fn event_weapon_snapshot(player: LivePlayer, attacker: PlayerIdentity, event_weapon: &str) -> Option<KillWeaponTarget> {
    if LivePlayer::resolve(player.slot) != Some(player) {
        return None;
    }
    let item_definition_reader = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    let (handle, classname, item_definition) = unique_event_weapon_details(
        event_weapon,
        s2sdk::GetClientWeapons(player.slot)
            .iter()
            .copied()
            .filter(|handle| s2sdk::IsValidEntHandle(*handle) && s2sdk::GetEntityOwner(*handle) == player.pawn_handle)
            .map(|handle| {
                let classname = s2sdk::GetEntityClassname(handle).to_string();
                let item_definition = unsafe { item_definition_reader(handle) };
                (handle, classname, item_definition)
            }),
    )?;
    Some(KillWeaponTarget {
        attacker,
        handle,
        classname,
        item_definition,
    })
}

#[cfg(test)]
fn unique_event_weapon(event_weapon: &str, weapons: impl IntoIterator<Item = (i32, String, u16)>) -> Option<i32> {
    unique_event_weapon_details(event_weapon, weapons).map(|(handle, _, _)| handle)
}

fn unique_event_weapon_details(event_weapon: &str, weapons: impl IntoIterator<Item = (i32, String, u16)>) -> Option<(i32, String, u16)> {
    if !upgrade_event_weapon(event_weapon) {
        return None;
    }
    let mut matching = weapons.into_iter().filter(|(_, classname, item_definition)| {
        crate::effects::equipment::kill_loadout_source_weapon(classname) && event_weapon_matches(event_weapon, classname, *item_definition)
    });
    let matched = matching.next()?;
    matching.next().is_none().then_some(matched)
}

fn upgrade_event_weapon(event_weapon: &str) -> bool {
    let name = event_weapon.strip_prefix("weapon_").unwrap_or(event_weapon);
    name != "healthshot" && !name.is_empty() && crate::effects::equipment::kill_loadout_source_weapon(&format!("weapon_{name}"))
}

fn event_weapon_matches(event_weapon: &str, classname: &str, item_definition: u16) -> bool {
    let event_weapon = event_weapon_name(event_weapon);
    crate::effects::equipment::give_name_for_original(classname, item_definition)
        .is_some_and(|give_name| event_weapon_name(&give_name) == event_weapon)
}

fn event_weapon_name(name: &str) -> &str {
    match name.strip_prefix("weapon_").unwrap_or(name) {
        "knife" | "knife_t" => "knife",
        name => name,
    }
}

fn fired_weapon(player: LivePlayer, event_weapon: &str) -> Option<FiredWeapon> {
    if LivePlayer::resolve(player.slot) != Some(player) || !crate::effects::firearm_event(event_weapon) {
        return None;
    }
    let handle = s2sdk::GetClientActiveWeapon(player.slot);
    if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityOwner(handle) != player.pawn_handle {
        return None;
    }
    let classname = s2sdk::GetEntityClassname(handle).to_string();
    let item_definition_reader = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    let item_definition = unsafe { item_definition_reader(handle) };
    event_weapon_matches(event_weapon, &classname, item_definition).then_some(FiredWeapon {
        handle,
        classname,
        item_definition,
    })
}

fn weapon_identity_is_current(player: LivePlayer, weapon: &FiredWeapon) -> bool {
    if LivePlayer::resolve(player.slot) != Some(player)
        || s2sdk::GetClientActiveWeapon(player.slot) != weapon.handle
        || !s2sdk::IsValidEntHandle(weapon.handle)
        || s2sdk::GetEntityOwner(weapon.handle) != player.pawn_handle
        || s2sdk::GetEntityClassname(weapon.handle).as_str() != weapon.classname
    {
        return false;
    }
    let item_definition_reader = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    (unsafe { item_definition_reader(weapon.handle) }) == weapon.item_definition
}

fn format_status(summary: &str, faults: &Faults, cleanup_pending: bool, details: &str) -> String {
    format!(
        "{summary} recovery={:?} cleanup_pending={cleanup_pending}{warnings}\nfaults={}\n{details}",
        if cleanup_pending && faults.recovery == Recovery::Ready {
            Recovery::Recovering
        } else {
            faults.recovery
        },
        faults.reasons(),
        warnings = match faults.operation_warning_count() {
            0 => String::new(),
            count => format!(" operation_warnings={count}"),
        },
    )
}

fn report_config_warnings(config: &Config) {
    if crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES) && config.hostage_rescue_compat_configured {
        logging::event(
            LogLevel::Warn,
            "config",
            &format!(
                "event=hostage_rescue_config_ignored legacy_hostage_rescue_compat={} owner=imomoe_server_fixes: migrate this value to sf_hostage_compat and remove the legacy key",
                config.hostage_rescue_compat
            ),
        );
    }
}

fn observe_lifecycle_tick(last: &mut Option<i32>, tick: i32, event: Option<&str>) -> bool {
    // Damage callbacks can rewind ticks; round boundaries can precede the first new-map frame.
    if event.is_some_and(|name| !matches!(name, "round_prestart" | "round_start")) {
        return false;
    }
    last.replace(tick).is_some_and(|previous| tick < previous)
}

fn round_selection_waits(game_warmup: bool, effects_ready_after_cleanup: bool) -> bool {
    game_warmup || !effects_ready_after_cleanup
}

fn warmup_reactivation_needed(state: Option<bool>, warmup_active: bool, phase: Phase, activation_pending: bool, activation_available: bool) -> bool {
    state == Some(true) && warmup_active && phase != Phase::Warmup && !activation_pending && activation_available
}

fn discard_map_effects<T>(effects: &mut HashMap<i32, T>, retired_effects: &mut Vec<T>) {
    effects.clear();
    retired_effects.clear();
}

fn restore_or_retain<T>(retained: &mut Vec<T>, index: usize, restore: impl FnOnce(&mut T) -> Result<bool, Fault>) -> Result<(), Fault> {
    if restore(&mut retained[index])? {
        retained.remove(index);
    }
    Ok(())
}

fn operation_log_fields(fault: &Fault, connection_id: Option<u64>) -> String {
    use std::fmt::Write as _;
    let mut fields = String::new();
    if let Some(connection_id) = connection_id {
        let _ = write!(fields, " connection_id={connection_id}");
    }
    if let Some(reason) = fault.reason {
        let _ = write!(fields, " cause={reason}");
    }
    if let Some(grenade) = fault.grenade {
        let _ = write!(fields, " target={}", grenade.classname());
    }
    fields
}

fn operation_category(operation: &'static str) -> &'static str {
    if operation.starts_with("fr_") {
        return "commands";
    }
    match operation.split('.').next().expect("operation name") {
        "loadout" | "grenade_refill" | "c4" | "ground_knives" | "kill_loadout" | "birth_properties" | "spawn_properties" => "equipment",
        category => category,
    }
}

fn roll_round_equipment(mode: &funrounds_core::Mode, rng: &mut impl rand::Rng) -> Vec<String> {
    if mode.weapons.per_spawn {
        return Vec::new();
    }
    mode.select_equipment(rng).into_iter().map(str::to_owned).collect()
}
fn warmup_spawn_needed(identity: Option<PlayerIdentity>, player: LivePlayer, effect_applied: bool, loadout_pending: bool) -> bool {
    identity.is_none_or(|identity| identity.pawn_handle != player.pawn_handle as u32) || !(effect_applied || loadout_pending)
}

fn escape_html_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn separate_console_output(message: String) -> String {
    format!("\n{message}")
}

fn grenade_thrown_route(mode: Option<&funrounds_core::Mode>, kind: Option<equipment::GrenadeKind>) -> GrenadeThrownRoute {
    let Some((mode, kind)) = mode.zip(kind) else {
        return GrenadeThrownRoute::default();
    };

    GrenadeThrownRoute {
        track_dodgeball_decoy: kind == equipment::GrenadeKind::Decoy && mode.dodgeball,
        replenish: mode.replenish.contains(&kind),
    }
}

#[cfg(test)]
mod tests;
