// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub(super) use super::{abilities::*, combat::*, economy::*, loadout::*, movement::*, rules::*, stats::*, visual::*};
pub(super) use crate::*;
pub(super) use serde::Deserialize;
pub(super) use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(crate) enum OptionalOverride<T> {
    Clear(bool),
    Value(T),
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for OptionalOverride<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        super::load::deserialize_override(deserializer)
    }
}

/// Missing fields skip deserialization; explicit null is handled by the leaf type.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leaf<T>(pub(crate) Option<T>);
impl<T> Default for Leaf<T> {
    fn default() -> Self {
        Self(None)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Leaf<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(|value| Self(Some(value)))
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for Leaf<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        T::schema_name()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }
    fn inline_schema() -> bool {
        T::inline_schema()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        T::json_schema(generator)
    }
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = super::schema::mode_labels))]
pub(super) struct ModeInput {
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "^[A-Za-z0-9_-]+$")))]
    pub(super) id: String,
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) name: Leaf<String>,
    #[serde(default)]
    pub(super) description: Leaf<String>,
    #[serde(default)]
    pub(super) name_key: Leaf<String>,
    #[serde(default)]
    pub(super) description_key: Leaf<String>,
    #[serde(default)]
    pub(super) mutators: super::mutators::MutatorsInput,
    #[serde(default)]
    pub(super) round_bgm_cue: Leaf<OptionalOverride<String>>,
    #[serde(default)]
    pub(super) loadout: LoadoutInput,
    #[serde(default)]
    pub(super) stats: StatsInput,
    #[serde(default)]
    pub(super) combat: CombatInput,
    #[serde(default)]
    pub(super) movement: MovementInput,
    #[serde(default)]
    pub(super) economy: EconomyInput,
    #[serde(default)]
    pub(super) rules: RulesInput,
    #[serde(default)]
    pub(super) visual: VisualInput,
    #[serde(default)]
    pub(super) abilities: AbilitiesInput,
    /// Named recipes, each with one or more selectable branches. Set false or null to clear inherited settings.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::recipe_map))]
    pub(super) recipes: Leaf<OptionalOverride<Recipes>>,
    /// Events that run recipes and track cooldowns and uses per life. Set false or null to clear inherited settings.
    #[serde(default)]
    pub(super) triggers: Leaf<OptionalOverride<Triggers>>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct DefaultsInput {
    #[serde(default)]
    pub(super) mutators: super::mutators::MutatorsInput,
    #[serde(default)]
    pub(super) round_bgm_cue: Leaf<OptionalOverride<String>>,
    #[serde(default)]
    pub(super) loadout: LoadoutInput,
    #[serde(default)]
    pub(super) stats: StatsInput,
    #[serde(default)]
    pub(super) combat: CombatInput,
    #[serde(default)]
    pub(super) movement: MovementInput,
    #[serde(default)]
    pub(super) economy: EconomyInput,
    #[serde(default)]
    pub(super) rules: RulesInput,
    #[serde(default)]
    pub(super) visual: VisualInput,
    #[serde(default)]
    pub(super) abilities: AbilitiesInput,
    /// Named recipes, each with one or more selectable branches. Set false or null to clear inherited settings.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::recipe_map))]
    pub(super) recipes: Leaf<OptionalOverride<Recipes>>,
    /// Events that run recipes and track cooldowns and uses per life. Set false or null to clear inherited settings.
    #[serde(default)]
    pub(super) triggers: Leaf<OptionalOverride<Triggers>>,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = super::schema::warmup_constraints))]
