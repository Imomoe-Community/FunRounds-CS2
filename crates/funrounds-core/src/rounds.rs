// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Ammo, Config, GrenadeKind, Headshots, Mode, RespawnTiming, RoundRespawn, TeamFilter, WinCondition};
use rand::{Rng, seq::SliceRandom};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub equipment: bool,
    pub health: bool,
    pub armor: bool,
    pub gravity: bool,
    pub speed: bool,
    pub helmet: bool,
    pub clear_weapons: bool,
    pub give_weapons: bool,
    pub give_knife: bool,
    pub ammo: bool,
    pub taser_charge: bool,
    pub chrono: bool,
    pub weapon_mode_switch: bool,
    pub temporal_stasis: bool,
    pub temporal_rewind: bool,
    pub recipe_on_hurt: bool,
    pub recipe_on_lethal: bool,
    pub recipe_on_fire: bool,
    pub recipe_bullet_impact: bool,
    pub direct_firearm_contact: bool,
    pub knife_strike: bool,
    pub knife_bullet_parry: bool,
    pub knife_parry_deflect: bool,
    pub knife_parry_disarm: bool,
    pub temporary_team_conversion: bool,
    pub recipe_inspect: bool,
    pub recipe_inspect_target: bool,
    pub spatial_transfer: bool,
    pub view_turn: bool,
    pub model_scale: bool,
    pub target_movement_hold: bool,
    pub target_attack_hold: bool,
    pub leave_chicken: bool,
    pub weapon_charge: bool,
    pub bunnyhop: bool,
    pub player_bunnyhop: bool,
    pub autostrafe: bool,
    pub boss_evolution: bool,
    pub boss_battle: bool,
    pub friction: bool,
    pub time_scale: bool,
    pub ground_acceleration: bool,
    pub ground_reverse: bool,
    pub player_ground_as_world: bool,
    pub no_spread: bool,
    pub recoil_view: bool,
    pub recoil_impulse: bool,
    pub fire_rate: bool,
    pub color: bool,
    pub single_shot: bool,
    pub fast_switch: bool,
    pub weapon_damage: bool,
    pub grenade_replenishment: bool,
    pub suicide: bool,
    pub death_explosion: bool,
    pub random_damage: bool,
    pub kill_loadout: bool,
    pub lifesteal: bool,
    pub headshots: bool,
    pub self_damage: bool,
    pub native_self_damage: bool,
    pub reflect_damage: bool,
    pub reflection_lifesteal_frame: bool,
    pub energy_shield: bool,
    pub combat_protection: bool,
    pub translucent: bool,
    pub ghost_visibility: bool,
    pub ghost_breath: bool,
    pub afterburn: bool,
    pub third_person: bool,
    pub delayed_damage: bool,
    pub win_condition: bool,
    pub football: bool,
    pub bomb_tracking: bool,
    pub c4_defuse_access: bool,
    pub block_c4_plant: bool,
    pub bomb_timing: bool,
    pub chicken_bomb: bool,
    pub carry_bomb: bool,
    pub bomb_bounce: bool,
    pub dodgeball: bool,
    pub throwing_knives: bool,
    pub knife_fan: bool,
    pub view_punch_decay: bool,
    pub no_scope: bool,
    pub fov: bool,
    pub hide_crosshair: bool,
    pub health_damage: bool,
    pub health_speed: bool,
    pub health_decay: bool,
    pub regeneration: bool,
    pub chicken_aura: bool,
    pub medical_smoke: bool,
    pub trampoline: bool,
    pub explosive_bullets: bool,
    pub friendly_fire_heal: bool,
    pub inferno_damage: bool,
    pub teamkill_punishment: bool,
    pub hide_all_hud: bool,
    pub hegrenade_impulse: bool,
    pub damage_multiplier: bool,
    pub proximity_he: bool,
    pub proximity_flash: bool,
    pub proximity_smoke: bool,
    pub proximity_molotov: bool,
    pub proximity_incendiary: bool,
    pub proximity_decoy: bool,
    pub wall_hang: bool,
    pub grapple: bool,
    pub grenade_guidance: bool,
    pub random_grenade_fuse: bool,
    pub he_dud_conversion: bool,
    pub guidance_terminal_observers: crate::GrenadeSet,
    pub extended_random_fuse: crate::GrenadeSet,
    pub typed_grenade_duds: bool,
    pub ground_knives: bool,
    pub grenade_rain: crate::GrenadeSet,
    pub wood_build: bool,
    pub grenade_rain_self_damage: crate::GrenadeSet,
    pub reload_sync: bool,
    pub allow_full_magazine_reload: bool,
    pub dont_stop: bool,
    pub hot_floor: bool,
    pub weapon_on_fire: bool,
    pub long_flash: bool,
    pub big_head: bool,
    pub self_push: bool,
    pub periodic_speed: bool,
    pub periodic_gravity: bool,
    pub c4_assignment: bool,
    pub c4_purchase: bool,
    pub round_respawn: bool,
    pub round_respawn_all: bool,
    pub hide_radar: bool,
    pub hide_player_identification: bool,
    pub respawn: bool,
    pub respawn_wave: bool,
    pub buy_time: bool,
    pub buy_limit: bool,
    pub money: bool,
    pub buy_access: bool,
    pub buy_anywhere: bool,
    pub team_flash: bool,
    pub friendly_fire_scale: bool,
    pub teammates_as_enemies: bool,
    pub random_spawn_convar: bool,
    pub random_spawn: bool,
    pub drop_weapons: bool,
    pub drop_grenades: bool,
    pub shoot_dropped_grenades: bool,
    pub fall_damage_scale: bool,
    pub bounce: bool,
    pub healthshot: bool,
    pub chicken_pose: bool,
    pub potato_mine: bool,
    pub grenade_launcher: bool,
    pub grenade_launcher_he: bool,
    pub grenade_launcher_smoke: bool,
    pub grenade_launcher_fire: bool,
    pub grenade_launcher_flight: bool,
    pub native_weapon_shot: bool,
    pub ordinary_chickens: bool,
}

impl Capabilities {
    pub fn supports_mode(self, mode: &Mode) -> bool {
        self.missing_for(mode).is_empty()
    }

