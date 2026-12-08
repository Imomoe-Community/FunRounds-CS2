// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;

use funrounds_core::{
    ChickenBlastConfig, ChickenDamageCause, ChickenDamageChainConfig, PlayerIdentity, RoundGeneration, filters_chicken_damage_chain,
};
use plugify::{Str, Vec3};

pub(crate) const EXPLOSION_PARTICLE: &str = "particles/explosions_fx/explosion_hegrenade.vpcf";
pub(crate) const C4_MODEL: &str = "weapons/models/c4/weapon_c4.vmdl";
pub(crate) const C4_BACK_OFFSET: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 10.0 };

const BASE_ENTITY: &str = "CBaseEntity";
const EXPLOSION: &str = "CEnvExplosion";
const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

#[derive(Clone, Copy)]
pub(crate) struct EntityDamageSource {
    pub victim: i32,
    pub attacker: i32,
    pub inflictor: i32,
    pub ability: i32,
    pub damage_type: u32,
    pub damage: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KillWeaponSource {
    pub attacker: PlayerIdentity,
    pub handle: i32,
    pub classname: String,
    pub item_definition: u16,
}

pub(crate) fn available() -> bool {
    use crate::s2sdk;

    let imports = unsafe {
        std::ptr::addr_of!(s2sdk::__s2sdk_FindEntityByClassname).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntityClassname).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_CreateEntityByName).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_DispatchSpawn).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_RemoveEntity).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_IsValidEntHandle).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_EntHandleToEntPointer).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_EntPointerToEntHandle).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntSchema2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntSchemaEnt2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_SetEntSchema2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetSchemaOffset).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntityAbsOrigin).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntSchemaVector3D2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_TraceLine).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_TraceHull).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_TeleportEntity).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_AcceptEntityInput).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_SetEntSchemaFloat2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_SetEntSchemaEnt2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_SetEntityOwner).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetEntityOwner).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientAbsOrigin).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientPawn).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_IsClientInGame).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientTeam).read().is_some()
    };
    imports
        && ["m_iHealth", "m_bTakesDamage", "m_lifeState"]
            .into_iter()
            .all(|field| s2sdk::GetSchemaOffset(&Str::from_str(BASE_ENTITY), &Str::from_str(field)) >= 0)
        && ["m_iMagnitude", "m_flPlayerDamage", "m_iRadiusOverride", "m_hInflictor"]
            .into_iter()
            .all(|field| s2sdk::GetSchemaOffset(&Str::from_str(EXPLOSION), &Str::from_str(field)) >= 0)
}

/// Create an ordinary chicken. Partial creations are removed before the caller reports failure.
pub(crate) fn spawn(origin: Vec3) -> Result<i32, String> {
    spawn_with_damageability(origin, true)
}

pub(crate) fn spawn_with_damageability(origin: Vec3, damageable: bool) -> Result<i32, String> {
    use crate::s2sdk;

    let handle = s2sdk::CreateEntityByName(&Str::from_str("chicken"));
    if !s2sdk::IsValidEntHandle(handle) {
        return Err("chicken entity creation failed".into());
    }
    let result = (|| {
        s2sdk::DispatchSpawn(handle);
        if !s2sdk::IsValidEntHandle(handle) {
            return Err("chicken disappeared during spawn".into());
        }
        let pointer = s2sdk::EntHandleToEntPointer(handle);
        if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
            return Err("chicken pointer unavailable after spawn".into());
        }
        let takes_damage = i64::from(damageable);
        s2sdk::SetEntSchema2(
            pointer,
            &Str::from_str(BASE_ENTITY),
            &Str::from_str("m_bTakesDamage"),
            takes_damage,
            true,
            0,
        );
        if s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_bTakesDamage"), 0) != takes_damage
            || s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_iHealth"), 0) <= 0
            || s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_lifeState"), 0) != 0
        {
            return Err("fresh chicken damage or alive-state readback failed".into());
        }
        s2sdk::TeleportEntity(handle, &origin, &ZERO, &ZERO);
        if !s2sdk::IsValidEntHandle(handle) || !same_position(s2sdk::GetEntityAbsOrigin(handle), origin) {
            return Err("chicken placement readback failed".into());
        }
        Ok(handle)
    })();
    if result.is_err() {
        remove(handle);
    }
    result
}

