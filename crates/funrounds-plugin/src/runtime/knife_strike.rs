// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, shooting};
use crate::{
    damage,
    game::{DamagePlayers, LivePlayer},
    s2sdk,
};
use funrounds_core::{Phase, PlayerTask};

#[derive(Clone, Copy)]
pub(super) struct Lease {
    wielder: PlayerTask,
    target: PlayerTask,
    until: f32,
}

impl Lease {
    pub(super) fn involves(self, slot: i32) -> bool {
        self.wielder.player.slot == slot || self.target.player.slot == slot
    }

    fn matches(self, wielder: PlayerTask, target: PlayerTask, now: f32) -> bool {
        now < self.until && self.wielder == wielder && self.target == target
    }
}

pub(super) fn available() -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_HasCurrentDirectKnifeContact }.is_some()
}

pub(super) fn enemies(wielder: LivePlayer, target: LivePlayer) -> bool {
    let a = s2sdk::GetClientTeam(wielder.slot) as i32;
    let b = s2sdk::GetClientTeam(target.slot) as i32;
    wielder.slot != target.slot && matches!(a, 2 | 3) && matches!(b, 2 | 3) && (a != b || shooting::teammates_are_friendly() == Ok(false))
}

fn lethal_scale(health: i32, armor: i32, raw: f32, ordinary: f32) -> Option<f32> {
    if health <= 0 || armor < 0 || !raw.is_finite() || raw <= 0.0 || !ordinary.is_finite() || ordinary <= 0.0 {
        return None;
    }
    // Native armor can absorb up to two damage per armor point. Leave room
    // for the engine's integer truncation and the multiplier's rounding.
    let needed = f64::from(health) + 2.0 * f64::from(armor) + 2.0;
    let scale = ((needed / f64::from(raw)) as f32).next_up().max(ordinary);
    scale.is_finite().then_some(scale)
}

impl Runtime {
    fn knife_strike_active(&self) -> bool {
        self.effects_ready
            && self.controller.enabled()
            && self.controller.phase() == Phase::Running
            && self.controller.capabilities().knife_strike
            && self.controller.current_mode().is_some_and(funrounds_core::Mode::uses_knife_strike)
    }

    pub(super) fn can_arm_knife_strike(&self, wielder: LivePlayer) -> bool {
        self.knife_strike_active() && self.knife_strikes.get(&wielder.slot).is_none_or(|old| s2sdk::GetGameTime() >= old.until)
    }

    pub(super) fn grant_knife_strike(&mut self, wielder: LivePlayer, target: LivePlayer, seconds: f32) -> bool {
        if !self.knife_strike_active() || !enemies(wielder, target) {
            return false;
        }
        let (Some(a), Some(b)) = (self.combat_task(wielder), self.combat_task(target)) else {
            return false;
        };
        if !self.followup_life_current(a, wielder) || !self.followup_life_current(b, target) {
            return false;
        }
        let now = s2sdk::GetGameTime();
        if self.knife_strikes.get(&wielder.slot).is_some_and(|old| now < old.until) {
            return false;
        }
        let lease = Lease {
            wielder: a,
            target: b,
            until: now + seconds,
        };
        self.knife_strikes.insert(wielder.slot, lease);
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "combat",
                "knife_strike granted wielder={} target={} until={:.3}",
                wielder.slot,
                target.slot,
                lease.until
            );
        }
        true
    }

    pub(crate) fn target_knife_strike_scale(&mut self, hit: &damage::Damage, players: &DamagePlayers, ordinary: f32) -> Option<f32> {
        if self.knife_strikes.is_empty()
            || hit.weapon_kind != 2
            || hit.skip_plugin_rules
            || damage::inside_internal_damage()
            || !self.knife_strike_active()
        {
            return None;
        }
        let wielder = players.attacker?;
        let target = players.victim?;
        let lease = *self.knife_strikes.get(&wielder.slot)?;
        let a = self.combat_task(wielder)?;
        let b = self.combat_task(target)?;
        if !lease.matches(a, b, s2sdk::GetGameTime())
            || !self.followup_life_current(a, wielder)
            || !self.followup_life_current(b, target)
            || !enemies(wielder, target)
            || hit.victim != target.pawn_handle
            || !s2sdk::IsValidEntHandle(hit.weapon)
            || s2sdk::GetClientActiveWeapon(wielder.slot) != hit.weapon
            || s2sdk::GetEntityOwner(hit.weapon) != wielder.pawn_handle
            || !crate::projectiles::knife_fire_event(s2sdk::GetEntityClassname(hit.weapon).as_str())
        {
            return None;
        }
        let query = unsafe { crate::imomoe_native_base::__imomoe_native_base_HasCurrentDirectKnifeContact }?;
        if !unsafe { query() } {
            return None;
        }
        let scale = lethal_scale(
            s2sdk::GetClientHealth(target.slot),
            s2sdk::GetClientArmor(target.slot),
            hit.amount,
            ordinary,
        )?;
        // One accepted original frame gets the effect; there is no follow-up damage call.
        self.knife_strikes.remove(&wielder.slot);
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "combat",
                "knife_strike applied wielder={} target={} scale={scale:.4}",
                wielder.slot,
                target.slot
            );
        }
        Some(scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_is_specific_to_both_lives_and_expires_at_the_boundary() {
        let mut lives = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
        assert!(lives.connect(0) && lives.connect(1));
        let a = PlayerTask {
            round,
            player: lives.spawn(0, 1, 100).unwrap(),
        };
        let b = PlayerTask {
            round,
            player: lives.spawn(1, 1, 101).unwrap(),
        };
        let lease = Lease {
            wielder: a,
            target: b,
            until: 4.0,
        };
        assert!(lease.matches(a, b, 3.99));
        assert!(!lease.matches(a, b, 4.0));
        assert!(!lease.matches(b, a, 3.0));
        let next_a = PlayerTask {
            round,
            player: lives.spawn(0, 2, 100).unwrap(),
        };
        let next_b = PlayerTask {
            round,
            player: lives.spawn(1, 2, 101).unwrap(),
        };
        assert!(!lease.matches(next_a, b, 3.0));
        assert!(!lease.matches(a, next_b, 3.0));
    }

    #[test]
    fn accepts_only_finite_positive_native_damage_and_scales_from_live_health_and_armor() {
        let scaled = |hp, armor| lethal_scale(hp, armor, 65.0, 1.0).unwrap() * 65.0;
        assert!(scaled(500, 0) > 500.0 && scaled(500, 0) < 503.0);
        assert!(scaled(500, 100) > 700.0 && scaled(500, 100) < 703.0);
        assert!(scaled(1000, 500) > 2000.0);
        assert_eq!(lethal_scale(500, 0, 65.0, 16.0), Some(16.0));
        assert_eq!(lethal_scale(0, 100, 65.0, 1.0), None);
        assert_eq!(lethal_scale(500, 100, 0.0, 1.0), None);
        assert_eq!(lethal_scale(500, 100, 65.0, 0.0), None);
    }
}
