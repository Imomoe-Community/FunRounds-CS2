// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    fault::Fault,
    game::{LivePlayer, engine_removal_acknowledged},
    s2sdk,
};
use funrounds_core::{PlayerTask, RoundGeneration, SuicideSequence, v2::SuicideSettings};
use plugify::{Str, Vec3};
use std::collections::HashMap;

const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
pub(crate) const EXPLOSION_PARTICLE: &str = "particles/explosions_fx/explosion_c4_short.vpcf";
pub(crate) const FEEDBACK_LIFETIME: f32 = 2.0;

pub fn c4_probe(purchase: bool) -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_GetClientWeapons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_IsValidEntHandle,
        __s2sdk_GetEntityClassname, __s2sdk_GiveNamedItem,
        __s2sdk_RemoveWeapon, __s2sdk_RemoveEntity, __s2sdk_SelectWeapon,
    );
    if purchase {
        probe.include(crate::cash::probe());
    }
    probe
}

pub(crate) fn resource_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_Precache, __s2sdk_OnBuildGameSessionManifest_Register,
        __s2sdk_OnBuildGameSessionManifest_Unregister,
    );
    probe
}

pub fn probe(hook_ready: bool) -> Probe {
    let mut probe = blast_probe();
    probe.require(hook_ready, "hook:CanAcquire");
    imports!(probe;
        __s2sdk_GetClientWeapons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner,
        __s2sdk_GiveNamedItem, __s2sdk_RemoveWeapon, __s2sdk_RemoveEntity, __s2sdk_SelectWeapon,
        __s2sdk_DropWeapon, __s2sdk_GetClientSpeed, __s2sdk_SetClientSpeed,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_GetEntSchemaFloat2,
        __s2sdk_SetEntSchemaFloat2,
    );
    for (class, field) in [
        ("CCSPlayerController", "m_pInGameMoneyServices"),
        ("CCSPlayerController_InGameMoneyServices", "m_iAccount"),
        ("CBasePlayerPawn", "m_pWeaponServices"),
        ("CCSPlayer_WeaponServices", "m_flNextAttack"),
    ] {
        probe.schema(class, field);
    }
    probe
}

pub(crate) fn blast_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe; __s2sdk_GetEntityAbsOrigin);
    for name in [
        "mp_friendlyfire",
        "ff_damage_reduction_bullets",
        "ff_damage_reduction_grenade",
        "ff_damage_reduction_other",
    ] {
        probe.require(crate::parameters::has_convar(name), format!("convar:{name}"));
    }
    probe
}

fn integer(pointer: usize, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), 0)
}

fn services(player: LivePlayer) -> usize {
    integer(s2sdk::EntHandleToEntPointer(player.pawn_handle), "CBasePlayerPawn", "m_pWeaponServices") as usize
}

fn attack_time(player: LivePlayer) -> f32 {
    s2sdk::GetEntSchemaFloat2(
        services(player),
        &Str::from_str("CCSPlayer_WeaponServices"),
        &Str::from_str("m_flNextAttack"),
        0,
    ) as f32
}

fn set_attack_time(player: LivePlayer, value: f32) {
    s2sdk::SetEntSchemaFloat2(
        services(player),
        &Str::from_str("CCSPlayer_WeaponServices"),
        &Str::from_str("m_flNextAttack"),
        f64::from(value),
        true,
        0,
    );
}

fn owned_item(player: LivePlayer, weapon: i32) -> bool {
    s2sdk::IsValidEntHandle(weapon)
        && s2sdk::GetEntityOwner(weapon) == player.pawn_handle
        && s2sdk::GetClientWeapons(player.slot).iter().any(|handle| *handle == weapon)
}

pub fn real_c4(player: LivePlayer, weapon: i32) -> bool {
    owned_item(player, weapon) && s2sdk::GetEntityClassname(weapon).as_str() == "weapon_c4"
}

pub fn grant_c4(player: LivePlayer, map_epoch: u64, current: impl Fn() -> bool) -> Result<i32, Fault> {
    let LivePlayer { slot, pawn_handle, .. } = player;
    let cancelled = || Fault::cancelled("C4 recipient is no longer current");
    let warn = |detail: String| Fault::operation("c4.grant", format!("slot={slot} pawn={pawn_handle}: {detail}"));
    if !current() {
        return Err(cancelled());
    }
    let inventory_before = s2sdk::GetClientWeapons(slot).iter().copied().collect::<Vec<_>>();
    let handle = s2sdk::GiveNamedItem(slot, &Str::from_str("weapon_c4"));
    let granted = current() && !inventory_before.contains(&handle) && real_c4(player, handle);
    if granted {
        s2sdk::SelectWeapon(slot, handle);
    }
    let still_current = current();
    let active = (granted && still_current).then(|| s2sdk::GetClientActiveWeapon(slot));
    if active == Some(handle) {
        return Ok(handle);
    }

    // The SDK can return an allocated weapon before inventory/selection settles.
    // Own only a new C4 from this call, and never resolve an old-map handle.
    let owns_new = || {
        crate::c4_grant_map_current(map_epoch)
            && !inventory_before.contains(&handle)
            && s2sdk::IsValidEntHandle(handle)
            && s2sdk::GetEntityClassname(handle).as_str() == "weapon_c4"
            && matches!(s2sdk::GetEntityOwner(handle), owner if owner == -1 || owner == pawn_handle)
    };
    if owns_new() && !engine_removal_acknowledged(handle) {
        if LivePlayer::resolve_present(slot) == Some(player) && owned_item(player, handle) {
            s2sdk::RemoveWeapon(slot, handle);
        }
        if owns_new() && !engine_removal_acknowledged(handle) {
            s2sdk::RemoveEntity(handle);
            if owns_new() && !engine_removal_acknowledged(handle) {
                crate::retain_failed_c4_grant(map_epoch, handle);
            }
        }
    }
    Err(if still_current {
        warn(format!(
            "delivery not confirmed: handle={handle} in_inventory={granted} active={active:?}"
        ))
    } else {
        cancelled()
    })
}

