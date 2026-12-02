// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct AbilitiesInput {
    /// Enable Zeus spatial transfer (requires `taser` and positive `combat.taser_charge`).
    pub(super) chrono: Leaf<bool>,
    /// Allow inspecting Zeus (F) to switch between spatial transfer and temporal stasis.
    pub(super) weapon_mode_switch: Leaf<bool>,
    /// Zeus channeled temporal stasis settings; set `false` or `null` to clear inherited defaults.
    pub(super) temporal_stasis: Leaf<OptionalOverride<TemporalStasisInput>>,
    /// Restore position, velocity and lost health from the current life. Set false or null to clear.
    pub(super) temporal_rewind: Leaf<OptionalOverride<TemporalRewind>>,
    /// Move relative to an enemy without moving that enemy. Set false or null to clear.
    pub(super) spatial_transfer: Leaf<OptionalOverride<SpatialTransfer>>,
    /// Restrict an enemy or arm the actor’s next knife strike. Set false or null to clear.
    pub(super) target_control: Leaf<OptionalOverride<TargetControl>>,
    /// Temporarily turn the target into a chicken. Set false or null to clear.
    pub(super) temporary_chicken: Leaf<OptionalOverride<TimedAbility>>,
    /// Spawn a real world chicken near the recipe target, without changing the target's pose.
    pub(super) world_chicken: Leaf<OptionalOverride<WorldChicken>>,
    /// Temporarily resize the actor's model and hitboxes; does not change passage width.
    pub(super) body_scale: Leaf<OptionalOverride<crate::BodyScale>>,
    /// Turn a player's first-person view by a sampled yaw delta.
    pub(super) view_turn: Leaf<OptionalOverride<crate::ViewTurn>>,
    /// Temporarily move the target to the actor’s team. Set false or null to clear.
    pub(super) temporary_team_conversion: Leaf<OptionalOverride<TimedAbility>>,
    /// Temporarily hide the actor without changing collision or sound. Set false or null to clear.
    pub(super) visual_invisibility: Leaf<OptionalOverride<TimedAbility>>,
    /// Frontal guard after a primary knife swing. The object replaces inherited settings; false or null clears them.
    pub(super) knife_bullet_parry: Leaf<OptionalOverride<KnifeBulletParry>>,
    /// Hold-to-charge single-shot firearm settings; set `false` or `null` to clear inherited defaults.
    pub(super) weapon_charge: Leaf<OptionalOverride<WeaponChargeInput>>,
    /// Allow C4 suicide detonation (T 5s countdown on inspect, CT instant).
    pub(super) suicide: Leaf<bool>,
    /// Per-team quota (`{ t, ct }`) of players rigged to explode on death; `{}` disables.
    pub(super) death_explosion: Leaf<DeathExplosion>,
    /// Boss evolution mode (`true` for built-in threshold, object to override, `false`/`null` to disable).
    pub(super) boss_evolution: Leaf<Option<BossModeInput<BossEvolutionSettings>>>,
    /// Boss battle mode (`true` for built-ins, object to override, `false`/`null` to disable).
    pub(super) boss_battle: Leaf<Option<BossModeInput<BossBattleSettings>>>,
    /// Enable decoy dodgeball impact damage (requires `decoy` in `loadout.weapons`).
    pub(super) dodgeball: Leaf<bool>,
    /// Enable primary-attack throwing knives (requires a knife recipient in `loadout.give_knife`).
    pub(super) throwing_knives: Leaf<bool>,
    /// Replace secondary knife attack with a fan for players who have throwing knives; false or null clears inheritance.
    pub(super) knife_fan: Leaf<OptionalOverride<KnifeFan>>,
    /// Explosive bullet impact settings; set `false` or `null` to clear inherited defaults.
    pub(super) explosive_bullets: Leaf<OptionalOverride<ExplosiveBulletsInput>>,
    /// Convert friendly-fire bullet damage into healing; switching `kind` discards incompatible `amount`/`ratio`.
    pub(super) friendly_fire_heal: Leaf<OptionalOverride<FriendlyFireHealInput>>,
    /// Outward velocity impulse applied on HE grenade detonation; `false`/`null` clears inherited defaults.
    pub(super) hegrenade_impulse: Leaf<OptionalOverride<HeGrenadeImpulseInput>>,
    /// Enemy proximity grenade fuse settings; set `false` or `null` to clear inherited defaults.
    pub(super) proximity_fuse: Leaf<OptionalOverride<ProximityFuseInput>>,
    /// Homing grenade guidance settings (defaults to `hegrenade`); `false`/`null` clears inherited defaults.
    pub(super) grenade_guidance: Leaf<OptionalOverride<GrenadeGuidanceInput>>,
    /// Random grenade fuse and dud settings; whole object replaces inherited defaults.
    pub(super) random_grenade_fuse: Leaf<OptionalOverride<RandomGrenadeFuseSettings>>,
    /// Periodic grenade rain settings (defaults to `molotov`; live rounds only); `false`/`null` clears inherited defaults.
    pub(super) grenade_rain: Leaf<OptionalOverride<GrenadeRainInput>>,
    /// Hold a knife and press inspect to build public wood walls and ramps.
    pub(super) wood_build: Leaf<OptionalOverride<WoodBuild>>,
    /// Two-goal football mode settings (`maps` replaces as a whole map); `false`/`null` clears inherited defaults.
    pub(super) football: Leaf<OptionalOverride<FootballInput>>,
    /// Transform players into chicken pose for the round.
    pub(super) chicken_pose: Leaf<bool>,
    /// Give a team the contact-triggered mine disguise. False or null clears inherited settings.
    pub(super) potato_mine: Leaf<OptionalOverride<PotatoMine>>,
    /// Firearm attachment: F switches modes, primary attack fires. False or null clears inheritance.
    pub(super) grenade_launcher: Leaf<OptionalOverride<GrenadeLauncher>>,
    /// Override global chicken-eating policy for this mode (`null` returns control to global setting).
    pub(super) chicken_eating: Leaf<Option<bool>>,
    /// Out-of-combat health regeneration (`heal` or `heal_percent` replaces inherited healing mode).
    pub(super) regeneration: Leaf<OptionalOverride<RegenerationInput>>,
    /// Healing aura around live ordinary chickens (`heal` or `heal_percent` replaces inherited healing mode).
    pub(super) chicken_aura: Leaf<OptionalOverride<ChickenAuraInput>>,
    /// Friendly smoke grenades heal teammates within 160 units.
    pub(super) medical_smoke: Leaf<bool>,
    /// Penalize players whose horizontal speed stays below threshold; `false`/`null` clears inherited defaults.
    pub(super) dont_stop: Leaf<OptionalOverride<DontStopInput>>,
    /// Damage and ignite players standing on the ground too long; `false`/`null` clears inherited defaults.
    pub(super) hot_floor: Leaf<OptionalOverride<HotFloorInput>>,
    /// Probabilistic weapon switch or drop on firearm shot; `false`/`null` clears inherited defaults.
    pub(super) weapon_on_fire: Leaf<OptionalOverride<WeaponOnFireInput>>,
    /// Extend native flashbang blind duration; `false`/`null` clears inherited defaults.
    pub(super) long_flash: Leaf<OptionalOverride<LongFlashInput>>,
    /// Scale player head size by K/D ratio; `false`/`null` clears inherited defaults.
    pub(super) big_head: Leaf<OptionalOverride<BigHeadInput>>,
    /// Managed afterburn damage after leaving fire; `false`/`null` clears inherited defaults.
    pub(super) afterburn: Leaf<OptionalOverride<AfterburnInput>>,
}
