// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl WarmupInput {
    pub(super) fn into_config(self, weapon_groups: &BTreeMap<String, Vec<String>>) -> Result<WarmupConfig, String> {
        let mut mode = ModeSettings::from(self);
        if matches!(mode.potato_mine, Some(OptionalOverride::Value(_))) {
            return Err("warmup: potato_mine requires a competitive round".into());
        }
        if mode.death_explosion.is_some_and(DeathExplosion::enabled) {
            return Err("warmup: death_explosion requires a competitive round".into());
        }
        if mode.chrono == Some(true)
            || mode.weapon_mode_switch == Some(true)
            || matches!(mode.temporal_stasis, Some(OptionalOverride::Value(_)))
            || matches!(mode.temporal_rewind, Some(OptionalOverride::Value(_)))
        {
            return Err("Temporal capabilities require a live round and are not available in warmup".into());
        }
        if matches!(mode.spatial_transfer, Some(OptionalOverride::Value(_)))
            || matches!(mode.target_control, Some(OptionalOverride::Value(_)))
            || matches!(mode.temporary_chicken, Some(OptionalOverride::Value(_)))
            || matches!(mode.world_chicken, Some(OptionalOverride::Value(_)))
            || matches!(mode.body_scale, Some(OptionalOverride::Value(_)))
            || matches!(mode.view_turn, Some(OptionalOverride::Value(_)))
            || matches!(mode.temporary_team_conversion, Some(OptionalOverride::Value(_)))
            || matches!(mode.visual_invisibility, Some(OptionalOverride::Value(_)))
            || matches!(mode.recipes, Some(OptionalOverride::Value(_)))
            || matches!(mode.triggers, Some(OptionalOverride::Value(_)))
        {
            return Err("recipe abilities, recipes and triggers require a live round and are not available in warmup".into());
        }
        if mode.boss_evolution.is_some() || mode.boss_battle.is_some() {
            return Err("Boss modes require a competitive round".into());
        }
        if matches!(mode.football, Some(OptionalOverride::Value(_))) {
            return Err("football requires a live round and is not available in warmup".into());
        }
        if mode.give_knife.is_some_and(KnifeAllocation::has_extras) {
            return Err("warmup.give_knife cannot create extra ground knives".into());
        }
        let enabled = mode.enabled.unwrap_or(true);
        mode.id = Some("warmup".into());
        mode.enabled = Some(true);
        mode.name_key = Some("warmup.name".into());
        mode.description_key = Some("warmup.description".into());
        // Preserve the original warmup defaults, independently of [defaults].
        let defaults = ModeSettings {
            health: Some(AttributeValue::Fixed(100)),
            armor: Some(AttributeValue::Fixed(100)),
            clear_weapons: Some(TeamFilter::All),
            give_weapons: Some(TeamFilter::All),
            give_knife: Some(TeamFilter::All.into()),
            ammo: Some(Ammo::Reserve),
            fast_switch: Some(true),
            self_push: Some(SelfPush::Preference(true)),
            respawn: Some(OptionalOverride::Value(RespawnInput {
                team: Some(TeamFilter::All),
                delay_seconds: Some(1.0),
                wave_seconds: None,
            })),
            ..ModeSettings::default()
        };
        let mode = mode.into_mode(&defaults, weapon_groups)?;
        if mode
            .big_head
            .is_some_and(|settings| matches!(settings.target, crate::BigHeadTarget::Solo { .. }))
        {
            return Err("warmup: big_head solo target requires a competitive round".into());
        }
        Ok(WarmupConfig { enabled, mode })
    }
}

fn choose_periodic(
    mode: Option<PeriodicSettingInput>,
    defaults: Option<PeriodicSettingInput>,
    name: &str,
) -> Result<Option<PeriodicSetting>, String> {
    mode.or(defaults).map(|setting| setting.resolve(name)).transpose().map(Option::flatten)
}

pub(super) fn equipment_input_error(owner: &str, item: &str) -> String {
    if item == "knife" || item == "weapon_knife" {
        return format!("{owner}: knife is configured separately from equipment; use give_knife");
    }
    if let Some(id) = item.strip_prefix("weapon_")
        && item_classname(id).is_some()
    {
        return format!("{owner}: use canonical item ID '{id}' without the 'weapon_' prefix");
    }
    format!("{owner}: equipment item '{item}' is not in the supported CS2 item whitelist")
}

pub(super) fn supported_equipment_id(item: &str) -> bool {
    weapon_slot(item).is_some() && item != "knife"
}

fn choose<T>(mode: Option<T>, defaults: Option<T>, fallback: T) -> T {
    mode.or(defaults).unwrap_or(fallback)
}

