// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    s2sdk,
};
use funrounds_core::v2::{self, Capabilities, Mode};
use funrounds_core::{RoundRespawn, SelfDamage, TeamFilter, WinCondition};
use plugify::Str;

pub(crate) const GROUND_FRICTION: &str = "sv_friction";
pub(crate) const GROUND_ACCELERATE: &str = "sv_accelerate";

const ENGINE_INFINITE_AMMO: &str = "sv_infinite_ammo";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoundParameterDemands {
    pub ground_knives: bool,
    pub fall_damage_scale: bool,
    pub engine_ammo_zero: bool,
}

const BUNNYHOP: &[(&str, f32)] = &[
    ("sv_enablebunnyhopping", 1.0),
    ("sv_autobunnyhopping", 1.0),
    ("sv_accelerate_use_weapon_speed", 0.0),
    ("sv_staminamax", 0.0),
    ("sv_staminajumpcost", 0.0),
    ("sv_staminalandcost", 0.0),
];
const ACCURATE: &[(&str, f32)] = &[("weapon_accuracy_nospread", 1.0)];
pub(crate) const NATIVE_DEATH_RESPAWN: [(i32, &str); 2] = [(2, "mp_respawn_on_death_t"), (3, "mp_respawn_on_death_ct")];
const PURCHASE_PARAMETERS: &[&str] = &["mp_buytime", "mp_maxmoney", "sv_buy_status_override", "mp_buy_anywhere"];

fn is_purchase_parameter(name: &str) -> bool {
    PURCHASE_PARAMETERS.contains(&name)
}

fn should_restore_prestart_purchase(name: &str, retained: &[&str]) -> bool {
    is_purchase_parameter(name) && !retained.contains(&name)
}

fn prestart_purchase_settings(mode: Option<&Mode>) -> Vec<(&'static str, String)> {
    mode.map(settings)
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, _)| is_purchase_parameter(name))
        .collect()
}

