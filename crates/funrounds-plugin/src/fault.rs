// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::{Capabilities, GrenadeKind, PlayerIdentity};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mechanism {
    Ammo,
    TaserCharge,
    Bunnyhop,
    PlayerBunnyhop,
    Autostrafe,
    Friction,
    TimeScale,
    GroundAcceleration,
    GroundReverse,
    PlayerGroundAsWorld,
    NoSpread,
    BuyTime,
    BuyLimit,
    BuyAccess,
    BuyAnywhere,
    Money,
    FriendlyFireScale,
    TeammatesAsEnemies,
    RandomSpawnConVar,
    RandomSpawn,
    HideRadar,
    HidePlayerIdentification,
    DropWeapons,
    DropGrenades,
    ShootDroppedGrenades,
    FallDamageScale,
    Bounce,
    RecoilView,
    RecoilImpulse,
    TeamFlash,
    SelfDamage,
    NativeSelfDamage,
    Translucent,
    GhostVisibility,
    GhostBreath,
    SilhouetteGlow,
    CommandAssist,
    SmokeLineOfSight,
    DelayedDamage,
    Reflection,
    ReflectionLifestealFrame,
    ParryReturn,
    TeamDeathmatch,
    Football,
    Chrono,
    ZeusAttack,
    TemporalStasis,
    TargetMovementHold,
    TargetAttackHold,
    WeaponCharge,
    TemporalRewind,
    VisualInvisibility,
    BombTiming,
    ChickenBomb,
    CarryBomb,
    MovingBlast,
    ProjectileDamage,
    Dodgeball,
    ThrowingKnives,
    ViewPunchDecay,
    ThirdPerson,
    ChickenPose,
    PeriodicMovement,
    NoC4,
    MedicalSmoke,
    PeriodicGravity,
    WinCondition,
    BossBattle,
    RespawnWave,
    C4DefuseAccess,
    C4PlantBlock,
    C4Assignment,
    RandomDamage,
    Suicide,
    DeathExplosion,
    PotatoMine,
    Devour,
    GrenadeLauncher,
    GrenadeLauncherIce,
    Healthshot,
    ChickenFollowBlocking,
    ChickenEating,
    DontStop,
    HotFloor,
    BigHead,
    InfernoDamage,
    TeamkillPunishment,
    WallHang,
    Grapple,
    GrenadeGuidance,
    RandomGrenadeFuse,
    GroundKnives,
    ReloadSync,
    FullMagazineReload,
    ExplosiveBullets,
    FriendlyFireHeal,
    ProximityFuse(funrounds_core::GrenadeKind),
}

