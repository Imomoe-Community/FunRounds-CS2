// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Mode;

impl Mode {
    pub fn roll_helmet_headshot_block(&self, rng: &mut impl rand::Rng) -> bool {
        rand::RngExt::random_ratio(rng, u32::from(self.helmet_headshot_block_percent), 100)
    }

    pub fn native_self_damage_enabled(&self) -> bool {
        matches!(self.self_damage, Some(crate::SelfDamage::Native { amount }) if amount > 0.0)
    }

    pub fn self_damage_finish_enabled(&self) -> bool {
        matches!(self.self_damage, Some(crate::SelfDamage::MissPenalty)) || self.native_self_damage_enabled()
    }
}

pub fn weapon_damage_scale(mode: &Mode, weapon: Option<&str>, player_attack: bool) -> f32 {
    if !player_attack {
        return 1.0;
    }
    weapon.map_or(1.0, |id| mode.damage.weapons.multiplier(id))
}

#[derive(Debug)]
pub struct CombatLife {
    attributes: crate::LifeAttributes,
    shield: Option<i32>,
    protected_until: Option<f32>,
    next_recharge: f32,
}

impl CombatLife {
    pub fn new(mode: &Mode, now: f32, rng: &mut impl rand::Rng) -> Self {
        let attributes = mode.sample_attributes(rng);
        Self {
            attributes,
            shield: mode.energy_shield.then_some(attributes.armor),
            protected_until: mode.spawn_protection.then_some(now + 0.5),
            next_recharge: now + 0.5,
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

    pub fn absorb(&mut self, damage: f32) -> bool {
        let Some(shield) = self.shield.as_mut().filter(|shield| **shield > 0) else {
            return false;
        };
        *shield = shield.saturating_sub((f64::from(damage) / 1.5).ceil().max(0.0) as i32).max(0);
        true
    }

    /// Settle the scheduled charge and return armor only when the mechanic changed the balance.
    pub fn recharge(&mut self, now: f32, health: i32, heal: impl FnOnce(i32)) -> Option<i32> {
        let shield = self.shield.as_mut().filter(|shield| **shield > 0)?;
        if now < self.next_recharge {
            return None;
        }
        self.next_recharge = now + 0.5;
        let missing = (i64::from(self.attributes.health) - i64::from(health)).max(0);
        if missing > 0 {
            heal(self.attributes.health);
        }
        // A negative balance is not a write; reaching exactly zero stops charging.
        let next = i64::from(*shield) + 1 - missing;
        if next < 0 {
            return None;
        }
        let next = next.min(i64::from(i32::MAX)) as i32;
        if next == *shield {
            return None;
        }
        *shield = next;
        Some(next)
    }
}

// Self damage can consume a shield without entering PvP reflection or knife rules.
pub fn combat_hit(mode: &Mode, life: &mut CombatLife, eligible: bool, allowed_self: bool, knife: bool, incoming: f32) -> (bool, Option<f32>) {
    if !(eligible || allowed_self) {
        return (false, None);
    }
    if eligible && knife && mode.damage.weapons.multiplier("knife") == 0.0 {
        return (true, None);
    }
    if life.absorb(incoming) {
        return (true, None);
    }
    if !eligible {
        return (false, None);
    }
    let reflected = mode.reflect_damage.map(|ratio| incoming * ratio).filter(|damage| *damage > 0.0);
    (false, reflected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode() -> Mode {
        crate::Config::parse(
            r#"{
    "modes": [
        {
            "id": "combat",
            "enabled": true,
            "name": "Combat test",
            "description": "Synthetic combat settings",
            "stats": {
                "health": 100,
                "armor": 100
            },
            "combat": {
                "energy_shield": true,
                "spawn_protection": true,
                "kill_protection": true
            }
        }
    ]
}"#,
        )
        .unwrap()
        .modes
        .remove(0)
    }

    #[test]
    fn each_life_keeps_its_sampled_base_and_a_new_life_uses_the_new_configuration() {
        use rand::{SeedableRng, rngs::StdRng};
        let mut mode = mode();
        mode.health = crate::AttributeValue::Range(crate::AttributeRange { min: 123, max: 789 });
        mode.armor = crate::AttributeValue::Range(crate::AttributeRange { min: 500, max: 1000 });
        mode.helmet = crate::HelmetValue::FromArmor;
        let mut rng = StdRng::seed_from_u64(42);
        let mut life = CombatLife::new(&mode, 0.0, &mut rng);
        let birth = life.attributes();
        assert!((123..=789).contains(&birth.health));
        assert!((500..=1000).contains(&birth.armor));
        assert_eq!(life.shield(), Some(birth.armor));
        mode.health = crate::AttributeValue::Fixed(37);
        mode.armor = crate::AttributeValue::Fixed(0);
        life.protect(0.0);
        let mut hp = 1;
        life.recharge(0.5, hp, |target| hp = target);
        assert_eq!(hp, birth.health);
        assert_eq!(life.attributes(), birth);
        let next_life = CombatLife::new(&mode, 1.0, &mut rng);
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
        let mode = mode();
        let mut life = CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert_eq!(combat_hit(&mode, &mut life, true, false, false, 150.0), (true, None));
        assert_eq!(life.shield(), Some(0));
        assert_eq!(combat_hit(&mode, &mut life, true, false, false, 150.0), (false, None));
        assert_eq!(life.recharge(1.0, 50, |_| panic!("an empty shield must not heal")), None);
        life.shield = Some(1);
        assert!(life.absorb(10000.0));
        assert_eq!(life.shield(), Some(0));
    }

    #[test]
    fn shield_keeps_full_native_armor_values_without_double_subtraction() {
        let mut life = CombatLife::new(&mode(), 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        life.shield = Some(255);
        assert_eq!(life.recharge(0.49, 100, |_| {}), None);
        assert_eq!(life.recharge(0.5, 100, |_| {}), Some(256));
        assert_eq!(life.shield(), Some(256));
        let mut high = mode();
        high.armor = crate::AttributeValue::Fixed(crate::MAX_NATIVE_ARMOR);
        let mut life = CombatLife::new(&high, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert_eq!(life.shield(), Some(100_000_000));
        assert!(life.absorb(1.0));
        assert!(life.absorb(150.0));
        assert_eq!(life.shield(), Some(99_999_899));
    }

    #[test]
    fn native_armor_loss_tracks_the_actual_event_delta_without_ordinary_absorption_scaling() {
        let mut life = CombatLife::new(&mode(), 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        life.shield = Some(200);
        life.lose_native_armor(7);
        assert_eq!(life.shield(), Some(193));
        life.lose_native_armor(0);
        life.lose_native_armor(-4);
        assert_eq!(life.shield(), Some(193));
        life.lose_native_armor(1000);
        assert_eq!(life.shield(), Some(0));

        let mut ordinary_mode = mode();
        ordinary_mode.energy_shield = false;
        let mut ordinary = CombatLife::new(&ordinary_mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        ordinary.lose_native_armor(7);
        assert_eq!(ordinary.shield(), None);
    }

    #[test]
    fn allowed_self_damage_absorbs_the_breaking_hit_without_reflection_or_knife_rules() {
        let mut mode = mode();
        mode.reflect_damage = Some(0.95);
        mode.damage.weapons.0.insert("knife".into(), 0.0);
        let mut life = CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert_eq!(combat_hit(&mode, &mut life, false, false, true, 8.6), (false, None));
        assert_eq!(life.shield(), Some(100));
        assert_eq!(combat_hit(&mode, &mut life, false, true, true, 0.0), (true, None));
        assert_eq!(life.shield(), Some(100));
        assert_eq!(combat_hit(&mode, &mut life, false, true, true, 8.6), (true, None));
        assert_eq!(life.shield(), Some(94));
        life.shield = Some(1);
        assert_eq!(combat_hit(&mode, &mut life, false, true, true, 8.6), (true, None));
        assert_eq!(life.shield(), Some(0));
        assert_eq!(combat_hit(&mode, &mut life, false, true, true, 8.6), (false, None));
    }

    #[test]
    fn recharge_preserves_negative_and_exact_zero_legacy_boundaries() {
        for (shield, health, expected) in [(100, 90, 91), (1, 90, 1), (1, 98, 0)] {
            let mut life = CombatLife::new(&mode(), 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
            life.shield = Some(shield);
            let mut hp = health;
            life.recharge(0.5, hp, |target| hp = target);
            assert_eq!(hp, 100);
            assert_eq!(life.shield(), Some(expected));
        }
    }

    #[test]
    fn protection_expires_at_half_second_and_refreshes_after_a_kill() {
        let mut life = CombatLife::new(&mode(), 10.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert!(life.protected(10.499));
        assert!(!life.protected(10.5));
        life.protect(11.0);
        assert!(life.protected(11.499));
        assert!(!life.protected(11.5));
    }

    #[test]
    fn spawn_and_kill_protection_are_independent_life_flags() {
        let mut spawn_only = mode();
        spawn_only.spawn_protection = true;
        spawn_only.kill_protection = false;
        let life = CombatLife::new(&spawn_only, 2.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert!(life.protected(2.0));
        assert!(!spawn_only.kill_protection);

        let mut kill_only = mode();
        kill_only.spawn_protection = false;
        kill_only.kill_protection = true;
        let mut life = CombatLife::new(&kill_only, 2.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert!(!life.protected(2.0));
        life.protect(2.0);
        assert!(life.protected(2.0));
        assert!(!life.protected(2.5));
    }

    #[test]
    fn reflection_uses_scaled_incoming_and_world_self_fall_do_not_use_shield() {
        let mut mode = mode();
        let mut life = CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert_eq!(combat_hit(&mode, &mut life, false, false, false, 100.0), (false, None));
        assert_eq!(life.shield(), Some(100));
        mode.energy_shield = false;
        mode.reflect_damage = Some(0.95);
        let mut life = CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert_eq!(combat_hit(&mode, &mut life, true, false, false, 100.0 * 0.86), (false, Some(81.7)));
        mode.damage.weapons.0.insert("knife".into(), 0.0);
        mode.reflect_damage = None;
        assert_eq!(combat_hit(&mode, &mut life, true, false, true, 100.0), (true, None));
        assert_eq!(combat_hit(&mode, &mut life, true, false, false, 100.0), (false, None));
        mode.spawn_protection = false;
        assert!(!CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1)).protected(0.0));
    }

    #[test]
    fn weapon_damage_scales_only_the_selected_player_weapon() {
        let mut mode = mode();
        mode.damage.weapons = crate::WeaponDamage([("taser".into(), 10.0), ("knife".into(), 20.0)].into());
        assert_eq!(weapon_damage_scale(&mode, Some("taser"), true), 10.0);
        assert_eq!(weapon_damage_scale(&mode, Some("knife"), true), 20.0);
        for weapon in [None, Some("ak47"), Some("hegrenade")] {
            assert_eq!(weapon_damage_scale(&mode, weapon, true), 1.0);
        }
        assert_eq!(weapon_damage_scale(&mode, Some("taser"), false), 1.0);
        mode.damage.weapons.0.insert("knife".into(), 0.0);
        assert_eq!(
            combat_hit(
                &mode,
                &mut CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1)),
                true,
                false,
                true,
                20.0
            ),
            (true, None)
        );
    }
}
