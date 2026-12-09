// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub(crate) mod afterburn;
mod assist;
mod boss;
pub(crate) mod boss_battle;
mod c4_access;
pub(crate) mod carrier_chicken;
pub(crate) mod chickens;
pub(crate) mod chrono;
pub(crate) mod combat;
mod commands;
mod composed;
pub(crate) mod devour;
mod equipment_transactions;
mod events;
pub(crate) mod football;
mod frame_sync;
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
pub(crate) mod personal_combat;
mod personal_grants;
mod player_lifecycle;
pub(crate) mod player_overlay;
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
mod round_lifecycle;
pub(crate) mod rules;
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
use funrounds_core::v2::{self, Capabilities, Config, Mode, ResolvedPlayerState, RoundController};
use funrounds_core::{
    Ammo, LogLevel, Phase, PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration, RoundKey, RoundRespawn, SelfDamage, TeamDeathmatch,
};
use plugify::Str;
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
    rollback_only: bool,
    slot: i32,
    controller_handle: i32,
    expected: PlayerIdentity,
    round: RoundGeneration,
    event_tick: i32,
}

impl PendingTakeover {
    fn covers_aborted_birth(self, effect: &Effect) -> bool {
        effect.birth_aborted() && (self.rollback_only || effect.round == self.round)
    }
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

fn rule_upgrade_target(effect: &Effect, player: LivePlayer, fired: Option<&FiredWeapon>, on_kill: bool) -> Option<KillWeaponTarget> {
    if let Some(tracked) = tracked_upgrade_weapon(effect, player) {
        return Some(tracked);
    }
    let candidate = if let Some(fired) = fired {
        fired.clone()
    } else {
        if on_kill {
            return None;
        }
        let handle = s2sdk::GetClientActiveWeapon(player.slot);
        if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityOwner(handle) != player.pawn_handle {
            return None;
        }
        FiredWeapon {
            handle,
            classname: s2sdk::GetEntityClassname(handle).to_string(),
            item_definition: unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition.expect("required native ABI checked at startup")(handle) },
        }
    };
    let target = KillWeaponTarget {
        attacker: effect.identity,
        handle: candidate.handle,
        classname: candidate.classname,
        item_definition: candidate.item_definition,
    };
    upgrade_target_current(player, effect.identity, &target).then_some(target)
}

fn upgrade_target_current(player: LivePlayer, identity: PlayerIdentity, target: &KillWeaponTarget) -> bool {
    if !s2sdk::IsValidEntHandle(target.handle) || !equipment::kill_loadout_source_weapon(&target.classname) {
        return false;
    }
    let owner = s2sdk::GetEntityOwner(target.handle);
    let inventory = s2sdk::GetClientWeapons(player.slot);
    let classname = s2sdk::GetEntityClassname(target.handle);
    let read_definition = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    kill_weapon_target_readback_matches(target, identity, true, owner, inventory.as_slice(), classname.as_str(), unsafe {
        read_definition(target.handle)
    })
}

