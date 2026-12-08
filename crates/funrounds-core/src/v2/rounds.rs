// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Capability eligibility and round selection for a resolved v2 configuration.

use super::mechanisms::AssistSmokePolicy;
use super::modifiers::{HeadshotsMode, ModifiersLayer};
use super::rules::{GrantLoadoutMode, HitSource, HurtSourceV2, SelfOrEnemyTarget, TargetControlEffect};
use super::runtime::{WorldCandidate, grant_is_active, pool_candidates, world_candidates};
use super::{
    Capabilities, CapabilityPack, Config, EventRule, LoadoutPack, MechanismsPack, Mode, OptionalOverride, OverlayStack, PoolEntry, RuleAction,
    RuleTrigger, VisualPack, WorldRules,
};
use crate::{
    Ammo, BombKind, GrenadeKind, GrenadeSet, LauncherPayload, NextMode, ParryFumble, Phase, RespawnTiming, RoundGeneration, RoundKey, RoundRespawn,
    SelfDamage, SpatialRoute, SpatialTarget, ViewTurnTarget, WinCondition,
};
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};
use std::collections::BTreeSet;

pub fn supports_mode(capabilities: Capabilities, mode: &Mode, config: &Config) -> bool {
    missing_for_mode(capabilities, mode, config).is_empty()
}

pub fn supports_warmup(capabilities: Capabilities, mode: &Mode, config: &Config) -> bool {
    missing_for_warmup(capabilities, mode, config).is_empty()
}

pub fn missing_for_mode(capabilities: Capabilities, mode: &Mode, config: &Config) -> Vec<&'static str> {
    // The adapter can leave the stock healthshot in place if its custom hook fails.
    let mut missing = missing_capabilities_for_mode(capabilities, mode, config, true);
    missing.retain(|capability| *capability != "healthshot");
    missing
}

pub fn missing_for_warmup(capabilities: Capabilities, mode: &Mode, config: &Config) -> Vec<&'static str> {
    let mut missing = missing_capabilities_for_mode(capabilities, mode, config, false);
    missing.retain(|capability| *capability != "healthshot");
    missing
}

macro_rules! require {
    ($scan:expr; $($cap:ident if $required:expr),+ $(,)?) => {{
        $(
            if $required {
                $scan.check($scan.capabilities.$cap, stringify!($cap));
            }
        )+
    }};
}

/// Inspect every statically reachable pack, without drawing from any pool.
pub fn missing_capabilities_for_mode(capabilities: Capabilities, mode: &Mode, config: &Config, require_bomb_tracking: bool) -> Vec<&'static str> {
    let mut scanner = CapabilityScan {
        capabilities,
        config,
        missing: Vec::new(),
        visited_presets: BTreeSet::new(),
        uses_reflection: false,
        uses_lifesteal: false,
    };
    scanner.intrinsic(require_bomb_tracking);
    scanner.world(&mode.world);
    require!(scanner; team_flash if mode.no_team_flash());
    for is_t in [true, false] {
        scanner.team_base(mode, is_t);
    }
    for channel in mode.grants.iter().filter(|channel| grant_is_active(channel)) {
        scanner.pool(&channel.payload.self_pool, &channel.exclude_presets, &channel.exclude_tags);
        scanner.pool(&channel.payload.team_aura_pool, &channel.exclude_presets, &channel.exclude_tags);
    }
    // The reflection frame protects lifesteal on reflected damage, even when
    // the two effects are available through different teams or overlay layers.
    require!(scanner; reflection_lifesteal_frame if scanner.uses_reflection && scanner.uses_lifesteal);
    scanner.missing
}

struct CapabilityScan<'a> {
    capabilities: Capabilities,
    config: &'a Config,
    missing: Vec<&'static str>,
    visited_presets: BTreeSet<&'a str>,
    uses_reflection: bool,
    uses_lifesteal: bool,
}

impl<'a> CapabilityScan<'a> {
    fn check(&mut self, available: bool, name: &'static str) {
        if !available && !self.missing.contains(&name) {
            self.missing.push(name);
        }
    }