pub(crate) fn valid_movement_multiplier(value: f32) -> bool {
    value.is_finite() && value > 0.0 && value <= 10.0
}

pub(crate) fn choose_optional<T>(mode: Option<OptionalOverride<T>>, defaults: Option<OptionalOverride<T>>, name: &str) -> Result<Option<T>, String> {
    fn apply<T>(setting: OptionalOverride<T>, name: &str) -> Result<Option<T>, String> {
        match setting {
            OptionalOverride::Value(value) => Ok(Some(value)),
            OptionalOverride::Clear(false) => Ok(None),
            OptionalOverride::Clear(true) => Err(format!("{name}: only false clears an optional setting")),
        }
    }
    match mode {
        Some(setting) => apply(setting, name),
        None => defaults.map_or(Ok(None), |setting| apply(setting, name)),
    }
}

fn merge_ghost(mode: Option<OptionalOverride<GhostInput>>, defaults: Option<OptionalOverride<GhostInput>>) -> Result<Option<GhostSettings>, String> {
    fn apply(setting: Option<OptionalOverride<GhostInput>>, base: Option<GhostSettings>) -> Result<Option<GhostSettings>, String> {
        match setting {
            None => Ok(base),
            Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("ghost: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(input)) => Ok(Some(input.resolve(base.unwrap_or_default()))),
        }
    }

    let base = apply(defaults, None)?;
    apply(mode, base)
}

fn merge_afterburn(
    mode: Option<OptionalOverride<AfterburnInput>>,
    defaults: Option<OptionalOverride<AfterburnInput>>,
) -> Result<Option<AfterburnSettings>, String> {
    fn apply(setting: Option<OptionalOverride<AfterburnInput>>, base: Option<AfterburnSettings>) -> Result<Option<AfterburnSettings>, String> {
        match setting {
            None => Ok(base),
            Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("afterburn: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(input)) => Ok(Some(input.resolve(base.unwrap_or_default())?)),
        }
    }
    apply(mode, apply(defaults, None)?)
}

pub(crate) fn merge_ability<T, S>(
    mode: Option<OptionalOverride<T>>,
    defaults: Option<OptionalOverride<T>>,
    name: &str,
    resolve: impl Fn(T, Option<S>) -> S,
) -> Result<Option<S>, String> {
    fn resolve_default<T, S>(setting: Option<OptionalOverride<T>>, name: &str, resolve: &impl Fn(T, Option<S>) -> S) -> Result<Option<S>, String> {
        match setting {
            None | Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err(format!("{name}: only false clears an optional setting")),
            Some(OptionalOverride::Value(input)) => Ok(Some(resolve(input, None))),
        }
    }

    let inherited = resolve_default(defaults, name, &resolve)?;
    match mode {
        None => Ok(inherited),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err(format!("{name}: only false clears an optional setting")),
        Some(OptionalOverride::Value(input)) => Ok(Some(resolve(input, inherited))),
    }
}

pub(crate) fn merge_ability_result<T, S>(
    mode: Option<OptionalOverride<T>>,
    defaults: Option<OptionalOverride<T>>,
    name: &str,
    resolve: impl Fn(T, Option<S>) -> Result<S, String>,
) -> Result<Option<S>, String> {
    fn resolve_input<T, S>(input: T, base: Option<S>, name: &str, resolve: &impl Fn(T, Option<S>) -> Result<S, String>) -> Result<Option<S>, String> {
        resolve(input, base).map(Some).map_err(|error| format!("{name}: {error}"))
    }
    let inherited = match defaults {
        None | Some(OptionalOverride::Clear(false)) => None,
        Some(OptionalOverride::Clear(true)) => return Err(format!("{name}: only false clears an optional setting")),
        Some(OptionalOverride::Value(input)) => resolve_input(input, None, name, &resolve)?,
    };
    match mode {
        None => Ok(inherited),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err(format!("{name}: only false clears an optional setting")),
        Some(OptionalOverride::Value(input)) => resolve_input(input, inherited, name, &resolve),
    }
}

fn merge_friendly_fire_heal(
    mode: Option<OptionalOverride<FriendlyFireHealInput>>,
    defaults: Option<OptionalOverride<FriendlyFireHealInput>>,
) -> Result<Option<FriendlyFireHealSettings>, String> {
    let inherited = match defaults {
        None | Some(OptionalOverride::Clear(false)) => None,
        Some(OptionalOverride::Clear(true)) => return Err("friendly_fire_heal: only false clears an optional setting".into()),
        Some(OptionalOverride::Value(input)) => Some(input.resolve(None).map_err(|error| format!("friendly_fire_heal: {error}"))?),
    };
    match mode {
        None => Ok(inherited),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err("friendly_fire_heal: only false clears an optional setting".into()),
        Some(OptionalOverride::Value(input)) => input.resolve(inherited).map(Some).map_err(|error| format!("friendly_fire_heal: {error}")),
    }
}

fn merge_third_person(
    mode: Option<OptionalOverride<ThirdPersonInput>>,
    defaults: Option<OptionalOverride<ThirdPersonInput>>,
) -> Result<Option<ThirdPersonSettings>, String> {
    fn apply(setting: Option<OptionalOverride<ThirdPersonInput>>, base: Option<ThirdPersonSettings>) -> Result<Option<ThirdPersonSettings>, String> {
        match setting {
            None => Ok(base),
            Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("third_person: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(input)) => Ok(Some(input.resolve(base.unwrap_or_default()))),
        }
    }

    apply(mode, apply(defaults, None)?)
}

fn merge_bomb_patch(patch: BombInput, base: Option<BombSettings>) -> Result<BombSettings, String> {
    let kind = patch
        .kind
        .or_else(|| base.as_ref().map(|settings| settings.kind))
        .unwrap_or(BombKind::Native);
    let base = base.filter(|settings| settings.kind == kind).unwrap_or_default();
    Ok(BombSettings {
        kind,
        plant_time: patch.plant_time.unwrap_or(base.plant_time),
        explode_time: patch.explode_time.unwrap_or(base.explode_time),
        defuse_kit_time: patch.defuse_kit_time.unwrap_or(base.defuse_kit_time),
        defuse_time: patch.defuse_time.unwrap_or(base.defuse_time),
        bounce: patch.bounce.unwrap_or(base.bounce),
        carrier_chicken: choose_optional(
            patch.carrier_chicken.0,
            base.carrier_chicken.map(OptionalOverride::Value),
            "bomb.carrier_chicken",
        )?,
    })
}

fn merge_bomb(mode: Option<OptionalOverride<BombInput>>, defaults: Option<OptionalOverride<BombInput>>) -> Result<Option<BombSettings>, String> {
    fn default_value(setting: Option<OptionalOverride<BombInput>>) -> Result<Option<BombSettings>, String> {
        match setting {
            None | Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("bomb: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(patch)) => merge_bomb_patch(patch, None).map(Some),
        }
    }

    match mode {
        None => default_value(defaults),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err("bomb: only false clears an optional setting".into()),
        Some(OptionalOverride::Value(patch)) => {
            let base = default_value(defaults)?;
            merge_bomb_patch(patch, base).map(Some)
        }
    }
}

fn merge_respawn_patch(patch: RespawnInput, base: Option<&RespawnInput>) -> Result<RespawnSettings, String> {
    let team = patch
        .team
        .or_else(|| base.and_then(|settings| settings.team))
        .ok_or("respawn.team is required")?;
    let inherited = base.map(RespawnInput::timing).transpose()?.flatten();
    let timing = patch.timing()?.or(inherited).unwrap_or(RespawnTiming::Delay(3.0));
    Ok(RespawnSettings { team, timing })
}

fn merge_respawn(
    mode: Option<OptionalOverride<RespawnInput>>,
    defaults: Option<OptionalOverride<RespawnInput>>,
) -> Result<Option<RespawnSettings>, String> {
    fn default_patch(setting: Option<OptionalOverride<RespawnInput>>) -> Result<Option<RespawnInput>, String> {
        match setting {
            None | Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("respawn: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(patch)) => Ok(Some(patch)),
        }
    }

    match mode {
        None => default_patch(defaults)?.map(|patch| merge_respawn_patch(patch, None)).transpose(),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err("respawn: only false clears an optional setting".into()),
        Some(OptionalOverride::Value(patch)) => {
            let base = default_patch(defaults)?;
            Ok(Some(merge_respawn_patch(patch, base.as_ref())?))
        }
    }
}

fn merge_self_damage_patch(patch: SelfDamageInput, base: Option<SelfDamageInput>) -> Result<SelfDamage, String> {
    let kind = patch.kind.or_else(|| base.and_then(|defaults| defaults.kind));
    let changed_kind = patch
        .kind
        .zip(base.and_then(|defaults| defaults.kind))
        .is_some_and(|(kind, default_kind)| kind != default_kind);
    let amount = if changed_kind {
        patch.amount
    } else {
        patch.amount.or_else(|| base.and_then(|defaults| defaults.amount))
    };

    match kind.ok_or("self_damage.kind is required unless inherited from defaults")? {
        SelfDamageKind::MissPenalty => {
            if amount.is_some() {
                return Err("self_damage.miss_penalty does not accept amount".into());
            }
            Ok(SelfDamage::MissPenalty)
        }
        SelfDamageKind::Native => amount
            .map(|amount| SelfDamage::Native { amount })
            .ok_or_else(|| "self_damage.native requires amount unless inherited from native defaults".into()),
    }
}

fn merge_self_damage(
    mode: Option<OptionalOverride<SelfDamageInput>>,
    defaults: Option<OptionalOverride<SelfDamageInput>>,
) -> Result<Option<SelfDamage>, String> {
    fn default_patch(setting: Option<OptionalOverride<SelfDamageInput>>) -> Result<Option<SelfDamageInput>, String> {
        match setting {
            None | Some(OptionalOverride::Clear(false)) => Ok(None),
            Some(OptionalOverride::Clear(true)) => Err("self_damage: only false clears an optional setting".into()),
            Some(OptionalOverride::Value(patch)) => Ok(Some(patch)),
        }
    }

    match mode {
        None => default_patch(defaults)?.map(|patch| merge_self_damage_patch(patch, None)).transpose(),
        Some(OptionalOverride::Clear(false)) => Ok(None),
        Some(OptionalOverride::Clear(true)) => Err("self_damage: only false clears an optional setting".into()),
        Some(OptionalOverride::Value(patch)) => merge_self_damage_patch(patch, default_patch(defaults)?).map(Some),
    }
}

impl ModeSettings {
    pub(super) fn validate_loadout(&self, groups: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
        if let Some(weapons) = &self.weapons {
            weapons.clone().resolve(groups, "defaults")?;
        }
        if let Some(upgrade) = choose_optional(self.kill_loadout.clone(), None, "kill_loadout")? {
            upgrade.resolve(groups, "defaults")?;
        }
        Ok(())
    }

    pub(super) fn validate_native_effect_inputs(&self) -> Result<(), String> {
        super::validate::validate_spawn_stats(self.health, self.armor)?;
        self.world_scale.clone().resolve(WorldScaleInput::default())?;
        let scale = choose_optional(self.recoil_impulse.clone(), None, "impulse_scale")?;
        super::validate::validate_recoil_impulse_range(scale)?;
        super::validate::validate_fire_rate(choose_optional(self.fire_rate.clone(), None, "combat.fire_rate")?)?;
        if let Some(setting) = &self.periodic_speed {
            setting.clone().resolve("periodic_speed")?;
        }
        if let Some(setting) = &self.periodic_gravity {
            setting.clone().resolve("periodic_gravity")?;
        }
        self.damage.clone().resolve(&DamageInput::default())?;
        if let Some(BossModeInput::Settings(settings)) = &self.boss_evolution
            && let Some(random) = &settings.random_damage
        {
            random.validate().map_err(|error| format!("boss_evolution.random_damage: {error}"))?;
        }
        if matches!(&self.inferno_damage, Some(OptionalOverride::Clear(true))) {
            return Err("inferno_damage: only false clears an optional setting".into());
        }
        if matches!(&self.inferno_damage, Some(OptionalOverride::Value(value)) if !value.is_finite() || *value < 0.0) {
            return Err("inferno_damage must be finite and nonnegative".into());
        }
        if matches!(&self.teamkill_limit, Some(OptionalOverride::Clear(true))) {
            return Err("teamkill_limit: only false clears an optional setting".into());
        }
        if matches!(&self.teamkill_limit, Some(OptionalOverride::Value(0))) {
            return Err("teamkill_limit must be a positive integer".into());
        }
        if matches!(&self.hegrenade_impulse, Some(OptionalOverride::Clear(true))) {
            return Err("hegrenade_impulse: only false clears an optional setting".into());
        }
        if let Some(OptionalOverride::Value(input)) = &self.hegrenade_impulse {
            HeGrenadeImpulseInput { impulse: input.impulse }
                .resolve(None)
                .validate()
                .map_err(str::to_owned)?;
        }
        if matches!(&self.grapple, Some(OptionalOverride::Clear(true))) {
            return Err("grapple: only false clears an optional setting".into());
        }
        if matches!(&self.grenade_guidance, Some(OptionalOverride::Clear(true))) {
            return Err("grenade_guidance: only false clears an optional setting".into());
        }
        if let Some(OptionalOverride::Value(input)) = &self.grapple {
            input.clone().resolve(None).validate().map_err(str::to_owned)?;
        }
        if let Some(OptionalOverride::Value(input)) = &self.grenade_guidance {
            input.clone().resolve(None).validate().map_err(str::to_owned)?;
        }
        if let Some(OptionalOverride::Value(input)) = &self.random_grenade_fuse {
            input.validate().map_err(str::to_owned)?;
        }
        Ok(())
    }

    pub(super) fn into_mode(self, defaults: &Self, groups: &BTreeMap<String, Vec<String>>) -> Result<Mode, String> {
        let id = self.id.ok_or("mode id is required")?;
        let enabled = self.enabled.ok_or_else(|| format!("{id}: enabled is required"))?;
        let name = resolve_mode_label(self.name, self.name_key.as_deref(), &id, "name")?;
        let description = resolve_mode_label(self.description, self.description_key.as_deref(), &id, "description")?;
        let weapons = self
            .weapons
            .or_else(|| defaults.weapons.clone())
            .map(|input| input.resolve(groups, &id))
            .transpose()?
            .unwrap_or_default();
        let kill_loadout = choose_optional(self.kill_loadout, defaults.kill_loadout.clone(), "kill_loadout")?
            .map(|input| input.resolve(groups, &id))
            .transpose()?;
        if kill_loadout.as_ref().is_some_and(|upgrade| upgrade.weapons.is_none()) && weapons.is_empty() {
            return Err(format!("{id}: kill_loadout requires equipment candidates"));
        }
        let armor = choose(self.armor, defaults.armor, AttributeValue::Fixed(0));
        let helmet = self.helmet.or(defaults.helmet).unwrap_or(match armor {
            AttributeValue::Fixed(value) => HelmetValue::Fixed(value > 0),
            AttributeValue::Range(_) => HelmetValue::FromArmor,
        });
        let spawn_protection = choose(self.spawn_protection, defaults.spawn_protection, false);
        let kill_protection = choose(self.kill_protection, defaults.kill_protection, false);
        let hide_hud = self.hide_hud.as_deref().or(defaults.hide_hud.as_deref()).unwrap_or(&[]);
        let boss_battle = self.boss_battle.or(defaults.boss_battle).and_then(BossModeInput::resolve);
        let battle_default_respawn = boss_battle.is_some() && self.respawn.is_none() && defaults.respawn.is_none();
        let round_bgm_cue = choose_optional(self.round_bgm_cue, defaults.round_bgm_cue.clone(), "round_bgm_cue")?;
        if round_bgm_cue.as_deref().is_some_and(|cue| {
            cue.strip_prefix("funrounds.flavor.")
                .is_none_or(|name| name.is_empty() || name.contains('.') || name.chars().any(|c| c.is_whitespace() || c.is_control()))
        }) {
            return Err(format!("{id}: round_bgm_cue must name a funrounds.flavor cue"));
        }
        let mut mutators = Mutators::default();
        // Preserve effective explicit opt-outs without changing existing ability consumers.
        for (ability, disabled) in [
            (
                Mutator::BigHead,
                matches!(
                    self.big_head.as_ref().or(defaults.big_head.as_ref()),
                    Some(OptionalOverride::Clear(false))
                ),
            ),
            (
                Mutator::Friction,
                matches!(
                    self.friction.as_ref().or(defaults.friction.as_ref()),
                    Some(OptionalOverride::Clear(false))
                ),
            ),
            (
                Mutator::SelfPush,
                self.self_push.or(defaults.self_push) == Some(SelfPush::Preference(false)),
            ),
            (
                Mutator::GroundAcceleration,
                matches!(
                    self.ground_acceleration.as_ref().or(defaults.ground_acceleration.as_ref()),
                    Some(OptionalOverride::Clear(false))
                ),
            ),
        ] {
            if disabled {
                mutators.vetoes.push(ability);
            }
        }
        Ok(Mode {
            mutators,
            id,
            enabled,
            name,
            description,
            name_key: self.name_key,
            description_key: self.description_key,
            round_bgm_cue,
            weapons,
            health: choose(self.health, defaults.health, AttributeValue::Fixed(100)),
            armor,
            gravity: choose(self.gravity, defaults.gravity, 1.0),
            speed: choose(self.speed, defaults.speed, 1.0),
            helmet,
            clear_weapons: choose(self.clear_weapons, defaults.clear_weapons, TeamFilter::None),
            give_weapons: choose(self.give_weapons, defaults.give_weapons, TeamFilter::None),
            give_knife: choose(self.give_knife, defaults.give_knife, KnifeAllocation::default()),
            color: choose_optional(self.color, defaults.color.clone(), "color")?,
            headshots: choose(self.headshots, defaults.headshots, Headshots::Normal),
            helmet_headshot_block_percent: choose(self.helmet_headshot_block_percent, defaults.helmet_headshot_block_percent, 0),
            ammo: choose(self.ammo, defaults.ammo, Ammo::Inherit),
            self_damage: merge_self_damage(self.self_damage, defaults.self_damage.clone())?,
            damage: self.damage.resolve(&defaults.damage)?,
            taser_charge: choose_optional(self.taser_charge, defaults.taser_charge.clone(), "taser_charge")?,
            chrono: choose(self.chrono, defaults.chrono, false),
            weapon_mode_switch: choose(self.weapon_mode_switch, defaults.weapon_mode_switch, false),
            temporal_stasis: merge_ability_result(
                self.temporal_stasis,
                defaults.temporal_stasis.clone(),
                "temporal_stasis",
                TemporalStasisInput::resolve,
            )?,
            temporal_rewind: choose_optional(self.temporal_rewind, defaults.temporal_rewind.clone(), "temporal_rewind")?,
            spatial_transfer: choose_optional(self.spatial_transfer, defaults.spatial_transfer.clone(), "spatial_transfer")?,
            target_control: choose_optional(self.target_control, defaults.target_control.clone(), "target_control")?,
            temporary_chicken: choose_optional(self.temporary_chicken, defaults.temporary_chicken.clone(), "temporary_chicken")?,
            world_chicken: choose_optional(self.world_chicken, defaults.world_chicken.clone(), "world_chicken")?,
            body_scale: choose_optional(self.body_scale, defaults.body_scale.clone(), "body_scale")?,
            view_turn: choose_optional(self.view_turn, defaults.view_turn.clone(), "view_turn")?,
            temporary_team_conversion: choose_optional(
                self.temporary_team_conversion,
                defaults.temporary_team_conversion.clone(),
                "temporary_team_conversion",
            )?,
            visual_invisibility: choose_optional(self.visual_invisibility, defaults.visual_invisibility.clone(), "visual_invisibility")?,
            recipes: choose_optional(self.recipes, defaults.recipes.clone(), "recipes")?.unwrap_or_default(),
            triggers: choose_optional(self.triggers, defaults.triggers.clone(), "triggers")?.unwrap_or_default(),
            knife_bullet_parry: merge_ability_result(
                self.knife_bullet_parry,
                defaults.knife_bullet_parry.clone(),
                "knife_bullet_parry",
                |input, _| input.validate(),
            )?,
            weapon_charge: merge_ability_result(
                self.weapon_charge,
                defaults.weapon_charge.clone(),
                "weapon_charge",
                WeaponChargeInput::resolve,
            )?,
            bunnyhop: self.bunnyhop.or(defaults.bunnyhop).flatten(),
            autostrafe: choose(self.autostrafe, defaults.autostrafe, false),
            friction: choose_optional(self.friction, defaults.friction.clone(), "friction")?,
            time_scale: choose_optional(self.time_scale, defaults.time_scale.clone(), "time_scale")?,
            ground_acceleration: choose_optional(self.ground_acceleration, defaults.ground_acceleration.clone(), "ground_acceleration")?,
            ground_reverse: choose_optional(self.ground_reverse, defaults.ground_reverse.clone(), "ground_reverse")?,
            player_ground_as_world: choose(self.player_ground_as_world, defaults.player_ground_as_world, false),
            no_spread: self.no_spread.or(defaults.no_spread).flatten(),
            recoil_view: choose_optional(self.recoil_view, defaults.recoil_view.clone(), "recoil_view")?,
            recoil_impulse: choose_optional(self.recoil_impulse, defaults.recoil_impulse.clone(), "impulse_scale")?,
            fire_rate: choose_optional(self.fire_rate, defaults.fire_rate.clone(), "combat.fire_rate")?.filter(|&rate| rate != 1.0),
            fast_switch: choose(self.fast_switch, defaults.fast_switch, false),
            replenish: choose(self.replenish, defaults.replenish.clone(), Vec::new()),
            suicide: choose(self.suicide, defaults.suicide, false),
            death_explosion: choose(self.death_explosion, defaults.death_explosion, DeathExplosion::default()),
            boss_evolution: self
                .boss_evolution
                .or_else(|| defaults.boss_evolution.clone())
                .and_then(BossModeInput::resolve),
            boss_battle,
            boss_abilities: None,
            kill_loadout,
            lifesteal: choose(self.lifesteal, defaults.lifesteal, false),
            reflect_damage: choose_optional(self.reflect_damage, defaults.reflect_damage.clone(), "reflect_damage")?,
            energy_shield: choose(self.energy_shield, defaults.energy_shield, false),
            spawn_protection,
            kill_protection,
            translucent: choose(self.translucent, defaults.translucent, false),
            ghost: merge_ghost(self.ghost, defaults.ghost.clone())?,
            afterburn: merge_afterburn(self.afterburn, defaults.afterburn.clone())?,
            third_person: merge_third_person(self.third_person, defaults.third_person.clone())?,
            world_scale: self.world_scale.resolve(defaults.world_scale.clone())?,
            delayed_damage: choose(self.delayed_damage, defaults.delayed_damage, false),
            win_condition: choose(self.win_condition, defaults.win_condition, WinCondition::Native),
            bomb: merge_bomb(self.bomb, defaults.bomb.clone())?,
            block_c4_plant: self.block_c4_plant.or(defaults.block_c4_plant).unwrap_or(false),
            dodgeball: choose(self.dodgeball, defaults.dodgeball, false),
            throwing_knives: choose(self.throwing_knives, defaults.throwing_knives, false),
            knife_fan: choose_optional(self.knife_fan, defaults.knife_fan.clone(), "knife_fan")?,
            view_punch_decay: choose_optional(self.view_punch_decay, defaults.view_punch_decay.clone(), "view_punch_decay")?,
            no_scope: choose(self.no_scope, defaults.no_scope, false),
            fov: choose_optional(self.fov, defaults.fov.clone(), "fov")?,
            hide_crosshair: hide_hud.contains(&HudElement::Crosshair),
            health_damage: choose(self.health_damage, defaults.health_damage, false),
            health_speed: choose(self.health_speed, defaults.health_speed, false),
            health_decay: choose(self.health_decay, defaults.health_decay, false),
            health_curve: self.health_curve.unwrap_or_default().resolve(defaults.health_curve.as_ref()),
            health_decay_settings: self.health_decay_settings.unwrap_or_default().resolve(defaults.health_decay_settings),
            self_push: choose(self.self_push, defaults.self_push, SelfPush::default()),
            periodic_speed: choose_periodic(self.periodic_speed, defaults.periodic_speed.clone(), "periodic_speed")?,
            periodic_gravity: choose_periodic(self.periodic_gravity, defaults.periodic_gravity.clone(), "periodic_gravity")?,
            c4_count: choose_optional(self.c4_count, defaults.c4_count.clone(), "c4_count")?,
            c4_buy: choose(self.c4_buy, defaults.c4_buy, false),
            round_respawn: choose(self.round_respawn, defaults.round_respawn, RoundRespawn::Disabled),
            hide_all_hud: hide_hud.contains(&HudElement::All),
            hide_radar: hide_hud.contains(&HudElement::Radar),
            hide_player_identification: self.hide_player_identification.or(defaults.hide_player_identification).flatten(),
            respawn: merge_respawn(self.respawn, defaults.respawn.clone())?.or_else(|| {
                battle_default_respawn.then_some(RespawnSettings {
                    team: TeamFilter::CounterTerrorists,
                    timing: RespawnTiming::Delay(5.0),
                })
            }),
            buy_time: self.buy_time.or(defaults.buy_time).flatten(),
            buy_limit: self.buy_limit.or(defaults.buy_limit).flatten(),
            round_money_floor: choose_optional(self.round_money_floor, defaults.round_money_floor.clone(), "round_money_floor")?,
            money_income: choose_optional(self.money_income, defaults.money_income.clone(), "money_income")?,
            buy_access: choose_optional(self.buy_access, defaults.buy_access.clone(), "buy_access")?,
            buy_anywhere: choose_optional(self.buy_anywhere, defaults.buy_anywhere.clone(), "buy_anywhere")?,
            no_team_flash: choose(self.no_team_flash, defaults.no_team_flash, false),
            friendly_fire_scale: self.friendly_fire_scale.or(defaults.friendly_fire_scale).flatten(),
            explosive_bullets: merge_ability(
                self.explosive_bullets,
                defaults.explosive_bullets.clone(),
                "explosive_bullets",
                ExplosiveBulletsInput::resolve,
            )?,
            friendly_fire_heal: merge_friendly_fire_heal(self.friendly_fire_heal, defaults.friendly_fire_heal.clone())?,
            inferno_damage: choose_optional(self.inferno_damage, defaults.inferno_damage.clone(), "inferno_damage")?,
            teamkill_limit: choose_optional(self.teamkill_limit, defaults.teamkill_limit.clone(), "teamkill_limit")?,
            hegrenade_impulse: merge_ability(
                self.hegrenade_impulse,
                defaults.hegrenade_impulse.clone(),
                "hegrenade_impulse",
                HeGrenadeImpulseInput::resolve,
            )?,
            proximity_fuse: merge_ability_result(
                self.proximity_fuse,
                defaults.proximity_fuse.clone(),
                "proximity_fuse",
                ProximityFuseInput::resolve,
            )?,
            wall_hang: choose(self.wall_hang, defaults.wall_hang, false),
            grapple: merge_ability(self.grapple, defaults.grapple.clone(), "grapple", |input, base| input.resolve(base))?,
            grenade_guidance: merge_ability(
                self.grenade_guidance,
                defaults.grenade_guidance.clone(),
                "grenade_guidance",
                |input, base| input.resolve(base),
            )?,
            random_grenade_fuse: choose_optional(self.random_grenade_fuse, defaults.random_grenade_fuse.clone(), "random_grenade_fuse")?,
            wood_build: choose_optional(self.wood_build, defaults.wood_build.clone(), "wood_build")?,
            grenade_rain: merge_ability_result(
                self.grenade_rain,
                defaults.grenade_rain.clone(),
                "grenade_rain",
                GrenadeRainInput::resolve,
            )?,
            football: merge_ability_result(self.football, defaults.football.clone(), "football", FootballInput::resolve)?,
            reload_sync: choose(self.reload_sync, defaults.reload_sync, false),
            allow_full_magazine_reload: choose(self.allow_full_magazine_reload, defaults.allow_full_magazine_reload, false),
            teammates_as_enemies: self.teammates_as_enemies.or(defaults.teammates_as_enemies).flatten(),
            random_spawn: self.random_spawn.or(defaults.random_spawn).flatten(),
            drop_weapons: self.drop_weapons.or(defaults.drop_weapons).flatten(),
            drop_grenades: self.drop_grenades.or(defaults.drop_grenades).flatten(),
            shoot_dropped_grenades: self.shoot_dropped_grenades.or(defaults.shoot_dropped_grenades).flatten(),
            fall_damage_scale: self.fall_damage_scale.or(defaults.fall_damage_scale).flatten(),
            bounce: choose_optional(self.bounce, defaults.bounce.clone(), "bounce")?,
            chicken_pose: choose(self.chicken_pose, defaults.chicken_pose, false),
            potato_mine: choose_optional(self.potato_mine, defaults.potato_mine.clone(), "potato_mine")?,
            grenade_launcher: choose_optional(self.grenade_launcher, defaults.grenade_launcher.clone(), "grenade_launcher")?,
            ordinary_chickens: choose(self.ordinary_chickens, defaults.ordinary_chickens, true),
            chicken_eating: self.chicken_eating.or(defaults.chicken_eating).flatten(),
            regeneration: merge_ability_result(
                self.regeneration,
                defaults.regeneration.clone(),
                "regeneration",
                RegenerationInput::resolve,
            )?,
            chicken_aura: merge_ability_result(
                self.chicken_aura,
                defaults.chicken_aura.clone(),
                "chicken_aura",
                ChickenAuraInput::resolve,
            )?,
            medical_smoke: choose(self.medical_smoke, defaults.medical_smoke, false),
            trampoline: choose(self.trampoline, defaults.trampoline, false),
            healing_cap_base_multiple: choose(self.healing_cap_base_multiple, defaults.healing_cap_base_multiple, 1.0),
            dont_stop: merge_ability(self.dont_stop, defaults.dont_stop.clone(), "dont_stop", DontStopInput::resolve)?,
            hot_floor: merge_ability(self.hot_floor, defaults.hot_floor.clone(), "hot_floor", HotFloorInput::resolve)?,
            weapon_on_fire: merge_ability(
                self.weapon_on_fire,
                defaults.weapon_on_fire.clone(),
                "weapon_on_fire",
                WeaponOnFireInput::resolve,
            )?,
            long_flash: merge_ability(self.long_flash, defaults.long_flash.clone(), "long_flash", LongFlashInput::resolve)?,
            big_head: merge_ability(self.big_head, defaults.big_head.clone(), "big_head", BigHeadInput::resolve)?,
        })
    }
}
pub(crate) fn resolve_mode_label(value: Option<String>, key: Option<&str>, id: &str, field: &str) -> Result<String, String> {
    match value {
        Some(value) => {
            if value.trim().is_empty() || value.contains(['\r', '\n', '\0']) {
                return Err(format!("{id}: explicit {field} must be nonempty single-line text"));
            }
            Ok(value)
        }
        None if key.is_some() => Ok(String::new()),
        None => Err(format!("{id}: {field} or {field}_key is required")),
    }
}
