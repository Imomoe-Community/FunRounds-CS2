// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::PlayerTask;
use rand::{Rng, RngExt};
use serde::Deserialize;

pub(crate) const WORLD_SCALE_MIN: f64 = 0.5;
pub(crate) const WORLD_SCALE_MAX: f64 = 15.0;

/// Draw an ordinary chicken's scale: 20% small, 60% normal, and 20% giant.
pub fn sample_ordinary_chicken_scale(rng: &mut impl Rng) -> f32 {
    match rng.random_range(1..=5) {
        5 => rng.random_range(3.0..=WORLD_SCALE_MAX as f32),
        4 => rng.random_range(WORLD_SCALE_MIN as f32..=0.75),
        _ => rng.random_range(0.75..=3.0),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ChickenHealthBasis {
    Current,
    Base,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ChickenPercentRange {
    pub min: f32,
    pub max: f32,
}

impl ChickenPercentRange {
    fn validate(self, name: &str) -> Result<(), String> {
        if !self.min.is_finite() || !self.max.is_finite() || self.min < 0.0 || self.max < self.min {
            return Err(format!("{name} must be a finite, non-negative increasing range"));
        }
        Ok(())
    }

    fn sample(self, rng: &mut impl Rng) -> f32 {
        if self.min == self.max {
            self.min
        } else {
            rng.random_range(self.min..=self.max)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenSpawnConfig {
    pub per_player: u32,
    pub minimum: u32,
}

impl Default for ChickenSpawnConfig {
    fn default() -> Self {
        Self { per_player: 2, minimum: 10 }
    }
}

impl ChickenSpawnConfig {
    /// `effective_players` is counted by the adapter from eligible players, not slots or observers.
    pub fn target_count(self, effective_players: u32) -> u32 {
        effective_players.saturating_mul(self.per_player).max(self.minimum)
    }

    /// Replenish by a full batch only below ceil(1.5 × target), preserving an
    /// unchanged population at the exact threshold.
    pub fn refill_threshold(self, target: u32) -> u32 {
        target.saturating_add(target / 2 + target % 2)
    }

    /// Populations above three batches are trimmed back to this limit.
    pub fn maximum_population(self, target: u32) -> u32 {
        target.saturating_mul(3)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenHealConfig {
    pub basis: ChickenHealthBasis,
    pub percent: ChickenPercentRange,
    pub minimum_health: i32,
}

impl Default for ChickenHealConfig {
    fn default() -> Self {
        Self {
            basis: ChickenHealthBasis::Current,
            percent: ChickenPercentRange { min: 0.70, max: 2.75 },
            minimum_health: 25,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChickenDamageRule {
    Percent {
        basis: ChickenHealthBasis,
        percent: ChickenPercentRange,
    },
    Fixed {
        amount: u32,
    },
}

impl Default for ChickenDamageRule {
    fn default() -> Self {
        Self::Percent {
            basis: ChickenHealthBasis::Current,
            percent: ChickenPercentRange { min: 0.10, max: 0.25 },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenEatingConfig {
    pub enabled: bool,
    pub digestion_seconds: f32,
    pub risk_offset: i32,
    pub risk_per_undigested: u32,
    pub heal: ChickenHealConfig,
    pub damage: ChickenDamageRule,
}

impl Default for ChickenEatingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            digestion_seconds: 20.0,
            risk_offset: 0,
            risk_per_undigested: 7,
            heal: ChickenHealConfig::default(),
            damage: ChickenDamageRule::default(),
        }
    }
}

impl ChickenEatingConfig {
    /// The global setting can disable eating; a mode can additionally disable it, never re-enable it.
    pub const fn enabled_for_mode(self, mode_enabled: Option<bool>) -> bool {
        self.enabled && !matches!(mode_enabled, Some(false))
    }

    fn validate(self) -> Result<(), String> {
        if !self.digestion_seconds.is_finite() || self.digestion_seconds <= 0.0 {
            return Err("chicken.eating.digestion_seconds must be finite and positive".into());
        }
        self.heal.percent.validate("chicken.eating.heal percent")?;
        if self.heal.minimum_health < 0 {
            return Err("chicken.eating.heal.minimum_health must be non-negative".into());
        }
        if let ChickenDamageRule::Percent { percent, .. } = self.damage {
            percent.validate("chicken.eating.damage percent")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenBlastConfig {
    pub damage: f32,
    pub radius: f32,
}

impl Default for ChickenBlastConfig {
    fn default() -> Self {
        Self {
            damage: 2000.0,
            radius: 1000.0,
        }
    }
}

impl ChickenBlastConfig {
    fn validate(self, name: &str) -> Result<(), String> {
        if !self.damage.is_finite() || self.damage < 0.0 || !self.radius.is_finite() || self.radius < 0.0 {
            return Err(format!("{name}.damage and radius must be finite and non-negative"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChickenDamageChainConfig {
    pub allow_fire: bool,
    pub allow_explosion: bool,
    pub allow_chicken_explosion: bool,
}

/// An opt-in population of invulnerable, decorative-C4 revenge chickens.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChickenRevengeC4 {
    pub max_alive: u8,
    pub radius: f32,
    pub grudge: u32,
    pub damage: f32,
}

impl Default for ChickenRevengeC4 {
    fn default() -> Self {
        Self {
            max_alive: 1,
            radius: 1200.0,
            grudge: 3,
            damage: 200.0,
        }
    }
}

impl ChickenRevengeC4 {
    fn validate(self) -> Result<(), String> {
        if !(1..=8).contains(&self.max_alive) || self.grudge == 0 {
            return Err("chicken.revenge.c4 requires max_alive in 1..=8 and positive grudge".into());
        }
        if !self.radius.is_finite() || !(0.0 < self.radius && self.radius <= 32768.0) || !self.damage.is_finite() || self.damage <= 0.0 {
            return Err("chicken.revenge.c4 requires radius in (0, 32768] and positive finite damage".into());
        }
        Ok(())
    }

    pub fn reaches(self, grudge: u32, distance_squared: f32) -> bool {
        grudge >= self.grudge && distance_squared <= self.radius * self.radius
    }
}

/// Optional shared chicken grudge. Existing chicken settings retain their old behavior
/// unless the server enables this separately from spawning or eating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenRevengeConfig {
    pub enabled: bool,
    pub eating_risk_per_grudge: u32,
    pub kill_chance_per_grudge: u32,
    pub c4: Option<ChickenRevengeC4>,
}

impl Default for ChickenRevengeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            eating_risk_per_grudge: 5,
            kill_chance_per_grudge: 5,
            c4: None,
        }
    }
}

impl ChickenRevengeConfig {
    fn validate(self) -> Result<(), String> {
        if self.kill_chance_per_grudge > 100 {
            return Err("chicken.revenge.kill_chance_per_grudge must be at most 100".into());
        }
        if let Some(c4) = self.c4 {
            if !self.enabled {
                return Err("chicken.revenge.c4 requires chicken.revenge.enabled".into());
            }
            c4.validate()?;
        }
        Ok(())
    }

    /// The prior grudge affects the next kill; the newly killed chicken is
    /// counted only after that chicken's death has been observed.
    pub fn kill_retaliates(self, prior_grudge: u32, roll: u32) -> bool {
        self.enabled && roll < self.kill_chance_per_grudge.saturating_mul(prior_grudge).min(100)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChickenConfig {
    pub spawn: ChickenSpawnConfig,
    pub eating: ChickenEatingConfig,
    pub kill_blast: ChickenBlastConfig,
    pub risk_blast: ChickenBlastConfig,
    pub damage_chain: ChickenDamageChainConfig,
    pub revenge: ChickenRevengeConfig,
}

impl ChickenConfig {
    pub fn validate(self) -> Result<(), String> {
        self.eating.validate()?;
        self.kill_blast.validate("chicken.kill_blast")?;
        self.risk_blast.validate("chicken.risk_blast")?;
        self.revenge.validate()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct HealthshotConfig {
    pub heal_base_fraction: f32,
    pub cap_base_multiple: u32,
}

impl Default for HealthshotConfig {
    fn default() -> Self {
        Self {
            heal_base_fraction: 0.5,
            cap_base_multiple: 3,
        }
    }
}

impl HealthshotConfig {
    pub fn validate(self) -> Result<(), String> {
        if !self.heal_base_fraction.is_finite() || self.heal_base_fraction < 0.0 || self.cap_base_multiple == 0 {
            return Err("healthshot.heal_base_fraction must be finite and non-negative and cap_base_multiple must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthshotOutcome {
    NotConsumed,
    Applied { health: i32, healed: i32 },
}

/// Returns NotConsumed at or above the B-relative cap, and never lowers health above that cap.
pub fn use_healthshot(config: HealthshotConfig, current_health: i32, base_health: i32) -> HealthshotOutcome {
    if config.validate().is_err() || current_health <= 0 || base_health <= 0 {
        return HealthshotOutcome::NotConsumed;
    }
    let cap = i64::from(base_health) * i64::from(config.cap_base_multiple);
    if i64::from(current_health) >= cap {
        return HealthshotOutcome::NotConsumed;
    }
    // Engine health is integer-valued; retain the project's floor rounding for healing amounts.
    let amount = (f64::from(base_health) * f64::from(config.heal_base_fraction)).floor() as i64;
    let cap = cap.min(i64::from(crate::MAX_SETTLED_HEALTH)) as i32;
    let health = crate::capped_growth(current_health, i64::from(current_health).saturating_add(amount), cap);
    if health > current_health {
        HealthshotOutcome::Applied {
            health,
            healed: health - current_health,
        }
    } else {
        HealthshotOutcome::NotConsumed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChickenDamageCause {
    Fire,
    Explosion,
    ChickenExplosion,
    Other,
}

/// Reports whether a damage source is blocked from creating a chicken blast chain.
pub const fn filters_chicken_damage_chain(config: ChickenDamageChainConfig, cause: ChickenDamageCause) -> bool {
    match cause {
        ChickenDamageCause::Fire => !config.allow_fire,
        ChickenDamageCause::Explosion => !config.allow_explosion,
        ChickenDamageCause::ChickenExplosion => !config.allow_chicken_explosion,
        ChickenDamageCause::Other => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChickenEatOutcome {
    Heal { health: i32, healed: i32 },
    Damage { amount: i32 },
    Death,
    RiskBlast(ChickenBlastConfig),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChickenEatError {
    Disabled,
    StaleTask,
    InvalidHealth,
    InvalidTime,
    InvalidConfig,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChickenEatingState {
    task: PlayerTask,
    undigested: u32,
    next_digestion_at: Option<f64>,
}

impl ChickenEatingState {
    pub const fn new(task: PlayerTask) -> Self {
        Self {
            task,
            undigested: 0,
            next_digestion_at: None,
        }
    }

    /// Rebind this life-bound stomach state after a confirmed controller takeover of the same pawn.
    /// The adapter must resolve and validate the new controller against the live engine pawn first.
    pub fn rebind_takeover(&mut self, new_task: PlayerTask) -> bool {
        let old_pawn = self.task.player.pawn_handle;
        if self.task.round != new_task.round || old_pawn == u32::MAX || new_task.player.pawn_handle != old_pawn {
            return false;
        }
        self.task = new_task;
        true
    }

    pub const fn undigested(&self) -> u32 {
        self.undigested
    }

    pub const fn next_digestion_at(&self) -> Option<f64> {
        self.next_digestion_at
    }

    /// Clear this life's stomach state when chicken use is disabled or the player dies.
    pub fn reset(&mut self) {
        self.undigested = 0;
        self.next_digestion_at = None;
    }

    /// Digests every chicken whose fixed 20-second cadence (or configured interval) elapsed.
    /// The deadline advances from the old deadline, not from the latest feed time.
    pub fn digest_due(&mut self, task: PlayerTask, now: f64, interval_seconds: f32) -> Result<u32, ChickenEatError> {
        if task != self.task {
            return Err(ChickenEatError::StaleTask);
        }
        if !now.is_finite() || now < 0.0 {
            return Err(ChickenEatError::InvalidTime);
        }
        if !interval_seconds.is_finite() || interval_seconds <= 0.0 {
            return Err(ChickenEatError::InvalidConfig);
        }
        if self.undigested == 0 {
            self.next_digestion_at = None;
            return Ok(0);
        }
        let Some(next_digestion_at) = self.next_digestion_at else {
            return Ok(0);
        };
        if now < next_digestion_at {
            return Ok(0);
        }
        let interval = f64::from(interval_seconds);
        let elapsed_intervals = (((now - next_digestion_at) / interval).floor() as u64).saturating_add(1);
        let digested = elapsed_intervals.min(u64::from(self.undigested)) as u32;
        self.undigested -= digested;
        self.next_digestion_at = (self.undigested > 0).then_some(next_digestion_at + f64::from(digested) * interval);
        Ok(digested)
    }

    /// Applies one accepted chicken interaction; the caller supplies the same round/life task
    /// used to create this state and the actual spawn-health base captured by the adapter.
    #[cfg(test)]
    pub fn consume(
        &mut self,
        task: PlayerTask,
        current_health: i32,
        base_health: i32,
        now: f64,
        config: ChickenConfig,
        rng: &mut impl Rng,
    ) -> Result<ChickenEatOutcome, ChickenEatError> {
        self.consume_with_grudge(task, (current_health, base_health), now, config, 0, rng)
    }

    /// Uses the grudge before this meal. Digestion and revenge are independent:
    /// a player with an empty stomach can still face accumulated chicken anger.
    pub fn consume_with_grudge(
        &mut self,
        task: PlayerTask,
        health: (i32, i32),
        now: f64,
        config: ChickenConfig,
        prior_grudge: u32,
        rng: &mut impl Rng,
    ) -> Result<ChickenEatOutcome, ChickenEatError> {
        let (current_health, base_health) = health;
        if task != self.task {
            return Err(ChickenEatError::StaleTask);
        }
        if !config.eating.enabled {
            return Err(ChickenEatError::Disabled);
        }
        if config.validate().is_err() {
            return Err(ChickenEatError::InvalidConfig);
        }
        if current_health <= 0 || base_health <= 0 {
            return Err(ChickenEatError::InvalidHealth);
        }
        if !now.is_finite() || now < 0.0 {
            return Err(ChickenEatError::InvalidTime);
        }
        self.digest_due(task, now, config.eating.digestion_seconds)?;

        let grudge = if config.revenge.enabled { prior_grudge } else { 0 };
        let risk = if self.undigested == 0 && grudge == 0 {
            ChickenRisk::Heal
        } else {
            classify_chicken_risk(
                rng.random_range(1..=100),
                self.undigested,
                config.eating.risk_per_undigested,
                config.eating.risk_offset,
                grudge,
                config.revenge.eating_risk_per_grudge,
            )
        };
        Ok(self.finish_consumption(risk, current_health, base_health, now, config, rng))
    }

    fn finish_consumption(
        &mut self,
        risk: ChickenRisk,
        current_health: i32,
        base_health: i32,
        now: f64,
        config: ChickenConfig,
        rng: &mut impl Rng,
    ) -> ChickenEatOutcome {
        let eaten_count = self.undigested.saturating_add(1);
        self.undigested = eaten_count;
        if self.next_digestion_at.is_none() {
            self.next_digestion_at = Some(now + f64::from(config.eating.digestion_seconds));
        }
        match risk {
            ChickenRisk::Heal => {
                let basis = match config.eating.heal.basis {
                    ChickenHealthBasis::Current => current_health,
                    ChickenHealthBasis::Base => base_health,
                };
                let percent = config.eating.heal.percent.sample(rng);
                let bonus = (f64::from(basis) * f64::from(percent) / f64::from(eaten_count)).floor() as i64;
                let next = i64::from(current_health)
                    .saturating_add(bonus)
                    .max(i64::from(base_health))
                    .max(i64::from(config.eating.heal.minimum_health));
                let health = crate::capped_growth(current_health, next, crate::MAX_SETTLED_HEALTH);
                ChickenEatOutcome::Heal {
                    health,
                    healed: health.saturating_sub(current_health),
                }
            }
            ChickenRisk::Damage => ChickenEatOutcome::Damage {
                amount: chicken_damage_amount(config.eating.damage, current_health, base_health, eaten_count, rng),
            },
            ChickenRisk::Death => ChickenEatOutcome::Death,
            ChickenRisk::Blast => ChickenEatOutcome::RiskBlast(config.risk_blast),
        }
    }
}

fn chicken_damage_amount(rule: ChickenDamageRule, current_health: i32, base_health: i32, eaten_count: u32, rng: &mut impl Rng) -> i32 {
    match rule {
        ChickenDamageRule::Percent { basis, percent } => {
            let basis = match basis {
                ChickenHealthBasis::Current => current_health,
                ChickenHealthBasis::Base => base_health,
            };
            let per_chicken = (basis as f32 * percent.sample(rng)).floor() as i32;
            per_chicken.saturating_mul(eaten_count.min(i32::MAX as u32) as i32).max(1)
        }
        ChickenDamageRule::Fixed { amount } => i32::try_from(amount).unwrap_or(i32::MAX),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChickenRisk {
    Heal,
    Damage,
    Death,
    Blast,
}

fn classify_chicken_risk(roll: u32, undigested: u32, per_undigested: u32, offset: i32, grudge: u32, per_grudge: u32) -> ChickenRisk {
    let risk = i64::from(roll)
        .saturating_add(i64::from(undigested).saturating_mul(i64::from(per_undigested)))
        .saturating_add(i64::from(offset));
    let risk = risk.saturating_add(i64::from(grudge).saturating_mul(i64::from(per_grudge)));
    match risk {
        ..=50 => ChickenRisk::Heal,
        51..=85 => ChickenRisk::Damage,
        86..=94 => ChickenRisk::Death,
        _ => ChickenRisk::Blast,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ChickenInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    spawn: Option<ChickenSpawnInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    eating: Option<ChickenEatingInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    kill_blast: Option<ChickenBlastInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    risk_blast: Option<ChickenBlastInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    damage_chain: Option<ChickenDamageChainInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    revenge: Option<ChickenRevengeInput>,
}

impl ChickenInput {
    pub(crate) fn resolve(self) -> Result<ChickenConfig, String> {
        let defaults = ChickenConfig::default();
        let config = ChickenConfig {
            spawn: self.spawn.map_or(defaults.spawn, |input| input.resolve(defaults.spawn)),
            eating: self.eating.map_or(Ok(defaults.eating), |input| input.resolve(defaults.eating))?,
            kill_blast: self.kill_blast.map_or(defaults.kill_blast, |input| input.resolve(defaults.kill_blast)),
            risk_blast: self.risk_blast.map_or(defaults.risk_blast, |input| input.resolve(defaults.risk_blast)),
            damage_chain: self
                .damage_chain
                .map_or(defaults.damage_chain, |input| input.resolve(defaults.damage_chain)),
            revenge: self.revenge.map_or(defaults.revenge, |input| input.resolve(defaults.revenge)),
        };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenRevengeInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    eating_risk_per_grudge: Option<u32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    kill_chance_per_grudge: Option<u32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    c4: Option<ChickenRevengeC4>,
}

impl ChickenRevengeInput {
    fn resolve(self, defaults: ChickenRevengeConfig) -> ChickenRevengeConfig {
        ChickenRevengeConfig {
            enabled: self.enabled.unwrap_or(defaults.enabled),
            eating_risk_per_grudge: self.eating_risk_per_grudge.unwrap_or(defaults.eating_risk_per_grudge),
            kill_chance_per_grudge: self.kill_chance_per_grudge.unwrap_or(defaults.kill_chance_per_grudge),
            c4: self.c4,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenDamageChainInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    allow_fire: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    allow_explosion: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    allow_chicken_explosion: Option<bool>,
}

impl ChickenDamageChainInput {
    fn resolve(self, defaults: ChickenDamageChainConfig) -> ChickenDamageChainConfig {
        ChickenDamageChainConfig {
            allow_fire: self.allow_fire.unwrap_or(defaults.allow_fire),
            allow_explosion: self.allow_explosion.unwrap_or(defaults.allow_explosion),
            allow_chicken_explosion: self.allow_chicken_explosion.unwrap_or(defaults.allow_chicken_explosion),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenSpawnInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    per_player: Option<u32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    minimum: Option<u32>,
}

impl ChickenSpawnInput {
    fn resolve(self, defaults: ChickenSpawnConfig) -> ChickenSpawnConfig {
        ChickenSpawnConfig {
            per_player: self.per_player.unwrap_or(defaults.per_player),
            minimum: self.minimum.unwrap_or(defaults.minimum),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenEatingInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    digestion_seconds: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    risk_offset: Option<i32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    risk_per_undigested: Option<u32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    heal: Option<ChickenHealInput>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    damage: Option<ChickenDamageInput>,
}

impl ChickenEatingInput {
    fn resolve(self, defaults: ChickenEatingConfig) -> Result<ChickenEatingConfig, String> {
        let config = ChickenEatingConfig {
            enabled: self.enabled.unwrap_or(defaults.enabled),
            digestion_seconds: self.digestion_seconds.unwrap_or(defaults.digestion_seconds),
            risk_offset: self.risk_offset.unwrap_or(defaults.risk_offset),
            risk_per_undigested: self.risk_per_undigested.unwrap_or(defaults.risk_per_undigested),
            heal: self.heal.map_or(defaults.heal, |input| input.resolve(defaults.heal)),
            damage: self.damage.map_or(Ok(defaults.damage), |input| input.resolve(defaults.damage))?,
        };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenHealInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    basis: Option<ChickenHealthBasis>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    min: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    max: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    minimum_health: Option<i32>,
}

impl ChickenHealInput {
    fn resolve(self, defaults: ChickenHealConfig) -> ChickenHealConfig {
        ChickenHealConfig {
            basis: self.basis.unwrap_or(defaults.basis),
            percent: ChickenPercentRange {
                min: self.min.unwrap_or(defaults.percent.min),
                max: self.max.unwrap_or(defaults.percent.max),
            },
            minimum_health: self.minimum_health.unwrap_or(defaults.minimum_health),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ChickenDamageInput {
    Percent {
        basis: Option<ChickenHealthBasis>,
        min: Option<f32>,
        max: Option<f32>,
    },
    Fixed {
        amount: Option<u32>,
    },
}

impl ChickenDamageInput {
    fn resolve(self, defaults: ChickenDamageRule) -> Result<ChickenDamageRule, String> {
        match self {
            Self::Percent { basis, min, max } => {
                let base = match defaults {
                    ChickenDamageRule::Percent { basis, percent } => (basis, percent),
                    ChickenDamageRule::Fixed { .. } => match ChickenDamageRule::default() {
                        ChickenDamageRule::Percent { basis, percent } => (basis, percent),
                        ChickenDamageRule::Fixed { .. } => unreachable!(),
                    },
                };
                Ok(ChickenDamageRule::Percent {
                    basis: basis.unwrap_or(base.0),
                    percent: ChickenPercentRange {
                        min: min.unwrap_or(base.1.min),
                        max: max.unwrap_or(base.1.max),
                    },
                })
            }
            Self::Fixed { amount } => match (amount, defaults) {
                (Some(amount), _) => Ok(ChickenDamageRule::Fixed { amount }),
                (None, ChickenDamageRule::Fixed { amount }) => Ok(ChickenDamageRule::Fixed { amount }),
                (None, ChickenDamageRule::Percent { .. }) => Err("chicken.eating.damage.amount is required for fixed damage".into()),
            },
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
struct ChickenBlastInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    damage: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    radius: Option<f32>,
}

impl ChickenBlastInput {
    fn resolve(self, defaults: ChickenBlastConfig) -> ChickenBlastConfig {
        ChickenBlastConfig {
            damage: self.damage.unwrap_or(defaults.damage),
            radius: self.radius.unwrap_or(defaults.radius),
        }
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct HealthshotInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    heal_base_fraction: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    cap_base_multiple: Option<u32>,
}

#[cfg(feature = "legacy-v1-migrate")]
impl HealthshotInput {
    pub(crate) fn resolve(self) -> Result<HealthshotConfig, String> {
        let defaults = HealthshotConfig::default();
        let config = HealthshotConfig {
            heal_base_fraction: self.heal_base_fraction.unwrap_or(defaults.heal_base_fraction),
            cap_base_multiple: self.cap_base_multiple.unwrap_or(defaults.cap_base_multiple),
        };
        config.validate()?;
        Ok(config)
    }
}

#[cfg(all(test, feature = "legacy-v1-migrate"))]
mod tests {
    use super::*;
    use crate::{Capabilities, Config, PlayerTracker, v2::RoundController};
    use rand::{SeedableRng, rngs::StdRng};

    fn task() -> PlayerTask {
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let mut rng = StdRng::seed_from_u64(17);
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        let mut players = PlayerTracker::default();
        assert!(players.connect(2));
        let player = players.spawn(2, 1, 50).unwrap();
        PlayerTask {
            round: rounds.generation(),
            player,
        }
    }

    #[test]
    fn defaults_preserve_legacy_chicken_count_and_keep_blasts_independent() {
        let config = ChickenConfig::default();
        assert_eq!(config.spawn.target_count(0), 10);
        assert_eq!(config.spawn.target_count(4), 10);
        assert_eq!(config.spawn.target_count(6), 12);
        assert_eq!(config.spawn.refill_threshold(10), 15);
        assert_eq!(config.spawn.refill_threshold(11), 17);
        assert_eq!(config.spawn.refill_threshold(12), 18);
        assert_eq!(config.spawn.refill_threshold(2_000_000_000), 3_000_000_000);
        assert_eq!(config.spawn.refill_threshold(u32::MAX), u32::MAX);
        assert_eq!(config.spawn.maximum_population(11), 33);
        assert_eq!(
            config.kill_blast,
            ChickenBlastConfig {
                damage: 2000.0,
                radius: 1000.0
            }
        );
        assert_eq!(
            config.risk_blast,
            ChickenBlastConfig {
                damage: 2000.0,
                radius: 1000.0
            }
        );
        assert_eq!(config.damage_chain, ChickenDamageChainConfig::default());
        assert!(config.eating.enabled_for_mode(None));
        assert!(!config.eating.enabled_for_mode(Some(false)));
        assert!(
            !ChickenEatingConfig {
                enabled: false,
                ..config.eating
            }
            .enabled_for_mode(Some(true))
        );
    }

    #[test]
    fn risk_roll_adds_seven_per_undigested_chicken_and_uses_inclusive_four_result_bands() {
        assert_eq!(classify_chicken_risk(50, 0, 7, 0, 0, 5), ChickenRisk::Heal);
        assert_eq!(classify_chicken_risk(51, 0, 7, 0, 0, 5), ChickenRisk::Damage);
        assert_eq!(classify_chicken_risk(85, 0, 7, 0, 0, 5), ChickenRisk::Damage);
        assert_eq!(classify_chicken_risk(86, 0, 7, 0, 0, 5), ChickenRisk::Death);
        assert_eq!(classify_chicken_risk(94, 0, 7, 0, 0, 5), ChickenRisk::Death);
        assert_eq!(classify_chicken_risk(95, 0, 7, 0, 0, 5), ChickenRisk::Blast);
        assert_eq!(classify_chicken_risk(44, 1, 7, 0, 0, 5), ChickenRisk::Damage);
        assert_eq!(classify_chicken_risk(37, 1, 7, 7, 0, 5), ChickenRisk::Damage);
        assert_eq!(classify_chicken_risk(1, u32::MAX, u32::MAX, i32::MAX, 0, 5), ChickenRisk::Blast);
    }

    #[test]
    fn accumulated_grudge_changes_risk_even_after_the_stomach_is_empty() {
        let task = task();
        let mut config = ChickenConfig::default();
        config.revenge.enabled = true;
        config.revenge.eating_risk_per_grudge = 100;
        let mut rng = StdRng::seed_from_u64(71);
        let mut state = ChickenEatingState::new(task);
        assert!(matches!(
            state.consume(task, 100, 100, 0.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { .. })
        ));
        assert_eq!(state.digest_due(task, 20.0, 20.0), Ok(1));
        assert_eq!(state.undigested(), 0);
        let mut no_grudge = state.clone();
        assert!(matches!(
            no_grudge.consume_with_grudge(task, (100, 100), 20.0, config, 0, &mut rng),
            Ok(ChickenEatOutcome::Heal { .. })
        ));
        assert_eq!(
            state.consume_with_grudge(task, (100, 100), 20.0, config, 1, &mut rng),
            Ok(ChickenEatOutcome::RiskBlast(config.risk_blast))
        );

        let mut disabled = no_grudge;
        disabled.reset();
        config.revenge.enabled = false;
        assert!(matches!(
            disabled.consume_with_grudge(task, (100, 100), 21.0, config, 1, &mut rng),
            Ok(ChickenEatOutcome::Heal { .. })
        ));
    }

    #[test]
    fn kill_retaliation_uses_prior_grudge_and_probability_caps_at_one_hundred_percent() {
        let mut config = ChickenConfig::default().revenge;
        assert!(!config.kill_retaliates(30, 0));
        config.enabled = true;
        assert!(!config.kill_retaliates(0, 0));
        assert!(config.kill_retaliates(2, 9));
        assert!(!config.kill_retaliates(2, 10));
        assert!(config.kill_retaliates(u32::MAX, 99));
    }

    #[test]
    fn c4_revenge_is_separately_opt_in_and_uses_bounded_settings() {
        use crate::config::tests::setting;
        use serde_json::json;
        let base = include_str!("migrate/fixtures/v1-minimal.jsonc");
        let with = |revenge| Config::parse(&setting(base, "/chicken/revenge", revenge));
        let config = with(json!({"enabled":true})).unwrap();
        assert_eq!(config.chicken.unwrap().revenge.c4, None);
        let config = with(json!({"enabled":true,"c4":{}})).unwrap();
        assert_eq!(config.chicken.unwrap().revenge.c4, Some(ChickenRevengeC4::default()));
        for revenge in [
            json!({"enabled":false,"c4":{}}),
            json!({"enabled":true,"c4":{"max_alive":0}}),
            json!({"enabled":true,"c4":{"grudge":0}}),
            json!({"enabled":true,"c4":{"radius":"nan"}}),
            json!({"enabled":true,"c4":{"damage":-1}}),
        ] {
            assert!(with(revenge).is_err());
        }
    }

    #[test]
    fn chicken_revenge_configuration_is_opt_in_and_validates_probability() {
        use crate::config::tests::setting;
        use serde_json::json;
        let base = include_str!("migrate/fixtures/v1-minimal.jsonc");
        let config = Config::parse(&setting(base, "/chicken", json!({}))).unwrap();
        assert!(!config.chicken.unwrap().revenge.enabled);
        let config = Config::parse(&setting(
            base,
            "/chicken/revenge",
            json!({"enabled":true,"eating_risk_per_grudge":9,"kill_chance_per_grudge":12}),
        ))
        .unwrap();
        let revenge = config.chicken.unwrap().revenge;
        assert!(revenge.enabled);
        assert_eq!((revenge.eating_risk_per_grudge, revenge.kill_chance_per_grudge), (9, 12));
        assert!(Config::parse(&setting(base, "/chicken/revenge/kill_chance_per_grudge", json!(101))).is_err());
    }

    #[test]
    fn disabled_chicken_eating_does_not_consume_or_start_digestion() {
        let task = task();
        let mut state = ChickenEatingState::new(task);
        let mut config = ChickenConfig::default();
        config.eating.enabled = false;
        let mut rng = StdRng::seed_from_u64(23);
        assert_eq!(state.consume(task, 100, 100, 0.0, config, &mut rng), Err(ChickenEatError::Disabled));
        assert_eq!(state.undigested(), 0);
        assert_eq!(state.next_digestion_at(), None);
    }

    #[test]
    fn first_chicken_is_safe_then_actual_base_and_minimum_health_floors_apply() {
        let eat_task = task();
        let mut state = ChickenEatingState::new(eat_task);
        let mut config = ChickenConfig::default();
        config.eating.heal.percent = ChickenPercentRange { min: 0.70, max: 0.70 };
        let mut rng = StdRng::seed_from_u64(31);
        assert_eq!(
            state.consume(eat_task, 100, 200, 0.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 200, healed: 100 })
        );
        assert_eq!(state.undigested(), 1);
        assert_eq!(state.next_digestion_at(), Some(20.0));

        let low_health_task = task();
        let mut low_health_state = ChickenEatingState::new(low_health_task);
        config.eating.heal.percent = ChickenPercentRange { min: 0.10, max: 0.10 };
        assert_eq!(
            low_health_state.consume(low_health_task, 10, 10, 0.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 25, healed: 15 })
        );
    }

    #[test]
    fn heal_and_damage_independently_use_current_or_spawn_health_and_fixed_damage_is_absolute() {
        let current_task = task();
        let mut rng = StdRng::seed_from_u64(31);
        let mut current_state = ChickenEatingState::new(current_task);
        let mut config = ChickenConfig::default();
        config.eating.heal.percent = ChickenPercentRange { min: 1.0, max: 1.0 };
        assert_eq!(
            current_state.consume(current_task, 300, 200, 0.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 600, healed: 300 })
        );

        let base_task = task();
        let mut base_state = ChickenEatingState::new(base_task);
        config.eating.heal.basis = ChickenHealthBasis::Base;
        assert_eq!(
            base_state.consume(base_task, 300, 200, 0.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 500, healed: 200 })
        );

        config.eating.damage = ChickenDamageRule::Percent {
            basis: ChickenHealthBasis::Base,
            percent: ChickenPercentRange { min: 0.10, max: 0.10 },
        };
        assert_eq!(
            base_state.finish_consumption(ChickenRisk::Damage, 300, 200, 10.0, config, &mut rng),
            ChickenEatOutcome::Damage { amount: 40 }
        );

        config.eating.damage = ChickenDamageRule::Percent {
            basis: ChickenHealthBasis::Current,
            percent: ChickenPercentRange { min: 0.10, max: 0.10 },
        };
        assert_eq!(
            current_state.finish_consumption(ChickenRisk::Damage, 300, 200, 10.0, config, &mut rng),
            ChickenEatOutcome::Damage { amount: 60 }
        );

        config.eating.damage = ChickenDamageRule::Fixed { amount: 17 };
        assert_eq!(
            base_state.finish_consumption(ChickenRisk::Damage, 300, 200, 11.0, config, &mut rng),
            ChickenEatOutcome::Damage { amount: 17 }
        );
        assert_eq!(base_state.undigested(), 3);
        assert_eq!(base_state.next_digestion_at(), Some(20.0));
    }

    #[test]
    fn digestion_advances_on_the_original_cadence_and_stale_life_is_rejected() {
        let task = task();
        let mut state = ChickenEatingState::new(task);
        let config = ChickenConfig::default();
        let mut rng = StdRng::seed_from_u64(71);
        state.consume(task, 100, 100, 5.0, config, &mut rng).unwrap();
        state.consume(task, 100, 100, 15.0, config, &mut rng).unwrap();
        assert_eq!(state.next_digestion_at(), Some(25.0));
        assert_eq!(state.digest_due(task, 24.99, 20.0), Ok(0));
        assert_eq!(state.digest_due(task, 25.0, 20.0), Ok(1));
        assert_eq!(state.undigested(), 1);
        assert_eq!(state.next_digestion_at(), Some(45.0));
        assert_eq!(state.digest_due(task, 66.0, 20.0), Ok(1));
        assert_eq!(state.undigested(), 0);
        assert_eq!(state.next_digestion_at(), None);

        let mut players = PlayerTracker::default();
        assert!(players.connect(2));
        let old = players.spawn(2, 1, 50).unwrap();
        let new = players.spawn(2, 2, 51).unwrap();
        let stale = PlayerTask {
            round: task.round,
            player: old,
        };
        let current = PlayerTask {
            round: task.round,
            player: new,
        };
        let mut stale_state = ChickenEatingState::new(stale);
        assert_eq!(stale_state.digest_due(current, 20.0, 20.0), Err(ChickenEatError::StaleTask));
        assert_eq!(
            stale_state.consume(current, 100, 100, 20.0, config, &mut rng),
            Err(ChickenEatError::StaleTask)
        );
    }

    #[test]
    fn confirmed_same_pawn_takeover_rebinds_eating_state_without_resetting_risk_or_cadence() {
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        let mut players = PlayerTracker::default();
        assert!(players.connect(2));
        assert!(players.connect(5));
        assert!(players.connect(7));
        let bot = players.spawn(5, 10, 0x5001).unwrap();
        let other = players.spawn(7, 11, 0x7001).unwrap();
        let old_task = PlayerTask { round, player: bot };
        let other_pawn_task = PlayerTask { round, player: other };

        let mut state = ChickenEatingState::new(old_task);
        let mut config = ChickenConfig::default();
        config.eating.heal.percent = ChickenPercentRange { min: 0.0, max: 0.0 };
        config.eating.risk_offset = 100;
        let mut rng = StdRng::seed_from_u64(101);
        assert_eq!(
            state.consume(old_task, 300, 200, 5.0, config, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 300, healed: 0 })
        );
        assert_eq!(state.undigested(), 1);
        assert_eq!(state.next_digestion_at(), Some(25.0));

        let takeover_controller = players.connection_identity(2).unwrap();
        let adopted = players.takeover(takeover_controller, bot.pawn_handle).unwrap();
        let new_task = PlayerTask { round, player: adopted };
        assert_ne!(new_task.player.slot, old_task.player.slot);
        assert_eq!(new_task.player.pawn_handle, old_task.player.pawn_handle);
        assert!(players.validates(new_task, round, bot.pawn_handle));

        let mut wrong_pawn_state = state.clone();
        assert!(!wrong_pawn_state.rebind_takeover(other_pawn_task));
        assert_eq!(wrong_pawn_state.undigested(), 1);
        assert_eq!(wrong_pawn_state.next_digestion_at(), Some(25.0));

        rounds.reset();
        let wrong_round_task = PlayerTask {
            round: rounds.generation(),
            player: adopted,
        };
        assert_ne!(wrong_round_task.round, old_task.round);
        let mut wrong_round_state = state.clone();
        assert!(!wrong_round_state.rebind_takeover(wrong_round_task));

        assert!(state.rebind_takeover(new_task));
        assert_eq!(state.undigested(), 1);
        assert_eq!(state.next_digestion_at(), Some(25.0));
        assert_eq!(state.consume(old_task, 300, 200, 10.0, config, &mut rng), Err(ChickenEatError::StaleTask));
        assert_eq!(
            state.digest_due(old_task, 24.0, config.eating.digestion_seconds),
            Err(ChickenEatError::StaleTask)
        );
        assert_eq!(
            state.consume(new_task, 300, 200, 10.0, config, &mut rng),
            Ok(ChickenEatOutcome::RiskBlast(config.risk_blast))
        );
        assert_eq!(state.undigested(), 2);
        assert_eq!(state.next_digestion_at(), Some(25.0));
        assert_eq!(state.digest_due(new_task, 24.99, config.eating.digestion_seconds), Ok(0));
        assert_eq!(state.digest_due(new_task, 25.0, config.eating.digestion_seconds), Ok(1));
        assert_eq!(state.next_digestion_at(), Some(45.0));
    }

    #[test]
    fn chicken_and_healthshot_policy_validation_filters_and_caps_are_explicit() {
        assert!(ChickenConfig::default().validate().is_ok());
        let blocked_by_default = ChickenDamageChainConfig::default();
        assert!(filters_chicken_damage_chain(blocked_by_default, ChickenDamageCause::Fire));
        assert!(filters_chicken_damage_chain(blocked_by_default, ChickenDamageCause::Explosion));
        assert!(filters_chicken_damage_chain(blocked_by_default, ChickenDamageCause::ChickenExplosion));
        assert!(!filters_chicken_damage_chain(blocked_by_default, ChickenDamageCause::Other));

        let allow_fire = ChickenDamageChainConfig {
            allow_fire: true,
            ..blocked_by_default
        };
        assert!(!filters_chicken_damage_chain(allow_fire, ChickenDamageCause::Fire));
        assert!(filters_chicken_damage_chain(allow_fire, ChickenDamageCause::Explosion));
        assert!(filters_chicken_damage_chain(allow_fire, ChickenDamageCause::ChickenExplosion));

        assert_eq!(
            use_healthshot(HealthshotConfig::default(), 250, 100),
            HealthshotOutcome::Applied { health: 300, healed: 50 }
        );
        assert_eq!(use_healthshot(HealthshotConfig::default(), 300, 100), HealthshotOutcome::NotConsumed);
        assert_eq!(use_healthshot(HealthshotConfig::default(), 350, 100), HealthshotOutcome::NotConsumed);
        assert_eq!(
            use_healthshot(HealthshotConfig::default(), 90, 101),
            HealthshotOutcome::Applied { health: 140, healed: 50 }
        );
        assert!(
            HealthshotConfig {
                heal_base_fraction: f32::NAN,
                ..HealthshotConfig::default()
            }
            .validate()
            .is_err()
        );
    }
}