impl Mechanism {
    fn exclude(self, capabilities: &mut Capabilities) {
        match self {
            Self::Ammo => {
                capabilities.ammo = false;
                capabilities.single_shot = false;
            }
            Self::TaserCharge => capabilities.taser_charge = false,
            Self::Bunnyhop => capabilities.bunnyhop = false,
            Self::PlayerBunnyhop => capabilities.player_bunnyhop = false,
            Self::Autostrafe => capabilities.autostrafe = false,
            Self::Friction => capabilities.friction = false,
            Self::TimeScale => capabilities.time_scale = false,
            Self::GroundAcceleration => {
                capabilities.ground_acceleration = false;
                capabilities.ground_reverse = false;
            }
            Self::GroundReverse => capabilities.ground_reverse = false,
            Self::PlayerGroundAsWorld => capabilities.player_ground_as_world = false,
            Self::NoSpread => capabilities.no_spread = false,
            Self::BuyTime => capabilities.buy_time = false,
            Self::BuyLimit => capabilities.buy_limit = false,
            Self::BuyAccess => capabilities.buy_access = false,
            Self::BuyAnywhere => capabilities.buy_anywhere = false,
            Self::Money => capabilities.money = false,
            Self::FriendlyFireScale => capabilities.friendly_fire_scale = false,
            Self::TeammatesAsEnemies => capabilities.teammates_as_enemies = false,
            Self::RandomSpawnConVar => capabilities.random_spawn_convar = false,
            Self::RandomSpawn => capabilities.random_spawn = false,
            Self::HideRadar => capabilities.hide_radar = false,
            Self::HidePlayerIdentification => capabilities.hide_player_identification = false,
            Self::DropWeapons => capabilities.drop_weapons = false,
            Self::DropGrenades => capabilities.drop_grenades = false,
            Self::ShootDroppedGrenades => capabilities.shoot_dropped_grenades = false,
            Self::FallDamageScale => capabilities.fall_damage_scale = false,
            Self::Bounce => capabilities.bounce = false,
            Self::RecoilView => capabilities.recoil_view = false,
            Self::RecoilImpulse => capabilities.recoil_impulse = false,
            Self::TeamFlash => capabilities.team_flash = false,
            Self::SelfDamage => capabilities.self_damage = false,
            Self::NativeSelfDamage => capabilities.native_self_damage = false,
            Self::Translucent => capabilities.translucent = false,
            Self::GhostVisibility => capabilities.ghost_visibility = false,
            Self::GhostBreath => capabilities.ghost_breath = false,
            Self::SilhouetteGlow => capabilities.silhouette_glow = false,
            Self::CommandAssist => {
                capabilities.view_magnet = false;
                capabilities.los_auto_discharge = false;
            }
            Self::SmokeLineOfSight => capabilities.smoke_line_of_sight = false,
            Self::DelayedDamage => capabilities.delayed_damage = false,
            Self::Reflection => capabilities.reflect_damage = false,
            Self::ReflectionLifestealFrame => capabilities.reflection_lifesteal_frame = false,
            Self::ParryReturn => capabilities.knife_parry_deflect = false,
            Self::Football => capabilities.football = false,
            Self::Chrono => capabilities.chrono = false,
            Self::ZeusAttack => {
                capabilities.chrono = false;
                capabilities.temporal_stasis = false;
            }
            Self::TemporalStasis => capabilities.temporal_stasis = false,
            Self::TargetMovementHold => capabilities.target_movement_hold = false,
            Self::TargetAttackHold => capabilities.target_attack_hold = false,
            Self::WeaponCharge => capabilities.weapon_charge = false,
            Self::TemporalRewind => capabilities.temporal_rewind = false,
            Self::VisualInvisibility => capabilities.translucent = false,
            Self::TeamDeathmatch | Self::WinCondition => capabilities.win_condition = false,
            Self::BossBattle => capabilities.boss_battle = false,
            Self::RespawnWave => capabilities.respawn_wave = false,
            Self::C4DefuseAccess => capabilities.c4_defuse_access = false,
            Self::C4PlantBlock => capabilities.block_c4_plant = false,
            Self::BombTiming => capabilities.bomb_timing = false,
            Self::ChickenBomb => capabilities.chicken_bomb = false,
            Self::CarryBomb => capabilities.carry_bomb = false,
            Self::MovingBlast => {
                capabilities.chicken_bomb = false;
                capabilities.carry_bomb = false;
            }
            Self::ProjectileDamage => {
                capabilities.dodgeball = false;
                capabilities.throwing_knives = false;
                capabilities.knife_fan = false;
            }
            Self::Dodgeball => capabilities.dodgeball = false,
            Self::ThrowingKnives => {
                capabilities.throwing_knives = false;
                capabilities.knife_fan = false;
            }
            Self::ViewPunchDecay => capabilities.view_punch_decay = false,
            Self::ThirdPerson => capabilities.third_person = false,
            Self::ChickenPose => capabilities.chicken_pose = false,
            Self::PeriodicMovement => {
                capabilities.periodic_speed = false;
                capabilities.periodic_gravity = false;
            }
            Self::PeriodicGravity => capabilities.periodic_gravity = false,
            Self::NoC4 | Self::C4Assignment => capabilities.c4_assignment = false,
            Self::MedicalSmoke => capabilities.medical_smoke = false,
            Self::RandomDamage => capabilities.random_damage = false,
            Self::Suicide => capabilities.suicide = false,
            Self::DeathExplosion => capabilities.death_explosion = false,
            Self::PotatoMine => capabilities.potato_mine = false,
            Self::Devour => capabilities.devour = false,
            Self::GrenadeLauncher => capabilities.grenade_launcher = false,
            Self::GrenadeLauncherIce => capabilities.grenade_launcher_flight = false,
            Self::Healthshot => capabilities.healthshot = false,
            Self::ChickenFollowBlocking => capabilities.ordinary_chickens = false,
            Self::ChickenEating => {}
            Self::DontStop => capabilities.dont_stop = false,
            Self::HotFloor => capabilities.hot_floor = false,
            Self::BigHead => capabilities.big_head = false,
            Self::InfernoDamage => capabilities.inferno_damage = false,
            Self::TeamkillPunishment => capabilities.teamkill_punishment = false,
            Self::WallHang => capabilities.wall_hang = false,
            Self::Grapple => capabilities.grapple = false,
            Self::GrenadeGuidance => capabilities.grenade_guidance = false,
            Self::RandomGrenadeFuse => {
                capabilities.random_grenade_fuse = false;
                capabilities.he_dud_conversion = false;
            }
            Self::GroundKnives => capabilities.ground_knives = false,
            Self::ReloadSync => capabilities.reload_sync = false,
            Self::FullMagazineReload => capabilities.allow_full_magazine_reload = false,
            Self::ExplosiveBullets => capabilities.explosive_bullets = false,
            Self::FriendlyFireHeal => capabilities.friendly_fire_heal = false,
            Self::ProximityFuse(kind) => match kind {
                funrounds_core::GrenadeKind::He => capabilities.proximity_he = false,
                funrounds_core::GrenadeKind::Flash => capabilities.proximity_flash = false,
                funrounds_core::GrenadeKind::Smoke => capabilities.proximity_smoke = false,
                funrounds_core::GrenadeKind::Molotov => capabilities.proximity_molotov = false,
                funrounds_core::GrenadeKind::Incendiary => capabilities.proximity_incendiary = false,
                funrounds_core::GrenadeKind::Decoy => capabilities.proximity_decoy = false,
            },
        }
    }
}