fn round_settings(settings: Vec<(&'static str, String)>, purchase_prepared: bool) -> (Vec<&'static str>, Vec<(&'static str, String)>) {
    let retained = settings.iter().map(|(name, _)| *name).collect();
    let writes = settings
        .into_iter()
        .filter(|(name, _)| !purchase_prepared || !is_purchase_parameter(name))
        .collect();
    (retained, writes)
}

pub fn settings(mode: &Mode) -> Vec<(&'static str, String)> {
    let world = &mode.world;
    let mut settings = Vec::new();
    if let Some(damage) = world.inferno_damage {
        settings.push(("inferno_damage", damage.to_string()));
    }
    if let Some(buy_time) = world.buy_time {
        settings.push(("mp_buytime", buy_time.to_string()));
    }
    if let Some(buy_limit) = world.buy_limit {
        settings.push(("mp_maxmoney", buy_limit.to_string()));
    }
    if let Some(access) = world.buy_access {
        settings.push(("sv_buy_status_override", buy_access_value(access).to_string()));
    }
    if let Some(teams) = world.buy_anywhere {
        settings.push(("mp_buy_anywhere", buy_anywhere_value(teams).to_string()));
    }
    if let Some(scale) = world.friendly_fire_scale {
        let enabled = if scale > 0.0 { "1" } else { "0" };
        settings.extend([
            ("mp_friendlyfire", enabled.to_owned()),
            ("ff_damage_reduction_bullets", scale.to_string()),
            ("ff_damage_reduction_grenade", scale.to_string()),
            ("ff_damage_reduction_other", scale.to_string()),
        ]);
    }
    if let Some(enemies) = world.teammates_as_enemies
        && world.boss_battle.is_none()
    {
        settings.push(("mp_teammates_are_enemies", if enemies { "1" } else { "0" }.to_owned()));
    }
    if let Some(spawn) = world.random_spawn {
        settings.push(("mp_randomspawn", spawn.convar_value().to_owned()));
    }
    if let Some(overhead) = world.teamid_overhead {
        settings.push(("sv_teamid_overhead", if overhead { "1" } else { "0" }.into()));
    }
    if let Some(drop) = world.drop_weapons {
        settings.push(("mp_death_drop_gun", if drop { "3" } else { "0" }.to_owned()));
    }
    if let Some(drop) = world.drop_grenades {
        settings.push(("mp_death_drop_grenade", if drop { "2" } else { "0" }.to_owned()));
    }
    if let Some(shoot) = world.shoot_dropped_grenades {
        settings.push(("mp_shoot_dropped_grenades", if shoot { "1" } else { "0" }.to_owned()));
    }
    if let Some(bounce) = world.bounce {
        settings.push(("sv_bounce", bounce.to_string()));
    }
    if world.bomb.as_ref().is_some_and(|bomb| bomb.kind == funrounds_core::BombKind::Carry) {
        settings.push(("mp_anyone_can_pickup_c4", "1".into()));
    }
    match world.self_damage {
        Some(SelfDamage::MissPenalty) => settings.push(("mp_weapon_self_inflict_amount", "1".into())),
        Some(SelfDamage::Native { amount }) => settings.push(("mp_weapon_self_inflict_amount", amount.to_string())),
        None => {}
    }
    if world.c4_count.is_some() {
        settings.push(("mp_give_player_c4", "0".into()));
    }
    if world.win_condition == WinCondition::TeamDeathmatch {
        settings.push(("mp_ignore_round_win_conditions", "1".into()));
    }
    // Boss battle already owns both native switches through the FFA transition.
    if world.boss_battle.is_none() && world.round_respawn != RoundRespawn::Disabled {
        settings.extend(NATIVE_DEATH_RESPAWN.into_iter().map(|(_, name)| (name, "0".into())));
    }
    if let Some(charge) = world.taser_charge {
        settings.push(("mp_taser_recharge_time", charge.to_string()));
    }
    if let Some(policy) = world.bunnyhop_convar {
        let enabled = matches!(policy, funrounds_core::v2::BunnyhopConvarPolicy::Enabled(_));
        if enabled {
            let policy = match policy {
                funrounds_core::v2::BunnyhopConvarPolicy::Enabled(s) => s,
                _ => unreachable!(),
            };
            settings.extend([("sv_enablebunnyhopping", "1".into())]);
            if policy.auto_bunnyhop {
                settings.push(("sv_autobunnyhopping", "1".into()));
            }
            if policy.ignore_weapon_speed_accel {
                settings.push(("sv_accelerate_use_weapon_speed", "0".into()));
            }
            if policy.remove_stamina {
                settings.extend([
                    ("sv_staminamax", "0".into()),
                    ("sv_staminajumpcost", "0".into()),
                    ("sv_staminalandcost", "0".into()),
                ]);
            }
        } else {
            settings.extend([("sv_enablebunnyhopping", "0".into()), ("sv_autobunnyhopping", "0".into())]);
        }
    }
    if let Some(friction) = world.friction {
        settings.push((GROUND_FRICTION, friction.to_string()));
    }
    if let Some(scale) = world.time_scale {
        settings.push(("host_timescale", scale.to_string()));
    }
    if let Some(acceleration) = world.ground_reverse.map(|_| 0.0).or(world.ground_acceleration) {
        settings.push((GROUND_ACCELERATE, acceleration.to_string()));
    }
    if let Some(enabled) = world.no_spread {
        settings.extend(
            ACCURATE
                .iter()
                .map(|(name, value)| (*name, if enabled { value.to_string() } else { "0".into() })),
        );
    }
    if let Some(decay) = world.view_punch_decay {
        settings.push(("view_punch_decay", decay.to_string()));
    }
    settings
}

fn buy_access_value(teams: TeamFilter) -> u8 {
    match teams {
        TeamFilter::All => 0,
        TeamFilter::CounterTerrorists => 1,
        TeamFilter::Terrorists => 2,
        TeamFilter::None => 3,
    }
}

fn buy_anywhere_value(teams: TeamFilter) -> u8 {
    match teams {
        TeamFilter::None => 0,
        TeamFilter::All => 1,
        TeamFilter::Terrorists => 2,
        TeamFilter::CounterTerrorists => 3,
    }
}

fn parameter_fault(name: &str, message: String) -> Fault {
    let mechanism = match name {
        ENGINE_INFINITE_AMMO => Mechanism::Ammo,
        "mp_taser_recharge_time" => Mechanism::TaserCharge,
        "inferno_damage" => Mechanism::InfernoDamage,
        GROUND_FRICTION => Mechanism::Friction,
        "host_timescale" => Mechanism::TimeScale,
        GROUND_ACCELERATE => Mechanism::GroundAcceleration,
        "weapon_accuracy_nospread" => Mechanism::NoSpread,
        "mp_weapon_self_inflict_amount" => Mechanism::SelfDamage,
        "mp_give_player_c4" => Mechanism::C4Assignment,
        "mp_ignore_round_win_conditions" => Mechanism::WinCondition,
        "mp_respawn_on_death_t" | "mp_respawn_on_death_ct" => Mechanism::RespawnWave,
        "mp_anyone_can_pickup_c4" => Mechanism::CarryBomb,
        "view_punch_decay" => Mechanism::ViewPunchDecay,
        "mp_buytime" => Mechanism::BuyTime,
        "mp_maxmoney" => Mechanism::BuyLimit,
        "sv_buy_status_override" => Mechanism::BuyAccess,
        "mp_buy_anywhere" => Mechanism::BuyAnywhere,
        "mp_friendlyfire" | "ff_damage_reduction_bullets" | "ff_damage_reduction_grenade" | "ff_damage_reduction_other" => {
            Mechanism::FriendlyFireScale
        }
        "mp_teammates_are_enemies" => Mechanism::TeammatesAsEnemies,
        "mp_randomspawn" => Mechanism::RandomSpawnConVar,
        "sv_disable_radar" => Mechanism::HideRadar,
        name if crate::identification::owns(name) => Mechanism::HidePlayerIdentification,
        "mp_death_drop_gun" => Mechanism::DropWeapons,
        "mp_drop_knife_enable" => Mechanism::GroundKnives,
        "mp_death_drop_grenade" => Mechanism::DropGrenades,
        "mp_shoot_dropped_grenades" => Mechanism::ShootDroppedGrenades,
        "sv_falldamage_scale" => Mechanism::FallDamageScale,
        "sv_bounce" => Mechanism::Bounce,
        "healthshot_health" | "healthshot_allow_use_at_full" => Mechanism::Healthshot,
        name if BUNNYHOP.iter().any(|(setting, _)| *setting == name) => Mechanism::Bunnyhop,
        _ => return Fault::round(message),
    };
    Fault::mechanism(mechanism, message)
}

fn replicates_clients(name: &str) -> bool {
    matches!(
        name,
        "weapon_accuracy_nospread"
            | "host_timescale"
            | GROUND_ACCELERATE
            | GROUND_FRICTION
            | "sv_falldamage_scale"
            | "sv_bounce"
            | "view_punch_decay"
            | "sv_disable_radar"
            | "sv_buy_status_override"
            | "mp_buy_anywhere"
            | "mp_buytime"
            | "mp_maxmoney"
            | "mp_drop_knife_enable"
    ) || crate::identification::owns(name)
}

pub(crate) fn convar_probe(names: impl IntoIterator<Item = &'static str>) -> Probe {
    let mut probe = Probe::default();
    for name in names {
        probe.require(has_convar(name), format!("convar:{name}"));
    }
    probe
}

fn read_write_convars_probe(names: impl IntoIterator<Item = &'static str>) -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_FindConVar, __s2sdk_GetConVarValue, __s2sdk_SetConVarValue);
    if probe.available() {
        probe.include(convar_probe(names));
    }
    probe
}

pub(crate) fn read_write_convar_probe(name: &'static str) -> Probe {
    read_write_convars_probe([name])
}

fn per_client_convar_probe(name: &'static str) -> Probe {
    let mut probe = read_write_convar_probe(name);
    crate::capability::imports!(probe; __s2sdk_GetMaxClients, __s2sdk_SendConVarValue, __s2sdk_GetClientSteamID64);
    probe
}

pub fn has_convar(name: &str) -> bool {
    let find = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_FindConVar).read() };
    find.is_some_and(|find| unsafe { valid_handle(find(&Str::from_str(name))) })
}