// Engine grant/equip can synchronously dispatch events: execute without the runtime lock.
pub(crate) fn purchase(
    player: LivePlayer,
    price: crate::cash::PurchasePrice,
    map_epoch: u64,
    current: impl Fn() -> bool,
    same_buyer: impl Fn() -> bool,
) -> Result<(i32, crate::cash::Paid), crate::cash::PurchaseError> {
    if !current() {
        return Err(crate::cash::PurchaseError::Rejected("purchase.cancelled"));
    }
    if s2sdk::GetClientTeam(player.slot) as i32 != 2 {
        return Err(crate::cash::PurchaseError::Rejected("c4.t_required"));
    }
    crate::cash::purchase(player, price, crate::cash::PurchaseItem::C4, same_buyer, || {
        grant_c4(player, map_epoch, current).map_err(|_| "C4 delivery failed".to_owned())
    })
}

#[derive(Clone, Copy)]
pub struct Owned {
    pub player: LivePlayer,
    speed_before: f32,
    speed_written: f32,
    attack_before: f32,
    attack_written: f32,
    pub settings: SuicideSettings,
}

impl Owned {
    fn capture(player: LivePlayer, now: f32, seconds: f32, settings: SuicideSettings) -> Result<Self, String> {
        if settings.disarm && services(player) == 0 {
            return Err("武器服务不可用".into());
        }
        let speed = s2sdk::GetClientSpeed(player.slot);
        let attack = if settings.disarm { attack_time(player) } else { 0.0 };
        if !speed.is_finite() || !attack.is_finite() || !now.is_finite() {
            return Err("自爆属性无效".into());
        }
        Ok(Self {
            player,
            speed_before: speed,
            speed_written: speed * settings.speed_multiplier,
            attack_before: attack,
            attack_written: now + seconds + 1.0,
            settings,
        })
    }

    pub fn restore(self) -> Result<(), String> {
        stop_start_sound(self.player);
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Ok(());
        }
        if s2sdk::GetClientSpeed(self.player.slot) == self.speed_written {
            s2sdk::SetClientSpeed(self.player.slot, self.speed_before);
            if s2sdk::GetClientSpeed(self.player.slot) != self.speed_before {
                return Err("自爆速度恢复失败".into());
            }
        }
        if self.settings.disarm && services(self.player) != 0 && attack_time(self.player) == self.attack_written {
            set_attack_time(self.player, self.attack_before);
            if attack_time(self.player) != self.attack_before {
                return Err("自爆攻击锁恢复失败".into());
            }
        }
        Ok(())
    }

    pub fn start(self, current: impl Fn() -> bool) -> Result<(), String> {
        if !current() {
            return Err("自爆生命已改变".into());
        }
        for weapon in s2sdk::GetClientWeapons(self.player.slot).iter().copied().collect::<Vec<_>>() {
            if !current() {
                return Err("自爆装备事务已取消".into());
            }
            if !s2sdk::IsValidEntHandle(weapon) || s2sdk::GetEntityOwner(weapon) != self.player.pawn_handle {
                continue;
            }
            if real_c4(self.player, weapon) {
                s2sdk::RemoveWeapon(self.player.slot, weapon);
                if s2sdk::IsValidEntHandle(weapon) {
                    s2sdk::RemoveEntity(weapon);
                }
            } else if self.settings.disarm {
                s2sdk::DropWeapon(self.player.slot, weapon, &ZERO, &ZERO);
            }
        }
        if !current() {
            return Err("自爆装备事务中生命已改变".into());
        }
        s2sdk::SetClientSpeed(self.player.slot, self.speed_written);
        if self.settings.disarm {
            set_attack_time(self.player, self.attack_written);
        }
        let remaining = s2sdk::GetClientWeapons(self.player.slot);
        if s2sdk::GetClientSpeed(self.player.slot) != self.speed_written
            || (self.settings.disarm && (!remaining.is_empty() || attack_time(self.player) != self.attack_written))
            || (!self.settings.disarm && remaining.iter().any(|&weapon| real_c4(self.player, weapon)))
        {
            return Err("自爆空手／速度／攻击锁读回失败".into());
        }
        Ok(())
    }
}

pub struct Entry {
    pub task: PlayerTask,
    pub player: LivePlayer,
    pub c4: i32,
    pub look_down: bool,
    pub sequence: Option<SuicideSequence>,
    pub owned: Option<Owned>,
}

#[derive(Clone, Copy)]
pub enum Action {
    Purchase {
        task: PlayerTask,
        player: LivePlayer,
        start: bool,
        price: crate::cash::PurchasePrice,
    },
    Start {
        task: PlayerTask,
        owned: Owned,
    },
    Blast {
        task: PlayerTask,
        player: LivePlayer,
    },
    Finish {
        task: PlayerTask,
        player: LivePlayer,
        amount: f32,
        tick: i32,
        after_round_end: bool,
    },
}

impl Action {
    pub fn task(self) -> PlayerTask {
        match self {
            Self::Purchase { task, .. } | Self::Start { task, .. } | Self::Blast { task, .. } | Self::Finish { task, .. } => task,
        }
    }
    pub fn player(self) -> LivePlayer {
        match self {
            Self::Start { owned, .. } => owned.player,
            Self::Purchase { player, .. } | Self::Blast { player, .. } | Self::Finish { player, .. } => player,
        }
    }
}