    fn intrinsic(&mut self, require_bomb_tracking: bool) {
        require!(self;
            health if true,
            armor if true,
            helmet if true,
            speed if true,
            gravity if true,
            bomb_tracking if require_bomb_tracking,
        );
    }

    fn respawn(&mut self, timing: Option<RespawnTiming>) {
        require!(self;
            respawn if timing.is_some(),
            respawn_wave if matches!(timing, Some(RespawnTiming::Wave(_))),
        );
    }

    fn world(&mut self, world: &WorldRules) {
        require!(self;
            time_scale if world.time_scale.is_some(),
            teammates_as_enemies if world.teammates_as_enemies.is_some(),
            friendly_fire_scale if world.friendly_fire_scale.is_some(),
            inferno_damage if world.inferno_damage.is_some(),
            bounce if world.bounce.is_some(),
            shoot_dropped_grenades if world.shoot_dropped_grenades.is_some(),
            drop_weapons if world.drop_weapons.is_some(),
            drop_grenades if world.drop_grenades.is_some(),
            self_damage if world.self_damage.is_some(),
            native_self_damage if matches!(world.self_damage, Some(SelfDamage::Native { amount }) if amount > 0.0),
            player_ground_as_world if world.player_ground_as_world,
            trampoline if world.trampoline.is_some(),
            reload_sync if world.reload_sync,
            team_names if world.team_names.as_ref().is_some_and(|names| names.t.is_some() || names.ct.is_some()),
            no_spread if world.no_spread.is_some(),
            friction if world.friction.is_some(),
            ground_acceleration if world.ground_acceleration.is_some(),
            ground_reverse if world.ground_reverse.is_some(),
            bunnyhop if world.bunnyhop_convar.is_some(),
            taser_charge if world.taser_charge.is_some(),
            view_punch_decay if world.view_punch_decay.is_some(),
            teamid_overhead if world.teamid_overhead.is_some(),
            random_spawn_convar if world.random_spawn.is_some(),
            win_condition if world.win_condition == WinCondition::TeamDeathmatch,
            bomb_timing if world.bomb.is_some(),
            block_c4_plant if world.block_c4_plant,
            c4_assignment if world.c4_count.is_some(),
            c4_purchase if world.c4_buy,
            buy_time if world.buy_time.is_some(),
            buy_limit if world.buy_limit.is_some(),
            money if world.round_money_floor.is_some(),
            buy_access if world.buy_access.is_some(),
            buy_anywhere if world.buy_anywhere.is_some(),
            round_respawn if world.round_respawn == RoundRespawn::Dead,
            round_respawn_all if world.round_respawn == RoundRespawn::All,
            ordinary_chickens if world.ordinary_chickens && self.config.chicken.is_some(),
            model_scale if world.world_scale.dropped_weapon.is_some() || world.world_scale.planted_c4.is_some() || world.world_scale.c4_chicken.is_some(),
            periodic_speed if world.periodic_speed.is_some(),
            periodic_gravity if world.periodic_gravity.is_some(),
            hegrenade_impulse if world.hegrenade_impulse.is_some(),
            death_explosion if world.death_explosion.is_some_and(|settings| settings.enabled()),
            football if world.football.is_some(),
            boss_battle if world.boss_battle.is_some(),
            boss_evolution if world.boss_evolution.is_some(),
        );
        if let Some(bomb) = &world.bomb {
            require!(self;
                chicken_bomb if bomb.kind == BombKind::Chicken,
                carry_bomb if bomb.kind == BombKind::Carry,
                bomb_bounce if bomb.bounce.as_option().is_some(),
            );
        }
        if let Some(proximity) = &world.proximity_fuse {
            let caps = self.capabilities;
            for kind in &proximity.grenades {
                let (available, name) = match kind {
                    GrenadeKind::He => (caps.proximity_he, "proximity_he"),
                    GrenadeKind::Flash => (caps.proximity_flash, "proximity_flash"),
                    GrenadeKind::Smoke => (caps.proximity_smoke, "proximity_smoke"),
                    GrenadeKind::Molotov => (caps.proximity_molotov, "proximity_molotov"),
                    GrenadeKind::Incendiary => (caps.proximity_incendiary, "proximity_incendiary"),
                    GrenadeKind::Decoy => (caps.proximity_decoy, "proximity_decoy"),
                };
                self.check(available, name);
            }
        }
        if let Some(guidance) = &world.grenade_guidance {
            self.check(self.capabilities.grenade_guidance, "grenade_guidance");
            self.check(
                guidance
                    .grenades
                    .iter()
                    .all(|kind| matches!(kind, GrenadeKind::He | GrenadeKind::Flash) || self.capabilities.guidance_terminal_observers.contains(kind)),
                "grenade_guidance_terminal_observer",
            );
        }
        if let Some(fuse) = &world.random_grenade_fuse {
            self.check(self.capabilities.random_grenade_fuse, "random_grenade_fuse");
            self.check(
                fuse.grenades
                    .iter()
                    .all(|kind| kind == GrenadeKind::He || self.capabilities.extended_random_fuse.contains(kind)),
                "extended_random_fuse",
            );
            require!(self;
                he_dud_conversion if !fuse.long_seconds.is_empty(),
                typed_grenade_duds if !fuse.long_seconds.is_empty() && !GrenadeSet::HE.covers(fuse.grenades),
            );
        }
        if let Some(rain) = &world.grenade_rain {
            self.check(self.capabilities.grenade_rain.covers(rain.grenades), "grenade_rain");
            if rain.forces_own_inferno_damage() {
                self.check(
                    self.capabilities.grenade_rain_self_damage.covers(rain.fire_grenades()),
                    "grenade_rain_self_damage",
                );
            }
        }
        if let Some(boss) = &world.boss_battle {
            self.respawn(boss.ct_respawn);
            self.pool(&boss.boss_pool, &[], &[]);
        }
        if let Some(boss) = &world.boss_evolution {
            require!(self; random_damage if boss.random_damage.is_some());
            self.pool(&boss.boss_pool, &[], &[]);
        }
        if let Some(mutators) = &world.mutators
            && mutators.chance > 0.0
        {
            for candidate in world_candidates(mutators, self.config) {
                match candidate {
                    WorldCandidate::World(preset) => {
                        require!(self;
                            friction if preset.friction.is_some(),
                            ground_acceleration if preset.ground_acceleration.is_some(),
                            time_scale if preset.time_scale.is_some(),
                            bounce if preset.bounce.is_some(),
                        );
                    }
                    WorldCandidate::Player(preset) => self.pack(&preset.pack),
                }
            }
        }
    }

