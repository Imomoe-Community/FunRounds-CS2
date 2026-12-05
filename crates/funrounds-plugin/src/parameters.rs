// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    s2sdk,
};
use funrounds_core::{Ammo, Capabilities, Mode, RespawnTiming, SelfDamage, TeamFilter, WinCondition};
use plugify::Str;

pub(crate) const GROUND_FRICTION: &str = "sv_friction";
pub(crate) const GROUND_ACCELERATE: &str = "sv_accelerate";

const ENGINE_INFINITE_AMMO: &str = "sv_infinite_ammo";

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
    let mut settings = Vec::new();
    match mode.ammo {
        // Suppress engine refill; WeaponRules owns individual magazines and reserves.
        Ammo::Clip | Ammo::Reserve | Ammo::SingleShot => settings.push((ENGINE_INFINITE_AMMO, "0".into())),
        Ammo::Inherit => {}
    }
    if let Some(damage) = mode.inferno_damage {
        settings.push(("inferno_damage", damage.to_string()));
    }
    if let Some(buy_time) = mode.buy_time {
        settings.push(("mp_buytime", buy_time.to_string()));
    }
    if let Some(buy_limit) = mode.buy_limit {
        settings.push(("mp_maxmoney", buy_limit.to_string()));
    }
    if let Some(access) = mode.buy_access {
        settings.push(("sv_buy_status_override", buy_access_value(access).to_string()));
    }
    if let Some(teams) = mode.buy_anywhere {
        settings.push(("mp_buy_anywhere", buy_anywhere_value(teams).to_string()));
    }
    if let Some(scale) = mode.friendly_fire_scale {
        let enabled = if scale > 0.0 { "1" } else { "0" };
        settings.extend([
            ("mp_friendlyfire", enabled.to_owned()),
            ("ff_damage_reduction_bullets", scale.to_string()),
            ("ff_damage_reduction_grenade", scale.to_string()),
            ("ff_damage_reduction_other", scale.to_string()),
        ]);
    }
    if let Some(enemies) = mode.teammates_as_enemies
        && mode.boss_battle.is_none()
    {
        settings.push(("mp_teammates_are_enemies", if enemies { "1" } else { "0" }.to_owned()));
    }
    if let Some(spawn) = mode.random_spawn {
        settings.push((
            "mp_randomspawn",
            match spawn {
                TeamFilter::None => "0",
                TeamFilter::All => "1",
                TeamFilter::Terrorists => "2",
                TeamFilter::CounterTerrorists => "3",
            }
            .to_owned(),
        ));
    }
    if mode.hide_radar {
        settings.push(("sv_disable_radar", "1".into()));
    }
    if let Some(drop) = mode.drop_weapons {
        settings.push(("mp_death_drop_gun", if drop { "3" } else { "0" }.to_owned()));
    }
    if let Some(drop) = mode.drop_grenades {
        settings.push(("mp_death_drop_grenade", if drop { "2" } else { "0" }.to_owned()));
    }
    if let Some(shoot) = mode.shoot_dropped_grenades {
        settings.push(("mp_shoot_dropped_grenades", if shoot { "1" } else { "0" }.to_owned()));
    }
    if let Some(scale) = mode.fall_damage_scale {
        settings.push(("sv_falldamage_scale", scale.to_string()));
    }
    if let Some(bounce) = mode.bounce {
        settings.push(("sv_bounce", bounce.to_string()));
    }
    if mode.bomb.as_ref().is_some_and(|bomb| bomb.kind == funrounds_core::BombKind::Carry) {
        settings.push(("mp_anyone_can_pickup_c4", "1".into()));
    }
    match mode.self_damage {
        Some(SelfDamage::MissPenalty) => settings.push(("mp_weapon_self_inflict_amount", "1".into())),
        Some(SelfDamage::Native { amount }) => settings.push(("mp_weapon_self_inflict_amount", amount.to_string())),
        None => {}
    }
    if mode.c4_count.is_some() {
        settings.push(("mp_give_player_c4", "0".into()));
    }
    if mode.win_condition == WinCondition::TeamDeathmatch {
        settings.push(("mp_ignore_round_win_conditions", "1".into()));
    }
    // Boss battle already owns both native switches through the FFA transition.
    if mode.boss_battle.is_none()
        && let Some(respawn) = mode.respawn.filter(|settings| matches!(settings.timing, RespawnTiming::Wave(_)))
    {
        settings.extend(
            NATIVE_DEATH_RESPAWN
                .into_iter()
                .filter(|(team, _)| respawn.team.matches(*team))
                .map(|(_, name)| (name, "0".into())),
        );
    }
    if let Some(charge) = mode.taser_charge {
        settings.push(("mp_taser_recharge_time", charge.to_string()));
    }
    if let Some(enabled) = mode.bunnyhop {
        if enabled {
            settings.extend(BUNNYHOP.iter().map(|(name, value)| (*name, value.to_string())));
        } else {
            settings.extend([("sv_enablebunnyhopping", "0".into()), ("sv_autobunnyhopping", "0".into())]);
        }
    }
    if let Some(friction) = mode.friction {
        settings.push((GROUND_FRICTION, friction.to_string()));
    }
    if let Some(scale) = mode.time_scale {
        settings.push(("host_timescale", scale.to_string()));
    }
    if let Some(acceleration) = mode.ground_reverse.map(|_| 0.0).or(mode.ground_acceleration) {
        settings.push((GROUND_ACCELERATE, acceleration.to_string()));
    }
    if let Some(enabled) = mode.no_spread {
        settings.extend(
            ACCURATE
                .iter()
                .map(|(name, value)| (*name, if enabled { value.to_string() } else { "0".into() })),
        );
    }
    if let Some(decay) = mode.view_punch_decay {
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

fn read_write_convar_probe(name: &'static str) -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_FindConVar, __s2sdk_GetConVarValue, __s2sdk_SetConVarValue);
    if probe.available() {
        probe.include(convar_probe([name]));
    }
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
        hide_radar: convar_probe(["sv_disable_radar"]).record("hide_radar", reasons),
        hide_player_identification: crate::identification::global_probe().record("hide_player_identification", reasons),
        drop_weapons: convar_probe(["mp_death_drop_gun"]).record("drop_weapons", reasons),
        drop_grenades: convar_probe(["mp_death_drop_grenade"]).record("drop_grenades", reasons),
        shoot_dropped_grenades: read_write_convar_probe("mp_shoot_dropped_grenades").record("shoot_dropped_grenades", reasons),
        fall_damage_scale: convar_probe(["sv_falldamage_scale"]).record("fall_damage_scale", reasons),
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

#[derive(Debug, PartialEq, Eq)]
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

    pub fn apply(&mut self, mode: &Mode) -> Result<(), Fault> {
        self.apply_settings(mode, false)
    }

    pub fn apply_after_prestart(&mut self, mode: &Mode) -> Result<(), Fault> {
        self.apply_settings(mode, true)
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

    fn apply_settings(&mut self, mode: &Mode, purchase_prepared: bool) -> Result<(), Fault> {
        let mut settings = settings(mode);
        if mode.give_knife.has_extras() {
            settings.push(("mp_drop_knife_enable", "1".to_owned()));
        }
        validate_settings(&settings)?;
        let (retained, writes) = round_settings(settings, purchase_prepared);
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

    /// Read an absolute server coefficient and its baseline for the round's effect notice.
    pub(crate) fn write_coefficient(&mut self, name: &'static str, value: f32) -> Result<(f64, f64), WriteFailure> {
        self.write(name, &value.to_string(), ValueKind::Number, |before| {
            parsed_value(before).ok_or_else(|| WriteFailure::Rejected(format!("{name}: cannot read coefficient {before:?}")))
        })
        .map(|(before, after)| (before, parsed_value(after.as_str()).expect("verified numeric write")))
    }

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

    fn owned(name: &'static str, previous: &str, written: &str) -> OwnedParameter {
        OwnedParameter {
            kind: ValueKind::Number,
            name,
            previous: previous.into(),
            written: written.into(),
        }
    }

    fn mode() -> Mode {
        funrounds_core::Config::parse(include_str!("../../../tests/fixtures/configs/minimal.jsonc"))
            .unwrap()
            .modes
            .remove(0)
    }

    fn setting<'a>(settings: &'a [(&str, String)], name: &str) -> Option<&'a str> {
        settings.iter().find(|(setting, _)| *setting == name).map(|(_, value)| value.as_str())
    }

    fn has_setting(settings: &[(&str, String)], name: &str, value: &str) -> bool {
        setting(settings, name).is_some_and(|actual| same_value(actual, value))
    }

    #[test]
    fn early_c4_restoration_uses_the_snapshot_and_leaves_other_parameters_owned() {
        for previous in ["true", "false"] {
            let mut parameters = Parameters(vec![
                owned("mp_give_player_c4", previous, "0"),
                owned("mp_ignore_round_win_conditions", "false", "1"),
            ]);
            let mut writes = Vec::new();
            parameters
                .restore_with(Some("mp_give_player_c4"), |p| {
                    let (name, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                    writes.push((name.to_owned(), previous.to_owned(), written.to_owned()));
                    true
                })
                .unwrap();
            assert_eq!(writes, [("mp_give_player_c4".into(), previous.into(), "0".into())]);
            assert_eq!(parameters.0, [owned("mp_ignore_round_win_conditions", "false", "1")]);
            parameters
                .restore_with(Some("mp_give_player_c4"), |_| panic!("unowned ConVar written"))
                .unwrap();
            parameters
                .restore_with(None, |p| {
                    let (name, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                    name == "mp_ignore_round_win_conditions" && previous == "false" && written == "1"
                })
                .unwrap();
            assert!(parameters.is_restored());
        }
    }

    #[test]
    fn respawn_waves_lease_only_the_matching_native_death_respawn() {
        for (respawn, boss, expected) in [
            (r#"{"team":"counter_terrorists","wave_seconds":5}"#, false, vec!["mp_respawn_on_death_ct"]),
            (
                r#"{"team":"all","wave_seconds":5}"#,
                false,
                vec!["mp_respawn_on_death_t", "mp_respawn_on_death_ct"],
            ),
            (r#"{"team":"all","delay_seconds":5}"#, false, vec![]),
            (r#"{"team":"counter_terrorists","wave_seconds":5}"#, true, vec![]),
        ] {
            let mode = funrounds_core::Config::parse(&format!(
                r#"{{"boss_abilities":{{"runner":{{"speed":2}}}},"modes":[{{"id":"waves","enabled":true,"name":"Wave","description":"Wave",
                    "rules":{{"respawn":{respawn}}},"abilities":{{"boss_battle":{boss}}}}}]}}"#
            ))
            .unwrap()
            .modes
            .remove(0);
            let writes = settings(&mode);
            let owned = writes
                .iter()
                .filter(|(name, _)| name.starts_with("mp_respawn_on_death_"))
                .map(|(name, value)| {
                    assert_eq!(value, "0");
                    *name
                })
                .collect::<Vec<_>>();
            assert_eq!(owned, expected, "{respawn}");
        }
    }

    #[test]
    fn failed_early_c4_restoration_retains_the_snapshot_for_full_cleanup() {
        let mut parameters = Parameters(vec![owned("mp_give_player_c4", "true", "0")]);
        assert_eq!(
            parameters.restore_with(Some("mp_give_player_c4"), |_| false),
            Err("ConVar restoration failed: mp_give_player_c4".into()),
        );
        assert_eq!(parameters.0, [owned("mp_give_player_c4", "true", "0")]);
        parameters
            .restore_with(None, |p| {
                let (name, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                name == "mp_give_player_c4" && previous == "true" && written == "0"
            })
            .unwrap();
        assert!(parameters.is_restored());
    }

    #[test]
    fn restoration_panic_keeps_every_convar_snapshot_owned() {
        let mut parameters = Parameters(vec![owned("mp_buytime", "15", "3600"), owned("sv_accelerate", "5.5", "8")]);
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                parameters.restore_with(None, |_| panic!("restoration panic"))
            }))
            .is_err()
        );
        assert_eq!(parameters.0, [owned("mp_buytime", "15", "3600"), owned("sv_accelerate", "5.5", "8")]);
    }

    #[test]
    fn explicit_ammo_rules_only_lease_zero_and_restore_nonzero_server_defaults() {
        use std::cell::{Cell, RefCell};

        let mut mode = mode();
        for host in ["1", "2"] {
            let mut parameters = Parameters::default();
            let current = Cell::new(host);
            let writes = RefCell::new(Vec::new());
            let set = |value: &str| {
                let value = match value {
                    "0" => "0",
                    value if value == host => host,
                    _ => panic!("unexpected engine ammo write {value}"),
                };
                current.set(value);
                writes.borrow_mut().push(value);
                value.to_owned()
            };
            for ammo in [Ammo::Clip, Ammo::Reserve, Ammo::SingleShot] {
                mode.ammo = ammo;
                let settings = settings(&mode);
                let (retained, writes) = round_settings(settings, true);
                assert!(retained.contains(&ENGINE_INFINITE_AMMO));
                let value = setting(&writes, ENGINE_INFINITE_AMMO).unwrap();
                assert_eq!(value, "0", "{ammo:?}");
                parameters
                    .write_with(ENGINE_INFINITE_AMMO, value, ValueKind::Number, |_| Ok(()), || current.get().into(), set)
                    .unwrap();
                assert_eq!(current.get(), "0");
                assert_eq!(parameters.0, [owned(ENGINE_INFINITE_AMMO, host, "0")]);
            }
            mode.ammo = Ammo::Inherit;
            let (retained, writes_after_transition) = round_settings(settings(&mode), true);
            assert!(!retained.contains(&ENGINE_INFINITE_AMMO));
            assert_eq!(setting(&writes_after_transition, ENGINE_INFINITE_AMMO), None);
            parameters
                .restore_omitted_with(&retained, |p| {
                    matches!(
                        release(&p.previous, &mut p.written, p.kind, current.get().into(), |value| Some(set(value))),
                        Release::Restored
                    )
                })
                .unwrap();
            assert_eq!(current.get(), host);
            assert_eq!(*writes.borrow(), ["0", "0", "0", host]);
            assert!(parameters.is_restored());
        }
    }

    #[test]
    fn parameter_failures_are_classified_by_the_actual_write_not_the_current_mode() {
        use crate::fault::Scope;
        assert_eq!(
            parameter_fault("mp_anyone_can_pickup_c4", "readback".into()).scope,
            Scope::Mechanism(Mechanism::CarryBomb)
        );
        assert_eq!(
            parameter_fault("mp_give_player_c4", "readback".into()).scope,
            Scope::Mechanism(Mechanism::C4Assignment)
        );
        for (name, _) in BUNNYHOP {
            assert_eq!(parameter_fault(name, "readback".into()).scope, Scope::Mechanism(Mechanism::Bunnyhop));
        }
        for (name, mechanism) in [
            (ENGINE_INFINITE_AMMO, Mechanism::Ammo),
            ("inferno_damage", Mechanism::InfernoDamage),
            ("mp_buytime", Mechanism::BuyTime),
            ("host_timescale", Mechanism::TimeScale),
            ("sv_accelerate", Mechanism::GroundAcceleration),
            ("mp_maxmoney", Mechanism::BuyLimit),
            ("sv_buy_status_override", Mechanism::BuyAccess),
            ("mp_buy_anywhere", Mechanism::BuyAnywhere),
            ("mp_friendlyfire", Mechanism::FriendlyFireScale),
            ("ff_damage_reduction_bullets", Mechanism::FriendlyFireScale),
            ("mp_teammates_are_enemies", Mechanism::TeammatesAsEnemies),
            ("mp_randomspawn", Mechanism::RandomSpawnConVar),
            ("sv_disable_radar", Mechanism::HideRadar),
            ("mp_playerid", Mechanism::HidePlayerIdentification),
            ("sv_teamid_overhead", Mechanism::HidePlayerIdentification),
            ("mp_death_drop_gun", Mechanism::DropWeapons),
            ("mp_death_drop_grenade", Mechanism::DropGrenades),
            ("mp_shoot_dropped_grenades", Mechanism::ShootDroppedGrenades),
            ("sv_falldamage_scale", Mechanism::FallDamageScale),
            ("sv_bounce", Mechanism::Bounce),
            ("mp_ignore_round_win_conditions", Mechanism::WinCondition),
        ] {
            assert_eq!(parameter_fault(name, "readback".into()).scope, Scope::Mechanism(mechanism));
        }
        assert_eq!(parameter_fault("unknown", "readback".into()).scope, Scope::Round);
    }

    #[test]
    fn movement_convars_use_owned_round_writes_and_do_not_change_purchase_timing() {
        let mut mode = mode();
        for (scale, acceleration) in [(Some(0.85), Some(5.5)), (Some(1.0), Some(0.0)), (Some(2.0), None), (None, None)] {
            mode.time_scale = scale;
            mode.ground_acceleration = acceleration;
            let settings = settings(&mode);
            assert_eq!(setting(&settings, "host_timescale"), scale.map(|value| value.to_string()).as_deref());
            assert_eq!(
                setting(&settings, "sv_accelerate"),
                acceleration.map(|value| value.to_string()).as_deref()
            );
            assert!(prestart_purchase_settings(Some(&mode)).is_empty());
            let (_, after_prestart) = round_settings(settings.clone(), true);
            assert_eq!(after_prestart, settings);
        }
        assert!(replicates_clients("host_timescale"));
        assert!(replicates_clients("sv_accelerate"));
    }

    #[test]
    fn ground_reverse_owns_zero_global_acceleration_independently_of_its_local_coefficient() {
        let mut mode = mode();
        mode.ground_reverse = Some(10.0);
        assert_eq!(setting(&settings(&mode), "sv_accelerate"), Some("0"));
        assert!(prestart_purchase_settings(Some(&mode)).is_empty());
        mode.ground_reverse = None;
        assert_eq!(setting(&settings(&mode), "sv_accelerate"), None);
    }

    #[test]
    fn failed_update_preserves_an_earlier_lease_and_does_not_overwrite_a_takeover() {
        use std::cell::RefCell;
        let value = RefCell::new("0.85".to_owned());
        let mut params = Parameters::default();
        let mut apply = |request, accept: fn(&str) -> String| {
            params.write_with(
                "host_timescale",
                request,
                ValueKind::Number,
                |before| Ok(before.to_owned()),
                || value.borrow().clone(),
                |request| {
                    *value.borrow_mut() = accept(request);
                    value.borrow().clone()
                },
            )
        };
        assert_eq!(apply("2", str::to_owned).unwrap(), "0.85");
        assert!(matches!(
            apply("3", |v| if v == "3" { "2.5".into() } else { v.into() }),
            Err(WriteFailure::Rejected(_))
        ));
        assert_eq!(*value.borrow(), "2");
        *value.borrow_mut() = "0.5".into();
        assert!(matches!(
            apply("3", |_| panic!("overwrote external value")),
            Err(WriteFailure::Rejected(_))
        ));
        assert!(params.is_restored());
    }

    #[test]
    fn rollback_yields_to_an_external_value_even_when_near_our_clamped_write() {
        let mut params = Parameters::default();
        let mut reads = ["5.5", "9.00001"].into_iter();
        let mut requests = Vec::new();
        let result = params.write_with(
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
        assert!(params.is_restored());
    }

    #[test]
    fn view_punch_decay_forwards_the_configured_value_without_a_mode_id_gate() {
        assert!(replicates_clients("view_punch_decay"));
        let mut mode = mode();
        mode.id = "custom-camera".into();
        for value in [Some(0.0), Some(12.5), Some(9999999.0), None] {
            mode.view_punch_decay = value;
            let parameters = settings(&mode);
            let expected = value.map(|value| value.to_string());
            assert_eq!(setting(&parameters, "view_punch_decay"), expected.as_deref());
        }
    }

    #[test]
    fn radar_flag_map_only_when_configured_and_replicate() {
        assert!(replicates_clients("sv_disable_radar"));
        let config = funrounds_core::Config::parse(
            r#"{
    "defaults": {
        "visual": {
            "hide_hud": ["radar"]
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherited display",
            "description": "Synthetic defaults"
        },
        {
            "id": "normal",
            "enabled": true,
            "name": "Normal display",
            "description": "Synthetic explicit opt-out",
            "visual": {
                "hide_hud": []
            }
        },
        {
            "id": "omitted",
            "enabled": true,
            "name": "Unmanaged display",
            "description": "Synthetic omitted flags inherit defaults"
        }
    ]
}"#,
        )
        .unwrap();
        let hidden = settings(&config.modes[0]);
        assert!(has_setting(&hidden, "sv_disable_radar", "1"));

        let normal = settings(&config.modes[1]);
        assert_eq!(setting(&normal, "sv_disable_radar"), None);
        assert_eq!(setting(&settings(&config.modes[2]), "sv_disable_radar"), Some("1"));

        let unmanaged = settings(&mode());
        assert_eq!(setting(&unmanaged, "sv_disable_radar"), None);
    }

    #[test]
    fn self_damage_policy_writes_the_raw_native_parameter() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "native",
            "enabled": true,
            "name": "Native",
            "description": "Synthetic native self damage",
            "combat": {
                "self_damage": {
                    "kind": "native",
                    "amount": 5.0
                }
            }
        },
        {
            "id": "miss-penalty",
            "enabled": true,
            "name": "Miss penalty",
            "description": "Synthetic miss penalty",
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert!(has_setting(&settings(&config.modes[0]), "mp_weapon_self_inflict_amount", "5"));
        assert!(has_setting(&settings(&config.modes[1]), "mp_weapon_self_inflict_amount", "1"));
        let mut parameters = Parameters(vec![owned("mp_weapon_self_inflict_amount", "0.25", "1")]);
        parameters
            .restore_with(None, |p| p.name == "mp_weapon_self_inflict_amount" && p.previous == "0.25")
            .unwrap();
        assert!(parameters.is_restored());
    }

    #[test]
    fn team_names_are_set_without_client_replication() {
        assert!(!replicates_clients("mp_teamname_1"));
        assert!(!replicates_clients("mp_teamname_2"));
        assert!(replicates_clients("view_punch_decay"));
    }

    #[test]
    fn only_carry_modes_enable_anyone_c4_pickup() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "carry",
            "enabled": true,
            "name": "Carry",
            "description": "Synthetic carry bomb",
            "rules": {
                "bomb": {
                    "kind": "carry"
                }
            }
        },
        {
            "id": "native",
            "enabled": true,
            "name": "Native",
            "description": "Synthetic native bomb",
            "rules": {
                "bomb": {
                    "kind": "native"
                }
            }
        },
        {
            "id": "ordinary",
            "enabled": true,
            "name": "Ordinary",
            "description": "No bomb override"
        }
    ]
}"#,
        )
        .unwrap();
        assert!(has_setting(&settings(&config.modes[0]), "mp_anyone_can_pickup_c4", "1"));
        assert!(!settings(&config.modes[1]).iter().any(|(name, _)| *name == "mp_anyone_can_pickup_c4"));
        assert!(!settings(&config.modes[2]).iter().any(|(name, _)| *name == "mp_anyone_can_pickup_c4"));
    }

    #[test]
    fn c4_suppression_does_not_enable_team_deathmatch_rules() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "no-c4",
            "enabled": true,
            "name": "No C4",
            "description": "Synthetic C4 assignment suppression",
            "rules": {
                "c4_count": 0
            }
        },
        {
            "id": "team-deathmatch",
            "enabled": true,
            "name": "Team deathmatch",
            "description": "Synthetic TDM rules",
            "rules": {
                "win_condition": "team_deathmatch"
            }
        }
    ]
}"#,
        )
        .unwrap();
        let no_c4 = &config.modes[0];
        let mode_settings = settings(no_c4);
        assert_eq!(no_c4.c4_count, Some(0));
        assert!(has_setting(&mode_settings, "mp_give_player_c4", "0"));
        assert!(!mode_settings.iter().any(|(name, _)| *name == "mp_ignore_round_win_conditions"));
        let team_deathmatch = &config.modes[1];
        assert!(has_setting(&settings(team_deathmatch), "mp_ignore_round_win_conditions", "1"));
    }

    #[test]
    fn captured_convars_remain_pending_until_their_snapshot_is_released() {
        assert!(Parameters::default().is_restored());
        assert!(!Parameters(vec![owned("mp_teamname_1", "original name", "FunRounds")]).is_restored());
    }

    #[test]
    fn convar_reference_uses_the_sdk_invalid_access_index() {
        assert!(valid_handle(0));
        assert!(valid_handle(42));
        assert!(!valid_handle(u64::from(u32::MAX)));
        assert!(!valid_handle(u64::MAX));
        assert!(!valid_handle(0x1234ffff));
    }

    #[test]
    fn cvar_readback_accepts_sdk_boolean_text_and_numeric_values() {
        for (actual, value) in [("true", 1.0), ("false", 0.0), ("1", 1.0), ("0.5", 0.5), ("100.000000", 100.0)] {
            assert!(same_value(actual, &value.to_string()));
        }
        for actual in ["true", "nan", "inf", "bad", "0.1"] {
            assert!(!same_value(actual, "0"));
        }
    }

    #[test]
    fn omitted_buy_time_is_not_written() {
        let mode = mode();
        assert_eq!(setting(&settings(&mode), "mp_buytime"), None);
    }

    #[test]
    fn economy_purchase_rules_map_team_values_for_arbitrary_configured_modes() {
        for (team, access, anywhere) in [
            ("all", "0", "1"),
            ("terrorists", "2", "2"),
            ("counter_terrorists", "1", "3"),
            ("none", "3", "0"),
        ] {
            let source = format!(
                r#"{{
    "modes": [
        {{
            "id": "custom-buy-policy",
            "enabled": true,
            "name": "Buy policy",
            "description": "Configured team policy",
            "economy": {{
                "buy_access": "{team}",
                "buy_anywhere": "{team}"
            }}
        }}
    ]
}}"#
            );
            let config = funrounds_core::Config::parse(&source).unwrap();
            let settings = settings(&config.modes[0]);
            assert!(has_setting(&settings, "sv_buy_status_override", access));
            assert!(has_setting(&settings, "mp_buy_anywhere", anywhere));
        }
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "custom-buy-policy",
            "enabled": true,
            "name": "Buy policy",
            "description": "Omitted policy stays unmanaged"
        }
    ]
}"#,
        )
        .unwrap();
        let settings = settings(&config.modes[0]);
        assert_eq!(setting(&settings, "sv_buy_status_override"), None);
        assert_eq!(setting(&settings, "mp_buy_anywhere"), None);
    }

    #[test]
    fn purchase_settings_are_prepared_from_the_selected_configuration_not_a_mode_id() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "server-defined-mode",
            "enabled": true,
            "name": "Configured purchase",
            "description": "Purchase policy is selected by config",
            "economy": {
                "buy_time": 3600.0,
                "buy_limit": 65535,
                "buy_access": "counter_terrorists",
                "buy_anywhere": "terrorists"
            },
            "combat": {
                "fall_damage_scale": 0.0
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];

        let early = prestart_purchase_settings(Some(mode));
        for (name, value) in [
            ("mp_buytime", "3600"),
            ("mp_maxmoney", "65535"),
            ("sv_buy_status_override", "1"),
            ("mp_buy_anywhere", "2"),
        ] {
            assert!(has_setting(&early, name, value), "{name}");
        }
        assert_eq!(early.len(), PURCHASE_PARAMETERS.len());
        assert!(prestart_purchase_settings(None).is_empty());

        let full = settings(mode);
        let (retained, late_writes) = round_settings(full.clone(), true);
        for name in PURCHASE_PARAMETERS {
            assert!(retained.contains(name), "{name} must remain owned across round_start");
            assert!(
                !late_writes.iter().any(|(written, _)| written == name),
                "{name} must not be written after round initialization"
            );
        }
        let (_, ordinary_writes) = round_settings(full, false);
        for name in PURCHASE_PARAMETERS {
            assert!(
                ordinary_writes.iter().any(|(written, _)| written == name),
                "fallback apply should preserve its existing behavior for {name}"
            );
        }
        assert!(late_writes.iter().any(|(name, _)| *name == "sv_falldamage_scale"));
        assert!(PURCHASE_PARAMETERS.iter().all(|name| replicates_clients(name)));
    }

    #[test]
    fn prestart_restoration_preserves_retained_and_external_values_and_ignores_other_parameters() {
        let mut parameters = Parameters(vec![
            owned("mp_buytime", "15", "3600"),
            owned("sv_buy_status_override", "3", "0"),
            owned("mp_randomspawn", "2", "3"),
        ]);
        let mut current = std::collections::HashMap::from([
            ("mp_buytime", "3600".to_owned()),
            ("sv_buy_status_override", "1".to_owned()), // External owner changed this value.
            ("mp_randomspawn", "3".to_owned()),
        ]);
        let retained = ["mp_buytime"];
        parameters
            .restore_if(
                |name| should_restore_prestart_purchase(name, &retained),
                |p| {
                    let (name, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                    let actual = current.get_mut(name).expect("fixture owns each parameter");
                    if same_value(actual, written) {
                        *actual = previous.to_owned();
                    }
                    true
                },
            )
            .unwrap();

        assert_eq!(current["mp_buytime"], "3600");
        assert_eq!(current["sv_buy_status_override"], "1");
        assert_eq!(current["mp_randomspawn"], "3");
        assert_eq!(parameters.0, [owned("mp_buytime", "15", "3600"), owned("mp_randomspawn", "2", "3")]);
    }

    #[test]
    fn purchase_rule_writes_and_restores_replicate_to_clients() {
        for name in ["sv_buy_status_override", "mp_buy_anywhere", "mp_buytime", "mp_maxmoney"] {
            assert!(replicates_clients(name), "{name} must replicate both writes and restoration");
        }
    }

    #[test]
    fn no_spread_is_replicated_without_missing_recoil_cvars() {
        let mut mode = mode();
        mode.no_spread = Some(true);
        let settings = settings(&mode);
        assert!(has_setting(&settings, "weapon_accuracy_nospread", "1"));
        assert!(!settings.iter().any(|(name, _)| *name == "weapon_accuracy_shotgun_spread_patterns"));
        assert!(
            !settings
                .iter()
                .any(|(name, _)| matches!(*name, "weapon_recoil_scale" | "weapon_recoil_view_punch_extra"))
        );
        assert!(replicates_clients("weapon_accuracy_nospread"));
        assert!(!replicates_clients("weapon_accuracy_shotgun_spread_patterns"));
    }

    #[test]
    fn bunnyhop_and_no_spread_distinguish_inherit_from_explicit_disable() {
        let mut mode = mode();
        mode.bunnyhop = None;
        mode.no_spread = None;
        let inherited = settings(&mode);
        for (name, _) in BUNNYHOP {
            assert_eq!(setting(&inherited, name), None);
        }
        assert_eq!(setting(&inherited, "weapon_accuracy_nospread"), None);

        mode.bunnyhop = Some(false);
        mode.no_spread = Some(false);
        let disabled = settings(&mode);
        assert_eq!(setting(&disabled, "sv_enablebunnyhopping"), Some("0"));
        assert_eq!(setting(&disabled, "sv_autobunnyhopping"), Some("0"));
        for (name, _) in &BUNNYHOP[2..] {
            assert_eq!(setting(&disabled, name), None);
        }
        assert_eq!(setting(&disabled, "weapon_accuracy_nospread"), Some("0"));

        mode.bunnyhop = Some(true);
        mode.no_spread = Some(true);
        let enabled = settings(&mode);
        for (name, value) in BUNNYHOP {
            assert!(has_setting(&enabled, name, &value.to_string()));
        }
        assert!(has_setting(&enabled, "weapon_accuracy_nospread", "1"));
    }

    #[test]
    fn recoil_view_is_a_message_effect_not_a_missing_cvar() {
        let mut mode = mode();
        mode.recoil_view = Some(100.0);
        assert!(!settings(&mode).iter().any(|(name, _)| name.contains("recoil")));
    }

    #[test]
    fn self_damage_and_team_rules_write_only_requested_values() {
        let config = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "miss-penalty",
            "enabled": true,
            "name": "Miss penalty",
            "description": "Synthetic self damage",
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        },
        {
            "id": "team-deathmatch",
            "enabled": true,
            "name": "Team deathmatch",
            "description": "Synthetic team rules",
            "rules": {
                "win_condition": "team_deathmatch",
                "c4_count": 0
            }
        }
    ]
}"#,
        )
        .unwrap();
        let miss_penalty = &config.modes[0];
        assert!(has_setting(&settings(miss_penalty), "mp_weapon_self_inflict_amount", "1"));
        let team = &config.modes[1];
        assert!(has_setting(&settings(team), "mp_ignore_round_win_conditions", "1"));
        if team.c4_count.is_some() {
            assert!(has_setting(&settings(team), "mp_give_player_c4", "0"));
        } else {
            assert_eq!(setting(&settings(team), "mp_give_player_c4"), None);
        }
        assert!(!settings(miss_penalty).iter().any(|(name, _)| *name == "mp_ignore_round_win_conditions"));
    }

    #[test]
    fn named_mode_rules_write_only_explicit_values_and_preserve_their_native_meaning() {
        let mut mode = mode();
        mode.inferno_damage = Some(8192.0);
        mode.buy_time = Some(3600.0);
        mode.buy_limit = Some(65535);
        mode.friendly_fire_scale = Some(0.65);
        mode.teammates_as_enemies = Some(true);
        mode.random_spawn = Some(TeamFilter::CounterTerrorists);
        mode.drop_weapons = Some(false);
        mode.drop_grenades = Some(true);
        mode.shoot_dropped_grenades = Some(true);
        mode.fall_damage_scale = Some(0.75);
        mode.bounce = Some(0.0);
        mode.c4_count = Some(0);
        mode.win_condition = WinCondition::TeamDeathmatch;

        let values = settings(&mode);
        for (name, expected) in [
            ("inferno_damage", "8192"),
            ("mp_buytime", "3600"),
            ("mp_maxmoney", "65535"),
            ("mp_friendlyfire", "1"),
            ("ff_damage_reduction_bullets", "0.65"),
            ("ff_damage_reduction_grenade", "0.65"),
            ("ff_damage_reduction_other", "0.65"),
            ("mp_teammates_are_enemies", "1"),
            ("mp_randomspawn", "3"),
            ("mp_death_drop_gun", "0"),
            ("mp_death_drop_grenade", "2"),
            ("mp_shoot_dropped_grenades", "1"),
            ("sv_falldamage_scale", "0.75"),
            ("sv_bounce", "0"),
            ("mp_give_player_c4", "0"),
            ("mp_ignore_round_win_conditions", "1"),
        ] {
            assert!(has_setting(&values, name, expected), "{name} should be {expected}");
        }

        mode.inferno_damage = Some(0.0);
        mode.friendly_fire_scale = Some(0.0);
        mode.random_spawn = Some(TeamFilter::None);
        mode.drop_grenades = Some(false);
        mode.shoot_dropped_grenades = Some(false);
        let disabled = settings(&mode);
        assert!(has_setting(&disabled, "inferno_damage", "0"));
        assert!(has_setting(&disabled, "mp_friendlyfire", "0"));
        assert!(has_setting(&disabled, "ff_damage_reduction_bullets", "0"));
        assert!(has_setting(&disabled, "mp_randomspawn", "0"));
        assert!(has_setting(&disabled, "mp_death_drop_grenade", "0"));
        assert!(has_setting(&disabled, "mp_shoot_dropped_grenades", "0"));
        assert!(replicates_clients("sv_bounce"));

        mode.inferno_damage = None;
        mode.buy_time = None;
        mode.buy_limit = None;
        mode.friendly_fire_scale = None;
        mode.teammates_as_enemies = None;
        mode.random_spawn = None;
        mode.drop_weapons = None;
        mode.drop_grenades = None;
        mode.shoot_dropped_grenades = None;
        mode.fall_damage_scale = None;
        mode.bounce = None;
        mode.c4_count = None;
        mode.win_condition = WinCondition::Native;
        let inherited = settings(&mode);
        for name in [
            "inferno_damage",
            "mp_buytime",
            "mp_maxmoney",
            "mp_friendlyfire",
            "mp_teammates_are_enemies",
            "mp_randomspawn",
            "mp_death_drop_gun",
            "mp_death_drop_grenade",
            "mp_shoot_dropped_grenades",
            "sv_falldamage_scale",
            "sv_bounce",
            "mp_give_player_c4",
            "mp_ignore_round_win_conditions",
        ] {
            assert_eq!(setting(&inherited, name), None, "{name} should remain inherited");
        }
    }

    #[test]
    fn round_parameters_restore_only_while_still_owned() {
        let mut mode = mode();
        mode.shoot_dropped_grenades = Some(true);
        let (name, value) = settings(&mode)
            .into_iter()
            .find(|(name, _)| *name == "mp_shoot_dropped_grenades")
            .expect("explicit mode should configure the native rule");
        assert_eq!(value, "1");

        for (name, previous, value, external) in [
            (name, "0", value.as_str(), "2"),
            ("inferno_damage", "40", "8192", "80"),
            ("sv_bounce", "0.5", "100", "3"),
            (GROUND_ACCELERATE, "5.5", "10", "7"),
        ] {
            for externally_changed in [false, true] {
                let mut parameters = Parameters::default();
                let current = std::cell::RefCell::new(previous.to_owned());
                parameters
                    .write_with(
                        name,
                        value,
                        ValueKind::Number,
                        |before| Ok(before.to_owned()),
                        || current.borrow().clone(),
                        |value| {
                            *current.borrow_mut() = value.to_owned();
                            current.borrow().clone()
                        },
                    )
                    .unwrap();
                assert_eq!(parameters.0, [owned(name, previous, value)]);

                if externally_changed {
                    *current.borrow_mut() = external.to_owned();
                }
                parameters
                    .restore_with(None, |p| {
                        let (parameter, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                        if !same_value(&current.borrow(), written) {
                            return true;
                        }
                        assert_eq!(parameter, name);
                        *current.borrow_mut() = previous.to_owned();
                        true
                    })
                    .unwrap();
                assert_eq!(*current.borrow(), if externally_changed { external } else { previous });
                assert!(parameters.is_restored());
            }
        }
    }

    #[test]
    fn write_refuses_to_overwrite_external_changes_and_releases_ownership() {
        let mut parameters = Parameters::default();
        let current = std::cell::RefCell::new("15".to_owned());
        parameters
            .write_with(
                "mp_buytime",
                "3600",
                ValueKind::Number,
                |before| Ok(before.to_owned()),
                || current.borrow().clone(),
                |value| {
                    *current.borrow_mut() = value.to_owned();
                    current.borrow().clone()
                },
            )
            .unwrap();
        assert_eq!(parameters.0, [owned("mp_buytime", "15", "3600")]);

        *current.borrow_mut() = "900".into();
        let mut writes = 0;
        assert_eq!(
            parameters.write_with(
                "mp_buytime",
                "0",
                ValueKind::Number,
                |before| Ok(before.to_owned()),
                || current.borrow().clone(),
                |value| {
                    writes += 1;
                    *current.borrow_mut() = value.to_owned();
                    current.borrow().clone()
                },
            ),
            Err(WriteFailure::Rejected("mp_buytime ownership lost before write".into()))
        );
        assert_eq!(*current.borrow(), "900");
        assert_eq!(writes, 0);
        assert!(parameters.is_restored());
    }

    #[test]
    fn omitted_values_restore_only_while_the_plugin_still_owns_the_written_value() {
        let mut parameters = Parameters(vec![
            owned("mp_buytime", "15", "3600"),
            owned("mp_randomspawn", "2", "3"),
            owned("mp_death_drop_gun", "2", "3"),
        ]);
        let mut current_buy = "3600".to_owned();
        let mut current_spawn = "1".to_owned();
        let mut current_drop = "3".to_owned();
        parameters
            .restore_omitted_with(&["mp_buytime"], |p| {
                let (name, previous, written) = (p.name, p.previous.as_str(), p.written.as_str());
                let current = match name {
                    "mp_buytime" => &mut current_buy,
                    "mp_randomspawn" => &mut current_spawn,
                    "mp_death_drop_gun" => &mut current_drop,
                    _ => unreachable!(),
                };
                if !same_value(current, written) {
                    return true;
                }
                *current = previous.to_owned();
                true
            })
            .unwrap();
        assert_eq!(current_buy, "3600");
        assert_eq!(current_spawn, "1");
        assert_eq!(current_drop, "2");
        assert_eq!(parameters.0, [owned("mp_buytime", "15", "3600")]);
    }

    #[test]
    fn conflicting_convar_values_are_rejected_before_parameter_application() {
        let conflict = [("mp_randomspawn", "1".to_owned()), ("mp_randomspawn", "2".to_owned())];
        assert!(validate_settings(&conflict).is_err());
        let identical = [("mp_randomspawn", "1".to_owned()), ("mp_randomspawn", "1.0".to_owned())];
        assert!(validate_settings(&identical).is_ok());
    }
}
