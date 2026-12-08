// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

#[derive(Debug)]
pub struct CombatLife {
    attributes: crate::LifeAttributes,
    shield: Option<i32>,
    protected_until: Option<f32>,
    next_recharge: f32,
    shield_settings: Option<crate::v2::EnergyShieldSettings>,
}

impl CombatLife {
    /// Initialize the life from already resolved settings; do not sample the life again.
    pub fn from_v2(state: &crate::v2::ResolvedPlayerState, now: f32) -> Self {
        let attributes = crate::LifeAttributes {
            health: state.modifiers.health,
            armor: state.modifiers.armor,
            helmet: state.modifiers.helmet,
        };
        let shield_settings = state.mechanisms.energy_shield;
        Self {
            attributes,
            shield: shield_settings.map(|_| attributes.armor),
            protected_until: None,
            next_recharge: shield_settings.map_or(now, |settings| now + settings.recharge_interval_seconds),
            shield_settings,
        }
    }

    /// Update resolved settings without discarding protection, shield charge, or recharge progress.
    pub fn reconfigure_v2(&mut self, state: &crate::v2::ResolvedPlayerState, now: f32) {
        self.attributes = crate::LifeAttributes {
            health: state.modifiers.health,
            armor: state.modifiers.armor,
            helmet: state.modifiers.helmet,
        };
        let next = state.mechanisms.energy_shield;
        if next != self.shield_settings {
            match (self.shield_settings, next) {
                (_, None) => self.shield = None,
                (None, Some(settings)) => {
                    self.shield = Some(self.attributes.armor);
                    self.next_recharge = now + settings.recharge_interval_seconds;
                }
                (Some(_), Some(settings)) => {
                    self.shield = self.shield.map(|value| value.min(self.attributes.armor));
                    self.next_recharge = self.next_recharge.max(now + settings.recharge_interval_seconds);
                }
            }
            self.shield_settings = next;
        }
    }

    pub fn attributes(&self) -> crate::LifeAttributes {
        self.attributes
    }

    pub fn protect(&mut self, now: f32) {
        self.protected_until = Some(now + 0.5);
    }

    pub fn protected(&self, now: f32) -> bool {
        self.protected_until.is_some_and(|until| now < until)
    }

    pub fn shield(&self) -> Option<i32> {
        self.shield
    }

    pub fn lose_native_armor(&mut self, amount: i32) {
        if amount <= 0 {
            return;
        }
        if let Some(shield) = &mut self.shield {
            *shield = shield.saturating_sub(amount).max(0);
        }
    }

    /// Subtract shield units, returning the damage that can reach the player.
    pub fn absorb_v2(&mut self, damage: f32) -> f32 {
        if !damage.is_finite() || damage <= 0.0 {
            return damage;
        }
        let Some(settings) = self.shield_settings else { return damage };
        let Some(shield) = self.shield.as_mut().filter(|shield| **shield > 0) else {
            return damage;
        };
        let old = *shield;
        *shield = shield.saturating_sub((damage / settings.damage_divisor).ceil() as i32).max(0);
        if settings.overflow_damage {
            (damage - old as f32 * settings.damage_divisor).max(0.0)
        } else {
            0.0
        }
    }