    fn pool(&mut self, entries: &[PoolEntry], exclude_presets: &[String], exclude_tags: &[String]) {
        for entry in pool_candidates(entries, &self.config.presets, exclude_presets, exclude_tags) {
            self.pack(entry.pack());
        }
    }

    fn team_base(&mut self, mode: &Mode, is_t: bool) {
        let stack = OverlayStack::team_base(mode, is_t);
        // One sampled value cannot rule out an effect later in a different life.
        self.numeric_layers(stack.modifier_layers());
        let mut state = stack.resolve(&mut StdRng::seed_from_u64(0));
        state.visual.ghost = state.visual.ghost.filter(|ghost| ghost.team_filter.matches_cs_team(is_t));
        self.loadout_visual(&state.loadout, state.visual);
        self.mechanisms(&state.mechanisms);
        let modifiers = &state.modifiers;
        require!(self;
            damage_multiplier if modifiers.damage_multiplier != 1.0 || modifiers.damage_taken_multiplier != 1.0
                || modifiers.crouch_damage_taken_multiplier != 1.0 || modifiers.fixed_outgoing_damage.is_some(),
            personal_movement if modifiers.crouch_damage_taken_multiplier != 1.0,
            fire_rate if modifiers.fire_rate != 1.0,
            fall_damage_scale if modifiers.fall_damage_scale.is_some(),
            recoil_view if modifiers.recoil_view_scale.is_some(),
            recoil_impulse if modifiers.recoil_impulse_scale.is_some(),
            model_scale if modifiers.body_scale.is_some(),
            big_head if modifiers.head_scale.is_some(),
            headshots if modifiers.headshots.mode != HeadshotsMode::Normal || modifiers.helmet_headshot_block_percent > 0,
            weapon_damage if !modifiers.weapon_damage.is_empty(),
            random_damage if modifiers.random_damage.is_some(),
        );
        for rule in state.rules.iter().filter(|rule| rule.is_active_for_team(is_t)) {
            self.rule(rule);
        }
    }