#[derive(Default)]
pub struct Suicides {
    pub entries: HashMap<i32, Entry>,
    pub pending: Vec<Action>,
    pub buying: HashMap<i32, PlayerTask>,
    pub ff: crate::parameters::Parameters,
    pub(crate) feedback: FeedbackEntities,
    pub(crate) c4_assigned: bool,
}

impl Suicides {
    pub(crate) fn discard_entry(&mut self, slot: i32) {
        self.discard_entry_except_warning_on(slot, None);
    }

    fn discard_entry_except_warning_on(&mut self, slot: i32, retained_pawn: Option<i32>) {
        if let Some(entry) = self.entries.remove(&slot)
            && entry.owned.is_some()
            && Some(entry.player.pawn_handle) != retained_pawn
        {
            stop_start_sound(entry.player);
        }
    }

    pub(crate) fn discard_life(&mut self, slot: i32) {
        self.discard_entry(slot);
        self.buying.remove(&slot);
        self.pending.retain(|action| action.task().player.slot != slot);
    }

    pub(crate) fn discard_map_state(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.buying.clear();
        self.feedback.discard_map_state();
        self.c4_assigned = false;
    }

    pub(crate) fn cleanup_complete(&self, round_transition: bool, now: f32) -> bool {
        self.entries.is_empty()
            && self.pending.is_empty()
            && self.buying.is_empty()
            && self.ff.is_restored()
            && self.feedback.cleanup_complete(round_transition, now)
    }

    pub fn qualify(&mut self, task: PlayerTask, player: LivePlayer, c4: i32) {
        if self
            .entries
            .get(&player.slot)
            .is_some_and(|entry| entry.task == task && (entry.c4 == c4 || entry.sequence.is_some()))
        {
            return;
        }
        self.discard_entry(player.slot);
        self.entries.insert(
            player.slot,
            Entry {
                task,
                player,
                c4,
                look_down: crate::imomoe_native_base::GetLookAtWeaponButtonState(player.pawn_handle) == 1,
                sequence: None,
                owned: None,
            },
        );
    }

    pub fn active(&self, player: LivePlayer) -> bool {
        self.entries
            .get(&player.slot)
            .is_some_and(|entry| entry.player == player && entry.sequence.is_some())
    }

    pub(crate) fn takeover(&mut self, source_slots: &[i32], player: LivePlayer, task: PlayerTask) -> Result<Option<i32>, String> {
        let mut sources = source_slots.to_vec();
        sources.sort_unstable();
        sources.dedup();
        let mut slots = sources.clone();
        slots.push(player.slot);
        slots.sort_unstable();
        slots.dedup();
        let matches_pawn = |entry: &Entry| {
            entry.task.round == task.round
                && entry.task.player.pawn_handle == task.player.pawn_handle
                && entry.player.pawn_handle == player.pawn_handle
        };
        let pending_round_end_finish = |slot: i32| {
            self.pending.iter().any(|action| {
                matches!(
                    action,
                    Action::Finish {
                        task: queued,
                        player: queued_player,
                        after_round_end: true,
                        ..
                    } if queued.player.slot == slot
                        && queued.player.pawn_handle == task.player.pawn_handle
                        && queued_player.pawn_handle == player.pawn_handle
                )
            })
        };
        let matching_sources = sources
            .iter()
            .copied()
            .filter(|slot| self.entries.get(slot).is_some_and(matches_pawn) || pending_round_end_finish(*slot))
            .collect::<Vec<_>>();
        let source_slot = matching_sources
            .iter()
            .copied()
            .find(|slot| {
                *slot == player.slot
                    && (self
                        .entries
                        .get(slot)
                        .is_some_and(|entry| entry.sequence.is_some() || entry.owned.is_some())
                        || pending_round_end_finish(*slot))
            })
            .or_else(|| {
                matching_sources.iter().copied().find(|slot| {
                    self.entries
                        .get(slot)
                        .is_some_and(|entry| entry.sequence.is_some() || entry.owned.is_some())
                        || pending_round_end_finish(*slot)
                })
            })
            .or_else(|| matching_sources.iter().copied().find(|slot| *slot == player.slot))
            .or_else(|| matching_sources.first().copied());
        self.buying.retain(|slot, _| !slots.contains(slot));
        self.pending.retain_mut(|action| {
            let queued = action.task();
            if !slots.contains(&queued.player.slot) {
                return true;
            }
            if matches!(action, Action::Purchase { .. }) || source_slot != Some(queued.player.slot) {
                return false;
            }
            match action {
                Action::Start { task: queued, owned } if queued.round == task.round && queued.player.pawn_handle == task.player.pawn_handle => {
                    *queued = task;
                    owned.player = player;
                    true
                }
                Action::Blast {
                    task: queued,
                    player: queued_player,
                } if queued.round == task.round && queued.player.pawn_handle == task.player.pawn_handle => {
                    *queued = task;
                    *queued_player = player;
                    true
                }
                Action::Finish {
                    task: queued,
                    player: queued_player,
                    after_round_end,
                    ..
                } if (queued.round == task.round || *after_round_end) && queued.player.pawn_handle == task.player.pawn_handle => {
                    *queued = task;
                    *queued_player = player;
                    true
                }
                _ => false,
            }
        });

        let Some(source_slot) = source_slot else {
            if self.entries.contains_key(&player.slot) {
                self.forget(player.slot)?;
            }
            return Ok(None);
        };
        let retained_warning = self
            .entries
            .get(&source_slot)
            .and_then(|entry| entry.owned)
            .map(|owned| owned.player.pawn_handle);
        if source_slot != player.slot && self.entries.contains_key(&player.slot) && !sources.contains(&player.slot) {
            // A target-slot entry that is not backed by a current same-pawn tracker
            // identity is stale, even when its old handle happens to match. Avoid
            // restoring a duplicate snapshot onto the pawn retained by its live owner.
            if self
                .entries
                .get(&player.slot)
                .is_some_and(|entry| entry.player.pawn_handle == player.pawn_handle)
            {
                self.discard_entry_except_warning_on(player.slot, retained_warning);
            } else {
                self.forget(player.slot)?;
            }
        }
        let Some(mut entry) = self.entries.remove(&source_slot) else {
            return Ok(Some(source_slot));
        };
        if entry.task.round != task.round
            || entry.task.player.pawn_handle != task.player.pawn_handle
            || entry.player.pawn_handle != player.pawn_handle
        {
            self.entries.insert(source_slot, entry);
            return Err("suicide owner changed during bot takeover".into());
        }

        if let Some(sequence) = &mut entry.sequence
            && !sequence.retarget(task)
        {
            self.entries.insert(source_slot, entry);
            return Err("active suicide sequence changed during bot takeover".into());
        }
        entry.task = task;
        entry.player = player;
        if let Some(owned) = &mut entry.owned {
            owned.player = player;
        }
        for slot in slots {
            if slot != source_slot {
                // Sounds tracks the warning by full pawn handle, not controlling slot.
                self.discard_entry_except_warning_on(slot, retained_warning);
            }
        }
        self.entries.insert(player.slot, entry);
        Ok(Some(source_slot))
    }