/// A player transaction has no authority over a round or a shared capability.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PlayerFailure {
    Stale(String),
    Failed {
        operation: &'static str,
        reason: Option<&'static str>,
        detail: String,
    },
}

pub(crate) type PlayerResult<T> = Result<T, PlayerFailure>;

impl PlayerFailure {
    pub(crate) fn stale(detail: impl Into<String>) -> Self {
        Self::Stale(detail.into())
    }

    pub(crate) fn failed(operation: &'static str, detail: impl Into<String>) -> Self {
        Self::Failed {
            operation,
            reason: None,
            detail: detail.into(),
        }
    }

    pub(crate) fn observed(operation: &'static str, reason: &'static str, detail: impl Into<String>) -> Self {
        Self::Failed {
            operation,
            reason: Some(reason),
            detail: detail.into(),
        }
    }

    pub(crate) fn into_fault(self, player: PlayerIdentity) -> Fault {
        let pawn = player.pawn_handle;
        match self {
            Self::Stale(detail) => Fault::cancelled(format!("pawn={pawn}: {detail}")).for_player(player),
            Self::Failed { operation, reason, detail } => {
                let fault = Fault::operation(operation, format!("pawn={pawn}: {detail}")).for_player(player);
                match reason {
                    Some(reason) => fault.with_reason(reason),
                    None => fault,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Cancelled,
    Operation(&'static str),
    Round,
    Mechanism(Mechanism),
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub scope: Scope,
    pub(crate) slot: Option<i32>,
    pub(crate) connection_id: Option<u64>,
    pub(crate) reason: Option<&'static str>,
    pub(crate) grenade: Option<GrenadeKind>,
    message: String,
}

impl Fault {
    pub fn operation(name: &'static str, message: impl Into<String>) -> Self {
        Self::with_scope(Scope::Operation(name), message)
    }

    pub(crate) fn operation_for_slot(name: &'static str, slot: i32, message: impl Into<String>) -> Self {
        Self {
            slot: Some(slot),
            ..Self::operation(name, message)
        }
    }

    pub(crate) fn with_scope(scope: Scope, message: impl Into<String>) -> Self {
        Self {
            scope,
            slot: None,
            connection_id: None,
            reason: None,
            grenade: None,
            message: message.into(),
        }
    }

    pub(crate) fn with_reason(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    pub(crate) fn with_grenade(mut self, grenade: GrenadeKind) -> Self {
        self.grenade = Some(grenade);
        self
    }

    pub(crate) fn for_player(mut self, player: PlayerIdentity) -> Self {
        self.slot = Some(player.slot);
        self.connection_id = Some(player.connection_generation());
        self
    }

    pub(crate) fn requires_recovery(&self) -> bool {
        matches!(self.scope, Scope::Round | Scope::Mechanism(_) | Scope::Global)
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::with_scope(Scope::Cancelled, message)
    }

    pub fn mechanism(mechanism: Mechanism, message: impl Into<String>) -> Self {
        Self::with_scope(Scope::Mechanism(mechanism), message)
    }

    pub fn round(message: impl Into<String>) -> Self {
        Self::with_scope(Scope::Round, message)
    }

    pub fn global(message: impl Into<String>) -> Self {
        Self::with_scope(Scope::Global, message)
    }

    pub fn context(mut self, context: impl fmt::Display) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(slot) = self.slot {
            write!(f, "slot={slot} ")?;
        }
        self.message.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    Ready,
    Recovering,
    Stopped,
}

pub(crate) struct OperationWarning {
    pub fault: Fault,
    pub occurrences: usize,
}

impl OperationWarning {
    fn matches_player_operation(&self, player: PlayerIdentity, operation: &'static str, grenade: Option<GrenadeKind>) -> bool {
        self.fault.scope == Scope::Operation(operation)
            && self.fault.grenade == grenade
            && self.fault.slot == Some(player.slot)
            && self.fault.connection_id == Some(player.connection_generation())
    }
}

pub struct Faults {
    available: Capabilities,
    pub recovery: Recovery,
    reasons: Vec<(Scope, String)>,
    operation_warnings: Vec<OperationWarning>,
}

impl Faults {
    pub fn new(available: Capabilities) -> Self {
        Self {
            available,
            recovery: Recovery::Ready,
            reasons: Vec::new(),
            operation_warnings: Vec::new(),
        }
    }

    pub(crate) fn finish_operation_round(&mut self) -> impl Iterator<Item = OperationWarning> + '_ {
        self.operation_warnings.drain(..).filter(|warning| warning.occurrences > 1)
    }

    pub(crate) fn finish_player_operation(
        &mut self,
        player: PlayerIdentity,
        operation: &'static str,
        grenade: Option<GrenadeKind>,
    ) -> impl Iterator<Item = OperationWarning> + '_ {
        self.operation_warnings
            .extract_if(.., move |warning| warning.matches_player_operation(player, operation, grenade))
            .filter(|warning| warning.occurrences > 1)
    }

    pub(crate) fn operation_warning_count(&self) -> usize {
        self.operation_warnings.len()
    }

    pub(crate) fn record_operation(&mut self, fault: &Fault, connection_id: Option<u64>) -> bool {
        if let Some(warning) = self.operation_warnings.iter_mut().find(|warning| {
            warning.fault.scope == fault.scope
                && warning.fault.slot == fault.slot
                && warning.fault.grenade == fault.grenade
                && match (warning.fault.reason, fault.reason) {
                    (Some(previous), Some(current)) => previous == current,
                    (None, None) => warning.fault.message == fault.message,
                    _ => false,
                }
                && warning.fault.connection_id == connection_id
        }) {
            warning.occurrences += 1;
            return false;
        }
        self.operation_warnings.push(OperationWarning {
            fault: Fault {
                connection_id,
                ..fault.clone()
            },
            occurrences: 1,
        });
        true
    }

    pub fn record(&mut self, fault: &Fault) -> bool {
        match fault.scope {
            Scope::Cancelled => return false,
            Scope::Operation(_) => return self.record_operation(fault, fault.connection_id),
            Scope::Round => {
                if self.recovery != Recovery::Stopped {
                    self.recovery = Recovery::Recovering;
                }
            }
            Scope::Mechanism(mechanism) => {
                mechanism.exclude(&mut self.available);
                if self.recovery != Recovery::Stopped {
                    self.recovery = Recovery::Recovering;
                }
            }
            Scope::Global => self.recovery = Recovery::Stopped,
        }
        let reason = (fault.scope, fault.to_string());
        if self.reasons.contains(&reason) {
            return false;
        }
        self.reasons.push(reason);
        true
    }

    /// Excludes one optional capability without putting unrelated gameplay into recovery.
    pub fn exclude(&mut self, mechanism: Mechanism, message: impl Into<String>) -> bool {
        mechanism.exclude(&mut self.available);
        let reason = (Scope::Mechanism(mechanism), message.into());
        if self.reasons.contains(&reason) {
            return false;
        }
        self.reasons.push(reason);
        true
    }

    pub fn capabilities(&self) -> Capabilities {
        if self.recovery == Recovery::Stopped {
            Capabilities::default()
        } else {
            self.available
        }
    }

    /// Promotes wall hang after its schema-dependent native probe becomes ready.
    /// A recorded runtime failure remains sticky for this recovery epoch.
    pub fn enable_wall_hang(&mut self) -> bool {
        if self.recovery == Recovery::Stopped || self.reasons.iter().any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::WallHang)) {
            return false;
        }
        let changed = !self.available.wall_hang;
        self.available.wall_hang = true;
        changed
    }

    pub fn enable_chrono(&mut self) -> bool {
        if self.recovery == Recovery::Stopped
            || self
                .reasons
                .iter()
                .any(|(scope, _)| matches!(scope, Scope::Mechanism(Mechanism::Chrono | Mechanism::ZeusAttack)))
        {
            return false;
        }
        let changed = !self.available.chrono;
        self.available.chrono = true;
        changed
    }

    pub fn awaiting_weapon_charge_support(&self) -> bool {
        self.recovery != Recovery::Stopped
            && !self.available.weapon_charge
            && !self.reasons.iter().any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::WeaponCharge))
    }