    fn numeric_layers<'b>(&mut self, layers: impl IntoIterator<Item = &'b ModifiersLayer>) {
        let changes_ratio = |op: &super::NumericMod<f64>| {
            op.set.is_some()
                || op.add.is_some_and(|value| value != 0.0)
                || op.add_pct.is_some_and(|value| value != 0.0)
                || op.mul.as_ref().is_some_and(|value| !matches!(value, super::DrawValue::Fixed(1.0)))
        };
        for modifiers in layers {
            let crouch = modifiers.crouch_damage_taken_multiplier.as_ref().is_some_and(changes_ratio);
            require!(self;
                damage_multiplier if modifiers.damage_multiplier.as_ref().is_some_and(changes_ratio)
                    || modifiers.damage_taken_multiplier.as_ref().is_some_and(changes_ratio) || crouch,
                personal_movement if crouch,
                fire_rate if modifiers.fire_rate.as_ref().is_some_and(changes_ratio),
            );
        }
    }

    fn loadout_visual(&mut self, loadout: &LoadoutPack, visual: VisualPack) {
        require!(self;
            clear_weapons if loadout.clear,
            equipment if !loadout.weapons.is_empty(),
            give_weapons if !loadout.weapons.is_empty(),
            give_knife if loadout.knives > 0,
            ground_knives if loadout.knives > 1,
            ammo if matches!(loadout.ammo, Ammo::Reserve | Ammo::Clip),
            single_shot if loadout.ammo == Ammo::SingleShot,
            fast_switch if loadout.fast_switch,
            grenade_replenishment if !loadout.replenish.is_empty(),
            allow_full_magazine_reload if loadout.allow_full_magazine_reload,
            color if visual.rgba.is_some(),
            translucent if visual.rgba.is_some_and(|[_, _, _, alpha]| alpha < 255) || visual.ghost.is_some(),
            ghost_visibility if visual.ghost.is_some(),
            ghost_breath if visual.ghost.is_some_and(|ghost| ghost.breath_interval > 0.0),
            silhouette_glow if visual.silhouette_glow.is_some(),
            hide_player_identification if visual.hud.hide_player_identification.is_some() || visual.ghost.is_some(),
            fov if visual.fov.is_some(),
            third_person if visual.third_person.is_some(),
            hide_all_hud if visual.hud.hide_all,
            hide_crosshair if visual.hud.hide_crosshair,
            hide_radar if visual.hud.hide_radar_override.is_some(),
        );
    }

    fn pack(&mut self, pack: &CapabilityPack) {
        self.loadout_visual(&pack.loadout.materialize(), pack.visual.materialize());
        self.numeric_layers(&pack.modifier_layers);
        for modifiers in &pack.modifier_layers {
            require!(self;
                damage_multiplier if matches!(modifiers.fixed_outgoing_damage, OptionalOverride::Value(_)),
                fall_damage_scale if modifiers.fall_damage_scale.is_some(),
                recoil_view if modifiers.recoil_view_scale.is_some(),
                recoil_impulse if modifiers.recoil_impulse_scale.is_some(),
                model_scale if modifiers.body_scale.is_some(),
                big_head if modifiers.head_scale.is_some(),
                headshots if modifiers.headshots.is_some_and(|headshots| headshots.mode != HeadshotsMode::Normal)
                    || modifiers.helmet_headshot_block_percent.is_some_and(|percent| percent > 0),
                weapon_damage if modifiers.weapon_damage.as_ref().is_some_and(|map| !map.is_empty()),
                random_damage if matches!(modifiers.random_damage, OptionalOverride::Value(_)),
            );
        }

        self.mechanisms(&pack.mechanisms.clone().materialize());
        for rule in pack.rules.iter().filter(|rule| rule.chance > 0.0) {
            self.rule(rule);
        }
    }

    fn mechanisms(&mut self, mechanisms: &MechanismsPack) {
        self.uses_reflection |= mechanisms.reflect_damage.is_some();
        self.uses_lifesteal |= mechanisms.lifesteal.is_some();
        require!(self;
            autostrafe if mechanisms.autostrafe,
            player_bunnyhop if mechanisms.auto_jump,
            money if mechanisms.money_income.is_some(),
            medical_smoke if mechanisms.medical_smoke.is_some(),
            healthshot if mechanisms.healthshot.is_some(),
            random_spawn if mechanisms.random_spawn,
            lifesteal if mechanisms.lifesteal.is_some(),
            reflect_damage if mechanisms.reflect_damage.is_some(),
            personal_hurt if mechanisms.first_hit_invulnerable,
            energy_shield if mechanisms.energy_shield.is_some(),
            delayed_damage if mechanisms.delayed_damage.is_some(),
            afterburn if mechanisms.afterburn.is_some(),
            regeneration if mechanisms.regeneration.is_some(),
            chicken_aura if mechanisms.chicken_aura.is_some(),
            health_damage if mechanisms.health_curve.as_ref().is_some_and(|policy| policy.damage),
            health_speed if mechanisms.health_curve.as_ref().is_some_and(|policy| policy.speed),
            damage_multiplier if mechanisms.low_hp_ramp.as_ref().is_some_and(|settings| settings.max_damage != 1.0),
            health_decay if mechanisms.health_decay.is_some(),
            dont_stop if mechanisms.dont_stop.is_some(),
            hot_floor if mechanisms.hot_floor.is_some(),
            long_flash if mechanisms.long_flash.is_some(),
            big_head if mechanisms.big_head.is_some(),
            no_scope if mechanisms.no_scope.is_some(),
            teamkill_punishment if mechanisms.teamkill_limit.is_some(),
            personal_footsteps if mechanisms.silent_footsteps,
            explosive_bullets if mechanisms.explosive_bullets.is_some(),
            friendly_fire_heal if mechanisms.friendly_fire_heal.is_some(),
            dodgeball if mechanisms.dodgeball.is_some(),
            throwing_knives if mechanisms.throwing_knives.is_some(),
            knife_fan if mechanisms.knife_fan.is_some(),
            weapon_charge if mechanisms.weapon_charge.is_some(),
            suicide if mechanisms.suicide.is_some(),
            grapple if mechanisms.grapple.is_some(),
            wall_hang if mechanisms.wall_hang,
            self_push if mechanisms.self_push.as_ref().is_some_and(|settings| settings.enabled),
            personal_movement if mechanisms.landing_bounce.is_some(),
            wood_build if mechanisms.wood_build.is_some(),
            potato_mine if mechanisms.potato_mine.is_some(),
            chicken_pose if mechanisms.chicken_pose.is_some(),
            devour if mechanisms.devour.is_some(),
            view_magnet if mechanisms.view_magnet.is_some(),
            los_auto_discharge if mechanisms.los_auto_discharge.is_some(),
            smoke_line_of_sight if mechanisms.view_magnet.as_ref().is_some_and(|v| v.smoke == AssistSmokePolicy::Block)
                || mechanisms.los_auto_discharge.as_ref().is_some_and(|l| l.smoke == AssistSmokePolicy::Block),
        );
        self.respawn(mechanisms.respawn);
        if let Some(chrono) = &mechanisms.chrono {
            require!(self;
                chrono if chrono.teleport.is_some(),
                temporal_stasis if chrono.stasis.is_some(),
                weapon_mode_switch if chrono.mode_switch,
            );
        }
        if let Some(parry) = &mechanisms.knife_bullet_parry {
            require!(self;
                knife_bullet_parry if true,
                knife_parry_deflect if parry.deflect.is_some(),
                knife_parry_disarm if matches!(parry.fumble, Some(ParryFumble::Disarm { .. })),
            );
        }
        if let Some(launcher) = &mechanisms.grenade_launcher {
            require!(self; grenade_launcher if true);
            for payload in &launcher.payloads {
                match payload {
                    LauncherPayload::He { .. } => require!(self; grenade_launcher_he if true),
                    LauncherPayload::Smoke { .. } => require!(self; grenade_launcher_smoke if true),
                    LauncherPayload::Fire { .. } => require!(self; grenade_launcher_fire if true),
                    LauncherPayload::NativeShot { .. } => require!(self; native_weapon_shot if true),
                    LauncherPayload::Ice { .. } => require!(self;
                        grenade_launcher_flight if true,
                        target_movement_hold if true,
                        target_attack_hold if true,
                    ),
                }
            }
        }
    }

    fn rule(&mut self, rule: &EventRule) {
        let hurt_trigger = matches!(
            rule.when,
            RuleTrigger::OnHurt { .. } | RuleTrigger::OnHit { .. } | RuleTrigger::OnLethal { .. }
        );
        require!(self;
            recipe_on_lethal if matches!(rule.when, RuleTrigger::OnLethal { .. }),
            recipe_on_hurt if matches!(rule.when, RuleTrigger::OnHurt { .. } | RuleTrigger::OnHit { .. }),
            direct_firearm_contact if matches!(rule.when,
                RuleTrigger::OnHurt { source: HurtSourceV2::DirectFirearm } | RuleTrigger::OnHit { source: HitSource::DirectFirearm, .. }),
            recipe_on_fire if matches!(rule.when, RuleTrigger::OnFire {}),
        );
        if matches!(rule.when, RuleTrigger::OnInspect { .. }) {
            require!(self;
                recipe_inspect if true,
                recipe_inspect_target if rule.condition.is_some_and(|condition| condition.target_present.is_some() || condition.target_alive.is_some())
                    || rule.iter_actions().into_iter().any(action_needs_inspect_target),
            );
        }
        for action in rule.iter_actions() {
            match action {
                RuleAction::TemporalRewind { leave_chicken, .. } => require!(self;
                    temporal_rewind if true,
                    leave_chicken if *leave_chicken,
                ),
                RuleAction::SpatialTransfer { route, .. } => require!(self;
                    spatial_transfer if true,
                    recipe_bullet_impact if *route == SpatialRoute::BulletImpact,
                ),
                RuleAction::TargetControl(TargetControlEffect::Hold(hold)) => require!(self;
                    target_movement_hold if hold.movement,
                    target_attack_hold if hold.fire,
                ),
                RuleAction::TargetControl(TargetControlEffect::ArmKnifeStrike { .. }) => require!(self; knife_strike if true),
                RuleAction::TemporaryChicken { .. } => require!(self; chicken_pose if true, target_attack_hold if true),
                RuleAction::WorldChicken { .. } => require!(self; leave_chicken if true),
                RuleAction::BodyScale(_) => require!(self; model_scale if true),
                RuleAction::ViewTurn { .. } => require!(self; view_turn if true),
                RuleAction::TemporaryTeamConversion { .. } => require!(self; temporary_team_conversion if true),
                RuleAction::VisualInvisibility { .. } => require!(self; translucent if true),
                RuleAction::GrantLoadout { mode, .. } => require!(self;
                    equipment if true, give_weapons if true, kill_loadout if *mode == GrantLoadoutMode::UpgradeOne,
                ),
                RuleAction::Heal { .. } => require!(self;
                    health if true, personal_kill_heal if matches!(rule.when, RuleTrigger::OnKill { .. }),
                ),
                RuleAction::Invulnerable { .. } => require!(self; combat_protection if true),
                RuleAction::Revive { at_death_spot, .. } => require!(self; respawn if true, personal_revive_location if *at_death_spot),
                RuleAction::Knockback { .. } => require!(self; personal_hurt if hurt_trigger, personal_movement if true),
                RuleAction::StealAmmo { .. } => require!(self; personal_hurt if hurt_trigger, personal_hit_bullet if true),
                RuleAction::ChainDamage { .. } => require!(self; personal_hurt if hurt_trigger, personal_chain_damage if true),
                RuleAction::DisarmOrSwitchWeapon { .. } => require!(self; weapon_on_fire if true),
                RuleAction::ApplyPreset { preset, .. } => {
                    if let Some((id, preset)) = self.config.presets.get_key_value(preset)
                        && self.visited_presets.insert(id)
                    {
                        self.pack(&preset.pack);
                    }
                }
            }
        }
    }
}