    pub fn begin(&mut self, slot: i32, tick: i32, now: f32, settings: SuicideSettings) -> Result<(), String> {
        let entry = self.entries.get_mut(&slot).ok_or("没有有效C4自爆资格")?;
        if entry.sequence.is_some() {
            return Err("已启动自爆".into());
        }
        if !real_c4(entry.player, entry.c4) {
            return Err("真实C4已不在身上".into());
        }
        let seconds = if s2sdk::GetClientTeam(slot) as i32 == 2 {
            settings.t_fuse_seconds
        } else {
            settings.ct_fuse_seconds
        };
        let owned = Owned::capture(entry.player, now, seconds, settings)?;
        entry.sequence = SuicideSequence::begin(entry.task, now + seconds, tick);
        entry.owned = Some(owned);
        self.pending.push(Action::Start { task: entry.task, owned });
        Ok(())
    }

    pub fn forget(&mut self, slot: i32) -> Result<(), String> {
        self.pending.retain(|action| action.task().player.slot != slot);
        self.buying.remove(&slot);
        if let Some(entry) = self.entries.get_mut(&slot) {
            entry.sequence = None;
            if let Some(owned) = entry.owned {
                owned
                    .restore()
                    .map_err(|error| format!("slot={slot} pawn={}: {error}", owned.player.pawn_handle))?;
            }
        }
        self.entries.remove(&slot);
        Ok(())
    }

    pub(crate) fn retire_takeover(&mut self, slots: &[i32], player: LivePlayer, round: RoundGeneration) -> Vec<String> {
        let mut failures = Vec::new();
        for slot in slots
            .iter()
            .copied()
            .filter(|slot| *slot != player.slot)
            .chain(std::iter::once(player.slot))
        {
            if let Some(entry) = self.entries.get_mut(&slot)
                && entry.task.round == round
                && let Some(owned) = entry.owned.as_mut()
                && owned.player.pawn_handle == player.pawn_handle
            {
                // The same pawn now resolves through the new controller, even when the sequence cannot be transferred.
                owned.player = player;
            }
            if let Err(error) = self.forget(slot) {
                failures.push(error);
            }
        }
        failures
    }

    pub fn cleanup(&mut self) -> Result<(), String> {
        self.pending.clear();
        self.cleanup_entries()
    }

    pub fn cleanup_after_round_end(&mut self) -> Result<(), String> {
        self.pending.retain_mut(|action| match action {
            Action::Finish { after_round_end, .. } => {
                *after_round_end = true;
                true
            }
            _ => false,
        });
        self.cleanup_entries()
    }

    pub(crate) fn take_due_actions(&mut self, tick: i32) -> impl Iterator<Item = Action> + '_ {
        self.pending.extract_if(
            ..,
            move |action| !matches!(action, Action::Finish { tick: queued, .. } if tick <= *queued),
        )
    }

    pub fn cancel_round_end_finishes(&mut self) {
        self.pending
            .retain(|action| !matches!(action, Action::Finish { after_round_end: true, .. }));
    }

    fn cleanup_entries(&mut self) -> Result<(), String> {
        let pending = std::mem::take(&mut self.pending);
        self.buying.clear();
        let mut failures = Vec::new();
        for slot in self.entries.keys().copied().collect::<Vec<_>>() {
            if let Err(error) = self.forget(slot) {
                failures.push(error);
            }
        }
        if let Err(error) = self.ff.restore() {
            failures.push(error);
        }
        self.pending = pending;
        if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
    }
}

pub fn hit(source: LivePlayer, target: LivePlayer, amount: f32, force: bool) -> Result<i32, String> {
    blast_hit(source, target, amount, force, "c4", crate::fault::Mechanism::Suicide)
}