pub(crate) fn remove(handle: i32) {
    let _ = std::panic::catch_unwind(|| {
        if crate::s2sdk::IsValidEntHandle(handle) {
            crate::s2sdk::RemoveEntity(handle);
        }
    });
}

pub(crate) fn health(handle: i32) -> Option<(i64, i64)> {
    use crate::s2sdk;

    let pointer = crate::game::live_entity_pointer(handle)?;
    let health = s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_iHealth"), 0);
    let life_state = s2sdk::GetEntSchema2(pointer, &Str::from_str(BASE_ENTITY), &Str::from_str("m_lifeState"), 0);
    Some((health, life_state))
}

pub(crate) fn position(handle: i32) -> Option<Vec3> {
    if !crate::s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    Some(crate::s2sdk::GetEntityAbsOrigin(handle))
}

pub(crate) enum BlastInflictor {
    Source,
    Explosion,
}

/// Shared native explosion setup; behavior registration remains consumer-owned.
pub(crate) fn prepare_explosion(
    source: i32,
    attacker: Option<i32>,
    origin: Vec3,
    config: ChickenBlastConfig,
    inflictor: BlastInflictor,
) -> Result<(i32, i32), String> {
    use crate::s2sdk;

    if !s2sdk::IsValidEntHandle(source) {
        return Err("chicken disappeared before blast".into());
    }
    let credited = blast_owner(source, attacker, current_player_pawn);
    let effect = s2sdk::CreateEntityByName(&Str::from_str("env_explosion"));
    if !s2sdk::IsValidEntHandle(effect) {
        return Err("chicken blast creation failed".into());
    }
    let result = (|| {
        let pointer = s2sdk::EntHandleToEntPointer(effect);
        if pointer == 0 {
            return Err("chicken blast entity unavailable before spawn".into());
        }
        let magnitude = config.damage.round().clamp(0.0, i32::MAX as f32) as i64;
        let radius = config.radius.round().clamp(0.0, i32::MAX as f32) as i64;
        s2sdk::SetEntSchema2(pointer, &Str::from_str(EXPLOSION), &Str::from_str("m_iMagnitude"), magnitude, false, 0);
        s2sdk::SetEntSchemaFloat2(
            pointer,
            &Str::from_str(EXPLOSION),
            &Str::from_str("m_flPlayerDamage"),
            f64::from(config.damage),
            false,
            0,
        );
        s2sdk::SetEntSchema2(pointer, &Str::from_str(EXPLOSION), &Str::from_str("m_iRadiusOverride"), radius, false, 0);
        // env_explosion's "No Sound" flag keeps audio under Sounds control.
        let class = Str::from_str("CBaseEntity");
        let flags = Str::from_str("m_spawnflags");
        let original = s2sdk::GetEntSchema2(pointer, &class, &flags, 0);
        s2sdk::SetEntSchema2(pointer, &class, &flags, original | 64, false, 0);
        s2sdk::SetEntityOwner(effect, credited);
        // Pointer-to-handle validates the active entity list, which CreateEntityByName has not populated yet.
        s2sdk::DispatchSpawn(effect);
        if !s2sdk::IsValidEntHandle(effect) {
            return Err("chicken blast disappeared during spawn".into());
        }
        let spawned_pointer = s2sdk::EntHandleToEntPointer(effect);
        if spawned_pointer == 0 || s2sdk::EntPointerToEntHandle(spawned_pointer) != effect {
            return Err("chicken blast pointer unavailable after spawn".into());
        }
        // The chicken remains the physical blast source; owner carries player credit.
        if matches!(inflictor, BlastInflictor::Source) {
            set_inflictor(spawned_pointer, source).map_err(|error| format!("chicken blast {error}"))?;
        }
        let mut credited = credited;
        if s2sdk::GetEntityOwner(effect) != credited {
            // A pawn can disconnect or be replaced after the lethal callback but
            // before this next-tick action. Keep the explosion and fall back to
            // its chicken source; never trust a reused client slot.
            credited = source;
            s2sdk::SetEntityOwner(effect, source);
            if s2sdk::GetEntityOwner(effect) != source {
                return Err("chicken blast source ownership readback failed".into());
            }
        }
        s2sdk::TeleportEntity(effect, &origin, &ZERO, &ZERO);
        if !s2sdk::IsValidEntHandle(effect) || !same_position(s2sdk::GetEntityAbsOrigin(effect), origin) {
            return Err("chicken blast placement readback failed".into());
        }
        // Bullet blasts identify themselves by their own effect, outside chicken exceptions.
        if matches!(inflictor, BlastInflictor::Explosion) {
            set_inflictor(s2sdk::EntHandleToEntPointer(effect), effect).map_err(|error| format!("explosion {error}"))?;
        }
        Ok((effect, credited))
    })();
    if result.is_err() {
        remove(effect);
    }
    result
}