    /// Settle the scheduled charge and return armor only when the mechanic changed the balance.
    pub fn recharge(&mut self, now: f32, health: i32, heal: impl FnOnce(i32)) -> Option<i32> {
        let settings = self.shield_settings?;
        let shield = self.shield.as_mut().filter(|shield| **shield > 0 || !settings.permanent_break)?;
        if now < self.next_recharge {
            return None;
        }
        self.next_recharge = now + settings.recharge_interval_seconds;
        let missing = if settings.restore_health_on_recharge {
            (i64::from(self.attributes.health) - i64::from(health)).max(0)
        } else {
            0
        };
        if missing > 0 {
            heal(self.attributes.health);
        }
        let next = i64::from(*shield) + i64::from(settings.recharge_amount) - missing;
        (next >= 0 && next != i64::from(*shield)).then(|| {
            *shield = next.min(i64::from(i32::MAX)) as i32;
            *shield
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{EnergyShieldSettings, OverlayStack, ResolvedPlayerState};
    use rand::{SeedableRng, rngs::StdRng};

    fn default_state() -> ResolvedPlayerState {
        OverlayStack::default().resolve(&mut StdRng::seed_from_u64(1))
    }

    fn shield_state(health: i32, armor: i32) -> ResolvedPlayerState {
        let mut state = default_state();
        state.modifiers.health = health;
        state.modifiers.armor = armor;
        state.modifiers.helmet = armor > 0;
        state.mechanisms.energy_shield = Some(EnergyShieldSettings::default());
        state
    }

    #[test]
    fn life_keeps_its_resolved_attributes_and_a_new_life_uses_the_new_configuration() {
        let mut state = shield_state(123, 500);
        let mut life = CombatLife::from_v2(&state, 0.0);
        let birth = life.attributes();
        assert_eq!(
            birth,
            crate::LifeAttributes {
                health: 123,
                armor: 500,
                helmet: true
            }
        );
        assert_eq!(life.shield(), Some(birth.armor));
        state = shield_state(37, 0);
        let mut hp = 1;
        life.recharge(0.5, hp, |target| hp = target);
        assert_eq!(hp, birth.health);
        assert_eq!(life.attributes(), birth);

        let next_life = CombatLife::from_v2(&state, 1.0);
        assert_eq!(
            next_life.attributes(),
            crate::LifeAttributes {
                health: 37,
                armor: 0,
                helmet: false
            }
        );
        assert_eq!(next_life.shield(), Some(0));
    }

    #[test]
    fn shield_absorbs_the_whole_breaking_hit_and_never_recharges_after_zero() {
        let mut life = CombatLife::from_v2(&shield_state(100, 100), 0.0);
        assert_eq!(life.absorb_v2(0.0), 0.0);
        assert_eq!(life.shield(), Some(100));
        assert_eq!(life.absorb_v2(8.6), 0.0);
        assert_eq!(life.shield(), Some(94));
        assert_eq!(life.absorb_v2(150.0), 0.0);
        assert_eq!(life.shield(), Some(0));
        assert_eq!(life.absorb_v2(150.0), 150.0);
        assert_eq!(life.recharge(1.0, 50, |_| panic!("an empty shield must not heal")), None);
    }

    #[test]
    fn shield_keeps_full_native_armor_values_without_double_subtraction() {
        let mut life = CombatLife::from_v2(&shield_state(100, 255), 0.0);
        assert_eq!(life.recharge(0.49, 100, |_| {}), None);
        assert_eq!(life.recharge(0.5, 100, |_| {}), Some(256));
        assert_eq!(life.shield(), Some(256));

        let mut life = CombatLife::from_v2(&shield_state(100, crate::MAX_NATIVE_ARMOR), 0.0);
        assert_eq!(life.shield(), Some(100_000_000));
        assert_eq!(life.absorb_v2(1.0), 0.0);
        assert_eq!(life.absorb_v2(150.0), 0.0);
        assert_eq!(life.shield(), Some(99_999_899));
    }

    #[test]
    fn native_armor_loss_tracks_the_actual_event_delta_without_ordinary_absorption_scaling() {
        let mut life = CombatLife::from_v2(&shield_state(100, 200), 0.0);
        life.lose_native_armor(7);
        assert_eq!(life.shield(), Some(193));
        life.lose_native_armor(0);
        life.lose_native_armor(-4);
        assert_eq!(life.shield(), Some(193));
        life.lose_native_armor(1000);
        assert_eq!(life.shield(), Some(0));

        let mut ordinary = CombatLife::from_v2(&default_state(), 0.0);
        ordinary.lose_native_armor(7);
        assert_eq!(ordinary.shield(), None);
        assert_eq!(ordinary.recharge(0.5, 50, |_| panic!("no shield")), None);
    }

    #[test]
    fn recharge_preserves_negative_and_exact_zero_boundaries() {
        for (shield, health, expected) in [(100, 90, 91), (1, 90, 1), (1, 98, 0)] {
            let mut life = CombatLife::from_v2(&shield_state(100, shield), 0.0);
            let mut hp = health;
            life.recharge(0.5, hp, |target| hp = target);
            assert_eq!(hp, 100);
            assert_eq!(life.shield(), Some(expected));
        }
    }

    #[test]
    fn protection_expires_at_half_second_and_refreshes() {
        let mut life = CombatLife::from_v2(&default_state(), 10.0);
        assert!(!life.protected(10.0));
        life.protect(10.0);
        assert!(life.protected(10.499));
        assert!(!life.protected(10.5));
        life.protect(11.0);
        assert!(life.protected(11.499));
        assert!(!life.protected(11.5));
    }
}