pub(crate) fn blast_hit(
    source: LivePlayer,
    target: LivePlayer,
    amount: f32,
    force: bool,
    death_weapon: &str,
    mechanism: crate::fault::Mechanism,
) -> Result<i32, String> {
    let result = crate::damage::with_internal_damage_context(
        crate::damage::InternalDamageContext {
            victim: target.pawn_handle,
            attacker: source.pawn_handle,
            inflictor: source.pawn_handle,
            weapon: -1,
            victim_slot: target.slot,
            attacker_slot: source.slot,
            headshot: false,
            check_protection: !force,
            suppress_lifesteal: false,
            random_heal: None,
            death_weapon: Some(death_weapon.into()),
        },
        || {
            crate::damage::apply_native_damage(
                crate::damage::NativeDamageCall {
                    victim: target.pawn_handle,
                    inflictor: source.pawn_handle,
                    attacker: source.pawn_handle,
                    force: &ZERO,
                    position: &ZERO,
                    amount,
                    damage_type: crate::damage::DMG_BLAST,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                mechanism,
                "native player blast was rejected",
            )
        },
    );
    result.map_err(|error| error.to_string())
}

pub(crate) fn spawn_blast_feedback_at(source: i32, origin: Vec3, particle: &str) -> Result<Option<i32>, String> {
    spawn_blast_feedback_at_with_cleanup(source, || origin, particle, remove_feedback)
}

pub(crate) fn spawn_blast_feedback_at_with_cleanup(
    source: i32,
    origin: impl FnOnce() -> Vec3,
    particle: &str,
    retire: impl FnOnce(i32),
) -> Result<Option<i32>, String> {
    if !crate::RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(None);
    }
    let mut probe = Probe::default();
    imports!(probe; __s2sdk_IsValidEntHandle, __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn2,
        __s2sdk_AcceptEntityInput, __s2sdk_TeleportEntity, __s2sdk_GetEntityAbsOrigin, __s2sdk_RemoveEntity);
    if !probe.available() {
        return Ok(None);
    }
    spawn_feedback_at_with_cleanup(source, origin(), particle, retire).map(Some)
}

pub(crate) fn spawn_feedback_at(source: i32, origin: Vec3, particle: &str) -> Result<i32, String> {
    spawn_feedback_at_with_cleanup(source, origin, particle, remove_feedback)
}

pub(crate) fn spawn_feedback_at_with_cleanup(source: i32, origin: Vec3, particle: &str, retire: impl FnOnce(i32)) -> Result<i32, String> {
    spawn_feedback_with_cleanup(
        source,
        particle,
        None,
        |effect| {
            s2sdk::TeleportEntity(effect, &origin, &ZERO, &ZERO);
            s2sdk::IsValidEntHandle(effect) && same_position(s2sdk::GetEntityAbsOrigin(effect), origin)
        },
        retire,
    )
}

pub(crate) fn spawn_feedback(source: i32, particle: &str, endpoint: Option<Vec3>, place: impl FnOnce(i32) -> bool) -> Result<i32, String> {
    spawn_feedback_with_cleanup(source, particle, endpoint, place, remove_feedback)
}

fn spawn_feedback_with_cleanup(
    source: i32,
    particle: &str,
    endpoint: Option<Vec3>,
    place: impl FnOnce(i32) -> bool,
    retire: impl FnOnce(i32),
) -> Result<i32, String> {
    if !s2sdk::IsValidEntHandle(source) {
        return Err("粒子反馈来源实体失效".into());
    }
    let effect = s2sdk::CreateEntityByName(&Str::from_str("info_particle_system"));
    if !s2sdk::IsValidEntHandle(effect) {
        return Err("粒子反馈创建失败".into());
    }
    let result = (|| {
        let mut keys = vec!["effect_name".to_owned()];
        let mut values = vec![plugify::Any::from(particle)];
        if let Some(p) = endpoint {
            // CS2's particle spawn reads cpointN_value as a string of three world coordinates.
            keys.push("cpoint1_value".to_owned());
            values.push(plugify::Any::from(format!("{} {} {}", p.x, p.y, p.z).as_str()));
        }
        s2sdk::DispatchSpawn2(effect, &plugify::Arr::from(keys), &plugify::Arr::from(values));
        if !s2sdk::IsValidEntHandle(effect) {
            return Err("粒子实体在生成时消失".into());
        }
        if !place(effect) {
            return Err("粒子实体定位失败".into());
        }
        s2sdk::AcceptEntityInput(
            effect,
            &Str::from_str("Start"),
            source,
            source,
            &plugify::Var::default(),
            s2sdk::FieldType::Auto,
            0,
        );
        if !s2sdk::IsValidEntHandle(effect) {
            return Err("粒子实体在启动时消失".into());
        }
        Ok(effect)
    })();
    if result.is_err() && s2sdk::IsValidEntHandle(effect) {
        retire(effect);
    }
    result
}

pub fn precache_feedback_resource() {
    for particle in [EXPLOSION_PARTICLE, crate::chicken_entities::EXPLOSION_PARTICLE] {
        s2sdk::Precache(&Str::from_str(particle));
    }
}

pub fn play_start_sound(player: LivePlayer) {
    crate::sounds::tactical(crate::sounds::SUICIDE_WARNING, player.pawn_handle, 0.0);
}

pub fn stop_start_sound(player: LivePlayer) {
    crate::sounds::stop(crate::sounds::SUICIDE_WARNING, player.pawn_handle);
}

pub fn play_explosion_sound(source: i32) {
    crate::sounds::tactical(crate::sounds::SUICIDE_EXPLOSION, source, 0.0);
}

pub fn remove_feedback(handle: i32) {
    if s2sdk::IsValidEntHandle(handle) {
        s2sdk::RemoveEntity(handle);
    }
}