fn action_needs_inspect_target(action: &RuleAction) -> bool {
    matches!(
        action,
        RuleAction::TargetControl(_)
            | RuleAction::TemporaryChicken { .. }
            | RuleAction::TemporaryTeamConversion { .. }
            | RuleAction::Knockback { .. }
            | RuleAction::StealAmmo { .. }
            | RuleAction::ChainDamage { .. }
            | RuleAction::WorldChicken { .. }
            | RuleAction::SpatialTransfer {
                target: SpatialTarget::Enemy,
                ..
            }
            | RuleAction::ViewTurn {
                target: ViewTurnTarget::Enemy | ViewTurnTarget::Both,
                ..
            }
            | RuleAction::ApplyPreset {
                target: SelfOrEnemyTarget::Enemy,
                ..
            }
    )
}

pub enum ModeEligibility {
    Eligible,
    Disabled,
    Missing(Vec<&'static str>),
}

/// Selects v2 modes at round boundaries and holds the active configuration.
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
            super::validate::validate_config(config)?;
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

    fn mode_available(&self, mode: &Mode, config: &Config) -> bool {
        matches!(self.mode_eligibility(mode, config), ModeEligibility::Eligible)
    }

    pub fn mode_eligibility(&self, mode: &Mode, config: &Config) -> ModeEligibility {
        if !mode.enabled {
            return ModeEligibility::Disabled;
        }
        let missing = self.missing_for_mode(mode, config);
        if missing.is_empty() {
            ModeEligibility::Eligible
        } else {
            ModeEligibility::Missing(missing)
        }
    }