    pub fn missing_for(self, mode: &Mode) -> Vec<&'static str> {
        self.missing_for_stage(mode, true)
    }

    pub fn supports_mode_with_chicken_config(self, mode: &Mode, chicken_configured: bool) -> bool {
        self.missing_for_with_chicken_config(mode, chicken_configured).is_empty()
    }

    pub fn missing_for_with_chicken_config(self, mode: &Mode, chicken_configured: bool) -> Vec<&'static str> {
        let mut missing = self.missing_for(mode);
        if chicken_configured && mode.ordinary_chickens && !self.ordinary_chickens {
            missing.push("ordinary_chickens");
        }
        missing
    }

    pub fn supports_warmup(self, mode: &Mode) -> bool {
        self.missing_for_stage(mode, false).is_empty()
    }

    pub fn supports_warmup_with_chicken_config(self, mode: &Mode, chicken_configured: bool) -> bool {
        self.supports_warmup(mode) && (!chicken_configured || !mode.ordinary_chickens || self.ordinary_chickens)
    }

    fn missing_for_stage(self, mode: &Mode, require_bomb_tracking: bool) -> Vec<&'static str> {
        let ghost_targets = |ghost: crate::GhostSettings| ghost.team != TeamFilter::None;
        let uses_ghost = mode.ghost.is_some_and(ghost_targets) || mode.grants(|group| group.ghost.is_some_and(ghost_targets));
        let ghost_breath = |ghost: crate::GhostSettings| ghost_targets(ghost) && ghost.breath_interval > 0.0;
        let mut missing: Vec<_> = [
            (mode.clear_weapons != TeamFilter::None, self.clear_weapons, "clear_weapons"),
            (
                mode.give_weapons != TeamFilter::None && !mode.weapons.is_empty(),
                self.give_weapons,
                "give_weapons",
            ),
            (mode.give_knife.recipients() != TeamFilter::None, self.give_knife, "give_knife"),
            (
                mode.give_weapons != TeamFilter::None && !mode.weapons.is_empty(),
                self.equipment,
                "equipment",
            ),
            (true, self.health, "health"),
            (true, self.armor, "armor"),
            (true, self.helmet, "helmet"),
            (true, self.gravity, "gravity"),
            (true, self.speed, "speed"),
            (matches!(mode.ammo, Ammo::Reserve | Ammo::Clip), self.ammo, "ammo"),
            (mode.ammo == Ammo::SingleShot, self.single_shot, "single_shot"),
            (mode.taser_charge.is_some(), self.taser_charge, "taser_charge"),
            (mode.chrono, self.chrono, "chrono"),
            (mode.weapon_mode_switch, self.weapon_mode_switch, "weapon_mode_switch"),
            (mode.temporal_stasis.is_some(), self.temporal_stasis, "temporal_stasis"),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::Rewind(_))),
                self.temporal_rewind,
                "temporal_rewind",
            ),
            (
                mode.recipe_abilities()
                    .any(|step| matches!(step, crate::AbilityStep::Hold(crate::Hold { movement: true, .. }))),
                self.target_movement_hold,
                "target_control.hold.movement",
            ),
            (
                mode.uses_target_attack_hold() || mode.uses_target_chicken(),
                self.target_attack_hold,
                "target_control.fire_gate",
            ),
            (mode.uses_knife_strike(), self.knife_strike, "knife_strike"),
            (mode.knife_bullet_parry.is_some(), self.knife_bullet_parry, "knife_bullet_parry"),
            (
                mode.knife_bullet_parry.is_some_and(|parry| parry.deflect.is_some()),
                self.knife_parry_deflect,
                "knife_bullet_parry.deflect",
            ),
            (
                mode.knife_bullet_parry
                    .is_some_and(|parry| matches!(parry.fumble, Some(crate::ParryFumble::Disarm { .. }))),
                self.knife_parry_disarm,
                "knife_bullet_parry.fumble.disarm",
            ),
            (mode.uses_team_conversion(), self.temporary_team_conversion, "temporary_team_conversion"),
            (
                mode.recipe_abilities()
                    .any(|step| matches!(step, crate::AbilityStep::Rewind(config) if config.leave_chicken)),
                self.leave_chicken,
                "leave_chicken",
            ),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::WorldChicken(_))),
                self.leave_chicken,
                "world_chicken",
            ),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::BodyScale(_))),
                self.model_scale,
                "model_scale",
            ),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::Invisibility(_))),
                self.translucent,
                "visual_invisibility",
            ),
            (mode.triggers.on_hurt.is_some(), self.recipe_on_hurt, "triggers.on_hurt"),
            (mode.triggers.on_lethal.is_some(), self.recipe_on_lethal, "triggers.on_lethal"),
            (mode.triggers.on_hit.is_some(), self.recipe_on_hurt, "triggers.on_hit"),
            (mode.triggers.on_fire.is_some(), self.recipe_on_fire, "triggers.on_fire"),
            (
                mode.recipe_abilities()
                    .any(|step| matches!(step, crate::AbilityStep::Transfer(crate::Relocation::BulletImpact(_)))),
                self.recipe_bullet_impact,
                "spatial_transfer.bullet_impact",
            ),
            (
                mode.triggers
                    .on_hurt
                    .iter()
                    .map(|trigger| trigger.source)
                    .chain(mode.triggers.on_hit.iter().map(|trigger| trigger.source))
                    .any(|source| source == crate::HurtSource::DirectFirearm),
                self.direct_firearm_contact,
                "direct_firearm_contact",
            ),
            (mode.triggers.inspect.is_some(), self.recipe_inspect, "triggers.inspect"),
            (
                mode.recipe_inspect_needs_enemy(),
                self.recipe_inspect_target,
                "triggers.inspect.enemy_target",
            ),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::Transfer(_))),
                self.spatial_transfer,
                "spatial_transfer",
            ),
            (
                mode.recipe_abilities().any(|step| matches!(step, crate::AbilityStep::ViewTurn(..))),
                self.view_turn,
                "view_turn",
            ),
            (mode.weapon_charge.is_some(), self.weapon_charge, "weapon_charge"),
            (mode.bunnyhop.is_some(), self.bunnyhop, "bunnyhop"),
            (
                mode.bunnyhop != Some(true) && mode.grants(|group| group.bunnyhop),
                self.player_bunnyhop,
                "player_bunnyhop",
            ),
            (mode.autostrafe || mode.grants(|group| group.autostrafe), self.autostrafe, "autostrafe"),
            (mode.boss_evolution.is_some(), self.boss_evolution, "boss_evolution"),
            (mode.boss_battle.is_some(), self.boss_battle, "boss_battle"),
            (mode.friction.is_some(), self.friction, "friction"),
            (mode.time_scale.is_some(), self.time_scale, "time_scale"),
            (mode.ground_acceleration.is_some(), self.ground_acceleration, "ground_acceleration"),
            (mode.ground_reverse.is_some(), self.ground_reverse, "ground_reverse"),
            (mode.player_ground_as_world, self.player_ground_as_world, "player_ground_as_world"),
            (mode.no_spread.is_some(), self.no_spread, "no_spread"),
            (mode.recoil_view.is_some(), self.recoil_view, "recoil_view"),
            (mode.recoil_impulse_factor().is_some(), self.recoil_impulse, "recoil_impulse"),
            (mode.fire_rate.is_some(), self.fire_rate, "fire_rate"),
            (mode.color.is_some(), self.color, "color"),
            (mode.fast_switch, self.fast_switch, "fast_switch"),
            (!mode.damage.weapons.is_empty(), self.weapon_damage, "weapon_damage"),
            (!mode.replenish.is_empty(), self.grenade_replenishment, "grenade_replenishment"),
            (mode.suicide, self.suicide, "suicide"),
            (mode.death_explosion.enabled(), self.death_explosion, "death_explosion"),
            (
                mode.damage.random.is_some() || mode.boss_evolution.as_ref().is_some_and(|evolution| evolution.random_damage.is_some()),
                self.random_damage,
                "random_damage",
            ),
            (mode.kill_loadout.is_some(), self.kill_loadout, "kill_loadout"),
            (mode.lifesteal, self.lifesteal, "lifesteal"),
            (mode.headshots != Headshots::Normal, self.headshots, "headshots"),
            (mode.helmet_headshot_block_percent > 0, self.headshots, "helmet_headshot_block"),
            (mode.self_damage.is_some(), self.self_damage, "self_damage"),
            (mode.native_self_damage_enabled(), self.native_self_damage, "native_self_damage"),
            (mode.reflect_damage.is_some(), self.reflect_damage, "reflect_damage"),
            (
                mode.reflect_damage.is_some() && mode.lifesteal,
                self.reflection_lifesteal_frame,
                "reflection_lifesteal_frame",
            ),
            (mode.energy_shield, self.energy_shield, "energy_shield"),
            (mode.spawn_protection || mode.kill_protection, self.combat_protection, "combat_protection"),
            (mode.translucent || uses_ghost, self.translucent, "translucent"),
            (uses_ghost, self.ghost_visibility, "ghost_visibility"),
            (mode.afterburn.is_some(), self.afterburn, "afterburn"),
            (mode.third_person.is_some(), self.third_person, "third_person"),
            (mode.chicken_pose || mode.uses_target_chicken(), self.chicken_pose, "chicken_pose"),
            (mode.potato_mine.is_some(), self.potato_mine, "potato_mine"),
            (mode.grenade_launcher.is_some(), self.grenade_launcher, "grenade_launcher"),
            (mode.uses_launcher_ice(), self.grenade_launcher_flight, "grenade_launcher visible flight"),
            (
                mode.grenade_launcher.as_ref().is_some_and(|launcher| {
                    launcher
                        .payloads
                        .iter()
                        .any(|payload| matches!(payload, crate::LauncherPayload::NativeShot { .. }))
                }),
                self.native_weapon_shot,
                "native weapon shot",
            ),
            (
                mode.grenade_launcher
                    .as_ref()
                    .is_some_and(|l| l.payloads.iter().any(|p| p.native_grenade() == Some(crate::GrenadeKind::He))),
                self.grenade_launcher_he,
                "grenade_launcher HE",
            ),
            (
                mode.grenade_launcher
                    .as_ref()
                    .is_some_and(|l| l.payloads.iter().any(|p| p.native_grenade() == Some(crate::GrenadeKind::Smoke))),
                self.grenade_launcher_smoke,
                "grenade_launcher smoke",
            ),
            (
                mode.grenade_launcher
                    .as_ref()
                    .is_some_and(|l| l.payloads.iter().any(|p| p.native_grenade() == Some(crate::GrenadeKind::Molotov))),
                self.grenade_launcher_fire,
                "grenade_launcher fire",
            ),
            (
                mode.uses_launcher_ice(),
                self.target_movement_hold && self.target_attack_hold,
                "grenade_launcher ice freeze",
            ),
            (
                mode.ghost.is_some_and(ghost_breath) || mode.grants(|group| group.ghost.is_some_and(ghost_breath)),
                self.ghost_breath,
                "ghost_breath",
            ),
            (mode.delayed_damage, self.delayed_damage, "delayed_damage"),
            (mode.win_condition == WinCondition::TeamDeathmatch, self.win_condition, "win_condition"),
            (mode.football.is_some(), self.football, "football"),
            (require_bomb_tracking, self.bomb_tracking, "bomb_tracking"),
            (mode.block_c4_plant, self.block_c4_plant, "block_c4_plant"),
            (mode.bomb.is_some(), self.bomb_timing, "bomb_timing"),
            (
                mode.bomb.as_ref().is_some_and(|bomb| bomb.kind == crate::BombKind::Chicken),
                self.chicken_bomb,
                "chicken_bomb",
            ),
            (
                mode.bomb.as_ref().is_some_and(|bomb| bomb.kind == crate::BombKind::Carry),
                self.carry_bomb,
                "carry_bomb",
            ),
            (mode.bomb.as_ref().is_some_and(|bomb| bomb.bounce), self.bomb_bounce, "bomb_bounce"),
            (mode.dodgeball, self.dodgeball, "dodgeball"),
            (
                mode.throwing_knives || mode.grants(|group| group.throwing_knives),
                self.throwing_knives,
                "throwing_knives",
            ),
            (mode.knife_fan.is_some(), self.knife_fan, "knife_fan"),
            (mode.view_punch_decay.is_some(), self.view_punch_decay, "view_punch_decay"),
            (mode.no_scope, self.no_scope, "no_scope"),
            (mode.fov.is_some(), self.fov, "fov"),
            (mode.hide_crosshair, self.hide_crosshair, "hide_crosshair"),
            (mode.health_damage, self.health_damage, "health_damage"),
            (mode.health_speed, self.health_speed, "health_speed"),
            (mode.health_decay, self.health_decay, "health_decay"),
            (mode.regeneration.is_some(), self.regeneration, "regeneration"),
            (mode.chicken_aura.is_some(), self.chicken_aura, "chicken_aura"),
            (mode.uses_medical_smoke(), self.medical_smoke, "medical_smoke"),
            (
                mode.explosive_bullets.is_some() || mode.grants(|group| group.explosive_bullets.is_some()),
                self.explosive_bullets,
                "explosive_bullets",
            ),
            (mode.friendly_fire_heal.is_some(), self.friendly_fire_heal, "friendly_fire_heal"),
            (mode.inferno_damage.is_some(), self.inferno_damage, "inferno_damage"),
            (mode.teamkill_limit.is_some(), self.teamkill_punishment, "teamkill_punishment"),
            (mode.hide_all_hud, self.hide_all_hud, "hide_all_hud"),
            (mode.hegrenade_impulse.is_some(), self.hegrenade_impulse, "hegrenade_impulse"),
            (mode.wall_hang, self.wall_hang, "wall_hang"),
            (
                mode.grapple.is_some() || mode.grants(|group| group.grapple.is_some()),
                self.grapple,
                "grapple",
            ),
            (mode.grenade_guidance.is_some(), self.grenade_guidance, "grenade_guidance"),
            (
                mode.grenade_guidance.is_some_and(|settings| {
                    settings
                        .grenades
                        .iter()
                        .any(|kind| !matches!(kind, GrenadeKind::He | GrenadeKind::Flash) && !self.guidance_terminal_observers.contains(kind))
                }),
                false,
                "grenade_guidance_terminal_observer",
            ),
            (
                mode.random_grenade_fuse.as_ref().is_some_and(|settings| {
                    settings
                        .grenades
                        .iter()
                        .any(|kind| kind != GrenadeKind::He && !self.extended_random_fuse.contains(kind))
                }),
                false,
                "extended_random_fuse",
            ),
            (
                mode.random_grenade_fuse
                    .as_ref()
                    .is_some_and(|settings| !settings.long_seconds.is_empty() && !crate::GrenadeSet::HE.covers(settings.grenades)),
                self.typed_grenade_duds,
                "typed_grenade_duds",
            ),
            (mode.random_grenade_fuse.is_some(), self.random_grenade_fuse, "random_grenade_fuse"),
            (
                mode.random_grenade_fuse
                    .as_ref()
                    .is_some_and(|settings| !settings.long_seconds.is_empty()),
                self.he_dud_conversion,
                "he_dud_conversion",
            ),
            (mode.give_knife.has_extras(), self.ground_knives, "ground_knives"),
            (
                mode.grenade_rain.is_some_and(|rain| !self.grenade_rain.covers(rain.grenades)),
                false,
                "grenade_rain",
            ),
            (mode.wood_build.is_some(), self.wood_build, "wood_build (SDK and local assets)"),
            (
                mode.grenade_rain
                    .is_some_and(|rain| rain.forces_own_inferno_damage() && !self.grenade_rain_self_damage.covers(rain.fire_grenades())),
                false,
                "grenade_rain_self_damage",
            ),
            (mode.reload_sync, self.reload_sync, "reload_sync"),
            (
                mode.allow_full_magazine_reload,
                self.allow_full_magazine_reload,
                "allow_full_magazine_reload",
            ),
            (
                mode.damage.multiplier != 1.0 || mode.grants(|group| group.damage_multiplier.is_some()),
                self.damage_multiplier,
                "damage_multiplier",
            ),
            (mode.dont_stop.is_some(), self.dont_stop, "dont_stop"),
            (mode.hot_floor.is_some(), self.hot_floor, "hot_floor"),
            (mode.weapon_on_fire.is_some(), self.weapon_on_fire, "weapon_on_fire"),
            (mode.long_flash.is_some(), self.long_flash, "long_flash"),
            (mode.big_head.is_some(), self.big_head, "big_head"),
            (mode.self_push.enabled(), self.self_push, "self_push"),
            (mode.periodic_speed.is_some(), self.periodic_speed, "periodic_speed"),
            (mode.periodic_gravity.is_some(), self.periodic_gravity, "periodic_gravity"),
            (mode.c4_count.is_some(), self.c4_assignment, "c4_assignment"),
            (mode.c4_buy, self.c4_purchase, "c4_purchase"),
            (mode.round_respawn == RoundRespawn::Dead, self.round_respawn, "round_respawn"),
            (mode.round_respawn == RoundRespawn::All, self.round_respawn_all, "round_respawn_all"),
            (mode.hide_radar, self.hide_radar, "hide_radar"),
            (
                mode.hide_player_identification.is_some(),
                self.hide_player_identification,
                "hide_player_identification",
            ),
            (mode.respawn.is_some(), self.respawn, "respawn"),
            (
                mode.respawn.is_some_and(|settings| matches!(settings.timing, RespawnTiming::Wave(_))),
                self.respawn_wave,
                "respawn_wave",
            ),
            (mode.buy_time.is_some(), self.buy_time, "buy_time"),
            (mode.buy_limit.is_some(), self.buy_limit, "buy_limit"),
            (mode.round_money_floor.is_some() || mode.money_income.is_some(), self.money, "money"),
            (mode.buy_access.is_some(), self.buy_access, "buy_access"),
            (mode.buy_anywhere.is_some(), self.buy_anywhere, "buy_anywhere"),
            (mode.no_team_flash, self.team_flash, "team_flash"),
            (mode.friendly_fire_scale.is_some(), self.friendly_fire_scale, "friendly_fire_scale"),
            (mode.teammates_as_enemies.is_some(), self.teammates_as_enemies, "teammates_as_enemies"),
            (mode.random_spawn.is_some(), self.random_spawn_convar, "random_spawn_convar"),
            (
                mode.random_spawn.is_some_and(|team| team != TeamFilter::None),
                self.random_spawn,
                "random_spawn",
            ),
            (mode.drop_weapons.is_some(), self.drop_weapons, "drop_weapons"),
            (mode.drop_grenades.is_some(), self.drop_grenades, "drop_grenades"),
            (
                mode.shoot_dropped_grenades.is_some(),
                self.shoot_dropped_grenades,
                "shoot_dropped_grenades",
            ),
            (mode.fall_damage_scale.is_some(), self.fall_damage_scale, "fall_damage_scale"),
            (mode.bounce.is_some(), self.bounce, "bounce"),
        ]
        .into_iter()
        .filter(|(required, available, _)| *required && !*available)
        .map(|(_, _, name)| name)
        .collect();
        if let Some(settings) = &mode.proximity_fuse {
            for grenade in &settings.grenades {
                let (supported, capability) = match grenade {
                    GrenadeKind::He => (self.proximity_he, "proximity_he"),
                    GrenadeKind::Flash => (self.proximity_flash, "proximity_flash"),
                    GrenadeKind::Smoke => (self.proximity_smoke, "proximity_smoke"),
                    GrenadeKind::Molotov => (self.proximity_molotov, "proximity_molotov"),
                    GrenadeKind::Incendiary => (self.proximity_incendiary, "proximity_incendiary"),
                    GrenadeKind::Decoy => (self.proximity_decoy, "proximity_decoy"),
                };
                if !supported && !missing.contains(&capability) {
                    missing.push(capability);
                }
            }
        }
        missing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundGeneration(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundKey {
    map: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Preparing,
    Running,
    Warmup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextMode {
    Random,
    Id(String),
}

pub enum ModeEligibility {
    Eligible,
    Disabled,
    Missing(Vec<&'static str>),
}

pub struct RoundController {
    config: Option<Config>,
    pending_config: Option<Config>,
    capabilities: Capabilities,
    enabled: bool,
    // Shuffled, unplayed modes for this cycle, including temporarily unavailable modes.
    remaining: Vec<usize>,
    last_mode: Option<String>,
    forced_next: Option<String>,
    current: Option<usize>,
    last_start: Option<RoundKey>,
    map: u64,
    map_name: String,
    football_sites: [bool; 3],
    generation: RoundGeneration,
    phase: Phase,
}

impl RoundController {
    pub fn new(config: Option<Config>, capabilities: Capabilities) -> Result<Self, String> {
        if let Some(config) = &config {
            config.validate()?;
        }
        Ok(Self {
            config,
            pending_config: None,
            capabilities,
            enabled: true,
            remaining: Vec::new(),
            last_mode: None,
            forced_next: None,
            current: None,
            last_start: None,
            map: 0,
            map_name: String::new(),
            football_sites: [false; 3],
            generation: RoundGeneration(0),
            phase: Phase::Idle,
        })
    }

    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    pub fn hostage_rescue_compat_enabled(&self) -> bool {
        self.config.as_ref().is_some_and(|config| config.hostage_rescue_compat)
    }

    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    pub fn pending_config(&self) -> Option<&Config> {
        self.pending_config.as_ref()
    }

    pub fn next_config(&self) -> Option<&Config> {
        self.pending_config().or(self.config())
    }

    pub fn current_mode(&self) -> Option<&Mode> {
        if self.phase == Phase::Warmup {
            return self
                .config
                .as_ref()?
                .warmup
                .as_ref()
                .filter(|warmup| warmup.enabled)
                .map(|warmup| &warmup.mode);
        }
        self.current.and_then(|index| self.config.as_ref()?.modes.get(index))
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn generation(&self) -> RoundGeneration {
        self.generation
    }

    pub fn round_key(&self, sequence: u64) -> RoundKey {
        RoundKey { map: self.map, sequence }
    }

    pub fn map_name(&self) -> &str {
        &self.map_name
    }

    pub fn set_map_name(&mut self, map: &str) {
        if self.map_name != map {
            map.clone_into(&mut self.map_name);
            self.football_sites = [false; 3];
        }
    }

    pub fn set_football_sites(&mut self, sites: [bool; 3]) {
        self.football_sites = sites;
    }

    fn mode_available(&self, mode: &Mode, chicken_configured: bool) -> bool {
        matches!(self.mode_eligibility(mode, chicken_configured), ModeEligibility::Eligible)
    }

    pub fn mode_eligibility(&self, mode: &Mode, chicken_configured: bool) -> ModeEligibility {
        if !mode.enabled {
            return ModeEligibility::Disabled;
        }
        let missing = self.missing_for_mode(mode, chicken_configured);
        if missing.is_empty() {
            ModeEligibility::Eligible
        } else {
            ModeEligibility::Missing(missing)
        }
    }

    pub fn missing_for_mode(&self, mode: &Mode, chicken_configured: bool) -> Vec<&'static str> {
        let mut missing = self.capabilities.missing_for_with_chicken_config(mode, chicken_configured);
        if mode.football.as_ref().is_some_and(|settings| {
            settings.field_for_map(&self.map_name).is_none() && settings.auto.is_none_or(|site| !self.football_sites[site.index()])
        }) {
            missing.push("football_layout");
        }
        missing
    }

    pub fn warmup_available(&self) -> bool {
        self.enabled
            && self.config.as_ref().is_some_and(|config| {
                config.warmup.as_ref().is_some_and(|warmup| {
                    warmup.enabled
                        && self
                            .capabilities
                            .supports_warmup_with_chicken_config(&warmup.mode, config.chicken.is_some())
                })
            })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn forced_next(&self) -> Option<&str> {
        self.forced_next.as_deref()
    }

    pub fn queue_reload(&mut self, source: &str) -> Result<(), String> {
        let config = Config::parse(source)?;
        self.queue_config(config);
        Ok(())
    }

    pub fn queue_config(&mut self, config: Config) {
        self.pending_config = Some(config);
    }

    pub fn force_next(&mut self, next: NextMode) -> Result<(), String> {
        match next {
            NextMode::Random => self.forced_next = None,
            NextMode::Id(id) => {
                let config = self.next_config().ok_or_else(|| format!("unknown mode: {id}"))?;
                let mode = config
                    .modes
                    .iter()
                    .find(|mode| mode.id == id)
                    .ok_or_else(|| format!("unknown mode: {id}"))?;
                match self.mode_eligibility(mode, config.chicken.is_some()) {
                    ModeEligibility::Eligible => self.forced_next = Some(id),
                    ModeEligibility::Disabled => return Err(format!("mode is disabled: {id}")),
                    ModeEligibility::Missing(missing) => {
                        return Err(format!("mode is unavailable: {id}; missing={}", missing.join(",")));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.clear_round();
        true
    }

    pub fn start_warmup(&mut self) -> bool {
        self.clear_round();
        if !self.warmup_available() {
            return false;
        }
        self.phase = Phase::Warmup;
        true
    }

    pub fn stop_warmup(&mut self) -> bool {
        if self.phase != Phase::Warmup {
            return false;
        }
        self.clear_round();
        true
    }

    pub fn clear_active_round(&mut self) {
        self.clear_round();
    }

    /// Updates selection eligibility. The adapter owns stopping and cleaning up a live round.
    pub fn set_capabilities(&mut self, capabilities: Capabilities) -> bool {
        if self.capabilities == capabilities {
            return false;
        }
        self.capabilities = capabilities;
        true
    }

    pub fn active_mode_supported(&self) -> bool {
        self.current_mode().is_none_or(|mode| {
            if self.phase == Phase::Warmup {
                self.warmup_available()
            } else {
                self.missing_for_mode(mode, self.config.as_ref().is_some_and(|config| config.chicken.is_some()))
                    .is_empty()
            }
        })
    }

    pub fn is_new_round(&self, key: RoundKey) -> bool {
        key.map == self.map && self.last_start.is_none_or(|previous| key.sequence > previous.sequence)
    }

    // The adapter supplies a monotonically increasing engine round identity within each map.
    pub fn start_round(&mut self, key: RoundKey, warmup: bool, rng: &mut impl Rng) -> bool {
        if key.map != self.map || self.last_start.is_some_and(|previous| key.sequence < previous.sequence) {
            return false;
        }
        if self.last_start == Some(key) {
            if warmup && self.phase != Phase::Idle {
                self.clear_round();
                return true;
            }
            return false;
        }
        self.clear_round();
        self.last_start = Some(key);
        if let Some(config) = self.pending_config.take() {
            self.config = Some(config);
            self.remaining.clear();
        }
        if warmup || !self.enabled {
            return true;
        }
        let Some(config) = &self.config else {
            return true;
        };
        let chicken_configured = config.chicken.is_some();
        let forced = self.forced_next.take().and_then(|id| {
            config
                .modes
                .iter()
                .position(|mode| mode.id == id && self.mode_available(mode, chicken_configured))
        });
        let is_available = |rounds: &Self, index| rounds.mode_available(&config.modes[index], chicken_configured);
        let mut next = self.remaining.iter().rposition(|&index| is_available(self, index));
        if next.is_none() {
            if !config.modes.iter().any(|mode| self.mode_available(mode, chicken_configured)) {
                return true;
            }
            self.remaining = config
                .modes
                .iter()
                .enumerate()
                .filter_map(|(index, mode)| mode.enabled.then_some(index))
                .collect();
            self.remaining.shuffle(rng);
            next = self.remaining.iter().rposition(|&index| is_available(self, index));
            if let Some(position) = next
                && self.last_mode.as_deref() == Some(&config.modes[self.remaining[position]].id)
                && let Some(alternative) = self.remaining[..position].iter().position(|&index| is_available(self, index))
            {
                self.remaining.swap(alternative, position);
            }
        }
        let selected = if let Some(index) = forced {
            if let Some(position) = self.remaining.iter().position(|&remaining| remaining == index) {
                self.remaining.remove(position);
            }
            Some(index)
        } else {
            next.map(|position| self.remaining.remove(position))
        };
        if let Some(index) = selected {
            self.last_mode = Some(config.modes[index].id.clone());
            self.current = Some(index);
            self.phase = Phase::Preparing;
        }
        true
    }

    pub fn freeze_end(&mut self, key: RoundKey) -> bool {
        if self.last_start != Some(key) || self.phase != Phase::Preparing {
            return false;
        }
        self.phase = Phase::Running;
        true
    }

    pub fn end_round(&mut self, key: RoundKey) -> bool {
        if self.last_start != Some(key) || self.phase == Phase::Idle {
            return false;
        }
        self.clear_round();
        true
    }

    pub fn reset(&mut self) {
        self.clear_round();
        self.last_start = None;
        self.set_map_name("");
        self.map = self.map.checked_add(1).expect("map generation exhausted");
    }

    fn clear_round(&mut self) {
        self.generation.0 = self.generation.0.checked_add(1).expect("round generation exhausted");
        self.current = None;
        self.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn only_ice_launcher_requires_the_target_freeze_probes() {
        let config = crate::Config::parse(
            r#"{"modes":[
            {"id":"ice","enabled":true,"name":"ice","description":"ice",
                "abilities":{"grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,"payloads":[{"kind":"ice","weight":1,"range":650,"duration_seconds":2}]}}},
            {"id":"he","enabled":true,"name":"he","description":"he",
                "abilities":{"grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,"payloads":[{"kind":"he","weight":1}]}}}
        ]}"#,
        )
        .unwrap();
        let ice = config.modes.iter().find(|mode| mode.id == "ice").unwrap();
        let he = config.modes.iter().find(|mode| mode.id == "he").unwrap();
        for (movement, attack, excluded) in [(false, false, true), (true, false, true), (false, true, true), (true, true, false)] {
            let available = super::Capabilities {
                grenade_launcher: true,
                grenade_launcher_flight: true,
                grenade_launcher_he: true,
                target_movement_hold: movement,
                target_attack_hold: attack,
                ..Default::default()
            };
            assert_eq!(available.missing_for(ice).contains(&"grenade_launcher ice freeze"), excluded);
            assert!(!available.missing_for(he).contains(&"grenade_launcher ice freeze"));
        }
    }

    use super::*;
    use crate::config::tests::setting;
    use rand::{SeedableRng, rngs::StdRng};
    use serde_json::json;
    use std::collections::HashSet;

    const CYCLE_CONFIG: &str = r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
        }
    ]
}"#;
    fn available() -> Capabilities {
        Capabilities {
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
            ..Capabilities::default()
        }
    }

    fn fully_available() -> Capabilities {
        Capabilities {
            ammo: true,
            taser_charge: true,
            bunnyhop: true,
            friction: true,
            time_scale: true,
            ground_acceleration: true,
            ground_reverse: true,
            no_spread: true,
            recoil_view: true,
            color: true,
            single_shot: true,
            fast_switch: true,
            weapon_damage: true,
            grenade_replenishment: true,
            kill_loadout: true,
            lifesteal: true,
            headshots: true,
            self_damage: true,
            native_self_damage: true,
            reflect_damage: true,
            reflection_lifesteal_frame: true,
            energy_shield: true,
            combat_protection: true,
            translucent: true,
            delayed_damage: true,
            win_condition: true,
            bomb_tracking: true,
            bomb_timing: true,
            chicken_bomb: true,
            carry_bomb: true,
            bomb_bounce: true,
            dodgeball: true,
            throwing_knives: true,
            view_punch_decay: true,
            no_scope: true,
            fov: true,
            hide_crosshair: true,
            health_damage: true,
            health_speed: true,
            health_decay: true,
            regeneration: true,
            chicken_aura: true,
            big_head: true,
            self_push: true,
            periodic_speed: true,
            periodic_gravity: true,
            c4_assignment: true,
            c4_purchase: true,
            round_respawn: true,
            round_respawn_all: true,
            respawn: true,
            respawn_wave: true,
            buy_time: true,
            buy_limit: true,
            friendly_fire_scale: true,
            teammates_as_enemies: true,
            random_spawn_convar: true,
            random_spawn: true,
            drop_weapons: true,
            drop_grenades: true,
            shoot_dropped_grenades: true,
            fall_damage_scale: true,
            bounce: true,
            suicide: true,
            random_damage: true,
            inferno_damage: true,
            teamkill_punishment: true,
            hide_all_hud: true,
            hegrenade_impulse: true,
            ..available()
        }
    }

    #[test]
    fn random_spawn_eligibility_distinguishes_host_control_from_point_selection() {
        for (rules, resolved) in [
            ("{}", Some(TeamFilter::All)),
            (r#"{"random_spawn":null}"#, None),
            (r#"{"random_spawn":"none"}"#, Some(TeamFilter::None)),
            (r#"{"random_spawn":"terrorists"}"#, Some(TeamFilter::Terrorists)),
            (r#"{"random_spawn":"counter_terrorists"}"#, Some(TeamFilter::CounterTerrorists)),
        ] {
            let config = Config::parse(&format!(
                r#"{{"defaults":{{"rules":{{"random_spawn":"all"}}}},
                     "modes":[{{"id":"spawn","enabled":true,"name":"Spawn","description":"Fixture","rules":{rules}}}],
                     "warmup":{{"rules":{rules}}}}}"#
            ))
            .unwrap();
            assert_eq!(config.modes[0].random_spawn, resolved);
            let warmup = &config.warmup.as_ref().unwrap().mode;
            for (convar, selector) in [(false, false), (true, false), (false, true), (true, true)] {
                let caps = Capabilities {
                    random_spawn_convar: convar,
                    random_spawn: selector,
                    ..fully_available()
                };
                let missing = |filter: Option<TeamFilter>| {
                    let mut missing = Vec::new();
                    if filter.is_some() && !convar {
                        missing.push("random_spawn_convar");
                    }
                    if matches!(filter, Some(TeamFilter::All | TeamFilter::Terrorists | TeamFilter::CounterTerrorists)) && !selector {
                        missing.push("random_spawn");
                    }
                    missing
                };
                let mut controller = RoundController::new(Some(config.clone()), caps).unwrap();
                let expected = missing(resolved);
                assert_eq!(controller.missing_for_mode(&config.modes[0], false), expected);
                assert_eq!(controller.warmup_available(), missing(warmup.random_spawn).is_empty());
                let mut rng = StdRng::seed_from_u64(1);
                assert!(controller.start_round(controller.round_key(1), false, &mut rng));
                assert_eq!(controller.current_mode().is_some(), expected.is_empty());
                assert_eq!(controller.force_next(NextMode::Id("spawn".into())).is_ok(), expected.is_empty());
            }
        }
    }

    #[test]
    fn mode_bounce_only_requires_the_convar_when_configured() {
        let config = Config::parse(
            r#"{
    "defaults": {
        "movement": {
            "bounce": 100.0
        }
    },
    "warmup": {
        "movement": {
            "bounce": 0.5
        }
    },
    "modes": [
        {
            "id": "inherit",
            "enabled": true,
            "name": "A",
            "description": "A"
        },
        {
            "id": "zero",
            "enabled": true,
            "name": "B",
            "description": "B",
            "movement": {
                "bounce": 0
            },
            "rules": {
                "bomb": {
                    "kind": "carry",
                    "bounce": true
                }
            }
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "C",
            "description": "C",
            "movement": {
                "bounce": false
            }
        }
    ]
}"#,
        )
        .unwrap();
        let unsupported = Capabilities {
            bounce: false,
            ..fully_available()
        };
        for (mode, expected) in config.modes.iter().zip([Some(100.0), Some(0.0), None]) {
            assert_eq!(mode.bounce, expected);
            assert_eq!(unsupported.missing_for(mode), if expected.is_some() { &["bounce"][..] } else { &[] });
            assert!(fully_available().missing_for(mode).is_empty());
        }
        assert!(config.modes[1].bomb.as_ref().unwrap().bounce);
        let warmup = &config.warmup.unwrap().mode;
        assert_eq!(warmup.bounce, Some(0.5));
        assert!(!unsupported.supports_warmup(warmup));
        assert!(fully_available().supports_warmup(warmup));
    }

    #[test]
    fn ordinary_chicken_support_is_required_only_when_the_global_feature_is_configured() {
        let no_chickens = Config::parse(CYCLE_CONFIG).unwrap();
        let mode = &no_chickens.modes[0];
        let unavailable = Capabilities {
            ordinary_chickens: false,
            ..fully_available()
        };
        assert!(unavailable.supports_mode_with_chicken_config(mode, false));

        let configured = Config::parse(
            r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
        }
    ],
    "chicken": {}
}"#,
        )
        .unwrap();
        let mode = &configured.modes[0];
        assert_eq!(unavailable.missing_for_with_chicken_config(mode, true), ["ordinary_chickens"]);
        assert!(!unavailable.supports_mode_with_chicken_config(mode, true));
        assert!(
            unavailable.supports_mode_with_chicken_config(
                &Config::parse(
                    r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ],
    "chicken": {}
}"#
                )
                .unwrap()
                .modes[2],
                true,
            )
        );

        let mut controller = RoundController::new(Some(configured), unavailable).unwrap();
        assert!(controller.start_round(controller.round_key(1), false, &mut StdRng::seed_from_u64(4)));
        assert!(controller.current_mode().is_none());
        assert!(controller.force_next(crate::NextMode::Id("alpha".into())).is_err());
    }

    #[test]
    fn football_layout_gates_both_forced_and_random_round_selection() {
        let source = r#"{
    "modes": [
        {
            "id": "football",
            "enabled": true,
            "name": "Football",
            "description": "Two goals",
            "abilities": {
                "football": {
                    "maps": {
                        "de_pitch": {
                            "kickoff": [
                                0.0,
                                0.0,
                                10.0
                            ],
                            "ct_goal": {
                                "min": [
                                    10.0,
                                    -5.0,
                                    0.0
                                ],
                                "max": [
                                    20.0,
                                    5.0,
                                    20.0
                                ]
                            },
                            "t_goal": {
                                "min": [
                                    -20.0,
                                    -5.0,
                                    0.0
                                ],
                                "max": [
                                    -10.0,
                                    5.0,
                                    20.0
                                ]
                            }
                        }
                    }
                }
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        let mut rounds = RoundController::new(
            Some(config),
            Capabilities {
                football: true,
                ..available()
            },
        )
        .unwrap();
        let mut rng = StdRng::seed_from_u64(14);
        rounds.set_map_name("de_pitch");
        rounds.force_next(NextMode::Id("football".into())).unwrap();
        rounds.reset();
        rounds.set_map_name("de_other");
        assert!(rounds.force_next(NextMode::Id("football".into())).is_err());
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        assert!(rounds.current_mode().is_none());
        rounds.reset();
        rounds.set_map_name("DE_PITCH");
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        assert_eq!(rounds.current_mode().map(|mode| mode.id.as_str()), Some("football"));
    }

    #[test]
    fn football_layout_gates_only_football_not_trampoline() {
        let config = Config::parse(
            r#"{
    "defaults": {
        "movement": {
            "trampoline": true
        }
    },
    "warmup": {
        "movement": {
            "trampoline": true,
            "self_push": false
        },
        "loadout": {
            "clear_weapons": "none",
            "give_weapons": "none",
            "give_knife": "none",
            "ammo": "inherit",
            "fast_switch": false
        },
        "rules": {
            "respawn": false
        }
    },
    "modes": [
        {
            "id": "football",
            "enabled": true,
            "name": "Football",
            "description": "Discover goals",
            "movement": {
                "trampoline": false
            },
            "abilities": {
                "football": {
                    "auto": "b"
                }
            }
        },
        {
            "id": "random-kickoff",
            "enabled": true,
            "name": "Random kickoff",
            "description": "Choose a live T",
            "movement": {
                "trampoline": false
            },
            "abilities": {
                "football": {
                    "auto": "random_t"
                }
            }
        },
        {
            "id": "jump",
            "enabled": true,
            "name": "Jump",
            "description": "Auto pad"
        }
    ]
}"#,
        )
        .unwrap();
        let mut rounds = RoundController::new(
            Some(config),
            Capabilities {
                football: true,
                ..available()
            },
        )
        .unwrap();
        let mut rng = StdRng::seed_from_u64(0);
        rounds.set_map_name("DE_CUSTOM");
        rounds.set_football_sites([true, false, false]);
        assert!(rounds.force_next(NextMode::Id("football".into())).is_err());
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        let mode = rounds.current_mode().unwrap();
        assert_eq!(mode.id, "jump");
        assert!(mode.trampoline);
        rounds.set_football_sites([true, true, true]);
        rounds.force_next(NextMode::Id("football".into())).unwrap();
        assert!(rounds.start_round(rounds.round_key(2), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "football");

        rounds.set_map_name("de_other");
        assert!(rounds.force_next(NextMode::Id("football".into())).is_err());
        rounds.set_football_sites([false, false, true]);
        assert!(rounds.force_next(NextMode::Id("football".into())).is_err());
        rounds.set_football_sites([true, true, true]);
        assert!(rounds.start_round(rounds.round_key(3), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "random-kickoff");
        assert_eq!(rounds.current_mode().unwrap().football.as_ref().unwrap().goal_grace_seconds, 20.0);
        assert!(rounds.start_warmup());
        assert!(rounds.current_mode().unwrap().trampoline);
    }

    #[test]
    fn trampoline_coordinates_are_no_longer_a_valid_setting() {
        let config = r#"{
    "defaults": {
        "movement": {
            "trampoline": {
                "maps": {
                    "de_example": [
                        128.0,
                        256.0,
                        64.0
                    ]
                }
            }
        }
    },
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
        }
    ]
}"#;
        assert!(Config::parse(config).is_err());
    }

    #[test]
    fn movement_capabilities_gate_their_modes_and_invalid_reload_preserves_selection() {
        let source = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        },
        {
            "id": "time",
            "enabled": true,
            "name": "Time",
            "description": "Game clock",
            "movement": {
                "time_scale": 2.0
            }
        },
        {
            "id": "ground",
            "enabled": true,
            "name": "Ground",
            "description": "Acceleration",
            "movement": {
                "ground_acceleration": 5.5
            }
        },
        {
            "id": "reverse",
            "enabled": true,
            "name": "Reverse",
            "description": "Human ground reverse",
            "movement": {
                "ground_reverse": 5.5
            }
        }
    ]
}"#
        .to_string();
        let config = Config::parse(&source).unwrap();
        for (index, missing) in [(1, "time_scale"), (2, "ground_acceleration"), (3, "ground_reverse")] {
            assert_eq!(available().missing_for(&config.modes[index]), [missing]);
        }
        let ground_only = Capabilities {
            ground_acceleration: true,
            ..available()
        };
        assert!(ground_only.supports_mode(&config.modes[2]));
        assert!(!ground_only.supports_mode(&config.modes[3]));
        assert!(
            Capabilities {
                ground_reverse: true,
                ..available()
            }
            .supports_mode(&config.modes[3])
        );
        let mut controller = RoundController::new(Some(config), available()).unwrap();
        let mut rng = StdRng::seed_from_u64(7);
        controller.start_round(controller.round_key(1), false, &mut rng);
        assert_eq!(controller.current_mode().unwrap().id, "synthetic");
        assert!(controller.force_next(NextMode::Id("ground".into())).is_err());
        assert!(
            controller
                .queue_reload(&source.replace(r#""time_scale": 2.0"#, r#""time_scale": 0.0"#))
                .is_err()
        );
        assert!(controller.pending_config().is_none());
        assert_eq!(controller.current_mode().unwrap().id, "synthetic");
        controller.set_capabilities(fully_available());
        assert!(controller.force_next(NextMode::Id("ground".into())).is_ok());
        controller.start_round(controller.round_key(2), false, &mut rng);
        assert_eq!(controller.current_mode().unwrap().id, "ground");
    }

    #[test]
    fn dropped_grenade_shot_mode_requires_the_engine_capability() {
        let source = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        },
        {
            "id": "grenade-shooting",
            "enabled": true,
            "name": "Grenade shooting",
            "description": "Engine-native dropped grenade effects",
            "combat": {
                "shoot_dropped_grenades": true
            }
        }
    ]
}"#
        .to_string();
        let config = Config::parse(&source).unwrap();
        let mode = &config.modes[1];
        assert_eq!(available().missing_for(mode), ["shoot_dropped_grenades"]);
        assert!(
            Capabilities {
                shoot_dropped_grenades: true,
                ..available()
            }
            .supports_mode(mode)
        );
    }

    #[test]
    fn each_new_ability_stays_out_of_the_pool_until_its_capability_is_available() {
        for (section, capability) in [
            ("regeneration", "regeneration"),
            ("chicken_aura", "chicken_aura"),
            ("dont_stop", "dont_stop"),
            ("hot_floor", "hot_floor"),
            ("weapon_on_fire", "weapon_on_fire"),
            ("long_flash", "long_flash"),
            ("big_head", "big_head"),
        ] {
            let index = Config::parse(CYCLE_CONFIG).unwrap().modes.len() - 1;
            let config = Config::parse(&setting(CYCLE_CONFIG, &format!("/modes/{index}/abilities/{section}"), json!({}))).unwrap();
            let mode = config.modes.last().unwrap();
            assert!(available().missing_for(mode).contains(&capability), "{section}");
            let supported = match capability {
                "regeneration" => Capabilities {
                    regeneration: true,
                    ..available()
                },
                "chicken_aura" => Capabilities {
                    chicken_aura: true,
                    ..available()
                },
                "dont_stop" => Capabilities {
                    dont_stop: true,
                    ..available()
                },
                "hot_floor" => Capabilities {
                    hot_floor: true,
                    ..available()
                },
                "weapon_on_fire" => Capabilities {
                    weapon_on_fire: true,
                    ..available()
                },
                "long_flash" => Capabilities {
                    long_flash: true,
                    ..available()
                },
                "big_head" => Capabilities {
                    big_head: true,
                    ..available()
                },
                _ => unreachable!(),
            };
            assert!(!supported.missing_for(mode).contains(&capability), "{section}");
        }
    }

    #[test]
    fn explosive_bullets_friendly_fire_heal_and_nondefault_multiplier_are_capability_gated() {
        let source = r#"{
    "modes": [
        {
            "id": "mechanisms",
            "enabled": true,
            "name": "Mechanisms",
            "description": "Synthetic capability gates",
            "combat": {
                "damage": {"multiplier": 0.5}
            },
            "abilities": {
                "explosive_bullets": {},
                "friendly_fire_heal": {}
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        let mode = &config.modes[0];
        let missing = available().missing_for(mode);
        assert!(missing.contains(&"explosive_bullets"));
        assert!(missing.contains(&"friendly_fire_heal"));
        assert!(missing.contains(&"damage_multiplier"));
        assert!(
            Capabilities {
                explosive_bullets: true,
                friendly_fire_heal: true,
                damage_multiplier: true,
                ..available()
            }
            .supports_mode(mode)
        );

        let default_mode = Config::parse(CYCLE_CONFIG).unwrap();
        assert_eq!(default_mode.modes[0].damage.multiplier, 1.0);
        assert!(!available().missing_for(&default_mode.modes[0]).contains(&"damage_multiplier"));
    }

    #[test]
    fn native_effects_and_hud_all_require_only_the_capability_the_mode_uses() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "inferno",
            "enabled": true,
            "name": "Inferno",
            "description": "Native fire damage",
            "combat": {
                "inferno_damage": 0.0
            }
        },
        {
            "id": "teamkill",
            "enabled": true,
            "name": "Teamkill",
            "description": "Teamkill threshold",
            "combat": {
                "teamkill_limit": 1
            }
        },
        {
            "id": "hud",
            "enabled": true,
            "name": "HUD",
            "description": "All HUD bits only",
            "visual": {
                "hide_hud": [
                    "all"
                ]
            }
        },
        {
            "id": "shockwave",
            "enabled": true,
            "name": "Shockwave",
            "description": "HE impulse",
            "abilities": {
                "hegrenade_impulse": {
                    "impulse": 300.0
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let available = available();
        assert_eq!(available.missing_for(&config.modes[0]), ["inferno_damage"]);
        assert_eq!(available.missing_for(&config.modes[1]), ["teamkill_punishment"]);
        assert_eq!(available.missing_for(&config.modes[2]), ["hide_all_hud"]);
        assert_eq!(available.missing_for(&config.modes[3]), ["hegrenade_impulse"]);

        let hud = &config.modes[2];
        assert!(!hud.hide_radar);
        assert!(!hud.hide_crosshair);
        assert!(
            Capabilities {
                hide_all_hud: true,
                ..available
            }
            .missing_for(hud)
            .is_empty()
        );
    }

    #[test]
    fn movement_capabilities_are_independent_and_only_gate_modes_that_request_them() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "wall",
            "enabled": true,
            "name": "Wall",
            "description": "Wall contact",
            "movement": {
                "wall_hang": true
            }
        },
        {
            "id": "grapple",
            "enabled": true,
            "name": "Grapple",
            "description": "World pull",
            "movement": {
                "grapple": {}
            }
        },
        {
            "id": "guidance",
            "enabled": true,
            "name": "Guidance",
            "description": "HE guidance",
            "abilities": {
                "grenade_guidance": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        let base = available();
        assert_eq!(base.missing_for(&config.modes[0]), ["wall_hang"]);
        assert_eq!(base.missing_for(&config.modes[1]), ["grapple"]);
        assert_eq!(base.missing_for(&config.modes[2]), ["grenade_guidance"]);
        assert!(Capabilities { wall_hang: true, ..base }.supports_mode(&config.modes[0]));
        assert!(Capabilities { grapple: true, ..base }.supports_mode(&config.modes[1]));
        assert!(
            Capabilities {
                grenade_guidance: true,
                ..base
            }
            .supports_mode(&config.modes[2])
        );
        assert!(
            Capabilities { wall_hang: true, ..base }
                .missing_for(&config.modes[1])
                .contains(&"grapple")
        );

        let no_new_abilities = Config::parse(CYCLE_CONFIG).unwrap();
        assert!(no_new_abilities.modes.iter().all(|mode| {
            base.missing_for(mode)
                .iter()
                .all(|name| !["wall_hang", "grapple", "grenade_guidance"].contains(name))
        }));
    }

    #[test]
    fn extended_throwables_require_their_native_boundary_and_dud_factory_only_when_requested() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "legacy",
            "enabled": true,
            "name": "HE",
            "description": "Legacy HE needs no new native imports",
            "abilities": {
                "random_grenade_fuse": {
                    "short_seconds": [
                        1
                    ]
                },
                "grenade_guidance": {}
            }
        },
        {
            "id": "decoy",
            "enabled": true,
            "name": "Decoy",
            "description": "Timed decoy, steering and duds",
            "abilities": {
                "grenade_guidance": {
                    "grenades": [
                        "decoy"
                    ]
                },
                "random_grenade_fuse": {
                    "grenades": [
                        "decoy"
                    ],
                    "long_seconds": [
                        10
                    ]
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mut caps = Capabilities {
            grenade_guidance: true,
            random_grenade_fuse: true,
            he_dud_conversion: true,
            ..available()
        };
        assert!(caps.supports_mode(&config.modes[0]));
        assert_eq!(
            caps.missing_for(&config.modes[1]),
            ["grenade_guidance_terminal_observer", "extended_random_fuse", "typed_grenade_duds",]
        );
        caps.guidance_terminal_observers.insert(GrenadeKind::Decoy);
        caps.extended_random_fuse.insert(GrenadeKind::Decoy);
        assert_eq!(caps.missing_for(&config.modes[1]), ["typed_grenade_duds"]);
        caps.typed_grenade_duds = true;
        assert!(caps.supports_mode(&config.modes[1]));
    }

    #[test]
    fn proximity_fuse_requires_only_the_capabilities_for_requested_grenade_types() {
        let he_only = Config::parse(
            r#"{
    "modes": [
        {
            "id": "he-only",
            "enabled": true,
            "name": "HE only",
            "description": "Only HE requires the HE early-fuse path",
            "abilities": {
                "proximity_fuse": {
                    "grenades": [
                        "hegrenade"
                    ]
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &he_only.modes[0];
        assert_eq!(available().missing_for(mode), ["proximity_he"]);
        assert!(
            Capabilities {
                proximity_he: true,
                ..available()
            }
            .supports_mode(mode)
        );

        let all_types = Config::parse(
            r#"{
    "modes": [
        {
            "id": "all-types",
            "enabled": true,
            "name": "All types",
            "description": "All supported early-fuse types",
            "abilities": {
                "proximity_fuse": {"grenades": ["hegrenade", "flashbang", "smokegrenade", "molotov", "incgrenade", "decoy"]}
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(
            available().missing_for(&all_types.modes[0]),
            [
                "proximity_he",
                "proximity_flash",
                "proximity_smoke",
                "proximity_molotov",
                "proximity_incendiary",
                "proximity_decoy",
            ]
        );
        assert!(
            Capabilities {
                proximity_he: true,
                proximity_flash: true,
                proximity_smoke: true,
                proximity_molotov: true,
                proximity_incendiary: true,
                proximity_decoy: true,
                ..available()
            }
            .supports_mode(&all_types.modes[0])
        );
    }

    #[test]
    fn grenade_rain_admission_checks_every_factory_and_only_fire_lineage() {
        let config = Config::parse(
            r#"{
            "modes": [{
                "id": "rain", "enabled": true, "name": "Rain", "description": "Mixed rain",
                "abilities": {"grenade_rain": {"attribution": "self", "grenades": ["hegrenade", "incgrenade"]}}
            }]
        }"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        let settings = mode.grenade_rain.unwrap();
        let mut caps = Capabilities {
            grenade_rain: crate::GrenadeSet::HE,
            grenade_rain_self_damage: crate::GrenadeSet::MOLOTOV,
            ..available()
        };
        assert_eq!(caps.missing_for(mode), ["grenade_rain", "grenade_rain_self_damage"]);
        caps.grenade_rain = settings.grenades;
        assert_eq!(caps.missing_for(mode), ["grenade_rain_self_damage"]);
        caps.grenade_rain_self_damage = settings.fire_grenades();
        assert!(caps.supports_mode(mode));
    }

    #[test]
    fn no_target_smoke_and_ghost_do_not_exclude_a_mode() {
        let caps = Capabilities {
            teammates_as_enemies: true,
            translucent: false,
            ghost_visibility: false,
            ghost_breath: false,
            medical_smoke: false,
            ..fully_available()
        };
        for (defaults, rules, team, expected) in [
            ("{}", r#"{"teammates_as_enemies":true}"#, "none", Vec::new()),
            (r#"{"rules":{"teammates_as_enemies":true}}"#, "{}", "none", Vec::new()),
            (
                r#"{"rules":{"teammates_as_enemies":true}}"#,
                r#"{"teammates_as_enemies":false}"#,
                "none",
                vec!["medical_smoke"],
            ),
            (
                "{}",
                r#"{"teammates_as_enemies":true}"#,
                "counter_terrorists",
                vec!["translucent", "ghost_visibility", "ghost_breath"],
            ),
        ] {
            let config = Config::parse(&format!(
                r#"{{"defaults":{defaults},"modes":[{{
                "id":"mode","enabled":true,"name":"Mode","description":"Fixture","rules":{rules},
                "abilities":{{"medical_smoke":true}},"visual":{{"ghost":{{"team":"{team}"}}}}
            }}]}}"#
            ))
            .unwrap();
            let mut controller = RoundController::new(Some(config), caps).unwrap();
            assert_eq!(controller.missing_for_mode(&controller.config().unwrap().modes[0], false), expected);
            let mut rng = StdRng::seed_from_u64(1);
            assert!(controller.start_round(controller.round_key(1), false, &mut rng));
            assert_eq!(controller.current_mode().is_some(), expected.is_empty());
            assert_eq!(controller.force_next(NextMode::Id("mode".into())).is_ok(), expected.is_empty());
        }
    }

    #[test]
    fn ghost_modes_require_both_alpha_and_native_visibility_capabilities() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        let full = fully_available();
        assert_eq!(full.missing_for(mode), ["ghost_visibility", "ghost_breath"]);
        assert!(
            Capabilities {
                ghost_visibility: true,
                ghost_breath: true,
                ..full
            }
            .supports_mode(mode)
        );
        assert_eq!(
            Capabilities {
                translucent: false,
                ghost_visibility: true,
                ghost_breath: true,
                ..full
            }
            .missing_for(mode),
            ["translucent"]
        );

        let breathing_disabled = Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": {
                    "breath_interval": 0.0
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(
            Capabilities {
                ghost_visibility: true,
                ..full
            }
            .missing_for(&breathing_disabled.modes[0]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn bomb_tracking_is_required_even_when_a_mode_has_no_bomb_timing_settings() {
        let config = Config::parse(CYCLE_CONFIG).unwrap();
        let ordinary = config.modes.iter().find(|mode| mode.bomb.is_none()).unwrap();
        let capabilities = Capabilities {
            bomb_tracking: false,
            ..fully_available()
        };
        assert_eq!(capabilities.missing_for(ordinary), ["bomb_tracking"]);
        assert!(!capabilities.supports_mode(ordinary));

        let mut controller = RoundController::new(Some(config), capabilities).unwrap();
        assert!(controller.start_round(controller.round_key(1), false, &mut StdRng::seed_from_u64(11)));
        assert!(controller.current_mode().is_none());
    }

    #[test]
    fn advanced_capability_absence_does_not_gate_basic_modes() {
        let config = Config::parse(CYCLE_CONFIG).unwrap();
        let mut controller = RoundController::new(Some(config), available()).unwrap();
        let mut rng = StdRng::seed_from_u64(1);
        assert!(controller.start_round(controller.round_key(1), false, &mut rng));
        assert_eq!(controller.phase(), Phase::Preparing);
        assert!(controller.force_next(NextMode::Id("alpha".into())).is_ok());
        assert!(controller.queue_reload(CYCLE_CONFIG).is_ok());
        assert!(controller.force_next(NextMode::Id("alpha".into())).is_ok());
        assert!(controller.start_round(controller.round_key(2), false, &mut rng));
        assert_eq!(controller.phase(), Phase::Preparing);
    }

    #[test]
    fn explicit_false_for_optional_cvars_requires_the_write_capability() {
        let mut without_cvars = available();
        without_cvars.bunnyhop = false;
        without_cvars.no_spread = false;
        without_cvars.hide_player_identification = false;

        let inherited = Config::parse(CYCLE_CONFIG).unwrap();
        let mode = &inherited.modes[0];
        assert_eq!(mode.bunnyhop, None);
        assert_eq!(mode.no_spread, None);
        assert!(!without_cvars.missing_for(mode).contains(&"bunnyhop"));
        assert!(!without_cvars.missing_for(mode).contains(&"no_spread"));
        assert!(!without_cvars.missing_for(mode).contains(&"hide_player_identification"));

        let source = setting(CYCLE_CONFIG, "/modes/0/movement/bunnyhop", json!(false));
        let explicitly_closed = Config::parse(&setting(&source, "/modes/0/combat/recoil/no_spread", json!(false))).unwrap();
        let mode = &explicitly_closed.modes[0];
        assert_eq!(mode.bunnyhop, Some(false));
        assert_eq!(mode.no_spread, Some(false));
        assert!(without_cvars.missing_for(mode).contains(&"bunnyhop"));
        assert!(without_cvars.missing_for(mode).contains(&"no_spread"));

        let explicit_display = Config::parse(&setting(
            CYCLE_CONFIG,
            "/modes/0/visual",
            json!({
                "hide_player_identification":true
            }),
        ))
        .unwrap();
        let mode = &explicit_display.modes[0];
        assert!(without_cvars.missing_for(mode).contains(&"hide_player_identification"));
    }

    fn controller() -> RoundController {
        RoundController::new(Some(Config::parse(CYCLE_CONFIG).unwrap()), available()).unwrap()
    }

    #[test]
    fn cycles_cover_each_mode_and_avoid_boundary_repetition() {
        for seed in 0..64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut controller = controller();
            let mut previous = None;
            for cycle in 0..20 {
                let mut ids = HashSet::new();
                for offset in 0..3 {
                    assert!(
                        controller.start_round(controller.round_key(cycle * 3 + offset), false, &mut rng),
                        "seed={seed}; cycle={cycle}; offset={offset}; config={CYCLE_CONFIG}"
                    );
                    let id = controller.current_mode().unwrap().id.clone();
                    assert_ne!(previous.as_ref(), Some(&id));
                    assert!(ids.insert(id.clone()));
                    previous = Some(id);
                }
                assert_eq!(ids.len(), 3, "seed={seed}; cycle={cycle}; config={CYCLE_CONFIG}");
            }
        }
    }

    #[test]
    fn unrelated_capability_changes_preserve_random_order() {
        let mut baseline = controller();
        let mut changed = controller();
        let mut baseline_rng = StdRng::seed_from_u64(1);
        let mut changed_rng = StdRng::seed_from_u64(1);
        for round in 1..=3 {
            if round == 2 {
                let mut capabilities = changed.capabilities();
                capabilities.wood_build = true;
                assert!(changed.set_capabilities(capabilities));
                assert!(!changed.set_capabilities(capabilities));
            }
            assert!(baseline.start_round(baseline.round_key(round), false, &mut baseline_rng));
            assert!(changed.start_round(changed.round_key(round), false, &mut changed_rng));
            assert_eq!(
                changed.current_mode().map(|mode| mode.id.as_str()),
                baseline.current_mode().map(|mode| mode.id.as_str()),
                "round {round}"
            );
        }
    }

    #[test]
    fn returning_modes_only_keep_their_unplayed_slots() {
        let source = setting(CYCLE_CONFIG, "/modes/0/movement/bunnyhop", json!(true));
        let source = setting(&source, "/modes/2/movement/bunnyhop", json!(true));
        let ready = Capabilities {
            bunnyhop: true,
            ..available()
        };
        let mut rounds = RoundController::new(Some(Config::parse(&source).unwrap()), ready).unwrap();
        let mut rng = StdRng::seed_from_u64(0);
        rounds.force_next(NextMode::Id("gamma".into())).unwrap();
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "gamma");

        rounds.force_next(NextMode::Id("alpha".into())).unwrap();
        assert!(rounds.set_capabilities(available()));
        assert!(rounds.start_round(rounds.round_key(2), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "beta");
        assert_eq!(rounds.forced_next(), None);

        assert!(rounds.set_capabilities(ready));
        assert!(rounds.start_round(rounds.round_key(3), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "alpha");

        for (round, id) in [(4, "gamma"), (5, "beta")] {
            rounds.force_next(NextMode::Id(id.into())).unwrap();
            assert!(rounds.start_round(rounds.round_key(round), false, &mut rng));
            assert_eq!(rounds.current_mode().unwrap().id, id);
        }
        // Alpha is still unplayed, but Beta is the only playable mode.
        assert!(rounds.set_capabilities(available()));
        assert!(rounds.start_round(rounds.round_key(6), false, &mut rng));
        assert_eq!(rounds.current_mode().unwrap().id, "beta");
    }

    #[test]
    fn disabled_modes_are_excluded_and_a_single_mode_repeats() {
        let mut config = Config::parse(CYCLE_CONFIG).unwrap();
        config.modes[1].enabled = false;
        config.modes[2].enabled = false;
        let mut controller = RoundController::new(Some(config), available()).unwrap();
        let mut rng = StdRng::seed_from_u64(0);
        for round in 0..10 {
            controller.start_round(controller.round_key(round), false, &mut rng);
            assert_eq!(controller.current_mode().unwrap().id, "alpha");
        }
    }

    #[test]
    fn forced_selection_consumes_the_pending_cycle_and_random_cancels_it() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(1);
        for (round, id) in [(1, "alpha"), (2, "alpha"), (3, "beta")] {
            controller.force_next(NextMode::Id(id.into())).unwrap();
            assert!(controller.start_round(controller.round_key(round), false, &mut rng));
            assert_eq!(controller.current_mode().unwrap().id, id);
        }
        controller.force_next(NextMode::Id("alpha".into())).unwrap();
        assert!(controller.force_next(NextMode::Id("unknown".into())).is_err());
        assert_eq!(controller.forced_next(), Some("alpha"));
        controller.force_next(NextMode::Random).unwrap();
        assert_eq!(controller.forced_next(), None);
        assert!(controller.start_round(controller.round_key(4), false, &mut rng));
        assert_eq!(controller.current_mode().unwrap().id, "gamma");
    }

    #[test]
    fn invalid_reload_retains_active_and_pending_configuration() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        controller.force_next(NextMode::Id("alpha".into())).unwrap();
        controller.start_round(controller.round_key(1), false, &mut rng);
        controller
            .queue_reload(&CYCLE_CONFIG.replace(r#""health": 35"#, r#""health": 45"#))
            .unwrap();
        let active = controller.config().cloned();
        let pending = controller.pending_config().cloned();
        for value in ["false", "true"] {
            assert!(
                controller
                    .queue_reload(&format!(
                        r#"{{
    "classic": {value},
    "modes": [
        {{
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {{
                "health": 35
            }},
            "movement": {{
                "gravity": 1.0
            }}
        }},
        {{
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        }},
        {{
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
        }}
    ]
}}"#
                    ))
                    .is_err()
            );
            assert_eq!(controller.config(), active.as_ref());
            assert_eq!(controller.pending_config(), pending.as_ref());
        }
        assert!(controller.queue_reload("modes = []").is_err());
        assert_eq!(controller.current_mode().unwrap().health, crate::AttributeValue::Fixed(35));
        assert_eq!(controller.pending_config().unwrap().modes[0].health, crate::AttributeValue::Fixed(45));
        controller.force_next(NextMode::Id("alpha".into())).unwrap();
        controller.start_round(controller.round_key(2), false, &mut rng);
        assert_eq!(controller.current_mode().unwrap().health, crate::AttributeValue::Fixed(45));
        assert!(controller.pending_config().is_none());
    }

    #[test]
    fn hostage_rescue_compat_reload_waits_for_the_next_distinct_round() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        let first = controller.round_key(1);
        controller.start_round(first, false, &mut rng);
        assert!(!controller.hostage_rescue_compat_enabled());

        controller
            .queue_reload(&setting(CYCLE_CONFIG, "/hostage_rescue_compat", json!(true)))
            .unwrap();
        assert!(!controller.hostage_rescue_compat_enabled());
        assert!(controller.pending_config().unwrap().hostage_rescue_compat);
        assert!(!controller.start_round(first, false, &mut rng));
        assert!(!controller.hostage_rescue_compat_enabled());

        controller.start_round(controller.round_key(2), false, &mut rng);
        assert!(controller.hostage_rescue_compat_enabled());
    }

    #[test]
    fn lifecycle_ignores_duplicates_and_old_round_events() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        controller.start_round(controller.round_key(1), false, &mut rng);
        let first = controller.generation();
        let mode = controller.current_mode().unwrap().id.clone();
        assert!(!controller.start_round(controller.round_key(1), false, &mut rng));
        assert_eq!(controller.generation(), first);
        assert_eq!(controller.current_mode().unwrap().id, mode);
        assert!(controller.freeze_end(controller.round_key(1)));
        assert!(!controller.freeze_end(controller.round_key(1)));
        controller.start_round(controller.round_key(2), false, &mut rng);
        assert_ne!(controller.generation(), first);
        assert!(!controller.start_round(controller.round_key(1), false, &mut rng));
        assert!(!controller.freeze_end(controller.round_key(1)));
        assert!(!controller.end_round(controller.round_key(1)));
        assert_eq!(controller.phase(), Phase::Preparing);
        assert!(controller.end_round(controller.round_key(2)));
        assert!(!controller.end_round(controller.round_key(2)));
        assert!(!controller.start_round(controller.round_key(2), false, &mut rng));
        assert!(controller.current_mode().is_none());
    }

    #[test]
    fn warmup_disable_and_missing_capabilities_do_not_consume_modes() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(1);
        controller.force_next(NextMode::Id("alpha".into())).unwrap();
        controller.start_round(controller.round_key(1), true, &mut rng);
        assert_eq!(controller.forced_next(), Some("alpha"));
        assert!(controller.current_mode().is_none());
        assert!(!controller.freeze_end(controller.round_key(1)));
        assert!(controller.set_enabled(false));
        controller.start_round(controller.round_key(2), false, &mut rng);
        assert!(controller.current_mode().is_none());
        controller.set_enabled(true);
        assert!(!controller.start_round(controller.round_key(2), false, &mut rng));
        controller.start_round(controller.round_key(3), false, &mut rng);
        assert_eq!(controller.current_mode().unwrap().id, "alpha");
        let active = controller.generation();
        controller.set_capabilities(Capabilities::default());
        assert!(!controller.active_mode_supported());
        assert_eq!(controller.generation(), active);
        assert_eq!(controller.phase(), Phase::Preparing);
        assert_eq!(controller.current_mode().unwrap().id, "alpha");
        controller.start_round(controller.round_key(4), false, &mut rng);
        assert!(controller.current_mode().is_none());
        assert!(controller.force_next(NextMode::Id("alpha".into())).is_err());

        controller.set_capabilities(available());
        let mut baseline = self::controller();
        let mut baseline_rng = StdRng::seed_from_u64(1);
        baseline.force_next(NextMode::Id("alpha".into())).unwrap();
        assert!(baseline.start_round(baseline.round_key(3), false, &mut baseline_rng));
        for round in 5..=8 {
            assert!(controller.start_round(controller.round_key(round), false, &mut rng));
            assert!(baseline.start_round(baseline.round_key(round), false, &mut baseline_rng));
            assert_eq!(controller.current_mode().unwrap().id, baseline.current_mode().unwrap().id);
        }
    }

    #[test]
    fn standalone_warmup_has_its_own_phase_and_preserves_formal_pool_selection() {
        let source = r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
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
        let config = Config::parse(source).unwrap();
        let mut controller = RoundController::new(Some(config), fully_available()).unwrap();
        controller.force_next(NextMode::Id("alpha".into())).unwrap();

        assert!(controller.start_warmup());
        assert_eq!(controller.phase(), Phase::Warmup);
        assert_eq!(controller.current_mode().unwrap().id, "warmup");
        assert_eq!(controller.forced_next(), Some("alpha"));
        assert!(controller.stop_warmup());
        assert_eq!(controller.phase(), Phase::Idle);

        assert!(controller.start_round(controller.round_key(1), false, &mut StdRng::seed_from_u64(4)));
        assert_eq!(controller.current_mode().unwrap().id, "alpha");
    }

    #[test]
    fn warmup_does_not_activate_when_disabled_or_missing_a_required_capability() {
        for (enabled, capabilities) in [
            (false, fully_available()),
            (
                true,
                Capabilities {
                    fast_switch: false,
                    ..fully_available()
                },
            ),
        ] {
            let source = format!(
                r#"{{
    "modes": [
        {{
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {{
                "health": 35
            }},
            "movement": {{
                "gravity": 1.0
            }}
        }},
        {{
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        }},
        {{
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
        }}
    ],
    "warmup": {{
        "enabled": {enabled},
        "loadout": {{
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }}
    }}
}}"#
            );
            let mut controller = RoundController::new(Some(Config::parse(&source).unwrap()), capabilities).unwrap();
            assert!(!controller.start_warmup());
            assert_eq!(controller.phase(), Phase::Idle);
            assert!(controller.current_mode().is_none());
        }
    }

    #[test]
    fn warmup_skips_only_the_formal_ct_bomb_guard_capability() {
        let source = r#"{
    "modes": [
        {
            "id": "alpha",
            "enabled": true,
            "name": "Alpha",
            "description": "Synthetic cycle mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            }
        },
        {
            "id": "beta",
            "enabled": true,
            "name": "Beta",
            "description": "Synthetic cycle mode"
        },
        {
            "id": "gamma",
            "enabled": true,
            "name": "Gamma",
            "description": "Synthetic cycle mode"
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
        let config = Config::parse(source).unwrap();
        let warmup_mode = &config.warmup.as_ref().unwrap().mode;
        let formal_mode = config.modes.iter().find(|mode| mode.bomb.is_none()).unwrap();
        let without_ct_guard = Capabilities {
            bomb_tracking: false,
            ..fully_available()
        };

        assert_eq!(without_ct_guard.missing_for(formal_mode), ["bomb_tracking"]);
        assert!(!without_ct_guard.supports_mode(formal_mode));
        assert!(!without_ct_guard.supports_mode(warmup_mode));
        assert!(without_ct_guard.supports_warmup(warmup_mode));

        let mut controller = RoundController::new(Some(config.clone()), without_ct_guard).unwrap();
        assert!(controller.start_warmup());
        assert_eq!(controller.phase(), Phase::Warmup);
        assert_eq!(controller.current_mode().unwrap().id, "warmup");

        let without_warmup_capability = Capabilities {
            fast_switch: false,
            ..without_ct_guard
        };
        assert!(!without_warmup_capability.supports_warmup(warmup_mode));
        let mut controller = RoundController::new(Some(config), without_warmup_capability).unwrap();
        assert!(!controller.start_warmup());
        assert_eq!(controller.phase(), Phase::Idle);
        assert!(controller.current_mode().is_none());
    }

    #[test]
    fn missing_configuration_can_be_recovered_on_a_later_round() {
        let mut controller = RoundController::new(None, available()).unwrap();
        let mut rng = StdRng::seed_from_u64(0);
        controller.start_round(controller.round_key(1), false, &mut rng);
        assert!(controller.current_mode().is_none());
        assert!(controller.queue_reload("modes = []").is_err());
        assert!(controller.config().is_none());
        controller.queue_reload(CYCLE_CONFIG).unwrap();
        controller.start_round(controller.round_key(2), false, &mut rng);
        assert!(controller.current_mode().is_some());
        let before_map = controller.generation();
        controller.reset();
        assert_ne!(controller.generation(), before_map);
        assert!(controller.current_mode().is_none());
        assert!(controller.start_round(controller.round_key(2), false, &mut rng));
    }

    #[test]
    fn constructor_rejects_unvalidated_public_configuration() {
        let mut config = Config::parse(CYCLE_CONFIG).unwrap();
        config.modes[0].health = crate::AttributeValue::Fixed(0);
        assert!(RoundController::new(Some(config), available()).is_err());
    }

    #[test]
    fn warmup_transitions_cannot_replay_an_ended_round() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        let key = controller.round_key(7);
        assert!(controller.start_round(key, false, &mut rng));
        assert!(controller.end_round(key));
        let ended = controller.generation();
        assert!(!controller.start_round(key, true, &mut rng));
        assert!(!controller.start_round(key, false, &mut rng));
        assert!(!controller.freeze_end(key));
        assert_eq!(controller.generation(), ended);
        assert!(controller.current_mode().is_none());
    }

    #[test]
    fn entering_warmup_cleans_an_active_round_without_reselecting_it() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        let key = controller.round_key(1);
        controller.start_round(key, false, &mut rng);
        let active = controller.generation();
        assert!(controller.start_round(key, true, &mut rng));
        assert_ne!(controller.generation(), active);
        assert!(controller.current_mode().is_none());
        assert!(!controller.start_round(key, false, &mut rng));
        assert!(!controller.freeze_end(key));
        assert!(controller.start_round(controller.round_key(2), false, &mut rng));
    }

    #[test]
    fn old_map_callbacks_cannot_touch_a_reused_round_sequence() {
        let mut controller = controller();
        let mut rng = StdRng::seed_from_u64(0);
        let old = controller.round_key(1);
        controller.start_round(old, false, &mut rng);
        controller.reset();
        assert!(!controller.start_round(old, false, &mut rng));
        let new = controller.round_key(1);
        controller.start_round(new, false, &mut rng);
        assert!(!controller.freeze_end(old));
        assert!(!controller.end_round(old));
        assert_eq!(controller.phase(), Phase::Preparing);
        assert!(controller.freeze_end(new));
    }

    #[test]
    fn synthetic_modes_are_filtered_by_the_capabilities_they_use() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "basic",
            "enabled": true,
            "name": "Basic",
            "description": "Needs no optional capabilities"
        },
        {
            "id": "advanced",
            "enabled": true,
            "name": "Advanced",
            "description": "Uses several optional capabilities",
            "loadout": {
                "ammo": "single_shot",
                "fast_switch": true
            },
            "visual": {
                "color": [
                    255,
                    0,
                    255
                ],
                "fov": 150,
                "hide_hud": [
                    "crosshair"
                ]
            },
            "combat": {
                "damage": {"weapons": {
                    "taser": 1.0,
                    "knife": 2.0
                }},
                "no_scope": true
            }
        },
        {
            "id": "clip-kill",
            "enabled": true,
            "name": "Clip kill loadout",
            "description": "Independent clip and kill upgrade capabilities",
            "loadout": {
                "weapons": [
                    "glock"
                ],
                "ammo": "clip",
                "kill_loadout": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        let limited = Capabilities {
            single_shot: false,
            ammo: false,
            kill_loadout: false,
            color: false,
            fast_switch: false,
            weapon_damage: false,
            no_scope: false,
            fov: false,
            hide_crosshair: false,
            ..fully_available()
        };
        let advanced = config.modes.iter().find(|mode| mode.id == "advanced").unwrap();
        assert_eq!(
            limited.missing_for(advanced),
            [
                "single_shot",
                "color",
                "fast_switch",
                "weapon_damage",
                "no_scope",
                "fov",
                "hide_crosshair"
            ]
        );
        let clip_kill = &config.modes[2];
        assert_eq!(limited.missing_for(clip_kill), ["ammo", "kill_loadout"]);
        assert!(fully_available().supports_mode(clip_kill));
        assert!(limited.supports_mode(&config.modes[0]));
        assert!(!limited.supports_mode(advanced));

        let mut controller = RoundController::new(Some(config), limited).unwrap();
        let mut rng = StdRng::seed_from_u64(23);
        assert!(controller.start_round(controller.round_key(1), false, &mut rng));
        assert_eq!(controller.current_mode().unwrap().id, "basic");
        assert!(controller.force_next(NextMode::Id("advanced".into())).is_err());
        assert!(controller.force_next(NextMode::Id("clip-kill".into())).is_err());
    }

    #[test]
    fn either_protection_setting_requires_the_shared_combat_capability() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "spawn-only",
            "enabled": true,
            "name": "Spawn only",
            "description": "Protects only on spawn",
            "combat": {
                "spawn_protection": true
            }
        },
        {
            "id": "kill-only",
            "enabled": true,
            "name": "Kill only",
            "description": "Protects only after kills",
            "combat": {
                "kill_protection": true
            }
        }
    ]
}"#,
        )
        .unwrap();
        let unavailable = Capabilities {
            combat_protection: false,
            ..fully_available()
        };
        for mode in &config.modes {
            assert_eq!(unavailable.missing_for(mode), ["combat_protection"]);
        }
        let available = fully_available();
        assert!(config.modes.iter().all(|mode| available.supports_mode(mode)));
    }

    #[test]
    fn all_round_respawn_has_an_independent_capability_from_dead_only() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "ordinary",
            "enabled": true,
            "name": "Ordinary",
            "description": "No respawn override"
        },
        {
            "id": "dead-only",
            "enabled": true,
            "name": "Dead only",
            "description": "Dead-only round respawn",
            "rules": {
                "round_respawn": "dead"
            }
        },
        {
            "id": "all",
            "enabled": true,
            "name": "All",
            "description": "Full-team round respawn",
            "rules": {
                "round_respawn": "all"
            }
        }
    ]
}"#,
        )
        .unwrap();
        let ordinary = &config.modes[0];
        let dead_only = &config.modes[1];
        let all = &config.modes[2];

        let fixed_sdk = Capabilities {
            round_respawn: true,
            round_respawn_all: false,
            ..fully_available()
        };
        assert!(fixed_sdk.supports_mode(ordinary));
        assert!(fixed_sdk.supports_mode(dead_only));
        assert!(!fixed_sdk.supports_mode(all));
        assert_eq!(fixed_sdk.missing_for(all), ["round_respawn_all"]);

        let all_only = Capabilities {
            round_respawn: false,
            round_respawn_all: true,
            ..fully_available()
        };
        assert!(all_only.supports_mode(all));
        assert!(all_only.missing_for(dead_only).contains(&"round_respawn"));
        assert!(!all_only.missing_for(ordinary).contains(&"round_respawn_all"));
    }
}