pub(super) struct WarmupInput {
    #[serde(default)]
    pub(super) enabled: Leaf<bool>,
    #[serde(default)]
    pub(super) round_bgm_cue: Leaf<OptionalOverride<String>>,
    #[serde(default)]
    pub(super) loadout: LoadoutInput,
    #[serde(default)]
    pub(super) stats: StatsInput,
    #[serde(default)]
    pub(super) combat: CombatInput,
    #[serde(default)]
    pub(super) movement: MovementInput,
    #[serde(default)]
    pub(super) economy: EconomyInput,
    #[serde(default)]
    pub(super) rules: RulesInput,
    #[serde(default)]
    pub(super) visual: VisualInput,
    #[serde(default)]
    pub(super) abilities: AbilitiesInput,
    /// Named recipes, each with one or more selectable branches. Set false or null to clear inherited settings.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::recipe_map))]
    pub(super) recipes: Leaf<OptionalOverride<Recipes>>,
    /// Events that run recipes and track cooldowns and uses per life. Set false or null to clear inherited settings.
    #[serde(default)]
    pub(super) triggers: Leaf<OptionalOverride<Triggers>>,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct MainInput {
    #[serde(default, rename = "$schema")]
    pub(super) _schema: Leaf<String>,
    #[serde(default)]
    pub(super) logging: LoggingConfig,
    #[serde(default)]
    pub(super) hostage_rescue_compat: Leaf<bool>,
    #[serde(default)]
    pub(super) prices: CashPrices,
    pub(super) chicken: Option<ChickenInput>,
    pub(super) healthshot: Option<HealthshotInput>,
    /// Settings for the personal night vision command, or false to disable it.
    #[serde(default)]
    pub(super) night_vision: Leaf<NightVisionInput>,
    pub(super) boss_abilities: Option<BTreeMap<String, AbilityGroupInput>>,
    #[serde(default)]
    pub(super) defaults: DefaultsInput,
    #[serde(default)]
    pub(super) weapon_groups: BTreeMap<String, Vec<String>>,
    /// Named pools of distinct round mutators.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = super::mutators::pool_schema))]
    pub(super) mutator_pools: super::mutators::MutatorPools,
    pub(super) warmup: Option<WarmupInput>,
    #[serde(default)]
    pub(super) modes: Vec<ModeInput>,
    #[serde(default)]
    pub(super) i18n: I18nInput,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct I18nInput {
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "^[A-Za-z][A-Za-z0-9]*([-_][A-Za-z0-9]+)*$")))]
    pub(super) default_language: String,
}