    pub fn missing_for_mode(&self, mode: &Mode, config: &Config) -> Vec<&'static str> {
        let mut missing = missing_for_mode(self.capabilities, mode, config);
        if mode.world.football.as_ref().is_some_and(|settings| {
            settings.base.field_for_map(&self.map_name).is_none() && settings.base.auto.is_none_or(|site| !self.football_sites[site.index()])
        }) {
            missing.push("football_layout");
        }
        missing
    }

    pub fn warmup_available(&self) -> bool {
        self.enabled
            && self.config.as_ref().is_some_and(|config| {
                config
                    .warmup
                    .as_ref()
                    .is_some_and(|warmup| warmup.enabled && supports_warmup(self.capabilities, &warmup.mode, config))
            })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn forced_next(&self) -> Option<&str> {
        self.forced_next.as_deref()
    }

    /// Queue a standalone main source. Parse file sets before passing them to `queue_config`.
    pub fn queue_reload(&mut self, source: &str) -> Result<(), String> {
        let config = Config::parse(source)?;
        self.queue_config(config);
        Ok(())
    }

    /// Queue an already validated configuration for the next new round.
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
                match self.mode_eligibility(mode, config) {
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
                self.config().is_some_and(|config| self.missing_for_mode(mode, config).is_empty())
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
        let forced = self
            .forced_next
            .take()
            .and_then(|id| config.modes.iter().position(|mode| mode.id == id && self.mode_available(mode, config)));
        let is_available = |rounds: &Self, index| rounds.mode_available(&config.modes[index], config);
        let mut next = self.remaining.iter().rposition(|&index| is_available(self, index));
        if next.is_none() {
            if !config.modes.iter().any(|mode| self.mode_available(mode, config)) {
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