fn blast_owner(source: i32, attacker: Option<i32>, is_current_player: impl FnOnce(i32) -> bool) -> i32 {
    attacker.filter(|handle| is_current_player(*handle)).unwrap_or(source)
}

fn current_player_pawn(handle: i32) -> bool {
    use crate::s2sdk;
    if !s2sdk::IsValidEntHandle(handle) {
        return false;
    }
    (0..s2sdk::GetMaxClients()).any(|slot| {
        s2sdk::IsClientInGame(slot)
            && matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3)
            && s2sdk::EntPointerToEntHandle(s2sdk::GetClientPawn(slot)) == handle
    })
}

fn set_inflictor(pointer: usize, inflictor: i32) -> Result<(), &'static str> {
    crate::s2sdk::SetEntSchemaEnt2(pointer, &Str::from_str(EXPLOSION), &Str::from_str("m_hInflictor"), inflictor, false, 0);
    if !inflictor_matches(pointer, inflictor) {
        return Err("inflictor readback failed");
    }
    Ok(())
}

fn inflictor_matches(effect: usize, source: i32) -> bool {
    crate::s2sdk::GetEntSchemaEnt2(effect, &Str::from_str(EXPLOSION), &Str::from_str("m_hInflictor"), 0) == source
}

pub(crate) fn detonate_blast(effect: i32, chicken: i32, attacker: i32) {
    // Particle spawn can synchronously queue a global stop before either caller reaches here.
    if !crate::callbacks_active() {
        return;
    }
    // Dead or consumed chickens still have a solid hull, which blocks their own
    // blast traces. Use the inherited CDynamicProp input to update physics while
    // retaining the chicken handle as the inflictor until damage has completed.
    crate::s2sdk::AcceptEntityInput(
        chicken,
        &Str::from_str("DisableCollision"),
        chicken,
        chicken,
        &plugify::Var::default(),
        crate::s2sdk::FieldType::Auto,
        0,
    );
    if crate::callbacks_active() {
        detonate(effect, attacker);
    }
}

pub(crate) fn detonate(effect: i32, source: i32) {
    crate::s2sdk::AcceptEntityInput(
        effect,
        &Str::from_str("Explode"),
        source,
        source,
        &plugify::Var::default(),
        crate::s2sdk::FieldType::Auto,
        0,
    );
}

fn damage_can_kill(health: i64, damage: f32) -> bool {
    health > 0 && damage.is_finite() && damage >= health as f32
}