fn prepare_kill_loadout_upgrade(plan: &v2::WeaponsPlan, rng: &mut impl rand::Rng, target: &KillWeaponTarget) -> Option<PreparedUpgrade> {
    let mut candidates = plan.candidates().collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    let mut distinct = candidates
        .iter()
        .copied()
        .filter(|candidate| !equipment::kill_loadout_candidate_matches_classname(candidate, &target.classname))
        .collect::<Vec<_>>();
    if distinct.is_empty() {
        distinct = candidates;
    }
    use rand::seq::IndexedRandom;
    Some(PreparedUpgrade {
        target: target.handle,
        weapon: (*distinct.choose(rng)?).to_owned(),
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
    devour: bool,
}

impl ModeListenerDemand {
    fn from_config(config: Option<&Config>) -> Self {
        let mut demand = Self::default();
        if let Some(config) = config {
            for mode in config.active_modes() {
                demand.grenade_guidance |= mode.world.grenade_guidance.is_some();
                demand.grapple |= mode_demands(config, mode, "grapple");
                demand.devour |= mode_demands(config, mode, "devour");
            }
        }
        demand
    }
}

fn mode_demands(config: &Config, mode: &Mode, capability: &str) -> bool {
    v2::missing_capabilities_for_mode(Capabilities::default(), mode, config, false).contains(&capability)
}

fn active_combat_phase(phase: Phase) -> bool {
    matches!(phase, Phase::Running | Phase::Warmup)
}

fn wall_hang_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetEntityMoveType, __s2sdk_GetClientFlags, __s2sdk_GetClientButtons,
        __s2sdk_GetClientAbsOrigin, __s2sdk_SetEntityAbsVelocity,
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
    Upgrade(PlayerTask, LivePlayer, Option<KillWeaponTarget>, v2::WeaponsPlan),
    OverlayLoadout(PlayerTask, LivePlayer, equipment::OverlayLoadout),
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
    ChainDamage(personal_combat::ChainHit),
    Chicken(chickens::Action),
    Healthshot(healthshot::Action),
    Afterburn(afterburn::Action),
    Grapple(grapple::Action),
    Stasis(chrono::stasis::Finish),
    Devour(devour::Action),
    Rules(rules::RulesAction),
    RuleLoadout(PlayerTask, LivePlayer, Vec<String>),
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
    pub upgrade: Option<PreparedUpgrade>,
}

#[derive(Default)]
struct RoundLog {
    key: Option<RoundKey>,
    sequence: u64,
    last_start: Option<(RoundKey, i32)>,
    ordinary_reason: Option<(LogLevel, String)>,
}

pub(crate) struct PeriodicMovement {
    speed: Option<(v2::PeriodicSettingV2, f32)>,
    gravity: Option<(v2::PeriodicSettingV2, f32)>,
    current: funrounds_core::MovementScale,
}

impl PeriodicMovement {
    pub(crate) fn start(now: f32, speed: Option<v2::PeriodicSettingV2>, gravity: Option<v2::PeriodicSettingV2>) -> Result<Self, String> {
        let schedule = |setting: v2::PeriodicSettingV2| {
            let due = now + setting.interval_seconds;
            (now >= 0.0 && due.is_finite())
                .then_some((setting, due))
                .ok_or_else(|| "periodic movement schedule is not finite".to_owned())
        };
        Ok(Self {
            speed: speed.map(schedule).transpose()?,
            gravity: gravity.map(schedule).transpose()?,
            current: Default::default(),
        })
    }

    pub(crate) fn update(&mut self, now: f32, rng: &mut impl rand::Rng) {
        for (slot, value) in [(&mut self.speed, &mut self.current.speed), (&mut self.gravity, &mut self.current.gravity)] {
            if let Some((setting, due)) = slot
                && now >= *due
            {
                *value = Some(setting.draw.sample(rng));
                *due = now + setting.interval_seconds;
            }
        }
    }

    pub(crate) fn current(&self) -> Option<funrounds_core::MovementScale> {
        (self.current.speed.is_some() || self.current.gravity.is_some()).then_some(self.current)
    }
}

struct PlayerWeaponDraws {
    connection: u64,
    plans: HashMap<v2::WeaponsPlan, Vec<String>>,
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
    personal_grants: personal_grants::State,
    death_presentation: crate::effects::death_presentation::DeathPresentation,
    third_person_map_detach_pending: bool,
    birth_layers: HashMap<i32, (PlayerTask, player_overlay::LifeLayers, ResolvedPlayerState)>,
    shared_weapon_draws: v2::SharedWeaponDraws,
    player_weapon_draws: HashMap<i32, PlayerWeaponDraws>,
    round_demands: Vec<&'static str>,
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
    silhouette_glow: crate::effects::SilhouetteGlowRuntime,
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
    devour: devour::State,
    rewind: rewind::State,
    recipe_hurt: recipe_hurt::State,
    rules: rules::State,
    knife_strikes: std::collections::HashMap<i32, knife_strike::Lease>,
    team_conversions: team_conversion::State,
    target_attack_callback_attempted: bool,
    recoil_impulse: recoil_impulse::Hook,
    team_flash: team_flash::Hook,
    leave_chicken: leave_chicken::State,
    assist: assist::State,
    weapon_charge: weapon_charge::State,
    fire_rate_cycle_offset: Option<usize>,
    periodic_movement: Option<(RoundGeneration, PeriodicMovement)>,
    money_income: HashMap<i32, (PlayerTask, v2::MoneyIncomeSettings, f32)>,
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
    potato_mines: potato_mine::State,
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

fn load_startup_config(config_path: &Path, i18n_path: &Path) -> Result<(Result<Config, String>, funrounds_core::TextBundle), String> {
    let mut config = Config::load(config_path);
    let default = config.as_ref().map_or("zh-CN", |config| config.default_language.as_str());
    let texts = crate::i18n::load(i18n_path, default, false, config.as_ref().ok())?;
    if let Ok(candidate) = &config
        && let Err(error) = texts.validate_v2_config(candidate)
    {
        config = Err(error);
    }
    let accepted = config.as_ref().ok();
    weapon_charge::set_pending_particles(accepted, false);
    crate::night_vision::queue_tint(accepted.and_then(|config| config.night_vision.as_ref()));
    Ok((config, texts))
}

enum EventBomb {
    Missing,
    Explicit(i32),
}

fn event_bomb(event: usize) -> EventBomb {
    match s2sdk::GetEventInt(event, &Str::from_str("c4")) {
        0 | -1 => EventBomb::Missing,
        handle => EventBomb::Explicit(handle),
    }
}

fn valid_planted_bomb(handle: i32) -> Option<i32> {
    (s2sdk::IsValidEntHandle(handle) && s2sdk::GetEntityClassname(handle).as_str() == "planted_c4").then_some(handle)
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
        let (config, texts) = load_startup_config(&config_path, &i18n_path)?;
        let listener_demand = ModeListenerDemand::from_config(config.as_ref().ok());
        let healthshot_configured = config
            .as_ref()
            .is_ok_and(|config| config.active_modes().any(|mode| mode_demands(config, mode, "healthshot")));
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
        if capabilities.fall_damage_scale && !events.damage {
            capabilities.fall_damage_scale = false;
            capability_reasons.push("fall_damage_scale:[hook:entity_damage]".into());
        }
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
        capabilities.silhouette_glow = crate::effects::silhouette_glow_probe().record("silhouette_glow", &mut capability_reasons);
        capabilities.grenade_replenishment = equipment::refill_probe(events.grenade_thrown).record("grenade_replenishment", &mut capability_reasons);
        capabilities.lifesteal = events.player_hurt;
        capabilities.headshots = events.damage;
        capabilities.personal_hurt = events.player_hurt;
        let mut kill_heal = crate::capability::Probe::default();
        kill_heal.require(events.combat_events, "events:player_spawn/player_death");
        kill_heal.schema("CBaseEntity", "m_iMaxHealth");
        capabilities.personal_kill_heal = kill_heal.record("kill_heal_fraction", &mut capability_reasons);
        let mut personal_movement = crate::capability::Probe::default();
        crate::capability::imports!(personal_movement; __s2sdk_GetClientFlags, __s2sdk_GetClientAbsOrigin,
            __s2sdk_GetClientAbsVelocity, __s2sdk_SetClientAbsVelocity);
        capabilities.personal_movement = personal_movement.record("personal_movement", &mut capability_reasons);
        capabilities.personal_chain_damage = events.damage && crate::damage::reflection_available();
        capabilities.personal_footsteps = unsafe {
            std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SetPlayerFootstepsSuppressed)
                .read()
                .is_some()
                && crate::imomoe_native_base::__imomoe_native_base_HasGhostPassiveSoundMessageSupport.is_some_and(|probe| probe())
        };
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
        capabilities.personal_hit_bullet = capabilities.ammo;
        capabilities.personal_revive_location =
            spatial_transfer::probe().available() && unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_TeleportEntity).read().is_some() };
        capabilities.view_turn = recipes::view_turn_capability(&mut capability_reasons);
        capabilities.recipe_inspect = recipes::inspect_capability(&mut capability_reasons);
        capabilities.recipe_inspect_target = spatial_transfer::probe().record("recipe_inspect_target", &mut capability_reasons);
        capabilities.target_movement_hold = recipes::movement_hold_capability(&mut capability_reasons);
        capabilities.target_attack_hold = target_attack_probe().record("target_attack_hold", &mut capability_reasons);
        capabilities.leave_chicken = leave_chicken::capability(&mut capability_reasons);
        let weapon_charge_events = events.combat_events && events.weapon_fire;
        capabilities.weapon_charge = weapon_charge::capability(weapon_charge_events, &mut capability_reasons);
        let command_assist_ready = assist::probe_command_assist(&mut capability_reasons);
        capabilities.view_magnet = command_assist_ready;
        capabilities.los_auto_discharge = command_assist_ready;
        capabilities.smoke_line_of_sight = assist::probe_smoke_los(&mut capability_reasons);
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
        let mut devour_probe = devour::probe();
        devour_probe.require(events.combat_events && events.damage, "events:devour");
        devour_probe.require(crate::CHAT_HOOKED.load(std::sync::atomic::Ordering::Acquire), "hook:chat");
        capabilities.devour = devour_probe.record("devour", &mut capability_reasons);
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
        ground_knives.include(crate::parameters::read_write_convar_probe("mp_drop_knife_enable"));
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
            birth_layers: HashMap::new(),
            shared_weapon_draws: v2::SharedWeaponDraws::default(),
            player_weapon_draws: HashMap::new(),
            round_demands: Vec::new(),
            parameters: Parameters::default(),
            mutators: None,
            personal_grants: personal_grants::State::default(),
            healthshot: healthshot::State::default(),
            ground_reverse: crate::ground_reverse::GroundReverse::default(),
            player_ground_support: Default::default(),
            air_strafe: Default::default(),
            pose_motion: Default::default(),
            player_bunnyhop: Default::default(),
            night_vision: crate::night_vision::NightVision::default(),
            ghost: crate::effects::GhostRuntime::default(),
            silhouette_glow: crate::effects::SilhouetteGlowRuntime::default(),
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
            devour: devour::State::default(),
            rewind: rewind::State::default(),
            recipe_hurt: recipe_hurt::State::default(),
            rules: rules::State::default(),
            knife_strikes: Default::default(),
            team_conversions: Default::default(),
            target_attack_callback_attempted: false,
            recoil_impulse: recoil_impulse::Hook::default(),
            team_flash: team_flash::Hook::default(),
            leave_chicken: leave_chicken::State::default(),
            assist: assist::State::default(),
            weapon_charge: weapon_charge::State::new(weapon_charge_events),
            fire_rate_cycle_offset,
            periodic_movement: None,
            money_income: HashMap::new(),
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
            potato_mines: potato_mine::State::default(),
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
            && self.controller.current_mode().is_some_and(|mode| mode.world.grenade_guidance.is_some())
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
            self.grapple_use_hook_failure(reason.clone());
        }
        if self.listener_demand.devour {
            let first = self.faults.exclude(Mechanism::Devour, reason.clone());
            if first {
                self.capability_reasons.push(format!("devour:[{reason}]"));
            }
            self.publish_capabilities();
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
        let dodgeball = self.demands("dodgeball");
        let claim = self
            .projectiles
            .claim_damage(damage, self.controller.generation(), &self.players, dodgeball, self.knife_modes());
        (!self.queue_projectile_claim(claim)).then_some((1.0, false))
    }

    pub fn active_knife_death(&self, victim: i32, attacker: i32) -> bool {
        self.projectiles.active_knife_death(victim, attacker)
    }

    pub fn projectile_touch(&mut self, entity: i32, other: i32, damageable_chicken: bool) -> bool {
        let remove_dodgeball_on_world_hit = self
            .projectiles
            .dodgeball_owner(entity)
            .and_then(|task| self.life_state(task.player.slot)?.mechanisms.dodgeball)
            .is_none_or(|settings| settings.remove_on_world_hit);
        let claim = self.projectiles.claim_touch(
            entity,
            other,
            self.controller.generation(),
            &self.players,
            crate::projectiles::TouchContext {
                dodgeball_enabled: active_combat_phase(self.controller.phase()) && self.demands("dodgeball"),
                remove_dodgeball_on_world_hit,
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
        if !active_combat_phase(self.controller.phase())
            || !(match impact.kind {
                crate::projectiles::Kind::Knife => {
                    LivePlayer::resolve(impact.task.player.slot).is_some_and(|player| self.launched_knife_allowed(impact.projectile, player))
                }
                crate::projectiles::Kind::Dodgeball => self
                    .life_state(impact.task.player.slot)
                    .is_some_and(|state| state.mechanisms.dodgeball.is_some()),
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
            let settings = self.life_state(impact.task.player.slot)?.mechanisms.dodgeball?;
            impact.amount = match settings.damage {
                v2::DodgeballDamageSpec::Multiplier { damage_multiplier } => s2sdk::GetClientHealth(impact.victim.slot) as f32 * damage_multiplier,
                v2::DodgeballDamageSpec::Fixed { fixed_damage } => fixed_damage,
            };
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
            && let crate::projectiles::ActionKind::SpawnKnife { task, player, fan, .. } = action.kind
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
        let extra = self.life_state(player.slot).map_or(0, |state| state.loadout.knives.saturating_sub(1));
        if extra == 0 {
            return;
        }
        self.engine_actions.push(EngineAction::GroundKnives(equipment::GroundKnives {
            map_epoch: self.world_item_epoch(),
            task,
            player,
            definition: equipment::ground_knife_definition(s2sdk::GetClientTeam(player.slot)),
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

    pub(crate) fn player_state(&self, player: LivePlayer) -> Option<&ResolvedPlayerState> {
        let task = self.combat_task(player)?;
        let effect = self.effects.get(&player.slot)?;
        (effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout()).then_some(&effect.state)
    }

    pub(crate) fn life_state(&self, slot: i32) -> Option<&ResolvedPlayerState> {
        let generation = self.controller.generation();
        let identity = self.players.identity(slot)?;
        if let Some(effect) = self.effects.get(&slot)
            && effect.identity == identity
            && effect.round == generation
        {
            return Some(&effect.state);
        }
        self.birth_layers
            .get(&slot)
            .and_then(|(task, _, state)| (task.player == identity && task.round == generation).then_some(state))
    }

    fn refresh_round_demands(&mut self) {
        self.round_demands = self
            .controller
            .current_mode()
            .zip(self.controller.config())
            .map_or_else(Vec::new, |(mode, config)| {
                v2::missing_capabilities_for_mode(Capabilities::default(), mode, config, false)
            });
    }

    fn demands(&self, capability: &str) -> bool {
        self.controller.current_mode().is_some() && self.round_demands.contains(&capability)
    }

    fn round_parameter_demands(&self) -> crate::parameters::RoundParameterDemands {
        crate::parameters::RoundParameterDemands {
            ground_knives: self.demands("ground_knives"),
            fall_damage_scale: self.demands("fall_damage_scale"),
            engine_ammo_zero: self.demands("ammo") || self.demands("single_shot"),
        }
    }

    fn throwing_knives_active(&self) -> bool {
        active_combat_phase(self.controller.phase()) && self.demands("throwing_knives")
    }

    fn throwing_knives_allowed(&self, player: LivePlayer) -> bool {
        self.player_state(player).is_some_and(|state| state.mechanisms.throwing_knives.is_some())
    }

    fn knife_modes(&self) -> crate::projectiles::KnifeModes {
        crate::projectiles::KnifeModes {
            throwing: self.throwing_knives_active(),
            fan: active_combat_phase(self.controller.phase()) && self.demands("knife_fan"),
        }
    }

    fn launched_knife_allowed(&self, projectile: i32, owner: LivePlayer) -> bool {
        self.projectiles.knife_is_fan(projectile).is_some_and(|fan| {
            if fan {
                self.player_state(owner).is_some_and(|state| state.mechanisms.knife_fan.is_some())
            } else {
                self.throwing_knives_allowed(owner)
            }
        })
    }

    fn air_strafe_active(&self) -> bool {
        self.classic_enabled() && active_combat_phase(self.controller.phase()) && self.demands("autostrafe")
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
        self.player_state(player).is_some_and(|state| state.mechanisms.autostrafe)
            && !self
                .effects
                .get(&slot)
                .is_some_and(|effect| effect.temporary_movement_owner().is_some() || self.zero_speed_input(effect, player))
    }

    fn chicken_motion_active(&self) -> bool {
        self.classic_enabled() && active_combat_phase(self.controller.phase()) && self.demands("chicken_pose")
    }

    fn ghost_hop_auto_jump_active(&self) -> bool {
        self.controller.capabilities().player_bunnyhop
            && self
                .effects
                .values()
                .any(|effect| !effect.has_pending_loadout() && effect.active_ghost().is_some_and(|ghost| ghost.hop_auto_jump))
    }

    fn player_bunnyhop_active(&self) -> bool {
        self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && (self.demands("player_bunnyhop") || self.ghost_hop_auto_jump_active())
    }

    pub(crate) fn player_bunnyhop_allowed(&self, slot: i32, pawn: i32, controller: i32) -> bool {
        if !self.on_game_thread() || !self.player_bunnyhop_active() {
            return false;
        }
        let player = LivePlayer {
            slot,
            pawn_handle: pawn,
            controller_handle: controller,
        };
        if self.player_state(player).is_some_and(|state| state.mechanisms.auto_jump) {
            return true;
        }
        let Some(task) = self.combat_task(player) else {
            return false;
        };
        self.effects.get(&slot).is_some_and(|effect| {
            let Some(ghost) = effect.active_ghost().filter(|ghost| ghost.hop_auto_jump) else {
                return false;
            };
            if effect.identity != task.player
                || effect.round != task.round
                || effect.has_pending_loadout()
                || self.zero_speed_input(effect, player)
                || effect.temporary_movement_owner().is_some()
            {
                return false;
            }
            let buttons = s2sdk::GetClientButtons(slot, 0);
            if buttons & (1 << 2) == 0 {
                return false;
            }
            let wish_forward = if buttons & (1 << 3) != 0 { 1.0 } else { 0.0 } - if buttons & (1 << 4) != 0 { 1.0 } else { 0.0 };
            let wish_right = if buttons & (1 << 10) != 0 { 1.0 } else { 0.0 } - if buttons & (1 << 9) != 0 { 1.0 } else { 0.0 };
            ghost.hop_direction.allows_auto_jump_wish(wish_forward, wish_right)
        })
    }

    pub(crate) fn pose_motion_for(&self, slot: i32, pawn: i32, controller: i32) -> Option<(Option<v2::mechanisms::ChickenPoseSettings>, bool)> {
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
        let chicken = effect.is_chicken().then(|| effect.state.mechanisms.chicken_pose.unwrap_or_default());
        Some((chicken, self.zero_speed_input(effect, player)))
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
        // A death event may still capture its present pawn. Ownership is
        // required here; live-only consumers also require LivePlayer::resolve.
        Self::player_owns_life(player, identity, &self.controllers).then_some(PlayerTask {
            round: self.controller.generation(),
            player: identity,
        })
    }

    fn owned_live_task_player(&self, task: PlayerTask) -> Option<LivePlayer> {
        if task.round != self.controller.generation() {
            return None;
        }
        self.owned_live_player(task.player)
    }

    fn owned_live_player(&self, identity: PlayerIdentity) -> Option<LivePlayer> {
        Self::resolve_owned_live_player(identity, &self.players, &self.controllers)
    }

    fn resolve_owned_live_player(identity: PlayerIdentity, players: &PlayerTracker, controllers: &HashMap<i32, i32>) -> Option<LivePlayer> {
        if players.identity(identity.slot) != Some(identity) {
            return None;
        }
        LivePlayer::resolve(identity.slot).filter(|&player| Self::player_owns_life(player, identity, controllers))
    }

    fn player_owns_life(player: LivePlayer, identity: PlayerIdentity, controllers: &HashMap<i32, i32>) -> bool {
        player.pawn_handle as u32 == identity.pawn_handle
            && controllers.get(&player.slot) == Some(&player.controller_handle)
            && player.pawn_controller().is_some()
    }

    fn clear_chicken_life(&mut self, identity: PlayerIdentity) {
        if self.effects.get(&identity.slot).is_some_and(|effect| effect.identity == identity) {
            self.cancel_fire_rate(identity.slot);
        }
        self.public_properties.release_body_scale(identity);
        self.rewind.forget(identity.slot);
        self.rules.forget_life(identity.slot);
        self.recipe_hurt.forget(identity.slot);
        self.assist.forget_slot(identity.slot);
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
        let Some(rate) = self.fire_rate_factor(slot) else { return };
        let Some(player) = LivePlayer::resolve(slot) else { return };
        let Some(task) = self.combat_task(player) else { return };
        if !self.visual_effect_ready(task, player) {
            return;
        }
        let Some(weapon) = fired_weapon(player, name) else { return };
        if self.primary_occupied(slot, weapon.handle) {
            return;
        }
        let effect = self.effects.get_mut(&slot).expect("matched effect");
        if let Some(shot) = fire_rate::Shot::capture(task, player, weapon.handle, rate, effect.effective_ammo()) {
            effect.fire_rate().pending = Some(shot);
        }
    }

    fn fire_rate_factor(&self, slot: i32) -> Option<f64> {
        if self.fire_rate_cycle_offset.is_none() || !self.classic_enabled() || !self.effects_ready || !active_combat_phase(self.controller.phase()) {
            return None;
        }
        let rate = self.life_state(slot)?.modifiers.fire_rate;
        (rate != 1.0).then_some(rate)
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
            EngineAction::WoodBuild(round, _) => *round == self.controller.generation() && self.wood_active(),
            EngineAction::Composed(action) => self.composed_action_valid(action),
            EngineAction::Shooting(action) => self.shooting_action_valid(action),
            EngineAction::Stasis(finish) => self.stasis_finish_current(*finish),
            EngineAction::Devour(action) => self.devour_action_valid(action),
            EngineAction::KnifeParry(action) => self.knife_parry_action_current(action),
            EngineAction::Rules(action) => action.current(self),
            EngineAction::RuleLoadout(task, player, _) => self.owned_live_task_player(*task) == Some(*player) && self.player_state(*player).is_some(),
            EngineAction::Proximity(action) => self.proximity_action_valid(*action),
            EngineAction::GrenadeGuidance(action) => self.grenade_guidance_action_valid(*action),
            EngineAction::GrenadeGuidanceFuseRestore(action) => self.grenade_guidance_fuse_restore_action_valid(*action),
            EngineAction::Grapple(action) => self.grapple_action_valid(action),
            EngineAction::Shockwave(action) => self.shockwave_action_valid(*action),
            EngineAction::Teamkill(action) => self.teamkill_action_valid(*action),
            EngineAction::PotatoMine(blast) => self.potato_blast_current(*blast),
            EngineAction::GrenadeLauncher(shot) => self.launcher_current(*shot),
            EngineAction::Rollback(task, player) => self.owned_live_player(task.player) == Some(*player),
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
                    && self.owned_live_task_player(*task) == Some(*player)
                    && expected_team == Some(s2sdk::GetClientTeam(player.slot) as i32)
            }
            EngineAction::OverlayLoadout(task, player, request) => {
                self.classic_round()
                    && self.owned_live_task_player(*task) == Some(*player)
                    && self
                        .equipment_lifecycle
                        .overlay_request(*task)
                        .is_some_and(|pending| pending.id == request.id)
            }
            EngineAction::Upgrade(task, player, ..) => self.classic_round() && self.owned_live_task_player(*task) == Some(*player),
            EngineAction::Presentation(task, player) => self.classic_round() && self.owned_live_task_player(*task) == Some(*player),
            EngineAction::Loadout(task, player, _) => {
                self.classic_round()
                    && self.players.validates(*task, self.controller.generation(), player.pawn_handle as u32)
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            }
            EngineAction::Suicide(action) => self.suicide_action_current(action),
            EngineAction::WeaponChargeFeedback(action) => self.charge_feedback_current(action),
            EngineAction::Combat(action) => self.combat_action_current(action),
            EngineAction::ChainDamage(hit) => self.chain_hit_current(hit),
            EngineAction::Hud(generation) => *generation == self.controller.generation(),
            EngineAction::Projectile(action) => {
                self.projectiles.action_current(*action)
                    && match action.kind {
                        crate::projectiles::ActionKind::SpawnKnife { task, player, fan, .. } => {
                            self.effects_ready
                                && active_combat_phase(self.controller.phase())
                                && match fan {
                                    Some(fan) => {
                                        self.player_state(player).is_some_and(|state| state.mechanisms.knife_fan.is_some())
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
                                && self
                                    .player_state(refill.player)
                                    .is_some_and(|state| state.loadout.replenish.contains(&refill.kind))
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
            && let Err(error) = self.public_properties.scale_chicken_bomb(bomb, chicken, scale.as_ref(), &mut self.rng)
        {
            self.record_fault(error);
        }
    }

    pub(crate) fn prepare_bomb_action_scales(&mut self, action: crate::bombs::Action) -> bool {
        // Detaching preserves world scale; restore the parent while the C4 is still attached.
        action
            .cleanup_chicken()
            .is_none_or(|chicken| self.public_properties.restore_model_scale(chicken))
    }

    pub fn prepare_carrier_disconnect(&mut self, slot: i32) -> Vec<crate::bombs::Action> {
        let Some(player) = LivePlayer::resolve_present(slot) else {
            return Vec::new();
        };
        // Death retires the effect life, but cleanup must still release that connection's native pawn.
        if self.players.connection_identity(slot).is_none() || self.controllers.get(&slot) != Some(&player.controller_handle) {
            return Vec::new();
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
        if self.bombs.finish_explosion(explosion, temporary, result.is_ok())
            && let Err(error) = result
        {
            self.handle_fault(error);
        }
    }

    pub fn blocks_native_bomb_damage(&self, inflictor: i32) -> bool {
        self.bombs.blocks_native_explosion(inflictor)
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
    if crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES) && config.hostage_rescue_compat {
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

fn warmup_spawn_needed(identity: Option<PlayerIdentity>, player: LivePlayer, effect_applied: bool, loadout_pending: bool) -> bool {
    identity.is_none_or(|identity| identity.pawn_handle != player.pawn_handle as u32) || !(effect_applied || loadout_pending)
}

fn escape_html_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn separate_console_output(message: String) -> String {
    format!("\n{message}")
}

fn summarize_capabilities(caps: funrounds_core::Capabilities) -> (usize, usize, Vec<String>) {
    let debug = format!("{caps:?}");
    let body = debug
        .strip_prefix("Capabilities {")
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(&debug);
    let mut ready = 0usize;
    let mut total = 0usize;
    let mut missing = Vec::new();
    for entry in body.split(',') {
        let Some((name, value)) = entry.split_once(':') else { continue };
        let name = name.trim();
        let value = value.trim();
        total += 1;
        if value == "true" || (value.starts_with("GrenadeSet(") && value != "GrenadeSet(0)") {
            ready += 1;
        } else {
            missing.push(name.to_owned());
        }
    }
    (ready, total, missing)
}

fn format_capabilities(caps: funrounds_core::Capabilities) -> String {
    let (ready, total, missing) = summarize_capabilities(caps);
    if missing.is_empty() {
        format!("{ready}/{total}")
    } else {
        format!("{ready}/{total} missing=[{}]", missing.join(","))
    }
}

fn grenade_thrown_route(state: Option<&ResolvedPlayerState>, kind: Option<equipment::GrenadeKind>) -> GrenadeThrownRoute {
    let Some((state, kind)) = state.zip(kind) else {
        return GrenadeThrownRoute::default();
    };

    GrenadeThrownRoute {
        track_dodgeball_decoy: kind == equipment::GrenadeKind::Decoy && state.mechanisms.dodgeball.is_some(),
        replenish: state.loadout.replenish.contains(&kind),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{parse_test_config, test_runtime_on_current_thread};