    pub fn enable_weapon_charge(&mut self) {
        self.available.weapon_charge = true;
    }

    pub fn awaiting_assist_support(&self) -> bool {
        self.recovery != Recovery::Stopped
            && (!self.available.view_magnet || !self.available.los_auto_discharge)
            && !self.reasons.iter().any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::CommandAssist))
    }

    pub fn enable_assist(&mut self) {
        self.available.view_magnet = true;
        self.available.los_auto_discharge = true;
    }

    pub fn awaiting_smoke_los_support(&self) -> bool {
        self.recovery != Recovery::Stopped
            && !self.available.smoke_line_of_sight
            && !self
                .reasons
                .iter()
                .any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::SmokeLineOfSight))
    }

    pub fn enable_smoke_line_of_sight(&mut self) {
        self.available.smoke_line_of_sight = true;
    }

    pub fn enable_recipe_capabilities(&mut self, inspect: bool, aim: bool, behind: bool) {
        self.available.recipe_inspect |= inspect;
        self.available.recipe_inspect_target |= aim;
        self.available.spatial_transfer |= behind;
    }

    pub fn awaiting_target_attack_support(&self) -> bool {
        !self.available.target_attack_hold
            && !self
                .reasons
                .iter()
                .any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::TargetAttackHold))
    }

    pub fn enable_target_attack_hold(&mut self) {
        self.available.target_attack_hold = true;
    }

    pub fn enable_temporal_rewind(&mut self) -> bool {
        if self.recovery == Recovery::Stopped
            || self
                .reasons
                .iter()
                .any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::TemporalRewind))
        {
            return false;
        }
        let changed = !self.available.temporal_rewind;
        self.available.temporal_rewind = true;
        changed
    }

    /// Promotes grapple after its schema-dependent use-target probe and callback are ready.
    pub fn enable_grapple(&mut self) -> bool {
        if self.recovery == Recovery::Stopped || self.reasons.iter().any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::Grapple)) {
            return false;
        }
        let changed = !self.available.grapple;
        self.available.grapple = true;
        changed
    }

    /// Promotes HE guidance only after its spawn observer has been attached.
    pub fn enable_grenade_guidance(&mut self) -> bool {
        if self.recovery == Recovery::Stopped
            || self
                .reasons
                .iter()
                .any(|(scope, _)| *scope == Scope::Mechanism(Mechanism::GrenadeGuidance))
        {
            return false;
        }
        let changed = !self.available.grenade_guidance;
        self.available.grenade_guidance = true;
        changed
    }

    pub(crate) fn set_wood_build_available(&mut self, available: bool) {
        self.available.wood_build = available;
    }

    pub fn finish_cleanup(&mut self, complete: bool) -> bool {
        if self.recovery != Recovery::Recovering || !complete {
            return false;
        }
        self.recovery = Recovery::Ready;
        true
    }

    pub fn reasons(&self) -> String {
        self.reasons
            .iter()
            .map(|(scope, reason)| format!("{scope:?}:[{reason}]"))
            .collect::<Vec<_>>()
            .join(";")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::v2::RoundController;
    use funrounds_core::{NextMode, Phase};
    use rand::{SeedableRng, rngs::StdRng};

    fn available() -> Capabilities {
        Capabilities {
            equipment: true,
            health: true,
            lifesteal: true,
            armor: true,
            gravity: true,
            speed: true,
            health_damage: true,
            health_speed: true,
            health_decay: true,
            self_push: true,
            helmet: true,
            clear_weapons: true,
            give_weapons: true,
            give_knife: true,
            ammo: true,
            single_shot: true,
            no_spread: true,
            color: true,
            headshots: true,
            weapon_damage: true,
            self_damage: true,
            native_self_damage: true,
            reflect_damage: true,
            reflection_lifesteal_frame: true,
            grenade_replenishment: true,
            bomb_timing: true,
            bomb_tracking: true,
            chicken_bomb: true,
            carry_bomb: true,
            bomb_bounce: true,
            dodgeball: true,
            throwing_knives: true,
            ordinary_chickens: true,
            win_condition: true,
            c4_assignment: true,
            c4_purchase: true,
            respawn: true,
            buy_time: true,
            buy_limit: true,
            friendly_fire_scale: true,
            teammates_as_enemies: true,
            random_spawn_convar: true,
            random_spawn: true,
            drop_weapons: true,
            drop_grenades: true,
            fall_damage_scale: true,
            afterburn: true,
            hot_floor: true,
            dont_stop: true,
            big_head: true,
            translucent: true,
            ghost_visibility: true,
            ghost_breath: true,
            silhouette_glow: true,
            view_magnet: true,
            los_auto_discharge: true,
            smoke_line_of_sight: true,
            long_flash: true,
            regeneration: true,
            chicken_aura: true,
            ..Capabilities::default()
        }
    }

    #[test]
    fn dependency_failures_exclude_shared_aliases_without_disabling_other_capabilities() {
        let original = available();
        for (mechanism, expected) in [
            (
                Mechanism::BombTiming,
                Capabilities {
                    bomb_timing: false,
                    ..original
                },
            ),
            (
                Mechanism::MovingBlast,
                Capabilities {
                    chicken_bomb: false,
                    carry_bomb: false,
                    ..original
                },
            ),
            (
                Mechanism::ProjectileDamage,
                Capabilities {
                    dodgeball: false,
                    throwing_knives: false,
                    ..original
                },
            ),
            (
                Mechanism::Dodgeball,
                Capabilities {
                    dodgeball: false,
                    ..original
                },
            ),
            (
                Mechanism::ChickenFollowBlocking,
                Capabilities {
                    ordinary_chickens: false,
                    ..original
                },
            ),
            (
                Mechanism::ThrowingKnives,
                Capabilities {
                    throwing_knives: false,
                    ..original
                },
            ),
            (
                Mechanism::SelfDamage,
                Capabilities {
                    self_damage: false,
                    ..original
                },
            ),
            (
                Mechanism::NativeSelfDamage,
                Capabilities {
                    native_self_damage: false,
                    ..original
                },
            ),
            (
                Mechanism::Reflection,
                Capabilities {
                    reflect_damage: false,
                    ..original
                },
            ),
            (
                Mechanism::ReflectionLifestealFrame,
                Capabilities {
                    reflection_lifesteal_frame: false,
                    ..original
                },
            ),
            (Mechanism::BigHead, Capabilities { big_head: false, ..original }),
            (
                Mechanism::CommandAssist,
                Capabilities {
                    view_magnet: false,
                    los_auto_discharge: false,
                    ..original
                },
            ),
            (
                Mechanism::SmokeLineOfSight,
                Capabilities {
                    smoke_line_of_sight: false,
                    ..original
                },
            ),
        ] {
            let mut faults = Faults::new(original);
            let fault = Fault::mechanism(mechanism, "native readback mismatch");
            assert!(faults.record(&fault));
            assert!(!faults.record(&fault));
            assert_eq!(faults.capabilities(), expected);
            assert_eq!(faults.recovery, Recovery::Recovering);
            assert!(!faults.finish_cleanup(false));
            assert!(faults.finish_cleanup(true));
            assert_eq!(faults.recovery, Recovery::Ready);
            assert_eq!(faults.capabilities(), expected);
            assert_eq!(faults.reasons.len(), 1);
        }
    }

    #[test]
    fn c4_assignment_failure_excludes_only_c4_assignment_modes() {
        let mut faults = Faults::new(available());
        assert!(faults.record(&Fault::mechanism(Mechanism::C4Assignment, "C4 assignment write failed")));
        assert!(!faults.capabilities().c4_assignment);
        assert!(faults.capabilities().win_condition);
        assert!(faults.capabilities().bomb_timing);
    }

    #[test]
    fn ghost_failures_quarantine_only_the_affected_ghost_capability() {
        let original = available();
        let mut visibility = Faults::new(original);
        assert!(visibility.record(&Fault::mechanism(Mechanism::GhostVisibility, "ghost hook publication failed")));
        let after_visibility = visibility.capabilities();
        assert!(!after_visibility.ghost_visibility);
        assert!(after_visibility.ghost_breath);
        assert!(after_visibility.translucent);
        assert!(after_visibility.give_weapons);

        let mut breath = Faults::new(original);
        assert!(breath.record(&Fault::mechanism(Mechanism::GhostBreath, "ghost sound playback failed")));
        let after_breath = breath.capabilities();
        assert!(!after_breath.ghost_breath);
        assert!(after_breath.ghost_visibility);
        assert!(after_breath.translucent);
        assert!(after_breath.give_weapons);
    }

    #[test]
    fn cancellation_does_not_quarantine_or_interrupt_a_healthy_round() {
        let original = available();
        let mut faults = Faults::new(original);
        for message in [
            "new life on the same pawn",
            "new connection in the same slot",
            "original item no longer owned",
        ] {
            assert!(!faults.record(&Fault::cancelled(message)));
        }
        assert_eq!(faults.capabilities(), original);
        assert_eq!(faults.recovery, Recovery::Ready);
        assert!(faults.reasons.is_empty());
    }

    #[test]
    fn operation_warnings_are_summarized_without_changing_recovery_or_capabilities() {
        let original = available();
        let mut faults = Faults::new(original);
        let fault = Fault::operation_for_slot("money.income", 3, "pawn=12345: player cash service is unavailable");
        let other_slot = Fault::operation_for_slot("money.income", 4, "pawn=12347: player cash service is unavailable");
        let other_reason = Fault::operation_for_slot("money.income", 3, "pawn=12345: player identity changed before cash access");
        assert!(faults.record(&fault));
        assert!(!faults.record(&fault));
        assert!(faults.record(&other_slot));
        assert!(!faults.record(&fault));
        assert!(faults.record(&other_reason));
        assert_eq!(faults.operation_warning_count(), 3);
        assert_eq!(faults.recovery, Recovery::Ready);
        assert_eq!(faults.capabilities(), original);
        let warnings: Vec<_> = faults.finish_operation_round().collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].fault, fault);
        assert_eq!(warnings[0].occurrences, 3);
        assert_eq!(faults.operation_warning_count(), 0);
        assert!(faults.record(&fault));
    }

    #[test]
    fn repeated_operation_counts_follow_the_connection_not_the_reused_slot() {
        let mut tracker = funrounds_core::PlayerTracker::default();
        let mut faults = Faults::new(available());
        let fault = Fault::operation_for_slot("grenade_refill", 3, "item grant rejected handle=303").with_reason("grant_rejected");
        assert!(tracker.connect(3));
        let first = tracker.spawn(3, 1, 303).unwrap();
        assert!(faults.record_operation(&fault, Some(first.connection_generation())));
        let next_life = tracker.spawn(3, 2, 304).unwrap();
        let repeated = Fault::operation_for_slot("grenade_refill", 3, "item grant rejected handle=304").with_reason("grant_rejected");
        assert!(!faults.record_operation(&repeated, Some(next_life.connection_generation())));
        assert!(tracker.disconnect(3));
        assert!(tracker.connect(3));
        assert!(faults.record_operation(&fault, tracker.connection_identity(3).map(PlayerIdentity::connection_generation)));
        let warnings: Vec<_> = faults.finish_operation_round().collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].fault.connection_id, Some(first.connection_generation()));
        assert_eq!(warnings[0].fault.to_string(), "slot=3 item grant rejected handle=303");
        assert_eq!(warnings[0].occurrences, 2);
    }

    #[test]
    fn recovery_finishes_only_the_matching_player_operation_and_target() {
        let mut tracker = funrounds_core::PlayerTracker::default();
        tracker.connect(2);
        tracker.connect(3);
        let a = tracker.connection_identity(2).unwrap();
        let b = tracker.connection_identity(3).unwrap();
        let mut faults = Faults::new(available());
        let warning = |player: PlayerIdentity, operation, grenade| {
            let fault = Fault::operation(operation, "write rejected").for_player(player);
            match grenade {
                Some(grenade) => fault.with_grenade(grenade),
                None => fault,
            }
        };
        let a_he = warning(a, "grenade_refill", Some(GrenadeKind::He));
        let a_flash = warning(a, "grenade_refill", Some(GrenadeKind::Flash));
        let b_he = warning(b, "grenade_refill", Some(GrenadeKind::He));
        let a_other = warning(a, "healthshot.use", None);
        for fault in [&a_he, &a_flash, &b_he, &a_other] {
            assert!(faults.record(fault));
            assert!(!faults.record(fault));
        }

        let summary: Vec<_> = faults.finish_player_operation(a, "grenade_refill", Some(GrenadeKind::He)).collect();
        assert_eq!(summary.len(), 1);
        assert_eq!(summary[0].fault, a_he);
        assert_eq!(summary[0].occurrences, 2);
        assert!(faults.record(&a_he));
        for fault in [&a_flash, &b_he, &a_other] {
            assert!(!faults.record(fault));
        }
    }

    #[test]
    fn unconfirmed_hook_detach_stays_stopped_after_successful_cleanup_and_later_local_faults() {
        let mut faults = Faults::new(available());
        faults.record(&Fault::mechanism(Mechanism::ThrowingKnives, "knife creation"));
        faults.record(&Fault::global("native hook detach unconfirmed"));
        assert_eq!(faults.capabilities(), Capabilities::default());
        assert!(!faults.finish_cleanup(false));
        assert!(!faults.finish_cleanup(true));
        faults.record(&Fault::mechanism(Mechanism::NoSpread, "no-spread mismatch"));
        faults.record(&Fault::round("an active mode lost a required capability"));
        faults.record(&Fault::operation("loadout", "slot=3 pawn=456: grant failed"));
        assert_eq!(faults.recovery, Recovery::Stopped);
        assert_eq!(faults.capabilities(), Capabilities::default());
        assert!(faults.reasons().contains("native hook detach unconfirmed"));
    }

    #[test]
    fn shared_engine_ammo_failure_excludes_all_explicit_ammo_rules() {
        let original = available();
        let mut faults = Faults::new(original);
        faults.record(&Fault::mechanism(Mechanism::Ammo, "sv_infinite_ammo write verification failed"));
        assert_eq!(
            faults.capabilities(),
            Capabilities {
                ammo: false,
                single_shot: false,
                ..original
            }
        );
        assert_eq!(faults.recovery, Recovery::Recovering);
    }

    #[test]
    fn round_failure_requires_cleanup_without_excluding_available_capabilities() {
        let original = available();
        let mut faults = Faults::new(original);
        let fault = Fault::round("an active mode lost a required capability");
        assert!(faults.record(&fault));
        assert_eq!(faults.capabilities(), original);
        assert_eq!(faults.recovery, Recovery::Recovering);
        assert!(!faults.finish_cleanup(false));
        assert!(faults.finish_cleanup(true));
        assert_eq!(faults.recovery, Recovery::Ready);
        assert_eq!(faults.capabilities(), original);
        // The same failure in a later round still requires cleanup even though
        // the diagnostic is already recorded.
        assert!(!faults.record(&fault));
        assert_eq!(faults.recovery, Recovery::Recovering);
    }

    #[test]
    fn pending_recovery_consumes_the_round_key_and_reload_enable_map_reset_keep_quarantine() {
        let source = r#"{
    "modes": [
        {
            "id": "knife",
            "enabled": true,
            "name": "Throwing knife",
            "description": "Synthetic capability-dependent mode",
            "abilities": {
                "throwing_knives": true
            },
            "loadout": {
                "give_knife": "all"
            }
        },
        {
            "id": "ordinary",
            "enabled": true,
            "name": "Ordinary",
            "description": "Synthetic baseline mode"
        }
    ]
}"#;
        let config = crate::runtime::parse_test_config(source).unwrap();
        let mut faults = Faults::new(available());
        let mut controller = RoundController::new(Some(config), faults.capabilities()).unwrap();
        let mut rng = StdRng::seed_from_u64(7);
        controller.force_next(NextMode::Id("knife".into())).unwrap();
        let first = controller.round_key(1);
        assert!(controller.is_new_round(first));
        assert!(controller.start_round(first, false, &mut rng));
        assert!(controller.freeze_end(first));
        let previous_generation = controller.generation();
        faults.record(&Fault::mechanism(Mechanism::ThrowingKnives, "knife Touch unavailable"));
        controller.set_capabilities(faults.capabilities());
        assert!(!controller.active_mode_supported());
        controller.clear_active_round();
        assert_ne!(controller.generation(), previous_generation);
        assert_eq!(controller.phase(), Phase::Idle);
        let blocked = controller.round_key(2);
        assert!(controller.start_round(blocked, faults.recovery != Recovery::Ready, &mut rng));
        assert!(!faults.finish_cleanup(false));
        assert!(faults.finish_cleanup(true));
        assert!(!controller.is_new_round(blocked));
        assert!(!controller.start_round(blocked, false, &mut rng));
        assert!(!controller.is_new_round(first));
        assert_eq!(controller.phase(), Phase::Idle);
        controller.queue_config(crate::runtime::parse_test_config(source).unwrap());
        controller.set_enabled(false);
        controller.set_enabled(true);
        assert!(controller.force_next(NextMode::Id("knife".into())).is_err());
        controller.reset();
        assert_eq!(controller.capabilities(), faults.capabilities());
        controller.force_next(NextMode::Id("ordinary".into())).unwrap();
        let next = controller.round_key(3);
        assert!(controller.start_round(next, false, &mut rng));
        assert_eq!(controller.current_mode().unwrap().id, "ordinary");
        assert!(controller.freeze_end(next));
        assert_eq!(controller.phase(), Phase::Running);
    }
}