pub(crate) fn valid_handle(handle: u64) -> bool {
    // Source SDK ConVarRef stores the access index in the low 16 bits; zero is valid.
    handle as u16 != u16::MAX
}

pub(crate) fn parsed_value(value: &str) -> Option<f64> {
    let value = match value {
        "true" => 1.0,
        "false" => 0.0,
        _ => value.parse::<f64>().ok()?,
    };
    value.is_finite().then_some(value)
}

fn same_value(actual: &str, expected: &str) -> bool {
    match (parsed_value(actual), parsed_value(expected)) {
        (Some(actual), Some(expected)) => (actual - expected).abs() < 0.0001,
        _ => actual == expected,
    }
}

pub fn capabilities(weapon_fire: bool, round_prestart: bool, reasons: &mut Vec<String>) -> Capabilities {
    let mut live_player = Probe::default();
    crate::capability::imports!(live_player;
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetClientHealth, __s2sdk_GetClientPawn,
        __s2sdk_GetEntityClassname,
        __s2sdk_PlayerSlotToEntHandle, __s2sdk_EntPointerToEntHandle, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_GetSchemaOffset, __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2,
    );
    live_player.schema("CBasePlayerPawn", "m_hController");
    let mut equipment = live_player.clone();
    crate::capability::imports!(equipment;
        __s2sdk_GetClientTeam, __s2sdk_GetClientWeapons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityClassname, __s2sdk_GetEntityOwner,
        __s2sdk_GiveNamedItem, __s2sdk_RemoveWeapon, __s2sdk_RemoveEntity, __s2sdk_SelectWeapon, __s2sdk_GetEntSchema2,
    );
    let clear_weapons = equipment.clone();
    let give_weapons = equipment.clone();
    let mut helmet = Probe::default();
    helmet.include(live_player);
    crate::capability::imports!(helmet;
        __s2sdk_GetSchemaOffset, __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2,
    );
    helmet.schema("CBasePlayerPawn", "m_pItemServices");
    helmet.schema("CCSPlayer_ItemServices", "m_bHasHelmet");
    let mut periodic_speed = Probe::default();
    crate::capability::imports!(periodic_speed; __s2sdk_GetClientSpeed, __s2sdk_SetClientSpeed);
    let speed = periodic_speed.clone();
    let mut periodic_gravity = Probe::default();
    crate::capability::imports!(periodic_gravity; __s2sdk_GetClientGravity, __s2sdk_SetClientGravity);
    let no_spread = convar_probe(ACCURATE.iter().map(|(name, _)| *name));
    let mut view = crate::effects::recoil_shake_probe();
    view.require(weapon_fire, "event:weapon_fire");
    let mut color = Probe::default();
    color.schema("CBaseModelEntity", "m_clrRender");
    let mut self_damage = convar_probe(["mp_weapon_self_inflict_amount"]);
    self_damage.require(weapon_fire, "event:weapon_fire");
    let mut win_condition = convar_probe(["mp_ignore_round_win_conditions"]);
    win_condition.require(round_prestart, "event:round_prestart");
    win_condition.include(crate::game::team_score_probe());
    let mut c4_assignment = convar_probe(["mp_give_player_c4"]);
    c4_assignment.require(round_prestart, "event:round_prestart");
    c4_assignment.include(crate::effects::c4_removal_probe());
    let engine_ammo = read_write_convar_probe(ENGINE_INFINITE_AMMO);
    let mut ammo = crate::effects::weapon_rules::ammo_probe();
    ammo.include(engine_ammo.clone());
    let mut single_shot = crate::effects::single_shot_probe();
    single_shot.include(engine_ammo);
    Capabilities {
        clear_weapons: clear_weapons.record("clear_weapons", reasons),
        give_weapons: give_weapons.clone().record("give_weapons", reasons),
        give_knife: give_weapons.record("give_knife", reasons),
        equipment: equipment.record("equipment", reasons),
        health: true,
        armor: true,
        gravity: true,
        speed: speed.record("speed", reasons),
        helmet: helmet.record("helmet", reasons),
        periodic_speed: periodic_speed.record("periodic_speed", reasons),
        periodic_gravity: periodic_gravity.record("periodic_gravity", reasons),
        ammo: ammo.record("ammo", reasons),
        taser_charge: convar_probe(["mp_taser_recharge_time"]).record("taser_charge", reasons),
        bunnyhop: convar_probe(BUNNYHOP.iter().map(|(name, _)| *name)).record("bunnyhop", reasons),
        inferno_damage: convar_probe(["inferno_damage"]).record("inferno_damage", reasons),
        friction: read_write_convar_probe(GROUND_FRICTION).record("friction", reasons),
        time_scale: convar_probe(["host_timescale"]).record("time_scale", reasons),
        ground_acceleration: convar_probe(["sv_accelerate"]).record("ground_acceleration", reasons),
        ground_reverse: {
            let mut probe = convar_probe(["sv_accelerate"]);
            probe.require(crate::ground_reverse::available(), "native:ground_reverse");
            probe.record("ground_reverse", reasons)
        },
        no_spread: no_spread.record("no_spread", reasons),
        recoil_view: view.record("recoil_view", reasons),
        color: color.record("color", reasons),
        single_shot: single_shot.record("single_shot", reasons),
        fast_switch: crate::effects::fast_switch_probe().record("fast_switch", reasons),
        kill_loadout: true,
        lifesteal: false,
        headshots: false,
        self_damage: self_damage.record("self_damage", reasons),
        win_condition: win_condition.record("win_condition", reasons),
        c4_assignment: c4_assignment.record("c4_assignment", reasons),
        view_punch_decay: convar_probe(["view_punch_decay"]).record("view_punch_decay", reasons),
        no_scope: crate::effects::no_scope_probe().record("no_scope", reasons),
        fov: crate::effects::fov_probe().record("fov", reasons),
        third_person: crate::effects::third_person_probe().record("third_person", reasons),
        hide_crosshair: crate::effects::crosshair_probe().record("hide_crosshair", reasons),
        hide_all_hud: crate::effects::hide_all_hud_probe().record("hide_all_hud", reasons),
        buy_time: {
            let mut probe = convar_probe(["mp_buytime"]);
            probe.require(round_prestart, "event:round_prestart");
            probe.record("buy_time", reasons)
        },
        buy_limit: {
            let mut probe = convar_probe(["mp_maxmoney"]);
            probe.require(round_prestart, "event:round_prestart");
            probe.record("buy_limit", reasons)
        },
        money: crate::cash::reward_probe().record("money", reasons),
        buy_access: {
            let mut probe = convar_probe(["sv_buy_status_override"]);
            probe.require(round_prestart, "event:round_prestart");
            probe.record("buy_access", reasons)
        },
        buy_anywhere: {
            let mut probe = convar_probe(["mp_buy_anywhere"]);
            probe.require(round_prestart, "event:round_prestart");
            probe.record("buy_anywhere", reasons)
        },
        friendly_fire_scale: convar_probe([
            "mp_friendlyfire",
            "ff_damage_reduction_bullets",
            "ff_damage_reduction_grenade",
            "ff_damage_reduction_other",
        ])
        .record("friendly_fire_scale", reasons),
        teammates_as_enemies: convar_probe(["mp_teammates_are_enemies"]).record("teammates_as_enemies", reasons),
        random_spawn_convar: read_write_convar_probe("mp_randomspawn").record("random_spawn_convar", reasons),
        random_spawn: crate::random_spawn::capability_probe().record("random_spawn", reasons),
        hide_radar: per_client_convar_probe("sv_disable_radar").record("hide_radar", reasons),
        hide_player_identification: per_client_convar_probe("mp_playerid").record("hide_player_identification", reasons),
        team_names: read_write_convars_probe(["mp_teamname_1", "mp_teamname_2"]).record("team_names", reasons),
        teamid_overhead: { read_write_convar_probe("sv_teamid_overhead").record("teamid_overhead", reasons) },
        drop_weapons: convar_probe(["mp_death_drop_gun"]).record("drop_weapons", reasons),
        drop_grenades: convar_probe(["mp_death_drop_grenade"]).record("drop_grenades", reasons),
        shoot_dropped_grenades: read_write_convar_probe("mp_shoot_dropped_grenades").record("shoot_dropped_grenades", reasons),
        fall_damage_scale: read_write_convar_probe("sv_falldamage_scale").record("fall_damage_scale", reasons),
        bounce: convar_probe(["sv_bounce"]).record("bounce", reasons),
        // Runtime replaces this with its native damage/ignition/schema capability probe.
        afterburn: false,
        ..Capabilities::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Number,
    Text,
}

impl ValueKind {
    fn matches_request(self, actual: &str, requested: &str) -> bool {
        match self {
            Self::Number => same_value(actual, requested),
            Self::Text => actual == requested,
        }
    }

    // Both are engine readbacks: a nearby but distinct external value is not our write.
    fn equal(self, a: &str, b: &str) -> bool {
        if matches!(self, Self::Number)
            && let (Some(a), Some(b)) = (parsed_value(a), parsed_value(b))
        {
            a == b
        } else {
            a == b
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OwnedParameter {
    kind: ValueKind,
    name: &'static str,
    previous: String,
    written: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WriteFailure {
    Rejected(String),
    CleanupPending(String),
}

pub(crate) enum PresetWriteOutcome {
    Applied,
    Rejected(String),
    Indeterminate(String),
}

impl WriteFailure {
    fn required(self, name: &'static str) -> Fault {
        match self {
            Self::Rejected(error) => parameter_fault(name, error),
            Self::CleanupPending(error) => Fault::round(error),
        }
    }
}

enum Release {
    Restored,
    TakenOver,
    Pending,
}

#[derive(Default)]
pub struct Parameters(Vec<OwnedParameter>);

impl Parameters {
    pub fn is_restored(&self) -> bool {
        self.0.is_empty()
    }

    pub fn apply(&mut self, mode: &Mode, demands: RoundParameterDemands) -> Result<(), Fault> {
        self.apply_settings(mode, false, demands)
    }

    pub fn apply_after_prestart(&mut self, mode: &Mode, demands: RoundParameterDemands) -> Result<(), Fault> {
        self.apply_settings(mode, true, demands)
    }

    pub fn baseline_number(&self, name: &str) -> Option<f32> {
        let owned = self.0.iter().find(|owned| owned.name == name)?;
        parsed_value(&owned.previous).map(|value| value as f32).filter(|value| value.is_finite())
    }

    pub fn apply_prestart_purchase(&mut self, mode: Option<&Mode>) -> Result<(), Fault> {
        let settings = prestart_purchase_settings(mode);
        validate_settings(&settings)?;
        let retained = settings.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        self.restore_if(|name| should_restore_prestart_purchase(name, &retained), restore_parameter)
            .map_err(Fault::round)?;
        for (name, value) in settings {
            self.write(name, &value, ValueKind::Number, |_| Ok(()))
                .map_err(|error| error.required(name))?;
        }
        Ok(())
    }

    fn apply_settings(&mut self, mode: &Mode, purchase_prepared: bool, demands: RoundParameterDemands) -> Result<(), Fault> {
        let mut settings = settings(mode);
        if demands.ground_knives {
            settings.push(("mp_drop_knife_enable", "1".into()));
        }
        if demands.fall_damage_scale {
            settings.push(("sv_falldamage_scale", "1".into()));
        }
        if demands.engine_ammo_zero {
            settings.push((ENGINE_INFINITE_AMMO, "0".into()));
        }
        validate_settings(&settings)?;
        let (mut retained, writes) = round_settings(settings, purchase_prepared);
        if let Some(names) = &mode.world.team_names {
            retained.extend(["mp_teamname_1", "mp_teamname_2"]);
            for (name, value) in [("mp_teamname_1", names.ct.as_deref()), ("mp_teamname_2", names.t.as_deref())] {
                if let Some(value) = value {
                    self.set_string(name, value)?;
                }
            }
        }
        self.restore_omitted(&retained).map_err(Fault::round)?;
        for (name, value) in writes {
            self.write(name, &value, ValueKind::Number, |_| Ok(()))
                .map_err(|error| error.required(name))?;
        }
        Ok(())
    }

    pub fn set_number(&mut self, name: &'static str, value: f32) -> Result<(), Fault> {
        self.write_number(name, value).map_err(|error| error.required(name))
    }

    pub(crate) fn write_number(&mut self, name: &'static str, value: f32) -> Result<(), WriteFailure> {
        self.write(name, &value.to_string(), ValueKind::Number, |_| Ok(())).map(|_| ())
    }

    /// Apply the sampled world values as one admission transaction. Rollback returns to the
    /// immediately preceding owned value, preserving the round's original restoration baseline.
    pub(crate) fn apply_world_preset(&mut self, preset: &v2::SampledWorldPreset) -> PresetWriteOutcome {
        let writes = [
            preset.friction.map(|value| (GROUND_FRICTION, value)),
            preset.ground_acceleration.map(|value| (GROUND_ACCELERATE, value)),
            preset.time_scale.map(|value| ("host_timescale", value)),
            preset.bounce.map(|value| ("sv_bounce", value)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let mut changed: Vec<(&'static str, Option<OwnedParameter>)> = Vec::new();
        for (name, value) in writes {
            let before = self.0.iter().find(|owned| owned.name == name).cloned();
            match self.write_number(name, value) {
                Ok(()) => changed.push((name, before)),
                Err(error) => {
                    let mut rollback_failed = matches!(error, WriteFailure::CleanupPending(_));
                    for (rollback_name, prior) in changed.into_iter().rev() {
                        let restored = if let Some(prior) = prior {
                            self.write(rollback_name, &prior.written, ValueKind::Number, |_| Ok(())).is_ok()
                        } else {
                            let Some(index) = self.0.iter().position(|owned| owned.name == rollback_name) else {
                                continue;
                            };
                            if restore_parameter(&mut self.0[index]) {
                                self.0.remove(index);
                                true
                            } else {
                                false
                            }
                        };
                        rollback_failed |= !restored;
                    }
                    let detail = match error {
                        WriteFailure::Rejected(detail) | WriteFailure::CleanupPending(detail) => detail,
                    };
                    return if rollback_failed {
                        PresetWriteOutcome::Indeterminate(detail)
                    } else {
                        PresetWriteOutcome::Rejected(detail)
                    };
                }
            }
        }
        PresetWriteOutcome::Applied
    }

    /// Read an absolute server coefficient and its baseline for the round's effect notice.
    pub fn set_string(&mut self, name: &'static str, value: &str) -> Result<(), Fault> {
        self.write(name, value, ValueKind::Text, |_| Ok(()))
            .map(|_| ())
            .map_err(|error| error.required(name))
    }

    /// Owns the native healing controls only while the explicit custom healthshot feature is active.
    /// Keeping these in their own Parameters value lets ordinary mode transitions leave them alone.
    pub fn set_healthshot_override(&mut self, active: bool) -> Result<(), Fault> {
        const SETTINGS: [(&str, f32); 2] = [("healthshot_health", 0.0), ("healthshot_allow_use_at_full", 1.0)];
        if !active {
            return self
                .restore_if(|name| SETTINGS.iter().any(|(setting, _)| *setting == name), restore_parameter)
                .map_err(|error| Fault::mechanism(Mechanism::Healthshot, error));
        }

        for (name, value) in SETTINGS {
            if let Err(fault) = self.set_number(name, value) {
                let cleanup = self
                    .restore_if(|owned| SETTINGS.iter().any(|(setting, _)| *setting == owned), restore_parameter)
                    .err();
                return Err(Fault::mechanism(
                    Mechanism::Healthshot,
                    cleanup.map_or_else(|| fault.to_string(), |cleanup| format!("{fault}; rollback failed: {cleanup}")),
                ));
            }
        }
        Ok(())
    }

    fn write<T>(
        &mut self,
        name: &'static str,
        value: &str,
        kind: ValueKind,
        snapshot: impl FnOnce(&str) -> Result<T, WriteFailure>,
    ) -> Result<(T, Str), WriteFailure> {
        let handle = s2sdk::FindConVar(&Str::from_str(name));
        if !valid_handle(handle) {
            let reason = format!("{name} unavailable");
            return Err(if self.0.iter().any(|p| p.name == name && !p.kind.equal(&p.previous, &p.written)) {
                WriteFailure::CleanupPending(reason)
            } else {
                WriteFailure::Rejected(reason)
            });
        }
        let publish = publication(name, handle).map_err(WriteFailure::Rejected)?;
        let mut observed = Str::default();
        let result = self.write_with(
            name,
            value,
            kind,
            snapshot,
            || s2sdk::GetConVarValue(handle).to_string(),
            |value| {
                observed = write_parameter(handle, value);
                observed.to_string()
            },
        );
        if !matches!(result, Err(WriteFailure::Rejected(_))) {
            publish(&observed);
        }
        result.map(|before| (before, observed))
    }

    pub fn restore(&mut self) -> Result<(), String> {
        self.restore_with(None, restore_parameter)
    }

    pub fn restore_c4_assignment(&mut self) -> Result<(), String> {
        self.restore_with(Some("mp_give_player_c4"), restore_parameter)
    }

    fn restore_omitted(&mut self, retained: &[&str]) -> Result<(), String> {
        self.restore_omitted_with(retained, restore_parameter)
    }

    fn restore_omitted_with(&mut self, retained: &[&str], restore: impl FnMut(&mut OwnedParameter) -> bool) -> Result<(), String> {
        self.restore_if(|name| !retained.contains(&name), restore)
    }

    fn write_with<T>(
        &mut self,
        name: &'static str,
        value: &str,
        kind: ValueKind,
        snapshot: impl FnOnce(&str) -> Result<T, WriteFailure>,
        mut read: impl FnMut() -> String,
        mut write: impl FnMut(&str) -> String,
    ) -> Result<T, WriteFailure> {
        let index = self.0.iter().position(|owned| owned.name == name);
        let before = read();
        if let Some(i) = index
            && !kind.equal(&before, &self.0[i].written)
        {
            self.0.remove(i);
            return Err(WriteFailure::Rejected(format!("{name} ownership lost before write")));
        }
        let snapshot = snapshot(&before)?;
        let mut actual = write(value);
        let failure = if kind.matches_request(&actual, value) {
            None
        } else {
            let reason = format!("{name} write verification failed: requested {value:?}, got {actual:?}");
            if kind.equal(&actual, &before) {
                return Err(WriteFailure::Rejected(reason));
            }
            // Undo this attempt, not a previously accepted write to the same ConVar.
            match release(&before, &mut actual, kind, read(), |v| Some(write(v))) {
                Release::Restored => return Err(WriteFailure::Rejected(reason)),
                Release::TakenOver => {
                    if let Some(i) = index {
                        self.0.remove(i);
                    }
                    return Err(WriteFailure::Rejected(reason));
                }
                Release::Pending => Some(WriteFailure::CleanupPending(format!(
                    "{reason}; {name} rollback pending (now {actual:?})"
                ))),
            }
        };
        if let Some(i) = index {
            self.0[i].written = actual;
        } else {
            self.0.push(OwnedParameter {
                kind,
                name,
                previous: before,
                written: actual,
            });
        }
        failure.map_or(Ok(snapshot), Err)
    }

    fn restore_with(&mut self, selected: Option<&str>, restore: impl FnMut(&mut OwnedParameter) -> bool) -> Result<(), String> {
        self.restore_if(|name| selected.is_none_or(|selected| selected == name), restore)
    }

    fn restore_if(
        &mut self,
        mut should_restore: impl FnMut(&str) -> bool,
        mut restore: impl FnMut(&mut OwnedParameter) -> bool,
    ) -> Result<(), String> {
        let mut failed = Vec::new();
        for index in (0..self.0.len()).rev() {
            let owned = &mut self.0[index];
            if !should_restore(owned.name) {
                continue;
            }
            if restore(owned) {
                self.0.remove(index);
                continue;
            }
            failed.push(owned.name);
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(format!("ConVar restoration failed: {}", failed.join(", ")))
        }
    }
}

fn validate_settings(settings: &[(&str, String)]) -> Result<(), Fault> {
    for (index, (name, value)) in settings.iter().enumerate() {
        if settings[index + 1..]
            .iter()
            .any(|(other, other_value)| name == other && !same_value(value, other_value))
        {
            return Err(Fault::round(format!("conflicting writes for ConVar {name}")));
        }
    }
    Ok(())
}

// S2SDK's setter broadcasts the request, even when CS2 rejects or clamps it.
fn write_parameter(handle: u64, value: &str) -> Str {
    s2sdk::SetConVarValue(handle, &Str::from_str(value), false, false);
    s2sdk::GetConVarValue(handle)
}

fn publication(name: &str, handle: u64) -> Result<impl Fn(&Str) + use<>, String> {
    let recipients = if replicates_clients(name) {
        let clients = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetMaxClients).read() }.ok_or_else(|| format!("{name} client count unavailable"))?;
        let slots = unsafe { clients() };
        if slots > 0 {
            let send = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_SendConVarValue).read() }
                .ok_or_else(|| format!("{name} client replication unavailable"))?;
            Some((slots, send))
        } else {
            None
        }
    } else {
        None
    };
    Ok(move |value: &Str| {
        if let Some((slots, send)) = recipients {
            for slot in 0..slots {
                unsafe {
                    send(slot, handle, value);
                }
            }
        }
    })
}

fn release(previous: &str, written: &mut String, kind: ValueKind, current: String, write: impl FnOnce(&str) -> Option<String>) -> Release {
    if kind.equal(&current, previous) {
        Release::Restored
    } else if !kind.equal(&current, written) {
        Release::TakenOver
    } else {
        // A clamped restoration is still our write. Retry against its readback, not the old value.
        let Some(actual) = write(previous) else {
            return Release::Pending;
        };
        *written = actual;
        if kind.equal(written, previous) {
            Release::Restored
        } else {
            Release::Pending
        }
    }
}

fn restore_parameter(owned: &mut OwnedParameter) -> bool {
    let OwnedParameter {
        name,
        kind,
        previous,
        written,
    } = owned;
    if kind.equal(previous, written) {
        return true;
    }
    let handle = s2sdk::FindConVar(&Str::from_str(name));
    if !valid_handle(handle) {
        return false;
    }
    let current = s2sdk::GetConVarValue(handle).to_string();
    !matches!(
        release(previous, written, *kind, current, |v| {
            let publish = publication(name, handle).ok()?;
            let actual = write_parameter(handle, v);
            publish(&actual);
            if kind.equal(actual.as_str(), previous) {
                crate::logging::emit!(Debug, "convar", "restored {name}={previous}");
            }
            Some(actual.to_string())
        }),
        Release::Pending
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(world: &str) -> Mode {
        let source = format!(
            r#"{{"schema_version":2,"modes":[{{"id":"test","enabled":true,"name":"Test","description":"Test parameters","world":{world}}}]}}"#
        );
        funrounds_core::v2::Config::parse(&source).unwrap().modes.remove(0)
    }

    fn owned(name: &'static str, previous: &str, written: &str) -> OwnedParameter {
        OwnedParameter {
            kind: ValueKind::Number,
            name,
            previous: previous.into(),
            written: written.into(),
        }
    }

    fn setting<'a>(settings: &'a [(&str, String)], name: &str) -> Option<&'a str> {
        settings.iter().find(|(setting, _)| *setting == name).map(|(_, value)| value.as_str())
    }

    #[test]
    fn v2_world_settings_write_only_configured_server_values() {
        let mode = mode(
            r#"{"friendly_fire_scale":0.25,"time_scale":1.25,"ground_acceleration":5.5,"no_spread":false,"teamid_overhead":false,"view_punch_decay":12.5,"drop_weapons":true,"drop_grenades":false,"bomb":{"kind":"carry"}}"#,
        );
        let settings = settings(&mode);
        assert_eq!(setting(&settings, "mp_friendlyfire"), Some("1"));
        assert_eq!(setting(&settings, "ff_damage_reduction_bullets"), Some("0.25"));
        assert_eq!(setting(&settings, "host_timescale"), Some("1.25"));
        assert_eq!(setting(&settings, GROUND_ACCELERATE), Some("5.5"));
        assert_eq!(setting(&settings, "weapon_accuracy_nospread"), Some("0"));
        assert_eq!(setting(&settings, "sv_teamid_overhead"), Some("0"));
        assert_eq!(setting(&settings, "view_punch_decay"), Some("12.5"));
        assert_eq!(setting(&settings, "mp_death_drop_gun"), Some("3"));
        assert_eq!(setting(&settings, "mp_death_drop_grenade"), Some("0"));
        assert_eq!(setting(&settings, "mp_anyone_can_pickup_c4"), Some("1"));
        assert!(!settings.iter().any(|(name, _)| *name == "mp_playerid" || *name == "sv_disable_radar"));
    }

    #[test]
    fn v2_settings_preserve_omitted_fields_and_map_world_rules() {
        assert!(settings(&mode("{}")).is_empty());
        let settings = settings(&mode(r#"{"random_spawn":"all","win_condition":"team_deathmatch","round_respawn":"all"}"#));
        assert_eq!(setting(&settings, "mp_randomspawn"), Some("1"));
        assert_eq!(setting(&settings, "mp_ignore_round_win_conditions"), Some("1"));
        assert_eq!(setting(&settings, "mp_respawn_on_death_t"), Some("0"));
        assert_eq!(setting(&settings, "mp_respawn_on_death_ct"), Some("0"));
        assert!(prestart_purchase_settings(Some(&mode("{}"))).is_empty());
    }

    #[test]
    fn team_names_are_owned_but_never_broadcast_as_server_parameter_writes() {
        assert!(!replicates_clients("mp_teamname_1"));
        assert!(!replicates_clients("mp_teamname_2"));
        assert!(replicates_clients("view_punch_decay"));
        assert!(replicates_clients("sv_disable_radar"));
        assert!(replicates_clients("mp_playerid"));
    }

    #[test]
    fn restoration_keeps_snapshots_until_released_and_only_restores_owned_values() {
        let mut parameters = Parameters(vec![owned("mp_give_player_c4", "true", "0"), owned("sv_accelerate", "5.5", "8")]);
        parameters
            .restore_with(Some("mp_give_player_c4"), |item| item.previous == "true")
            .unwrap();
        assert_eq!(parameters.0, [owned("sv_accelerate", "5.5", "8")]);
        assert_eq!(
            parameters.restore_with(None, |_| false),
            Err("ConVar restoration failed: sv_accelerate".into())
        );
        assert_eq!(parameters.0, [owned("sv_accelerate", "5.5", "8")]);
        parameters.restore_with(None, |item| item.previous == "5.5").unwrap();
        assert!(parameters.is_restored());
    }

    #[test]
    fn write_rejects_clamps_and_external_takeover_without_losing_the_original_lease() {
        use std::cell::RefCell;
        let value = RefCell::new("0.85".to_owned());
        let mut parameters = Parameters::default();
        let mut write = |request: &str, result: &str| {
            parameters.write_with(
                "host_timescale",
                request,
                ValueKind::Number,
                |before| Ok(before.to_owned()),
                || value.borrow().clone(),
                |request| {
                    *value.borrow_mut() = if request == "3" { result.to_owned() } else { request.to_owned() };
                    value.borrow().clone()
                },
            )
        };
        write("2", "2").unwrap();
        assert!(matches!(write("3", "2.5"), Err(WriteFailure::Rejected(_))));
        drop(write);
        assert_eq!(*value.borrow(), "2");
        assert_eq!(parameters.0, [owned("host_timescale", "0.85", "2")]);
        *value.borrow_mut() = "0.5".into();
        let result = parameters.write_with(
            "host_timescale",
            "3",
            ValueKind::Number,
            |before| Ok(before.to_owned()),
            || value.borrow().clone(),
            |_| panic!("external takeover must not be overwritten"),
        );
        assert!(matches!(result, Err(WriteFailure::Rejected(_))));
        assert!(parameters.is_restored());
        assert_eq!(*value.borrow(), "0.5");
    }

    #[test]
    fn rollback_does_not_overwrite_a_nearby_external_value() {
        let mut parameters = Parameters::default();
        let mut reads = ["5.5", "9.00001"].into_iter();
        let mut requests = Vec::new();
        let result = parameters.write_with(
            GROUND_ACCELERATE,
            "10",
            ValueKind::Number,
            |before| Ok(before.to_owned()),
            || reads.next().unwrap().into(),
            |value| {
                requests.push(value.to_owned());
                "9".into()
            },
        );
        assert!(matches!(result, Err(WriteFailure::Rejected(_))));
        assert_eq!(requests, ["10"]);
        assert!(parameters.is_restored());
    }

    #[test]
    fn convar_and_failure_classification_contracts_remain_stable() {
        assert!(valid_handle(0));
        assert!(valid_handle(42));
        assert!(!valid_handle(u64::from(u32::MAX)));
        assert!(!valid_handle(u64::MAX));
        for (actual, value) in [("true", 1.0), ("false", 0.0), ("1", 1.0), ("0.5", 0.5), ("100.000000", 100.0)] {
            assert!(same_value(actual, &value.to_string()));
        }
        use crate::fault::Scope;
        assert_eq!(
            parameter_fault("mp_anyone_can_pickup_c4", "readback".into()).scope,
            Scope::Mechanism(Mechanism::CarryBomb)
        );
        assert_eq!(
            parameter_fault("mp_playerid", "readback".into()).scope,
            Scope::Mechanism(Mechanism::HidePlayerIdentification)
        );
        assert_eq!(parameter_fault("unknown", "readback".into()).scope, Scope::Round);
        assert_eq!(
            validate_settings(&[("x", "1".into()), ("x", "2".into())]).unwrap_err().to_string(),
            "conflicting writes for ConVar x"
        );
    }

    #[test]
    fn round_demands_own_and_restore_fall_damage_and_infinite_ammo_convars() {
        use std::sync::Mutex;
        static CONVARS: Mutex<[f32; 2]> = Mutex::new([0.0, 2.0]);
        unsafe extern "C" fn find(name: &Str) -> u64 {
            match name.as_str() {
                "sv_falldamage_scale" => 0,
                ENGINE_INFINITE_AMMO => 1,
                _ => u64::MAX,
            }
        }
        unsafe extern "C" fn get(handle: u64) -> Str {
            Str::from_str(&CONVARS.lock().unwrap()[handle as usize].to_string())
        }
        unsafe extern "C" fn set(handle: u64, value: &Str, _: bool, _: bool) {
            CONVARS.lock().unwrap()[handle as usize] = value.as_str().parse().unwrap();
        }
        unsafe extern "C" fn zero_clients() -> i32 {
            0
        }

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let saved = unsafe {
            let saved = (
                s2sdk::__s2sdk_FindConVar,
                s2sdk::__s2sdk_GetConVarValue,
                s2sdk::__s2sdk_SetConVarValue,
                s2sdk::__s2sdk_GetMaxClients,
            );
            s2sdk::__s2sdk_FindConVar = Some(find);
            s2sdk::__s2sdk_GetConVarValue = Some(get);
            s2sdk::__s2sdk_SetConVarValue = Some(set);
            s2sdk::__s2sdk_GetMaxClients = Some(zero_clients);
            saved
        };
        *CONVARS.lock().unwrap() = [0.0, 2.0];
        let mut parameters = Parameters::default();
        parameters
            .apply(
                &mode("{}"),
                RoundParameterDemands {
                    ground_knives: false,
                    fall_damage_scale: true,
                    engine_ammo_zero: true,
                },
            )
            .unwrap();
        assert_eq!(*CONVARS.lock().unwrap(), [1.0, 0.0]);
        assert_eq!(parameters.baseline_number("sv_falldamage_scale"), Some(0.0));
        parameters.restore().unwrap();
        assert_eq!(*CONVARS.lock().unwrap(), [0.0, 2.0]);
        assert_eq!(parameters.baseline_number("sv_falldamage_scale"), None);
        assert!(parameters.is_restored());
        unsafe {
            (
                s2sdk::__s2sdk_FindConVar,
                s2sdk::__s2sdk_GetConVarValue,
                s2sdk::__s2sdk_SetConVarValue,
                s2sdk::__s2sdk_GetMaxClients,
            ) = saved;
        }
    }
}