fn same_position(left: Vec3, right: Vec3) -> bool {
    left.x.is_finite()
        && left.y.is_finite()
        && left.z.is_finite()
        && (left.x - right.x).abs() < 0.1
        && (left.y - right.y).abs() < 0.1
        && (left.z - right.z).abs() < 0.1
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LethalStrike {
    pub attacker: PlayerIdentity,
    pub damage: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Chicken {
    created: bool,
    round: RoundGeneration,
    dead: bool,
    blast_pending: bool,
    killer: Option<i32>,
    killer_weapon: Option<KillWeaponSource>,
    lethal_strike: Option<LethalStrike>,
}

/// Full-handle behavior registration, separate from creation ownership.
/// External chickens participate without granting lifecycle deletion rights.
#[derive(Default)]
pub(crate) struct Chickens {
    chickens: HashMap<i32, Chicken>,
    explosions: HashMap<i32, (RoundGeneration, i32)>,
}

impl Chickens {
    pub(crate) fn track(&mut self, handle: i32, round: RoundGeneration) -> bool {
        self.register(handle, round, true)
    }

    pub(crate) fn discover(&mut self, handle: i32, round: RoundGeneration) -> bool {
        self.register(handle, round, false)
    }

    fn register(&mut self, handle: i32, round: RoundGeneration, created: bool) -> bool {
        if self.chickens.contains_key(&handle) || self.explosions.contains_key(&handle) {
            return false;
        }
        self.chickens.insert(
            handle,
            Chicken {
                created,
                round,
                dead: false,
                blast_pending: false,
                killer: None,
                killer_weapon: None,
                lethal_strike: None,
            },
        );
        true
    }

    pub(crate) fn contains(&self, handle: i32, round: RoundGeneration) -> bool {
        self.chickens.get(&handle).is_some_and(|chicken| chicken.round == round)
    }

    pub(crate) fn owned_handles(&self, round: RoundGeneration) -> Vec<i32> {
        self.active_handles(round)
            .into_iter()
            .filter(|handle| self.chickens[handle].created)
            .collect()
    }

    pub(crate) fn active_handles(&self, round: RoundGeneration) -> Vec<i32> {
        let mut handles = self
            .chickens
            .iter()
            .filter_map(|(handle, chicken)| (chicken.round == round && !chicken.dead).then_some(*handle))
            .collect::<Vec<_>>();
        handles.sort_unstable();
        handles
    }

    /// Retag living registrations; only plugin-created stale entities may be removed.
    pub(crate) fn advance_round(&mut self, round: RoundGeneration, mut alive: impl FnMut(i32) -> bool) -> Vec<i32> {
        let mut stale = Vec::new();
        self.chickens.retain(|&handle, chicken| {
            let keep = !chicken.dead && alive(handle);
            if !keep && chicken.created {
                stale.push(handle);
            }
            keep
        });
        for chicken in self.chickens.values_mut() {
            chicken.round = round;
            chicken.dead = false;
            chicken.blast_pending = false;
            chicken.killer = None;
            chicken.killer_weapon = None;
            chicken.lethal_strike = None;
        }
        stale.extend(self.explosions.keys().copied());
        self.explosions.clear();
        stale.sort_unstable();
        stale
    }

    pub(crate) fn has_only_active_chickens(&self) -> bool {
        self.explosions.is_empty() && self.chickens.values().all(|chicken| !chicken.dead)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.chickens.is_empty() && self.explosions.is_empty()
    }

    pub(crate) fn track_explosion(&mut self, handle: i32, round: RoundGeneration, source: i32) -> bool {
        if self.chickens.contains_key(&handle) || self.explosions.contains_key(&handle) {
            return false;
        }
        self.explosions.insert(handle, (round, source));
        true
    }

    pub(crate) fn is_chicken_explosion(&self, handle: i32, round: RoundGeneration) -> bool {
        self.explosion_source(&[handle], round).is_some()
    }

    pub(crate) fn explosion_source(&self, handles: &[i32], round: RoundGeneration) -> Option<i32> {
        handles
            .iter()
            .find_map(|handle| {
                self.explosions
                    .get(handle)
                    .filter(|(generation, _)| *generation == round)
                    .map(|(_, source)| *source)
            })
            .or_else(|| {
                self.explosions
                    .values()
                    .find_map(|(generation, source)| (*generation == round && handles.contains(source)).then_some(*source))
            })
    }

    /// Return true exactly once, after a readback observes the actual dead state.
    pub(crate) fn mark_dead(&mut self, handle: i32, round: RoundGeneration) -> bool {
        let Some(chicken) = self.chickens.get_mut(&handle).filter(|chicken| chicken.round == round && !chicken.dead) else {
            return false;
        };
        chicken.dead = true;
        chicken.blast_pending = true;
        true
    }

    pub(crate) fn record_lethal_attacker(
        &mut self,
        damage: EntityDamageSource,
        round: RoundGeneration,
        player: impl FnOnce() -> Option<PlayerIdentity>,
        weapon_source: impl FnOnce() -> Option<KillWeaponSource>,
    ) {
        let Some(chicken) = self
            .chickens
            .get_mut(&damage.victim)
            .filter(|chicken| chicken.round == round && !chicken.dead)
        else {
            return;
        };
        let Some((health, _)) = health(damage.victim) else { return };
        if !damage_can_kill(health, damage.damage) {
            return;
        }
        // Only retain a live player pawn. World and entity attackers must not become kill credit.
        let attacker = (0..crate::s2sdk::GetMaxClients()).find_map(|slot| {
            (crate::s2sdk::IsClientInGame(slot)
                && crate::s2sdk::EntPointerToEntHandle(crate::s2sdk::GetClientPawn(slot)) == damage.attacker
                && crate::s2sdk::GetClientTeam(slot) as i32 >= 2)
                .then_some(damage.attacker)
        });
        chicken.killer = attacker;
        chicken.lethal_strike = player()
            .filter(|identity| attacker == Some(identity.pawn_handle as i32))
            .map(|attacker| LethalStrike {
                attacker,
                damage: damage.damage,
            });
        chicken.killer_weapon = weapon_source()
            .filter(|source| attacker == Some(source.attacker.pawn_handle as i32) && source.attacker.pawn_handle as i32 == damage.attacker);
    }

    pub(crate) fn lethal_strike(&self, handle: i32, round: RoundGeneration) -> Option<LethalStrike> {
        self.chickens.get(&handle).filter(|chicken| chicken.round == round)?.lethal_strike
    }

    pub(crate) fn killer(&self, handle: i32, round: RoundGeneration) -> Option<i32> {
        self.chickens
            .get(&handle)
            .filter(|chicken| chicken.round == round)
            .and_then(|chicken| chicken.killer)
    }

    pub(crate) fn blast_kill_weapon_source(&self, handles: &[i32], round: RoundGeneration) -> Option<KillWeaponSource> {
        let source = self.explosion_source(handles, round)?;
        self.chickens
            .get(&source)
            .filter(|chicken| chicken.round == round && chicken.dead)
            .and_then(|chicken| chicken.killer_weapon.clone())
    }

    /// Reserves a chicken for one accepted E interaction without scheduling the kill-blast path.
    pub(crate) fn mark_consumed(&mut self, handle: i32, round: RoundGeneration) -> bool {
        let Some(chicken) = self.chickens.get_mut(&handle).filter(|chicken| chicken.round == round && !chicken.dead) else {
            return false;
        };
        chicken.dead = true;
        chicken.blast_pending = false;
        chicken.killer = None;
        chicken.killer_weapon = None;
        chicken.lethal_strike = None;
        true
    }

    /// Undo a reservation immediately when the life-bound eating rule rejects it.
    pub(crate) fn release_consumed(&mut self, handle: i32, round: RoundGeneration) {
        if let Some(chicken) = self
            .chickens
            .get_mut(&handle)
            .filter(|chicken| chicken.round == round && !chicken.blast_pending)
        {
            chicken.dead = false;
        }
    }

    pub(crate) fn take_blast(&mut self, handle: i32, round: RoundGeneration) -> bool {
        let Some(chicken) = self.chickens.get_mut(&handle).filter(|chicken| chicken.round == round && chicken.dead) else {
            return false;
        };
        std::mem::replace(&mut chicken.blast_pending, false)
    }

    pub(crate) fn remove_chicken(&mut self, handle: i32, round: RoundGeneration) -> bool {
        if self.chickens.get(&handle).is_some_and(|chicken| chicken.round == round) {
            self.chickens.remove(&handle);
            true
        } else {
            false
        }
    }

    pub(crate) fn remove_explosion(&mut self, handle: i32, round: RoundGeneration) -> bool {
        if self.explosions.get(&handle).is_some_and(|&(generation, _)| generation == round) {
            self.explosions.remove(&handle);
            true
        } else {
            false
        }
    }

    pub(crate) fn damage_blocked(&self, damage: EntityDamageSource, round: RoundGeneration, chain: ChickenDamageChainConfig) -> bool {
        if !self.contains(damage.victim, round) {
            return false;
        }
        let cause = if damage.damage_type & (1 << 3) != 0 {
            ChickenDamageCause::Fire
        } else if [damage.inflictor, damage.attacker, damage.ability]
            .into_iter()
            .any(|handle| self.is_chicken_explosion(handle, round))
        {
            ChickenDamageCause::ChickenExplosion
        } else if damage.damage_type & (1 << 6) != 0 {
            ChickenDamageCause::Explosion
        } else {
            ChickenDamageCause::Other
        };
        filters_chicken_damage_chain(chain, cause)
    }

    /// A new map may reuse complete handles; forget old ownership without engine cleanup.
    pub(crate) fn discard_map_state(&mut self) {
        self.chickens.clear();
        self.explosions.clear();
    }

    pub(crate) fn registered_handles(&self) -> Vec<i32> {
        self.chickens.keys().copied().collect()
    }

    pub(crate) fn clear(&mut self) -> Vec<i32> {
        let mut handles = self
            .chickens
            .iter()
            .filter_map(|(&handle, chicken)| chicken.created.then_some(handle))
            .chain(self.explosions.keys().copied())
            .collect::<Vec<_>>();
        self.chickens.clear();
        self.explosions.clear();
        handles.sort_unstable();
        handles
    }

    pub(crate) fn take_blast_config(&mut self, handle: i32, round: RoundGeneration, config: ChickenBlastConfig) -> Option<ChickenBlastConfig> {
        self.take_blast(handle, round).then_some(config)
    }
}

#[cfg(test)]
mod tests {
    use super::{Chickens, EntityDamageSource, inflictor_matches};
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, ChickenBlastConfig, ChickenDamageChainConfig, PlayerTracker, RoundGeneration};
    use rand::{SeedableRng, rngs::StdRng};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn blast_credit_requires_a_lethal_damage_callback() {
        assert!(!super::damage_can_kill(2, 1.0));
        assert!(super::damage_can_kill(2, 2.0));
        assert!(super::damage_can_kill(2, 3.0));
        assert!(!super::damage_can_kill(2, f32::NAN));
        assert!(!super::damage_can_kill(0, 2.0));
    }

    #[test]
    fn blast_owner_falls_back_to_chicken_when_recorded_player_is_no_longer_current() {
        assert_eq!(super::blast_owner(40, Some(42), |_| true), 42);
        assert_eq!(super::blast_owner(40, Some(42), |_| false), 40);
        assert_eq!(super::blast_owner(40, None, |_| true), 40);
    }

    fn rounds() -> (RoundGeneration, RoundGeneration) {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        let first = controller.generation();
        let mut rng = StdRng::seed_from_u64(1);
        assert!(controller.start_round(controller.round_key(1), true, &mut rng));
        (first, controller.generation())
    }

    #[test]
    fn only_owned_full_handles_and_confirmed_deaths_produce_one_blast() {
        let (round_a, round_b) = rounds();
        let mut chickens = Chickens::default();
        assert!(chickens.track(-17, round_a));
        assert!(!chickens.track(-17, round_a));
        assert!(!chickens.contains(17, round_a));
        assert!(!chickens.mark_dead(-17, round_b));
        assert!(chickens.mark_dead(-17, round_a));
        assert!(!chickens.mark_dead(-17, round_a));
        assert_eq!(
            chickens.take_blast_config(-17, round_a, ChickenBlastConfig::default()),
            Some(ChickenBlastConfig::default())
        );
        assert_eq!(chickens.take_blast_config(-17, round_a, ChickenBlastConfig::default()), None);
    }

    #[test]
    fn chicken_blast_retains_the_exact_weapon_source_only_for_its_round_and_handle() {
        let (round_a, round_b) = rounds();
        let mut players = PlayerTracker::default();
        assert!(players.connect(2));
        let attacker = players.spawn(2, 1, 0x8000_1100).unwrap();
        let source = super::KillWeaponSource {
            attacker,
            handle: 0x8100_2200_u32 as i32,
            classname: "weapon_sg556".into(),
            item_definition: 39,
        };
        let mut chickens = Chickens::default();
        assert!(chickens.track(40, round_a));
        chickens.chickens.get_mut(&40).unwrap().killer_weapon = Some(source.clone());
        assert!(chickens.mark_dead(40, round_a));
        assert!(chickens.track_explosion(-50, round_a, 40));

        assert_eq!(chickens.blast_kill_weapon_source(&[-50], round_a), Some(source.clone()));
        assert_eq!(chickens.blast_kill_weapon_source(&[40], round_a), Some(source));
        assert_eq!(chickens.blast_kill_weapon_source(&[-50], round_b), None);
        assert_eq!(chickens.blast_kill_weapon_source(&[-51], round_a), None);

        chickens.remove_explosion(-50, round_a);
        assert_eq!(chickens.blast_kill_weapon_source(&[-50], round_a), None);
        assert_eq!(chickens.blast_kill_weapon_source(&[40], round_a), None);
    }

    #[test]
    fn living_owned_chicken_keeps_its_handle_across_rounds_while_dead_state_is_retired() {
        let (round_a, round_b) = rounds();
        let mut chickens = Chickens::default();
        assert!(chickens.track(-17, round_a));
        assert!(chickens.track(-18, round_a));
        assert!(chickens.mark_dead(-18, round_a));
        assert!(chickens.track_explosion(-50, round_a, -18));

        let removed = chickens.advance_round(round_b, |handle| handle == -17 || handle == -18);

        assert_eq!(removed, [-50, -18]);
        assert!(chickens.contains(-17, round_b));
        assert!(!chickens.contains(-17, round_a));
        assert!(!chickens.contains(-18, round_b));
        assert!(!chickens.is_chicken_explosion(-18, round_b));
        assert_eq!(chickens.owned_handles(round_b), [-17]);
    }

    #[test]
    fn living_chicken_is_retagged_after_cleanup_and_new_round_selection_advance_generation_twice() {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        let first = controller.generation();
        let mut chickens = Chickens::default();
        assert!(chickens.track(-17, first));

        // Round cleanup ends the old life generation; selecting the next round advances it again.
        controller.clear_active_round();
        let mut rng = StdRng::seed_from_u64(91);
        assert!(controller.start_round(controller.round_key(2), true, &mut rng));
        let selected_round = controller.generation();
        assert_ne!(selected_round, first);

        assert!(chickens.advance_round(selected_round, |handle| handle == -17).is_empty());
        assert!(chickens.contains(-17, selected_round));
        assert_eq!(chickens.owned_handles(selected_round), [-17]);
    }

    #[test]
    fn consumed_chicken_is_reserved_without_entering_the_kill_blast_path() {
        let (round_a, _) = rounds();
        let mut chickens = Chickens::default();
        assert!(chickens.track(-17, round_a));
        assert!(chickens.mark_consumed(-17, round_a));
        assert!(chickens.contains(-17, round_a));
        assert!(chickens.owned_handles(round_a).is_empty());
        assert!(!chickens.mark_dead(-17, round_a));
        assert_eq!(chickens.take_blast_config(-17, round_a, ChickenBlastConfig::default()), None);
        assert!(chickens.remove_chicken(-17, round_a));
        assert!(!chickens.contains(-17, round_a));
    }

    #[test]
    fn chain_filter_uses_registered_chickens_and_exact_source_handles() {
        let (round_a, round_b) = rounds();
        let mut chickens = Chickens::default();
        chickens.track(40, round_a);
        chickens.track_explosion(-50, round_a, -17);
        assert!(chickens.is_chicken_explosion(-17, round_a));
        assert!(!chickens.is_chicken_explosion(-18, round_a));
        assert!(!chickens.is_chicken_explosion(-17, round_b));
        let default_chain = ChickenDamageChainConfig::default();
        let damage = |victim, attacker, inflictor, ability, damage_type| EntityDamageSource {
            victim,
            attacker,
            inflictor,
            ability,
            damage_type,
            damage: 1.0,
        };
        assert!(chickens.damage_blocked(damage(40, -1, -1, -1, 1 << 3), round_a, default_chain));
        assert!(chickens.damage_blocked(damage(40, -1, -1, -1, 1 << 6), round_a, default_chain));
        assert!(chickens.damage_blocked(damage(40, -1, -50, -1, 0), round_a, default_chain));
        assert!(!chickens.damage_blocked(damage(40, -1, -1, -1, 1 << 1), round_a, default_chain));
        assert!(!chickens.damage_blocked(damage(41, -1, -1, -1, 1 << 6), round_a, default_chain));
        assert!(!chickens.damage_blocked(damage(40, -1, -50, -1, 0), round_b, default_chain));
        let allow_chain = ChickenDamageChainConfig {
            allow_fire: true,
            allow_explosion: true,
            allow_chicken_explosion: true,
        };
        assert!(!chickens.damage_blocked(damage(40, -1, -1, -1, 1 << 3), round_a, allow_chain));
        assert!(!chickens.damage_blocked(damage(40, -1, -1, -1, 1 << 6), round_a, allow_chain));
        assert!(!chickens.damage_blocked(damage(40, -1, -50, -1, 0), round_a, allow_chain));
        assert!(chickens.damage_blocked(damage(40, -1, -17, -1, 0), round_a, default_chain));
        assert!(chickens.remove_explosion(-50, round_a));
        assert!(!chickens.is_chicken_explosion(-50, round_a));
        assert!(!chickens.is_chicken_explosion(-17, round_a));
    }

    #[test]
    fn cleanup_returns_only_created_handles_but_external_chickens_share_behavior() {
        let (round_a, round_b) = rounds();
        let mut chickens = Chickens::default();
        assert!(chickens.track(40, round_a));
        assert!(chickens.discover(41, round_a));
        assert!(!chickens.track(41, round_a), "discovery cannot acquire creation ownership");
        assert!(chickens.track_explosion(-50, round_a, 41));
        assert_eq!(chickens.active_handles(round_a), [40, 41]);
        assert_eq!(chickens.owned_handles(round_a), [40]);
        assert!(chickens.mark_dead(41, round_a));
        assert!(chickens.take_blast(41, round_a));
        assert!(!chickens.take_blast(41, round_a));
        assert_eq!(chickens.advance_round(round_b, |_| true), [-50]);
        assert!(!chickens.contains(41, round_b));
        assert!(chickens.discover(42, round_b));
        assert!(chickens.mark_consumed(42, round_b));
        assert!(!chickens.mark_dead(42, round_b));
        assert!(chickens.remove_chicken(42, round_b));
        assert!(chickens.discover(43, round_b));
        assert_eq!(chickens.clear(), [40]);
        assert!(chickens.clear().is_empty());
        assert!(!chickens.contains(43, round_b));
        // A new map can reuse even a complete handle without inheriting registration.
        assert!(chickens.discover(40, round_b));
        chickens.discard_map_state();
        assert!(chickens.track(40, round_b));
        assert_eq!(chickens.clear(), [40]);
    }

    static HANDLE_READS: AtomicU32 = AtomicU32::new(0);
    static ENTITY_INPUTS: Mutex<Vec<(i32, String, i32, i32)>> = Mutex::new(Vec::new());

    unsafe extern "C" fn record_entity_input(
        entity: i32,
        input: &plugify::Str,
        activator: i32,
        caller: i32,
        _: &plugify::Var,
        _: crate::s2sdk::FieldType,
        _: i32,
    ) {
        ENTITY_INPUTS.lock().unwrap().push((entity, input.to_string(), activator, caller));
    }

    unsafe extern "C" fn generic_schema_read(_: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> i64 {
        0
    }

    unsafe extern "C" fn typed_handle_read(_: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> i32 {
        HANDLE_READS.fetch_add(1, Ordering::Relaxed);
        123
    }

    struct ResetImports;

    impl Drop for ResetImports {
        fn drop(&mut self) {
            unsafe {
                crate::s2sdk::__s2sdk_GetEntSchema2 = None;
                crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
                crate::s2sdk::__s2sdk_AcceptEntityInput = None;
            }
        }
    }

    #[test]
    fn chicken_blast_fences_pending_panic_and_only_disables_its_own_collision() {
        // Both inputs use an empty variant, which has no payload to release.
        unsafe extern "C" fn destroy_empty_variant(_: *mut plugify::Var) {}

        let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetImports;
        crate::test_support::init_plugify_strings();
        plugify::variant::init_destroy_variant(destroy_empty_variant as *const () as usize);
        ENTITY_INPUTS.lock().unwrap().clear();
        unsafe { crate::s2sdk::__s2sdk_AcceptEntityInput = Some(record_entity_input) };

        let active = crate::ACTIVE.swap(true, Ordering::AcqRel);
        let pending = crate::PANIC_PENDING.swap(true, Ordering::AcqRel);
        // A synchronous particle callback has queued a stop before the blast.
        super::detonate_blast(-51, -18, 42);
        crate::PANIC_PENDING.store(false, Ordering::Release);
        super::detonate_blast(-50, -17, 42);
        crate::PANIC_PENDING.store(pending, Ordering::Release);
        crate::ACTIVE.store(active, Ordering::Release);
        // Explosive bullets use the shared detonation without altering the shooter.
        super::detonate(-60, 42);

        assert_eq!(
            *ENTITY_INPUTS.lock().unwrap(),
            [
                (-17, "DisableCollision".into(), -17, -17),
                (-50, "Explode".into(), 42, 42),
                (-60, "Explode".into(), 42, 42),
            ]
        );
    }

    #[test]
    fn blast_inflictor_readback_uses_the_typed_entity_handle_getter() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetImports;
        crate::test_support::init_plugify_strings();
        HANDLE_READS.store(0, Ordering::Relaxed);
        unsafe {
            // The generic schema getter intentionally returns an unusable value
            // for CHandle<T>; the typed getter returns the exact entity handle.
            crate::s2sdk::__s2sdk_GetEntSchema2 = Some(generic_schema_read);
            crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(typed_handle_read);
        }

        assert!(inflictor_matches(7, 123));
        assert!(!inflictor_matches(7, 124));
        assert_eq!(HANDLE_READS.load(Ordering::Relaxed), 2);
    }
}