fn same_position(left: Vec3, right: Vec3) -> bool {
    left.x.is_finite()
        && left.y.is_finite()
        && left.z.is_finite()
        && (left.x - right.x).abs() < 0.1
        && (left.y - right.y).abs() < 0.1
        && (left.z - right.z).abs() < 0.1
}

#[derive(Default)]
pub struct FeedbackEntities {
    active: HashMap<i32, f32>,
    removals: Vec<i32>,
}

impl FeedbackEntities {
    pub fn track(&mut self, handle: i32, expires_at: f32) -> bool {
        if handle == -1 || !expires_at.is_finite() {
            return false;
        }
        self.active.insert(handle, expires_at);
        true
    }

    pub fn expire(&mut self, now: f32) {
        if !now.is_finite() {
            return;
        }
        self.active.retain(|handle, expires_at| {
            if *expires_at <= now {
                self.removals.push(*handle);
                false
            } else {
                true
            }
        });
    }

    pub fn clear(&mut self) {
        self.removals.extend(self.active.drain().map(|(handle, _)| handle));
    }

    pub fn queue_removal(&mut self, handle: i32) {
        self.removals.push(handle);
    }

    pub fn take_removals(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.removals)
    }

    pub fn discard_map_state(&mut self) {
        self.active.clear();
        self.removals.clear();
    }

    pub fn cleanup_complete(&self, round_transition: bool, now: f32) -> bool {
        self.removals.is_empty() && (self.is_empty() || (round_transition && self.has_only_unexpired(now)))
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    pub fn has_only_unexpired(&self, now: f32) -> bool {
        now.is_finite() && self.active.values().all(|expires_at| *expires_at > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, PlayerTracker};
    use std::sync::Mutex;

    static MOCK_CUES: Mutex<Vec<(String, i32, bool)>> = Mutex::new(Vec::new());
    static MOCK_PRECACHED_RESOURCES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    unsafe extern "C" fn play(cue: &Str, source: i32, _: f32, tactical: bool) -> bool {
        MOCK_CUES.lock().unwrap().push((cue.to_string(), source, tactical));
        true
    }

    unsafe extern "C" fn stop(cue: &Str, source: i32) -> bool {
        MOCK_CUES.lock().unwrap().push((cue.to_string(), source, false));
        true
    }

    unsafe extern "C" fn mock_precache(resource: &Str) {
        MOCK_PRECACHED_RESOURCES.lock().unwrap().push(resource.to_string());
    }

    #[test]
    fn suicide_feedback_precaches_the_exact_particle_resource() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        MOCK_PRECACHED_RESOURCES.lock().unwrap().clear();
        let previous = unsafe { s2sdk::__s2sdk_Precache };
        unsafe { s2sdk::__s2sdk_Precache = Some(mock_precache) };
        precache_feedback_resource();
        unsafe { s2sdk::__s2sdk_Precache = previous };

        assert_eq!(
            MOCK_PRECACHED_RESOURCES.lock().unwrap().as_slice(),
            [EXPLOSION_PARTICLE, crate::chicken_entities::EXPLOSION_PARTICLE]
        );
    }

    #[test]
    fn suicide_uses_distinct_spatial_cues_and_stops_warning_on_the_same_pawn() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        MOCK_CUES.lock().unwrap().clear();
        let (previous_play, previous_stop) = unsafe {
            let previous = (crate::sounds::__imomoe_sounds_PlaySpatialCue, crate::sounds::__imomoe_sounds_StopCue);
            crate::sounds::__imomoe_sounds_PlaySpatialCue = Some(play);
            crate::sounds::__imomoe_sounds_StopCue = Some(stop);
            previous
        };
        let player = LivePlayer {
            slot: 2,
            controller_handle: 7,
            pawn_handle: 99,
        };
        play_start_sound(player);
        stop_start_sound(player);
        play_explosion_sound(102);
        unsafe {
            crate::sounds::__imomoe_sounds_PlaySpatialCue = previous_play;
            crate::sounds::__imomoe_sounds_StopCue = previous_stop;
        }
        assert_eq!(
            MOCK_CUES.lock().unwrap().as_slice(),
            [
                (crate::sounds::SUICIDE_WARNING.into(), 99, true),
                (crate::sounds::SUICIDE_WARNING.into(), 99, false),
                (crate::sounds::SUICIDE_EXPLOSION.into(), 102, true),
            ]
        );
    }

    #[test]
    fn suicide_feedback_entities_expire_independently_and_clear_as_a_group() {
        let mut feedback = FeedbackEntities::default();
        assert!(feedback.track(41, 12.0));
        assert!(feedback.track(42, 14.0));
        feedback.expire(11.99);
        assert!(feedback.take_removals().is_empty());
        feedback.expire(12.0);
        assert!(!feedback.cleanup_complete(true, 12.0));
        assert_eq!(feedback.take_removals(), vec![41]);
        assert!(feedback.cleanup_complete(true, 12.0));
        assert!(!feedback.cleanup_complete(false, 12.0));
        feedback.clear();
        assert_eq!(feedback.take_removals(), vec![42]);
        assert!(feedback.is_empty());
        assert!(feedback.track(43, 16.0));
        feedback.expire(16.0);
        assert!(feedback.track(44, 18.0));
        feedback.discard_map_state();
        assert!(feedback.is_empty());
        assert!(feedback.take_removals().is_empty());
        assert!(feedback.cleanup_complete(false, 16.0));
    }

    #[test]
    fn suicide_feedback_rejects_invalid_entity_or_expiry() {
        let mut feedback = FeedbackEntities::default();
        assert!(!feedback.track(-1, 12.0));
        assert!(!feedback.track(41, f32::INFINITY));
        assert!(feedback.is_empty());
        feedback.expire(f32::NAN);
        assert!(feedback.take_removals().is_empty());
        let full_handle = 0x8000_0041_u32 as i32;
        assert!(feedback.track(full_handle, 12.0));
        feedback.clear();
        assert_eq!(feedback.take_removals(), [full_handle]);
    }

    #[test]
    fn suicide_feedback_round_transition_retains_only_unexpired_entities() {
        let mut feedback = FeedbackEntities::default();
        assert!(feedback.has_only_unexpired(3.0));
        assert!(feedback.track(41, 4.0));
        assert!(feedback.has_only_unexpired(3.0));
        assert!(!feedback.has_only_unexpired(4.0));
        assert!(!feedback.has_only_unexpired(f32::NAN));
    }

    #[test]
    fn cancellation_removes_only_the_exact_players_queued_transactions_and_active_state() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        let mut suicides = Suicides::default();
        let mut tasks = Vec::new();
        for slot in 0..2 {
            tracker.connect(slot);
            let player = LivePlayer {
                slot,
                controller_handle: 100 + slot,
                pawn_handle: 200 + slot,
            };
            let task = PlayerTask {
                player: tracker.spawn(slot, 1, player.pawn_handle as u32).unwrap(),
                round,
            };
            tasks.push(task);
            suicides.buying.insert(slot, task);
            suicides.entries.insert(
                slot,
                Entry {
                    task,
                    player,
                    c4: 400 + slot,
                    look_down: true,
                    sequence: SuicideSequence::begin(task, 10.0, 5),
                    owned: None,
                },
            );
            suicides.pending.push(Action::Finish {
                task,
                player,
                amount: 1000.0,
                tick: 5,
                after_round_end: false,
            });
            suicides.pending.push(Action::Purchase {
                task,
                player,
                start: false,
                price: crate::cash::PurchasePrice::cash_only(10_000),
            });
            assert!(suicides.active(player));
            assert!(!suicides.active(LivePlayer {
                pawn_handle: player.pawn_handle + 1000,
                ..player
            }));
        }
        suicides.forget(0).unwrap();
        assert!(!suicides.entries.contains_key(&0));
        assert!(!suicides.buying.contains_key(&0));
        assert_eq!(suicides.buying.get(&1), Some(&tasks[1]));
        assert_eq!(suicides.pending.len(), 2);
        assert!(suicides.pending.iter().all(|action| action.task() == tasks[1]));
        suicides.cleanup().unwrap();
        assert!(suicides.entries.is_empty());
        assert!(suicides.pending.is_empty());
        assert!(suicides.buying.is_empty());
    }

    #[test]
    fn takeover_moves_active_suicide_without_restarting_its_timer_or_owned_snapshot() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        MOCK_CUES.lock().unwrap().clear();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        tracker.connect(2);
        tracker.connect(5);
        tracker.connect(7);
        let bot_identity = tracker.spawn(5, 10, 0x5001).unwrap();
        let second_bot_identity = tracker.spawn(7, 11, 0x5001).unwrap();
        let takeover_connection = tracker.connection_identity(2).unwrap();
        let new_identity = tracker.takeover_identity(takeover_connection, bot_identity.pawn_handle).unwrap();
        let original_task = PlayerTask { player: bot_identity, round };
        let new_task = PlayerTask { player: new_identity, round };
        let bot = LivePlayer {
            slot: 5,
            controller_handle: 105,
            pawn_handle: 0x5001,
        };
        let human = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 0x5001,
        };
        let second_bot = LivePlayer {
            slot: 7,
            controller_handle: 107,
            pawn_handle: 0x5001,
        };
        let sequence = SuicideSequence::begin(original_task, 42.0, 90).unwrap();
        let owned = Owned {
            player: bot,
            speed_before: 1.0,
            speed_written: 1.6,
            attack_before: 7.0,
            attack_written: 48.0,
            settings: SuicideSettings::default(),
        };
        let mut suicides = Suicides::default();
        suicides.entries.insert(
            bot.slot,
            Entry {
                task: original_task,
                player: bot,
                c4: 900,
                look_down: true,
                sequence: Some(sequence),
                owned: Some(owned),
            },
        );
        suicides.entries.insert(
            second_bot.slot,
            Entry {
                task: PlayerTask {
                    player: second_bot_identity,
                    round,
                },
                player: second_bot,
                c4: 901,
                look_down: false,
                sequence: Some(
                    SuicideSequence::begin(
                        PlayerTask {
                            player: second_bot_identity,
                            round,
                        },
                        50.0,
                        100,
                    )
                    .unwrap(),
                ),
                owned: Some(Owned {
                    player: second_bot,
                    speed_before: 1.0,
                    speed_written: 1.6,
                    attack_before: 7.0,
                    attack_written: 48.0,
                    settings: SuicideSettings::default(),
                }),
            },
        );
        suicides.entries.insert(
            human.slot,
            Entry {
                task: new_task,
                player: human,
                c4: 902,
                look_down: false,
                sequence: None,
                owned: None,
            },
        );
        suicides.pending.push(Action::Finish {
            task: original_task,
            player: bot,
            amount: 1000.0,
            tick: 90,
            after_round_end: false,
        });
        suicides.pending.push(Action::Finish {
            task: PlayerTask {
                player: second_bot_identity,
                round,
            },
            player: second_bot,
            amount: 2000.0,
            tick: 100,
            after_round_end: false,
        });
        suicides.buying.insert(bot.slot, original_task);

        let saved_stop = unsafe {
            let saved = crate::sounds::__imomoe_sounds_StopCue;
            crate::sounds::__imomoe_sounds_StopCue = Some(stop);
            saved
        };
        let takeover = suicides.takeover(&[second_bot.slot, bot.slot], human, new_task);
        let warning_untouched = MOCK_CUES.lock().unwrap().is_empty();
        unsafe { crate::sounds::__imomoe_sounds_StopCue = saved_stop };
        assert_eq!(takeover.unwrap(), Some(bot.slot));
        assert!(warning_untouched, "discarding a duplicate must not stop the retained pawn's warning");
        let entry = suicides.entries.get(&human.slot).unwrap();
        assert!(!suicides.entries.contains_key(&bot.slot));
        assert!(!suicides.entries.contains_key(&second_bot.slot));
        assert_eq!(entry.task, new_task);
        assert_eq!(entry.player, human);
        let mut retargeted = entry.sequence.unwrap();
        assert_eq!(retargeted.task(), new_task);
        assert!(!retargeted.take_due(89, 41.9));
        assert!(retargeted.take_due(90, 42.0));
        assert_eq!(entry.owned.unwrap().player, human);
        assert_eq!(entry.owned.unwrap().speed_before, 1.0);
        assert_eq!(entry.owned.unwrap().speed_written, 1.6);
        assert_eq!(entry.owned.unwrap().attack_before, 7.0);
        assert_eq!(entry.owned.unwrap().attack_written, 48.0);
        assert!(suicides.buying.is_empty());
        assert!(
            matches!(suicides.pending.as_slice(), [Action::Finish { task, player, amount: 1000.0, tick: 90, after_round_end: false }] if *task == new_task && *player == human)
        );
    }

    #[test]
    fn round_end_cleanup_preserves_only_a_tagged_finish_and_new_round_cleanup_cancels_it() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        tracker.connect(0);
        let player = LivePlayer {
            slot: 0,
            controller_handle: 100,
            pawn_handle: 200,
        };
        let task = PlayerTask {
            player: tracker.spawn(0, 1, player.pawn_handle as u32).unwrap(),
            round,
        };
        let mut suicides = Suicides::default();
        suicides.pending.push(Action::Finish {
            task,
            player,
            amount: 1000.0,
            tick: 5,
            after_round_end: false,
        });
        suicides.pending.push(Action::Purchase {
            task,
            player,
            start: false,
            price: crate::cash::PurchasePrice::cash_only(10_000),
        });
        suicides.cleanup_after_round_end().unwrap();
        assert!(matches!(
            suicides.pending.as_slice(),
            [Action::Finish { task: queued, player: queued_player, after_round_end: true, tick: 5, .. }]
                if *queued == task && *queued_player == player
        ));

        suicides.cancel_round_end_finishes();
        assert!(suicides.pending.is_empty());

        suicides.pending.push(Action::Finish {
            task,
            player,
            amount: 1000.0,
            tick: 5,
            after_round_end: true,
        });
        suicides.cleanup().unwrap();
        assert!(suicides.pending.is_empty());
    }

    #[test]
    fn discarding_a_stale_life_stops_its_pawn_warning() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        MOCK_CUES.lock().unwrap().clear();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(2);
        let life = players.spawn(2, 1, 99).unwrap();
        let player = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 99,
        };
        let task = PlayerTask { player: life, round };
        let mut suicides = Suicides::default();
        suicides.entries.insert(
            2,
            Entry {
                task,
                player,
                c4: 800,
                look_down: false,
                sequence: SuicideSequence::begin(task, 42.0, 90),
                owned: Some(Owned {
                    player,
                    speed_before: 1.0,
                    speed_written: 1.6,
                    attack_before: 0.0,
                    attack_written: 43.0,
                    settings: SuicideSettings::default(),
                }),
            },
        );
        let saved_stop = unsafe {
            let saved = crate::sounds::__imomoe_sounds_StopCue;
            crate::sounds::__imomoe_sounds_StopCue = Some(stop);
            saved
        };
        suicides.discard_entry(2);
        unsafe { crate::sounds::__imomoe_sounds_StopCue = saved_stop };
        assert!(suicides.entries.is_empty());
        assert_eq!(*MOCK_CUES.lock().unwrap(), [(crate::sounds::SUICIDE_WARNING.into(), 99, false)]);
    }

    #[test]
    fn same_life_takeover_retargets_the_round_end_finish() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        tracker.connect(2);
        tracker.connect(5);
        let bot_identity = tracker.spawn(5, 10, 0x5001).unwrap();
        let takeover_connection = tracker.connection_identity(2).unwrap();
        let new_identity = tracker.takeover_identity(takeover_connection, bot_identity.pawn_handle).unwrap();
        let old_task = PlayerTask { player: bot_identity, round };
        let mut next_controller = RoundController::new(None, Capabilities::default()).unwrap();
        let next_capabilities = Capabilities {
            speed: true,
            ..Capabilities::default()
        };
        next_controller.set_capabilities(next_capabilities);
        let new_task = PlayerTask {
            player: new_identity,
            round: next_controller.generation(),
        };
        let bot = LivePlayer {
            slot: 5,
            controller_handle: 105,
            pawn_handle: 0x5001,
        };
        let human = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 0x5001,
        };
        let mut suicides = Suicides::default();
        suicides.pending.push(Action::Finish {
            task: old_task,
            player: bot,
            amount: 1000.0,
            tick: 90,
            after_round_end: true,
        });

        assert_eq!(suicides.takeover(&[bot.slot], human, new_task).unwrap(), Some(bot.slot));
        assert!(matches!(
            suicides.pending.as_slice(),
            [Action::Finish { task, player, after_round_end: true, .. }]
                if *task == new_task && *player == human
        ));
    }
}