impl Default for I18nInput {
    fn default() -> Self {
        Self {
            default_language: "zh-CN".into(),
        }
    }
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct FragmentObject {
    #[serde(default, rename = "$schema")]
    pub(super) _schema: Leaf<String>,
    pub(super) modes: Vec<ModeInput>,
}
/// A fragment contains only modes; globals live in the main document.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(untagged))]
pub(super) enum ModeFragmentInput {
    Array(Vec<ModeInput>),
    Object(FragmentObject),
}

impl<'de> Deserialize<'de> for ModeFragmentInput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{self, value};
        struct Fragment;
        impl<'de> de::Visitor<'de> for Fragment {
            type Value = ModeFragmentInput;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of modes or a fragment object")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, array: A) -> Result<Self::Value, A::Error> {
                Vec::deserialize(value::SeqAccessDeserializer::new(array)).map(ModeFragmentInput::Array)
            }
            fn visit_map<A: de::MapAccess<'de>>(self, object: A) -> Result<Self::Value, A::Error> {
                FragmentObject::deserialize(value::MapAccessDeserializer::new(object)).map(ModeFragmentInput::Object)
            }
        }
        deserializer.deserialize_any(Fragment)
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct ModeSettings {
    pub(super) id: Option<String>,
    pub(super) enabled: Option<bool>,
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) name_key: Option<String>,
    pub(super) description_key: Option<String>,
    pub(super) round_bgm_cue: Option<OptionalOverride<String>>,
    pub(super) weapons: Option<WeaponLoadoutInput>,
    pub(super) damage: DamageInput,
    pub(super) health: Option<AttributeValue<i32>>,
    pub(super) armor: Option<AttributeValue<i32>>,
    pub(super) gravity: Option<f32>,
    pub(super) speed: Option<f32>,
    pub(super) helmet: Option<HelmetValue>,
    pub(super) clear_weapons: Option<TeamFilter>,
    pub(super) give_weapons: Option<TeamFilter>,
    pub(super) give_knife: Option<KnifeAllocation>,
    pub(super) color: Option<OptionalOverride<[u8; 3]>>,
    pub(super) headshots: Option<Headshots>,
    pub(super) helmet_headshot_block_percent: Option<u8>,
    pub(super) ammo: Option<Ammo>,
    pub(super) self_damage: Option<OptionalOverride<SelfDamageInput>>,
    pub(super) taser_charge: Option<OptionalOverride<f32>>,
    pub(super) chrono: Option<bool>,
    pub(super) weapon_mode_switch: Option<bool>,
    pub(super) temporal_stasis: Option<OptionalOverride<TemporalStasisInput>>,
    pub(super) temporal_rewind: Option<OptionalOverride<TemporalRewind>>,
    pub(super) spatial_transfer: Option<OptionalOverride<SpatialTransfer>>,
    pub(super) target_control: Option<OptionalOverride<TargetControl>>,
    pub(super) temporary_chicken: Option<OptionalOverride<TimedAbility>>,
    pub(super) world_chicken: Option<OptionalOverride<WorldChicken>>,
    pub(super) body_scale: Option<OptionalOverride<crate::BodyScale>>,
    pub(super) view_turn: Option<OptionalOverride<crate::ViewTurn>>,
    pub(super) temporary_team_conversion: Option<OptionalOverride<TimedAbility>>,
    pub(super) visual_invisibility: Option<OptionalOverride<TimedAbility>>,
    pub(super) recipes: Option<OptionalOverride<Recipes>>,
    pub(super) triggers: Option<OptionalOverride<Triggers>>,
    pub(super) knife_bullet_parry: Option<OptionalOverride<KnifeBulletParry>>,
    pub(super) weapon_charge: Option<OptionalOverride<WeaponChargeInput>>,
    pub(super) bunnyhop: Option<Option<bool>>,
    pub(super) autostrafe: Option<bool>,
    pub(super) friction: Option<OptionalOverride<f32>>,
    pub(super) time_scale: Option<OptionalOverride<f32>>,
    pub(super) ground_acceleration: Option<OptionalOverride<f32>>,
    pub(super) ground_reverse: Option<OptionalOverride<f32>>,
    pub(super) player_ground_as_world: Option<bool>,
    pub(super) no_spread: Option<Option<bool>>,
    pub(super) recoil_view: Option<OptionalOverride<f32>>,
    pub(super) recoil_impulse: Option<OptionalOverride<f32>>,
    pub(super) fire_rate: Option<OptionalOverride<f64>>,
    pub(super) view_punch_decay: Option<OptionalOverride<f32>>,
    pub(super) fast_switch: Option<bool>,
    pub(super) replenish: Option<Vec<GrenadeKind>>,
    pub(super) suicide: Option<bool>,
    pub(super) death_explosion: Option<DeathExplosion>,
    pub(super) boss_evolution: Option<BossModeInput<BossEvolutionSettings>>,
    pub(super) boss_battle: Option<BossModeInput<BossBattleSettings>>,
    pub(super) kill_loadout: Option<OptionalOverride<KillLoadoutInput>>,
    pub(super) lifesteal: Option<bool>,
    pub(super) reflect_damage: Option<OptionalOverride<f32>>,
    pub(super) energy_shield: Option<bool>,
    pub(super) spawn_protection: Option<bool>,
    pub(super) kill_protection: Option<bool>,
    pub(super) translucent: Option<bool>,
    pub(super) delayed_damage: Option<bool>,
    pub(super) win_condition: Option<WinCondition>,
    pub(super) bomb: Option<OptionalOverride<BombInput>>,
    pub(super) block_c4_plant: Option<bool>,
    pub(super) dodgeball: Option<bool>,
    pub(super) throwing_knives: Option<bool>,
    pub(super) knife_fan: Option<OptionalOverride<KnifeFan>>,
    pub(super) no_scope: Option<bool>,
    pub(super) fov: Option<OptionalOverride<i32>>,
    pub(super) hide_hud: Option<Vec<HudElement>>,
    pub(super) health_damage: Option<bool>,
    pub(super) health_speed: Option<bool>,
    pub(super) health_decay: Option<bool>,
    pub(super) health_curve: Option<HealthCurveInput>,
    pub(super) health_decay_settings: Option<HealthDecayInput>,
    pub(super) self_push: Option<SelfPush>,
    pub(super) periodic_speed: Option<PeriodicSettingInput>,
    pub(super) periodic_gravity: Option<PeriodicSettingInput>,
    pub(super) c4_count: Option<OptionalOverride<u8>>,
    pub(super) c4_buy: Option<bool>,
    pub(super) round_respawn: Option<RoundRespawn>,
    pub(super) hide_player_identification: Option<Option<bool>>,
    pub(super) respawn: Option<OptionalOverride<RespawnInput>>,
    pub(super) buy_time: Option<Option<f32>>,
    pub(super) buy_limit: Option<Option<u32>>,
    pub(super) round_money_floor: Option<OptionalOverride<u32>>,
    pub(super) money_income: Option<OptionalOverride<MoneyIncome>>,
    pub(super) buy_access: Option<OptionalOverride<TeamFilter>>,
    pub(super) buy_anywhere: Option<OptionalOverride<TeamFilter>>,
    pub(super) no_team_flash: Option<bool>,
    pub(super) friendly_fire_scale: Option<Option<f32>>,
    pub(super) explosive_bullets: Option<OptionalOverride<ExplosiveBulletsInput>>,
    pub(super) friendly_fire_heal: Option<OptionalOverride<FriendlyFireHealInput>>,
    pub(super) inferno_damage: Option<OptionalOverride<f32>>,
    pub(super) teamkill_limit: Option<OptionalOverride<u32>>,
    pub(super) hegrenade_impulse: Option<OptionalOverride<HeGrenadeImpulseInput>>,
    pub(super) proximity_fuse: Option<OptionalOverride<ProximityFuseInput>>,
    pub(super) wall_hang: Option<bool>,
    pub(super) grapple: Option<OptionalOverride<GrappleInput>>,
    pub(super) grenade_guidance: Option<OptionalOverride<GrenadeGuidanceInput>>,
    pub(super) random_grenade_fuse: Option<OptionalOverride<RandomGrenadeFuseSettings>>,
    pub(super) grenade_rain: Option<OptionalOverride<GrenadeRainInput>>,
    pub(super) wood_build: Option<OptionalOverride<WoodBuild>>,
    pub(super) football: Option<OptionalOverride<FootballInput>>,
    pub(super) reload_sync: Option<bool>,
    pub(super) allow_full_magazine_reload: Option<bool>,
    pub(super) teammates_as_enemies: Option<Option<bool>>,
    pub(super) random_spawn: Option<Option<TeamFilter>>,
    pub(super) drop_weapons: Option<Option<bool>>,
    pub(super) drop_grenades: Option<Option<bool>>,
    pub(super) shoot_dropped_grenades: Option<Option<bool>>,
    pub(super) fall_damage_scale: Option<Option<f32>>,
    pub(super) bounce: Option<OptionalOverride<f32>>,
    pub(super) chicken_pose: Option<bool>,
    pub(super) potato_mine: Option<OptionalOverride<PotatoMine>>,
    pub(super) grenade_launcher: Option<OptionalOverride<GrenadeLauncher>>,
    pub(super) ordinary_chickens: Option<bool>,
    pub(super) chicken_eating: Option<Option<bool>>,
    pub(super) regeneration: Option<OptionalOverride<RegenerationInput>>,
    pub(super) chicken_aura: Option<OptionalOverride<ChickenAuraInput>>,
    pub(super) medical_smoke: Option<bool>,
    pub(super) trampoline: Option<bool>,
    pub(super) healing_cap_base_multiple: Option<f32>,
    pub(super) dont_stop: Option<OptionalOverride<DontStopInput>>,
    pub(super) hot_floor: Option<OptionalOverride<HotFloorInput>>,
    pub(super) weapon_on_fire: Option<OptionalOverride<WeaponOnFireInput>>,
    pub(super) long_flash: Option<OptionalOverride<LongFlashInput>>,
    pub(super) big_head: Option<OptionalOverride<BigHeadInput>>,
    pub(super) ghost: Option<OptionalOverride<GhostInput>>,
    pub(super) afterburn: Option<OptionalOverride<AfterburnInput>>,
    pub(super) third_person: Option<OptionalOverride<ThirdPersonInput>>,
    pub(super) world_scale: WorldScaleInput,
}
impl From<DefaultsInput> for ModeSettings {
    fn from(wire: DefaultsInput) -> Self {
        Self {
            round_bgm_cue: wire.round_bgm_cue.0,
            weapons: wire.loadout.weapons.0,
            damage: wire.combat.damage,
            health: wire.stats.health.0,
            armor: wire.stats.armor.0,
            gravity: wire.movement.gravity.0,
            speed: wire.movement.speed.0,
            helmet: wire.stats.helmet.0,
            clear_weapons: wire.loadout.clear_weapons.0,
            give_weapons: wire.loadout.give_weapons.0,
            give_knife: wire.loadout.give_knife.0,
            color: wire.visual.color.0,
            headshots: wire.combat.headshots.0,
            helmet_headshot_block_percent: wire.combat.helmet_headshot_block_percent.0,
            ammo: wire.loadout.ammo.0,
            self_damage: wire.combat.self_damage.0,
            taser_charge: wire.combat.taser_charge.0,
            chrono: wire.abilities.chrono.0,
            weapon_mode_switch: wire.abilities.weapon_mode_switch.0,
            temporal_stasis: wire.abilities.temporal_stasis.0,
            temporal_rewind: wire.abilities.temporal_rewind.0,
            spatial_transfer: wire.abilities.spatial_transfer.0,
            target_control: wire.abilities.target_control.0,
            temporary_chicken: wire.abilities.temporary_chicken.0,
            world_chicken: wire.abilities.world_chicken.0,
            body_scale: wire.abilities.body_scale.0,
            view_turn: wire.abilities.view_turn.0,
            temporary_team_conversion: wire.abilities.temporary_team_conversion.0,
            visual_invisibility: wire.abilities.visual_invisibility.0,
            recipes: wire.recipes.0,
            triggers: wire.triggers.0,
            knife_bullet_parry: wire.abilities.knife_bullet_parry.0,
            weapon_charge: wire.abilities.weapon_charge.0,
            bunnyhop: wire.movement.bunnyhop.0,
            autostrafe: wire.movement.autostrafe.0,
            friction: wire.movement.friction.0,
            time_scale: wire.movement.time_scale.0,
            ground_acceleration: wire.movement.ground_acceleration.0,
            ground_reverse: wire.movement.ground_reverse.0,
            player_ground_as_world: wire.movement.player_ground_as_world.0,
            no_spread: wire.combat.recoil.no_spread.0,
            recoil_view: wire.combat.recoil.view_scale.0,
            recoil_impulse: wire.combat.recoil.impulse_scale.0,
            fire_rate: wire.combat.fire_rate.0,
            view_punch_decay: wire.combat.recoil.view_punch_decay.0,
            fast_switch: wire.loadout.fast_switch.0,
            replenish: wire.loadout.replenish.0,
            suicide: wire.abilities.suicide.0,
            death_explosion: wire.abilities.death_explosion.0,
            boss_evolution: wire
                .abilities
                .boss_evolution
                .0
                .map(|value| value.unwrap_or(BossModeInput::Enabled(false))),
            boss_battle: wire.abilities.boss_battle.0.map(|value| value.unwrap_or(BossModeInput::Enabled(false))),
            kill_loadout: wire.loadout.kill_loadout.0,
            lifesteal: wire.combat.lifesteal.0,
            reflect_damage: wire.combat.reflect_damage.0,
            energy_shield: wire.combat.energy_shield.0,
            spawn_protection: wire.combat.spawn_protection.0,
            kill_protection: wire.combat.kill_protection.0,
            translucent: wire.visual.translucent.0,
            delayed_damage: wire.combat.delayed_damage.0,
            win_condition: wire.rules.win_condition.0,
            bomb: wire.rules.bomb.0,
            block_c4_plant: wire.rules.block_c4_plant.0,
            dodgeball: wire.abilities.dodgeball.0,
            throwing_knives: wire.abilities.throwing_knives.0,
            knife_fan: wire.abilities.knife_fan.0,
            no_scope: wire.combat.no_scope.0,
            fov: wire.visual.fov.0,
            hide_hud: wire.visual.hide_hud.0,
            health_damage: wire.stats.health_damage.0,
            health_speed: wire.stats.health_speed.0,
            health_decay: wire.stats.health_decay.0,
            health_curve: wire.stats.health_curve.0,
            health_decay_settings: wire.stats.health_decay_settings.0,
            self_push: wire.movement.self_push.0,
            periodic_speed: wire
                .movement
                .periodic_speed
                .0
                .map(|value| value.unwrap_or(PeriodicSettingInput::Enabled(false))),
            periodic_gravity: wire
                .movement
                .periodic_gravity
                .0
                .map(|value| value.unwrap_or(PeriodicSettingInput::Enabled(false))),
            c4_count: wire.rules.c4_count.0,
            c4_buy: wire.economy.c4_buy.0,
            round_respawn: wire.rules.round_respawn.0,
            hide_player_identification: wire.visual.hide_player_identification.0,
            respawn: wire.rules.respawn.0,
            buy_time: wire.economy.buy_time.0,
            buy_limit: wire.economy.buy_limit.0,
            round_money_floor: wire.economy.round_money_floor.0,
            money_income: wire.economy.money_income.0,
            buy_access: wire.economy.buy_access.0,
            buy_anywhere: wire.economy.buy_anywhere.0,
            no_team_flash: wire.combat.no_team_flash.0,
            friendly_fire_scale: wire.combat.friendly_fire_scale.0,
            explosive_bullets: wire.abilities.explosive_bullets.0,
            friendly_fire_heal: wire.abilities.friendly_fire_heal.0,
            inferno_damage: wire.combat.inferno_damage.0,
            teamkill_limit: wire.combat.teamkill_limit.0,
            hegrenade_impulse: wire.abilities.hegrenade_impulse.0,
            proximity_fuse: wire.abilities.proximity_fuse.0,
            wall_hang: wire.movement.wall_hang.0,
            grapple: wire.movement.grapple.0,
            grenade_guidance: wire.abilities.grenade_guidance.0,
            random_grenade_fuse: wire.abilities.random_grenade_fuse.0,
            grenade_rain: wire.abilities.grenade_rain.0,
            wood_build: wire.abilities.wood_build.0,
            football: wire.abilities.football.0,
            reload_sync: wire.loadout.reload_sync.0,
            allow_full_magazine_reload: wire.loadout.allow_full_magazine_reload.0,
            teammates_as_enemies: wire.rules.teammates_as_enemies.0,
            random_spawn: wire.rules.random_spawn.0,
            drop_weapons: wire.loadout.drop_weapons.0,
            drop_grenades: wire.loadout.drop_grenades.0,
            shoot_dropped_grenades: wire.combat.shoot_dropped_grenades.0,
            fall_damage_scale: wire.combat.fall_damage_scale.0,
            bounce: wire.movement.bounce.0,
            chicken_pose: wire.abilities.chicken_pose.0,
            potato_mine: wire.abilities.potato_mine.0,
            grenade_launcher: wire.abilities.grenade_launcher.0,
            ordinary_chickens: wire.rules.ordinary_chickens.0,
            chicken_eating: wire.abilities.chicken_eating.0,
            regeneration: wire.abilities.regeneration.0,
            chicken_aura: wire.abilities.chicken_aura.0,
            medical_smoke: wire.abilities.medical_smoke.0,
            trampoline: wire.movement.trampoline.0,
            healing_cap_base_multiple: wire.stats.healing_cap_base_multiple.0,
            dont_stop: wire.abilities.dont_stop.0,
            hot_floor: wire.abilities.hot_floor.0,
            weapon_on_fire: wire.abilities.weapon_on_fire.0,
            long_flash: wire.abilities.long_flash.0,
            big_head: wire.abilities.big_head.0,
            ghost: wire.visual.ghost.0,
            afterburn: wire.abilities.afterburn.0,
            third_person: wire.visual.third_person.0,
            world_scale: wire.visual.world_scale,
            ..Self::default()
        }
    }
}
impl From<ModeInput> for ModeSettings {
    fn from(wire: ModeInput) -> Self {
        Self {
            id: Some(wire.id),
            enabled: Some(wire.enabled),
            name: wire.name.0,
            description: wire.description.0,
            name_key: wire.name_key.0,
            description_key: wire.description_key.0,
            ..DefaultsInput {
                round_bgm_cue: wire.round_bgm_cue,
                loadout: wire.loadout,
                stats: wire.stats,
                combat: wire.combat,
                movement: wire.movement,
                economy: wire.economy,
                rules: wire.rules,
                visual: wire.visual,
                abilities: wire.abilities,
                mutators: Default::default(),
                recipes: wire.recipes,
                triggers: wire.triggers,
            }
            .into()
        }
    }
}
impl From<WarmupInput> for ModeSettings {
    fn from(wire: WarmupInput) -> Self {
        Self {
            enabled: wire.enabled.0,
            ..DefaultsInput {
                round_bgm_cue: wire.round_bgm_cue,
                loadout: wire.loadout,
                stats: wire.stats,
                combat: wire.combat,
                movement: wire.movement,
                economy: wire.economy,
                rules: wire.rules,
                visual: wire.visual,
                abilities: wire.abilities,
                mutators: Default::default(),
                recipes: wire.recipes,
                triggers: wire.triggers,
            }
            .into()
        }
    }
}
