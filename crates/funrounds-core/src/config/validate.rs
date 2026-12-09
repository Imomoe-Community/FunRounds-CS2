// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use std::collections::HashSet;

pub(super) fn validate_fire_rate(rate: Option<f64>) -> Result<(), String> {
    if rate.is_some_and(|rate| !rate.is_finite() || rate <= 0.0) {
        return Err("combat.fire_rate must be positive and finite".into());
    }
    Ok(())
}

pub(super) fn validate_recoil_impulse_range(scale: Option<f32>) -> Result<(), String> {
    if scale.is_some_and(|scale| !scale.is_finite()) {
        return Err("impulse_scale must be finite".into());
    }
    Ok(())
}

pub(super) fn validate_spawn_stats(health: Option<AttributeValue<i32>>, armor: Option<AttributeValue<i32>>) -> Result<(), String> {
    if health.is_some_and(|health| !health.validate(1, crate::MAX_SETTLED_HEALTH)) {
        return Err(format!("health must be in 1..={}", crate::MAX_SETTLED_HEALTH));
    }
    if armor.is_some_and(|armor| !armor.validate(0, crate::MAX_NATIVE_ARMOR)) {
        return Err(format!("armor must be in 0..={}", crate::MAX_NATIVE_ARMOR));
    }
    Ok(())
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(chicken) = self.chicken {
            chicken.validate()?;
        }
        if let Some(healthshot) = self.healthshot {
            healthshot.validate()?;
        }
        let mut ids = HashSet::new();
        for mode in &self.modes {
            if !ids.insert(&mode.id) {
                return Err(format!("duplicate mode id: {}", mode.id));
            }
        }
        for mode in self.modes.iter().chain(self.warmup.iter().map(|warmup| &warmup.mode)) {
            if let Some(settings) = &mode.weapon_charge {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if !mode.healing_cap_base_multiple.is_finite() || mode.healing_cap_base_multiple <= 0.0 {
                return Err(format!("{}: healing_cap_base_multiple must be finite and positive", mode.id));
            }
            if let Some(settings) = mode.regeneration {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.chicken_aura {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if mode.boss_evolution.is_some() && mode.boss_battle.is_some() {
                return Err(format!("{}: boss_evolution and boss_battle cannot be combined", mode.id));
            }
            if let Some(evolution) = &mode.boss_evolution
                && let Some(random) = &evolution.random_damage
            {
                if mode.damage.random.is_some() {
                    return Err(format!("{}: boss_evolution controls random_damage through threshold_hp", mode.id));
                }
                random
                    .validate()
                    .map_err(|error| format!("{}: boss_evolution.random_damage: {error}", mode.id))?;
            }
            if let Some(battle) = mode.boss_battle {
                if battle.count == 0 {
                    return Err(format!("{}: boss_battle.count must be positive", mode.id));
                }
                if mode.round_respawn != RoundRespawn::Disabled {
                    return Err(format!(
                        "{}: boss_battle requires round_respawn to be disabled; use respawn for CT deaths",
                        mode.id
                    ));
                }
                if mode.win_condition != WinCondition::Native || mode.football.is_some() || mode.bomb.is_some() {
                    return Err(format!(
                        "{}: boss_battle owns round settlement and cannot be combined with a different win condition, football or bomb",
                        mode.id
                    ));
                }
            }
            if mode.grants(|group| group.ghost.is_some()) && mode.translucent {
                return Err(format!(
                    "{}: the Ghost skill group shares player render ownership with translucent and chicken_pose",
                    mode.id
                ));
            }
            if mode.grants(|group| group.body_scale.is_some()) && mode.potato_mine.is_some() {
                return Err(format!("{}: body_scale and potato_mine share the same pawn model scale", mode.id));
            }
            if mode.grants(|group| group.silent_footsteps) && mode.can_turn_players_into_chickens() {
                return Err(format!(
                    "{}: silent_footsteps and chicken form share the same native footsteps target",
                    mode.id
                ));
            }
            if mode.grants(|group| group.revive_once.is_some()) && mode.boss_battle.is_some() {
                return Err(format!("{}: revive_once cannot override boss_battle elimination", mode.id));
            }
            if mode.inferno_damage.is_some_and(|damage| !damage.is_finite() || damage < 0.0) {
                return Err(format!("{}: inferno_damage must be finite and nonnegative", mode.id));
            }
            if mode.teamkill_limit == Some(0) {
                return Err(format!("{}: teamkill_limit must be a positive integer", mode.id));
            }
            if let Some(settings) = mode.explosive_bullets {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.friendly_fire_heal {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.hegrenade_impulse {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = &mode.proximity_fuse {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.grapple {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.grenade_guidance {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = &mode.random_grenade_fuse {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if mode.wood_build.is_some() && mode.triggers.inspect.is_some() {
                return Err(format!("{}: wood_build and an inspect recipe both use the knife inspect input", mode.id));
            }
            if mode.wood_build.is_some() && mode.knife_fan.is_some() {
                return Err(format!("{}: wood_build and knife_fan both use the knife secondary input", mode.id));
            }
            if let Some(settings) = mode.grenade_rain {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = &mode.football {
                settings.validate().map_err(|error| format!("{}: football: {error}", mode.id))?;
            }
            if let Some(settings) = mode.dont_stop {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.hot_floor {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.weapon_on_fire {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.long_flash {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(settings) = mode.big_head {
                settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(afterburn) = mode.afterburn {
                afterburn.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            if let Some(mine) = mode.potato_mine {
                if mine.team == TeamFilter::None
                    || !mine.arm_seconds.is_finite()
                    || mine.arm_seconds < 0.0
                    || !mine.radius.is_finite()
                    || mine.radius < 1.0
                    || !mine.damage.is_finite()
                    || mine.damage < 1.0
                {
                    return Err(format!(
                        "{}: potato_mine requires a participating team, a nonnegative arm time, and positive radius and damage",
                        mode.id
                    ));
                }
                if mode.wood_build.is_some() || mode.triggers.inspect.is_some() {
                    return Err(format!(
                        "{}: potato_mine shares the knife inspect input with wood_build or an inspect recipe",
                        mode.id
                    ));
                }
                if mode.chicken_pose
                    || mode.third_person.is_some()
                    || mode.uses_target_chicken()
                    || mode.translucent
                    || mode.ghost.is_some()
                    || mode.grants(|group| group.ghost.is_some())
                    || mode.visual_invisibility.is_some()
                    || mode.body_scale.is_some()
                    || mode.death_explosion.enabled()
                    || mode.suicide
                {
                    return Err(format!(
                        "{}: potato_mine shares the pawn's presentation or detonation with another ability",
                        mode.id
                    ));
                }
            }
            if let Some(launcher) = &mode.grenade_launcher {
                if launcher.shots_per_life == 0
                    || !launcher.cooldown_seconds.is_finite()
                    || launcher.cooldown_seconds < 0.0
                    || !launcher.projectile_speed.is_finite()
                    || launcher.projectile_speed < 1.0
                    || launcher.payloads.is_empty()
                    || launcher.payloads.iter().any(|payload| !payload.validate())
                    || launcher
                        .weapons
                        .iter()
                        .any(|item| !matches!(weapon_slot(item), Some(WeaponSlot::Primary | WeaponSlot::Secondary)))
                {
                    return Err(format!(
                        "{}: grenade_launcher needs firearm item IDs, positive shots and valid weighted payloads",
                        mode.id
                    ));
                }
                if mode.triggers.inspect.is_some() {
                    return Err(format!("{}: grenade_launcher and the Inspect trigger share the same input", mode.id));
                }
            }
            if mode.chicken_pose {
                let conflict = if mode.third_person.is_some() {
                    Some(("third_person", "camera"))
                } else if mode.ghost.is_some() || mode.grants(|group| group.ghost.is_some()) {
                    Some(("ghost", "render state"))
                } else if mode.translucent {
                    Some(("translucent", "render state"))
                } else if mode.autostrafe || mode.grants(|group| group.autostrafe) {
                    Some(("autostrafe", "movement input"))
                } else if mode.ground_reverse.is_some() {
                    Some(("ground_reverse", "movement input"))
                } else {
                    None
                };
                if let Some((other, resource)) = conflict {
                    return Err(format!("{}: chicken_pose and {other} share the player {resource}", mode.id));
                }
            }
            if let Some(third_person) = mode.third_person {
                third_person.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            }
            mode.health_curve.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            mode.health_decay_settings.validate().map_err(|error| format!("{}: {error}", mode.id))?;
            if let Some(ghost) = mode.ghost {
                ghost.validate().map_err(|error| format!("{}: {error}", mode.id))?;
                if mode.translucent {
                    return Err(format!("{}: ghost and translucent cannot be combined", mode.id));
                }
            }
            if !valid_ascii_id(&mode.id) {
                return Err("mode id must contain ASCII letters, digits, '_' or '-'".into());
            }
            if (mode.name.trim().is_empty() && mode.name_key.is_none()) || (mode.description.trim().is_empty() && mode.description_key.is_none()) {
                return Err(format!(
                    "{}: name or name_key and description or description_key must not be empty",
                    mode.id
                ));
            }
            if mode.name.contains(['\r', '\n']) || mode.description.contains(['\r', '\n']) {
                return Err(format!("{}: name and description must each fit one line", mode.id));
            }
            validate_spawn_stats(Some(mode.health), Some(mode.armor)).map_err(|error| format!("{}: {error}", mode.id))?;
            if !valid_movement_multiplier(mode.gravity) {
                return Err(format!("{}: gravity must be finite, positive and at most 10", mode.id));
            }
            if !valid_movement_multiplier(mode.speed) {
                return Err(format!("{}: speed must be finite, positive and at most 10", mode.id));
            }
            crate::recipes::validate(mode).map_err(|error| format!("{}: {error}", mode.id))?;
            if mode.uses_team_conversion()
                && (mode.boss_battle.is_some() || mode.teammates_as_enemies == Some(true) || mode.win_condition != WinCondition::Native)
            {
                return Err(format!(
                    "{}: temporary team conversion requires native T/CT settlement without Boss or FFA team ownership",
                    mode.id
                ));
            }
            if mode.chrono && !mode.taser_charge.is_some_and(|charge| charge > 0.0) {
                return Err(format!("{}: chrono requires positive taser_charge", mode.id));
            }
            if mode.weapon_mode_switch != (mode.chrono && mode.temporal_stasis.is_some()) {
                return Err(format!(
                    "{}: enable weapon_mode_switch exactly when combining chrono and temporal_stasis",
                    mode.id
                ));
            }
            if mode.temporal_stasis.is_some() && !mode.contains_candidate("taser") {
                return Err(format!("{}: temporal_stasis requires a taser equipment candidate", mode.id));
            }
            if mode.taser_charge.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: taser charge must be finite and non-negative", mode.id));
            }
            if mode.taser_charge.is_some() && !mode.contains_candidate("taser") {
                return Err(format!("{}: taser charge requires a taser equipment candidate", mode.id));
            }
            if mode.friction.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: friction must be finite and non-negative", mode.id));
            }
            if mode.time_scale.is_some_and(|value| !value.is_finite() || value <= 0.0) {
                return Err(format!("{}: time scale must be finite and positive", mode.id));
            }
            if mode.ground_acceleration.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: ground acceleration must be finite and non-negative", mode.id));
            }
            if mode.ground_reverse.is_some_and(|value| !value.is_finite() || value <= 0.0) {
                return Err(format!("{}: ground reverse acceleration must be finite and positive", mode.id));
            }
            if mode.ground_reverse.is_some() && mode.ground_acceleration.is_some_and(|value| value != 0.0) {
                return Err(format!(
                    "{}: ground_reverse requires zero global ground_acceleration; clear it or set it to zero",
                    mode.id
                ));
            }
            validate_recoil_impulse_range(mode.recoil_impulse).map_err(|error| format!("{}: {error}", mode.id))?;
            validate_fire_rate(mode.fire_rate).map_err(|error| format!("{}: {error}", mode.id))?;
            if mode.recoil_view.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: view recoil must be finite and non-negative", mode.id));
            }
            if mode.view_punch_decay.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: view-punch decay must be finite and non-negative", mode.id));
            }
            if mode.fov.is_some_and(|value| !(1..=179).contains(&value)) {
                return Err(format!("{}: FOV must be between 1 and 179", mode.id));
            }
            if mode.bomb.as_ref().is_some_and(|bomb| {
                matches!(bomb.plant_time, PlantTime::Seconds(seconds) if !seconds.is_finite() || seconds < 0.0)
                    || [bomb.explode_time, bomb.defuse_kit_time, bomb.defuse_time]
                        .iter()
                        .any(|value| !value.is_finite() || *value < 0.0)
            }) {
                return Err(format!("{}: bomb times must be finite and non-negative", mode.id));
            }
            if let Some(bomb) = mode.bomb.as_ref()
                && let Some(carrier) = bomb.carrier_chicken
                && (bomb.kind != BombKind::Native || !carrier.on_carrier_death.has_outcome())
            {
                return Err(format!(
                    "{}: bomb.carrier_chicken requires kind=native and at least one nonzero death weight",
                    mode.id
                ));
            }
            if matches!(mode.self_damage, Some(SelfDamage::Native { amount }) if !amount.is_finite() || amount < 0.0)
                || mode.reflect_damage.is_some_and(|value| !value.is_finite() || value < 0.0)
            {
                return Err(format!("{}: self and reflected damage must be finite and non-negative", mode.id));
            }
            if mode.friendly_fire_scale.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: friendly fire scale must be finite and nonnegative", mode.id));
            }
            if mode.fall_damage_scale.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: fall damage scale must be finite and non-negative", mode.id));
            }
            if mode.bounce.is_some_and(|value| !value.is_finite()) {
                return Err(format!("{}: bounce must be finite", mode.id));
            }
            if mode.buy_time.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(format!("{}: buy time must be finite and non-negative", mode.id));
            }
            if mode
                .money_income
                .is_some_and(|income| !income.interval.is_finite() || income.interval <= 0.0 || income.amount == 0)
            {
                return Err(format!("{}: money income needs a positive finite interval and positive amount", mode.id));
            }
            if mode.dodgeball && !mode.contains_candidate("decoy") {
                return Err(format!("{}: dodgeball requires decoy equipment", mode.id));
            }
            if mode.throwing_knives && mode.give_knife.recipients() == TeamFilter::None {
                return Err(format!("{}: throwing knives require a configured knife recipient", mode.id));
            }
            if let Some(fan) = mode.knife_fan
                && (!(1..=16).contains(&fan.knives) || !fan.cooldown_seconds.is_finite() || fan.cooldown_seconds < 0.0)
            {
                return Err(format!("{}: knife_fan requires 1–16 knives and a finite cooldown_seconds >= 0", mode.id));
            }
            if mode.replenish.iter().any(|kind| !mode.contains_candidate(kind.item_id())) {
                return Err(format!("{}: replenishment requires each grenade in the equipment candidates", mode.id));
            }
            if mode
                .respawn
                .is_some_and(|respawn| respawn.team == TeamFilter::None || !respawn.timing.valid())
            {
                return Err(format!(
                    "{}: respawn requires a team and a finite delay >= 0 or wave interval > 0",
                    mode.id
                ));
            }
            if mode.win_condition == WinCondition::TeamDeathmatch && mode.teammates_as_enemies == Some(true) {
                return Err(format!("{}: team deathmatch cannot be combined with teammates as enemies", mode.id));
            }
            if mode.football.is_some() && mode.win_condition != WinCondition::Native {
                return Err(format!("{}: football requires native win conditions", mode.id));
            }
        }
        if let Some(warmup) = &self.warmup {
            if warmup.mode.win_condition != WinCondition::Native {
                return Err("warmup: win_condition is only available in formal rounds".into());
            }
            if warmup.mode.round_respawn != RoundRespawn::Disabled {
                return Err("warmup: use respawn instead of formal round_respawn".into());
            }
        }
        if !self.modes.iter().any(|mode| mode.enabled) {
            return Err("enabled mode pool is empty".into());
        }
        Ok(())
    }
}
