// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::BigHeadTarget;
use rand::{
    TryRng,
    prelude::{IndexedRandom, IteratorRandom},
};

#[derive(Clone)]
pub enum Action {
    Penalty {
        task: PlayerTask,
        player: LivePlayer,
        amount: f32,
        burn: bool,
    },
    Weapon {
        task: PlayerTask,
        player: LivePlayer,
        fired: FiredWeapon,
        switch_to: Option<i32>,
    },
}

impl Action {
    pub fn task(&self) -> PlayerTask {
        match self {
            Self::Penalty { task, .. } | Self::Weapon { task, .. } => *task,
        }
    }

    fn player(&self) -> LivePlayer {
        match self {
            Self::Penalty { player, .. } | Self::Weapon { player, .. } => *player,
        }
    }
}

#[derive(Clone, Copy)]
struct Life {
    task: PlayerTask,
    last_combat: f64,
    regeneration_at: f64,
    breath_pending: bool,
    aura_at: f64,
    stopped_since: f64,
    stopped_tick: f64,
    grounded_since: f64,
    grounded_tick: f64,
    weapon_ready: f64,
}

impl Life {
    fn new(task: PlayerTask, now: f64) -> Self {
        Self {
            task,
            last_combat: now,
            regeneration_at: now,
            breath_pending: true,
            aura_at: now,
            stopped_since: now,
            stopped_tick: now,
            grounded_since: now,
            grounded_tick: now,
            weapon_ready: now,
        }
    }
}

#[derive(Clone, Copy)]
struct Flash {
    task: PlayerTask,
    player: LivePlayer,
    tick: i32,
    pending_until: f64,
    native_until: f64,
    native_duration: f64,
    installed: Option<(f64, f64)>,
}

#[derive(Default)]
pub(super) struct State {
    lives: HashMap<i32, Life>,
    weapons: Vec<(i32, Action)>,
    flashes: HashMap<i32, Flash>, // Full pawn handle; BOT takeover changes the controlling slot.
    heads: HashMap<i32, f32>,
    rejected_heads: HashSet<i32>, // No native lease; skip this pawn until its life ends.
    head_round: Option<(RoundGeneration, RoundHeads)>,
    head_scales: HashMap<i32, f32>,
}

#[derive(Clone, Copy)]
pub(super) enum RoundHeads {
    Off,
    All,
    Solo { player: PlayerIdentity, scale: f32 },
}

impl State {
    pub fn is_clean(&self) -> bool {
        self.heads.is_empty() && self.flashes.is_empty() && self.weapons.is_empty()
    }
}

pub(super) fn probe(events: &EventCapabilities, caps: &mut funrounds_core::Capabilities, reasons: &mut Vec<String>) {
    let mut health = crate::capability::Probe::default();
    crate::capability::imports!(health; __s2sdk_GetGameTime, __s2sdk_GetClientHealth, __s2sdk_SetClientHealth);
    health.require(events.combat_events, "events:player_lifecycle");
    let mut regeneration = health.clone();
    regeneration.require(
        events.player_hurt && events.weapon_fire && events.grenade_thrown,
        "events:player_hurt/weapon_fire/grenade_thrown",
    );
    caps.regeneration = regeneration.record("regeneration", reasons);
    let mut aura = health;
    crate::capability::imports!(aura; __s2sdk_GetEntityAbsOrigin, __s2sdk_GetClientAbsOrigin);
    aura.require(crate::chicken_entities::available(), "ordinary_chicken_identity");
    caps.chicken_aura = aura.record("chicken_aura", reasons);
    let mut movement = crate::capability::Probe::default();
    crate::capability::imports!(movement; __s2sdk_GetClientAbsVelocity, __s2sdk_GetClientFlags, __s2sdk_GetGameTime);
    movement.require(events.damage && events.combat_events, "hooks:damage/lifecycle");
    movement.require(crate::damage::reflection_available(), "native:TakeEntityDamageWithWeapon");
    caps.dont_stop = movement.clone().record("dont_stop", reasons);
    movement.require(caps.afterburn, "managed_afterburn");
    caps.hot_floor = movement.record("hot_floor", reasons);
    let mut weapon = crate::capability::Probe::default();
    crate::capability::imports!(weapon; __s2sdk_DropWeapon, __s2sdk_SelectWeapon, __s2sdk_GetClientWeapons,
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname);
    weapon.require(events.weapon_fire && events.combat_events, "events:weapon_fire/lifecycle");
    caps.weapon_on_fire = weapon.record("weapon_on_fire", reasons);
    let mut flash = crate::capability::Probe::default();
    crate::capability::imports!(flash; __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2, __s2sdk_GetGameTime, __s2sdk_GetEventFloat);
    flash.require(events.player_blind && events.combat_events, "events:player_blind/lifecycle");
    flash.schema("CCSPlayerPawn", "m_blindUntilTime");
    flash.schema("CCSPlayerPawn", "m_flFlashDuration");
    caps.long_flash = flash.record("long_flash", reasons);
    let mut head = crate::capability::Probe::default();
    crate::capability::imports!(head; __s2sdk_GetClientKills, __s2sdk_GetClientDeaths);
    head.require(big_head_supported(), "native:BigHeadScaleSupport");
    head.require(
        unsafe { crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget }.is_some()
            && unsafe { crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget }.is_some(),
        "native:BigHeadScaleTarget",
    );
    caps.big_head = head.record("big_head", reasons);
}

pub(super) fn big_head_supported() -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_HasBigHeadScaleSupport }.is_some_and(|query| unsafe { query() })
}

fn read_flash(player: LivePlayer, field: &str) -> f64 {
    s2sdk::GetEntSchemaFloat2(
        s2sdk::EntHandleToEntPointer(player.pawn_handle),
        &Str::from_str("CCSPlayerPawn"),
        &Str::from_str(field),
        0,
    )
}

fn write_flash(player: LivePlayer, field: &str, value: f64) {
    s2sdk::SetEntSchemaFloat2(
        s2sdk::EntHandleToEntPointer(player.pawn_handle),
        &Str::from_str("CCSPlayerPawn"),
        &Str::from_str(field),
        value,
        true,
        0,
    );
}

fn restore_flash(flash: &Flash) {
    if !s2sdk::IsValidEntHandle(flash.player.pawn_handle) {
        return;
    }
    let Some((until, duration)) = flash.installed else {
        return;
    };
    if read_flash(flash.player, "m_blindUntilTime") != until || read_flash(flash.player, "m_flFlashDuration") != duration {
        return;
    }
    write_flash(flash.player, "m_blindUntilTime", flash.native_until);
    write_flash(flash.player, "m_flFlashDuration", flash.native_duration);
}

impl Runtime {
    fn composed_active(&self) -> bool {
        self.classic_enabled() && self.effects_ready && active_combat_phase(self.controller.phase())
    }

    pub(super) fn composed_action_valid(&self, action: &Action) -> bool {
        let player = action.player();
        self.composed_active()
            && self.combat_task(player) == Some(action.task())
            && LivePlayer::resolve(player.slot) == Some(player)
            && match action {
                Action::Penalty { .. } => !self.combat_protected(&game::DamagePlayers {
                    victim: Some(player),
                    attacker: None,
                }),
                Action::Weapon { fired, switch_to, .. } => {
                    weapon_identity_is_current(player, fired) && switch_to.is_none_or(|handle| inventory_weapon(player, handle))
                }
            }
    }

    pub(super) fn record_regeneration_combat(&mut self, slot: i32) {
        if !self.classic_enabled() || self.controller.current_mode().is_none_or(|mode| mode.regeneration.is_none()) {
            return;
        }
        let Some(player) = LivePlayer::resolve(slot) else { return };
        let Some(task) = self.combat_task(player) else { return };
        self.record_regeneration_combat_for(task, f64::from(s2sdk::GetGameTime()));
    }

    pub(super) fn record_regeneration_combat_for(&mut self, task: PlayerTask, now: f64) {
        if self.controller.current_mode().is_none_or(|mode| mode.regeneration.is_none()) {
            return;
        }
        let life = self.composed.lives.entry(task.player.slot).or_insert_with(|| Life::new(task, now));
        if life.task != task {
            *life = Life::new(task, now);
        }
        life.last_combat = now;
        life.regeneration_at = now;
        life.breath_pending = true;
    }

    pub(super) fn queue_weapon_on_fire(&mut self, player: LivePlayer, event_weapon: &str) {
        if !self.composed_active() {
            return;
        }
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.weapon_on_fire) else {
            return;
        };
        let Some(task) = self.combat_task(player) else { return };
        let Some(fired) = fired_weapon(player, event_weapon) else { return };
        let now = f64::from(s2sdk::GetGameTime());
        let life = self.composed.lives.entry(player.slot).or_insert_with(|| Life::new(task, now));
        if life.task != task {
            *life = Life::new(task, now);
        }
        if now < life.weapon_ready || self.rng.random::<f32>() >= settings.chance {
            return;
        }
        let switch_to = if self
            .rng
            .random_range(0..u64::from(settings.switch_weight) + u64::from(settings.drop_weight))
            < u64::from(settings.switch_weight)
        {
            let targets: Vec<_> = s2sdk::GetClientWeapons(player.slot)
                .iter()
                .copied()
                .filter(|handle| *handle != fired.handle && inventory_weapon(player, *handle))
                .collect();
            let Some(target) = targets.choose(&mut self.rng) else { return };
            Some(*target)
        } else {
            None
        };
        life.weapon_ready = now + f64::from(settings.cooldown_seconds);
        self.composed.weapons.push((
            s2sdk::GetGameTickCount(),
            Action::Weapon {
                task,
                player,
                fired,
                switch_to,
            },
        ));
    }

    pub(super) fn queue_long_flash(&mut self, slot: i32, event: usize) {
        if !self.composed_active() || self.controller.current_mode().is_none_or(|mode| mode.long_flash.is_none()) {
            return;
        }
        let Some(player) = LivePlayer::resolve(slot) else { return };
        let Some(task) = self.combat_task(player) else { return };
        let duration = f64::from(s2sdk::GetEventFloat(event, &Str::from_str("blind_duration")));
        let now = f64::from(s2sdk::GetGameTime());
        let current_until = read_flash(player, "m_blindUntilTime");
        let current_duration = read_flash(player, "m_flFlashDuration");
        let settings = self.controller.current_mode().and_then(|mode| mode.long_flash).expect("checked setting");
        let Some(pending_until) = funrounds_core::extended_flash_deadline(
            now,
            now + duration,
            current_until,
            settings.duration_multiplier,
            settings.duration_cap_seconds,
        ) else {
            return;
        };
        let previous = self.composed.flashes.get(&player.pawn_handle).copied();
        let previous = previous.filter(|flash| flash.task == task);
        let pending_until = previous.map_or(pending_until, |previous| previous.pending_until.max(pending_until));
        let mut native_until = current_until;
        let mut native_duration = current_duration;
        let mut installed = None;
        if let Some(previous) = previous
            && let Some((until, owned_duration)) = previous.installed
        {
            if current_until == until {
                native_until = previous.native_until.max(now + duration);
            }
            if current_duration == owned_duration {
                native_duration = previous.native_duration.max(duration);
            }
            installed = previous.installed;
        }
        self.composed.flashes.insert(
            player.pawn_handle,
            Flash {
                task,
                player,
                native_until,
                native_duration,
                pending_until,
                tick: s2sdk::GetGameTickCount(),
                installed,
            },
        );
    }

    pub(super) fn update_composed(&mut self, now: f64, tick: i32) {
        self.update_big_heads(roll_big_head);
        if !self.composed_active() {
            // Hurt events can create a life during freeze. Keep their healing delay,
            // but never carry frozen time into a movement penalty at freeze_end.
            for life in self.composed.lives.values_mut() {
                life.stopped_since = now;
                life.stopped_tick = now;
                life.grounded_since = now;
                life.grounded_tick = now;
            }
            return;
        }
        let pending = std::mem::take(&mut self.composed.weapons);
        for (queued, action) in pending {
            if tick > queued {
                self.engine_actions.push(EngineAction::Composed(action));
            } else {
                self.composed.weapons.push((queued, action));
            }
        }
        for (pawn, mut flash) in std::mem::take(&mut self.composed.flashes) {
            if self.combat_task(flash.player) != Some(flash.task) || LivePlayer::resolve(flash.player.slot) != Some(flash.player) {
                restore_flash(&flash);
                continue;
            }
            if flash.pending_until > 0.0 && tick > flash.tick {
                let current = read_flash(flash.player, "m_blindUntilTime");
                let target = flash.pending_until;
                flash.pending_until = 0.0;
                if target > current {
                    let duration = read_flash(flash.player, "m_flFlashDuration") + target - current;
                    let until = f64::from(target as f32);
                    let duration = f64::from(duration as f32);
                    flash.installed = Some((until, duration));
                    write_flash(flash.player, "m_blindUntilTime", until);
                    write_flash(flash.player, "m_flFlashDuration", duration);
                }
            }
            if flash.pending_until > 0.0 || flash.installed.is_some_and(|(until, _)| until > now) {
                self.composed.flashes.insert(pawn, flash);
            }
        }
        self.composed
            .lives
            .retain(|slot, life| self.players.identity(*slot) == Some(life.task.player));
        let Some(mode) = self.controller.current_mode() else { return };
        if mode.chicken_aura.is_none() && mode.regeneration.is_none() && mode.dont_stop.is_none() && mode.hot_floor.is_none() {
            return;
        }
        let chicken_positions: Vec<_> = if mode.chicken_aura.is_some() {
            self.ordinary_chickens
                .entities
                .active_handles(self.controller.generation())
                .into_iter()
                .filter(|handle| crate::chicken_entities::health(*handle).is_some_and(|(health, state)| health > 0 && state == 0))
                .filter_map(crate::chicken_entities::position)
                .collect()
        } else {
            Vec::new()
        };
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            let Some(task) = self.combat_task(player) else { continue };
            let Some((expected, combat)) = self.combat.lives.get(&slot).filter(|(expected, _)| *expected == task) else {
                continue;
            };
            let base = combat.attributes().health;
            let protected = combat.protected(now as f32);
            let task = *expected;
            if self.effects.get(&slot).is_none_or(|effect| effect.has_pending_loadout()) {
                continue;
            }
            let life = self.composed.lives.entry(slot).or_insert_with(|| Life::new(task, now));
            if life.task != task {
                *life = Life::new(task, now);
            }
            if let Some(settings) = mode.chicken_aura
                && now >= life.aura_at
            {
                life.aura_at = now + f64::from(settings.interval_seconds);
                let position = s2sdk::GetClientAbsOrigin(slot);
                if chicken_positions.iter().any(|chicken| {
                    (chicken.x - position.x).powi(2) + (chicken.y - position.y).powi(2) + (chicken.z - position.z).powi(2) <= settings.radius.powi(2)
                }) {
                    heal(player, base, settings.heal, mode.healing_cap_base_multiple);
                }
            }
            if let Some(settings) = mode.dont_stop {
                let velocity = s2sdk::GetClientAbsVelocity(slot);
                if protected
                    || !matches!(self.controller.phase(), Phase::Running | Phase::Warmup)
                    || velocity.x.hypot(velocity.y) >= settings.minimum_horizontal_speed
                {
                    life.stopped_since = now;
                    life.stopped_tick = now;
                } else if now >= life.stopped_since + f64::from(settings.grace_seconds) && now >= life.stopped_tick {
                    life.stopped_tick = now + f64::from(settings.damage_interval_seconds);
                    self.engine_actions.push(EngineAction::Composed(Action::Penalty {
                        task,
                        player,
                        amount: settings.damage as f32,
                        burn: false,
                    }));
                }
            }
            if let Some(settings) = mode.hot_floor {
                if protected || !matches!(self.controller.phase(), Phase::Running | Phase::Warmup) || s2sdk::GetClientFlags(slot) & 1 == 0 {
                    life.grounded_since = now;
                    life.grounded_tick = now;
                } else {
                    let elapsed = now - life.grounded_since;
                    if elapsed >= f64::from(settings.grounded_seconds) && now >= life.grounded_tick {
                        life.grounded_tick = now + f64::from(settings.damage_interval_seconds);
                        self.engine_actions.push(EngineAction::Composed(Action::Penalty {
                            task,
                            player,
                            amount: settings.damage as f32,
                            burn: true,
                        }));
                    }
                    if elapsed >= f64::from(settings.ignite_after_seconds) {
                        self.afterburns.refresh_source(
                            task,
                            player,
                            now,
                            funrounds_core::AfterburnSettings {
                                duration_seconds: settings.burn_duration_seconds,
                                damage_fraction: settings.burn_damage_fraction,
                                minimum_damage: settings.burn_minimum_damage,
                            },
                            true,
                        );
                        if self.afterburns.queue_ignite(task, player) {
                            self.engine_actions
                                .push(EngineAction::Afterburn(super::afterburn::Action::Ignite { task, player }));
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn settle_regeneration(&mut self, now: f64) {
        if !self.composed_active() {
            return;
        }
        let Some(mode) = self.controller.current_mode() else { return };
        let Some(settings) = mode.regeneration else { return };
        let cap = mode.healing_cap_base_multiple;
        // Native penalty and delayed damage actions dispatch hurt synchronously.
        // Check the latest combat time only after those actions have settled.
        for (&slot, life) in &mut self.composed.lives {
            if now < life.last_combat + f64::from(settings.delay_seconds) || now < life.regeneration_at {
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            let Some((expected, combat)) = self.combat.lives.get(&slot) else {
                continue;
            };
            if *expected != life.task
                || !self.players.validates(life.task, self.controller.generation(), player.pawn_handle as u32)
                || self.controllers.get(&slot) != Some(&player.controller_handle)
                || self.effects.get(&slot).is_none_or(|effect| effect.has_pending_loadout())
            {
                continue;
            }
            life.regeneration_at = now + f64::from(settings.interval_seconds);
            if heal(player, combat.attributes().health, settings.heal, cap) && life.breath_pending {
                life.breath_pending = false;
                crate::sounds::play("funrounds.flavor.regeneration", slot);
            }
        }
    }

    pub(super) fn update_big_heads(&mut self, roll: impl FnOnce(f32) -> bool) {
        if let Err(reason) = self.sync_big_heads(roll)
            && let Some(fault) = self.big_head_fault(reason)
        {
            self.handle_fault(fault);
        }
    }

    fn sync_big_heads(&mut self, roll: impl FnOnce(f32) -> bool) -> Result<(), String> {
        if !self.classic_enabled() || self.controller.phase() == Phase::Idle {
            return Ok(());
        }
        let (settings, overlay_heads) = if let Some(settings) = self.controller.current_mode().and_then(|mode| mode.big_head) {
            (settings, None)
        } else if self.controller.capabilities().big_head
            && let Some(heads) = self.mutators.as_ref().and_then(super::mutators::State::heads)
        {
            (funrounds_core::BigHeadSettings::default(), Some(heads))
        } else {
            return Ok(());
        };
        let warmup = self.controller.phase() == Phase::Warmup;
        if !warmup && (settings.chance != 1.0 || matches!(settings.target, BigHeadTarget::Solo { .. })) && self.round.is_none() {
            // Prestart selects the mode; round_start still has to confirm the engine reset.
            return Ok(());
        }
        let generation = self.controller.generation();
        let first_update = self.composed.head_round.is_none_or(|(round, _)| round != generation);
        if first_update {
            let active = warmup || settings.chance == 1.0 || (settings.chance > 0.0 && roll(settings.chance));
            let heads = if let Some(heads) = overlay_heads {
                heads
            } else if !active {
                RoundHeads::Off
            } else {
                match settings.target {
                    BigHeadTarget::All {} => RoundHeads::All,
                    BigHeadTarget::Solo { scale } => match StdRng::try_from_rng(&mut rand::rngs::SysRng) {
                        Ok(mut rng) => (0..s2sdk::GetMaxClients())
                            .filter_map(|slot| self.live_big_head_player(slot).map(|(_, identity)| identity))
                            .choose(&mut rng)
                            .map_or(RoundHeads::Off, |player| RoundHeads::Solo { player, scale }),
                        Err(error) => {
                            crate::logging::emit!(Warn, "mutators", "big_head: solo draw failed: {error}");
                            RoundHeads::Off
                        }
                    },
                }
            };
            self.composed.head_round = Some((generation, heads));
            self.composed.head_scales.clear();
        }
        let Some((_, heads)) = self.composed.head_round else { return Ok(()) };
        if matches!(heads, RoundHeads::Off) {
            return Ok(());
        }
        if !big_head_supported() {
            return Err("native Big Head support or owned state lost".into());
        }
        if let RoundHeads::Solo { player, scale } = heads {
            let live = self
                .live_big_head_player(player.slot)
                .filter(|(_, current)| player.same_connection(*current))
                .map(|(live, _)| live);
            // The connection keeps the role. A replacement pawn, including BOT
            // takeover, must not retain the scale of the departed life.
            if let Some(old) = self
                .composed
                .heads
                .keys()
                .copied()
                .find(|&pawn| live.is_none_or(|live| live.pawn_handle != pawn))
                && !self.clear_big_head_target(old)
            {
                return Err(format!("solo Big Head restoration pending pawn={old}"));
            }
            if let Some(live) = live {
                self.set_big_head_target(live, scale, overlay_heads.is_some())?;
            }
            return Ok(());
        }
        if first_update {
            for slot in 0..s2sdk::GetMaxClients() {
                if s2sdk::IsClientInGame(slot) {
                    self.composed.head_scales.insert(
                        s2sdk::PlayerSlotToEntHandle(slot),
                        funrounds_core::big_head_scale(
                            s2sdk::GetClientKills(slot).max(0) as u32,
                            s2sdk::GetClientDeaths(slot).max(0) as u32,
                            settings.min_scale,
                            settings.max_scale,
                        ),
                    );
                }
            }
        }
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            if self.combat_task(player).is_none() {
                continue;
            }
            // A respawn or takeover reuses this round's controller snapshot; no mid-round K/D resampling.
            let scale = self.composed.heads.get(&player.pawn_handle).copied().unwrap_or_else(|| {
                *self.composed.head_scales.entry(player.controller_handle).or_insert_with(|| {
                    funrounds_core::big_head_scale(
                        s2sdk::GetClientKills(slot).max(0) as u32,
                        s2sdk::GetClientDeaths(slot).max(0) as u32,
                        settings.min_scale,
                        settings.max_scale,
                    )
                })
            });
            self.set_big_head_target(player, scale, overlay_heads.is_some())?;
        }
        Ok(())
    }

    fn live_big_head_player(&self, slot: i32) -> Option<(LivePlayer, PlayerIdentity)> {
        let player = LivePlayer::resolve(slot)?;
        let task = self.combat_task(player)?;
        super::mutators::playing_pawn(player).then_some((player, task.player))
    }

    fn set_big_head_target(&mut self, player: LivePlayer, scale: f32, overlay: bool) -> Result<(), String> {
        let pawn = player.pawn_handle;
        if self.composed.heads.get(&pawn) == Some(&scale) || self.composed.rejected_heads.contains(&pawn) {
            return Ok(());
        }
        let Some(set) = (unsafe { crate::imomoe_native_base::__imomoe_native_base_SetBigHeadScaleTarget }) else {
            return Err("native Big Head registration unavailable".into());
        };
        // A rejected write can still own a native snapshot. Keep it until Clear confirms release.
        self.composed.heads.insert(pawn, scale);
        if unsafe { set(pawn, scale) } {
            return Ok(());
        }
        let reason = format!("Big Head target registration failed slot={} pawn={pawn}", player.slot);
        if overlay && big_head_supported() && self.clear_big_head_target(pawn) {
            self.composed.rejected_heads.insert(pawn);
            self.record_fault(
                Fault::operation_for_slot("big_head", player.slot, format!("Big Head target registration failed pawn={pawn}"))
                    .with_reason("target_registration_failed"),
            );
            Ok(())
        } else {
            Err(reason)
        }
    }

    fn big_head_fault(&mut self, reason: String) -> Option<Fault> {
        if self.mutators.as_ref().and_then(super::mutators::State::heads).is_some() && self.release_big_head_targets() {
            crate::logging::emit!(Error, "mutators", "big_head overlay disabled: {reason}");
            self.faults.exclude(Mechanism::BigHead, reason);
            self.publish_capabilities();
            return None;
        }
        Some(Fault::mechanism(Mechanism::BigHead, reason))
    }

    fn release_big_head_targets(&mut self) -> bool {
        let clear = unsafe { crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget };
        self.composed
            .heads
            .retain(|handle, _| !clear.is_some_and(|clear| unsafe { clear(*handle) }));
        self.composed.heads.is_empty()
    }

    fn clear_big_head_target(&mut self, pawn: i32) -> bool {
        if !self.composed.heads.contains_key(&pawn) {
            return true;
        }
        if !unsafe { crate::imomoe_native_base::__imomoe_native_base_ClearBigHeadScaleTarget }.is_some_and(|clear| unsafe { clear(pawn) }) {
            return false;
        }
        self.composed.heads.remove(&pawn);
        true
    }

    pub(super) fn clear_composed_life(&mut self, identity: PlayerIdentity) {
        if self.composed.lives.get(&identity.slot).is_some_and(|life| life.task.player == identity) {
            self.composed.lives.remove(&identity.slot);
        }
        self.composed.weapons.retain(|(_, action)| action.task().player != identity);
        let handle = identity.pawn_handle as i32;
        if let Some(flash) = self.composed.flashes.remove(&handle) {
            if flash.task.player == identity {
                restore_flash(&flash);
            } else {
                self.composed.flashes.insert(handle, flash);
            }
        }
        self.composed.rejected_heads.remove(&handle);
        if !self.clear_big_head_target(handle)
            && let Some(fault) = self.big_head_fault(format!("Big Head life restoration pending pawn={handle}"))
        {
            self.record_fault(fault);
        }
    }

    pub(super) fn takeover_composed(&mut self, task: PlayerTask, player: LivePlayer) {
        if let Some(slot) = self
            .composed
            .lives
            .iter()
            .find_map(|(slot, life)| (life.task.round == task.round && life.task.player.pawn_handle == task.player.pawn_handle).then_some(*slot))
            && let Some(mut life) = self.composed.lives.remove(&slot)
        {
            life.task = task;
            self.composed.lives.insert(player.slot, life);
        }
        if let Some(flash) = self
            .composed
            .flashes
            .get_mut(&player.pawn_handle)
            .filter(|flash| flash.task.round == task.round)
        {
            if flash.installed.is_some() {
                flash.task = task;
                flash.player = player;
                flash.pending_until = 0.0;
            } else {
                self.composed.flashes.remove(&player.pawn_handle);
            }
        }
    }

    pub(super) fn cleanup_composed(&mut self) {
        self.composed.lives.clear();
        self.composed.weapons.clear();
        for flash in std::mem::take(&mut self.composed.flashes).into_values() {
            restore_flash(&flash);
        }
        self.composed.rejected_heads.clear();
        if !self.release_big_head_targets() {
            self.record_fault(Fault::mechanism(Mechanism::BigHead, "Big Head restoration pending"));
        }
    }
}

fn roll_big_head(chance: f32) -> bool {
    // Leave the gameplay RNG stream (including future mode selection) untouched.
    match rand::rngs::SysRng.try_next_u32() {
        Ok(sample) => f64::from(sample) < f64::from(chance) * (f64::from(u32::MAX) + 1.0),
        Err(error) => {
            crate::logging::emit!(Warn, "mutators", "big_head: round draw failed: {error}");
            false
        }
    }
}

fn inventory_weapon(player: LivePlayer, handle: i32) -> bool {
    s2sdk::IsValidEntHandle(handle)
        && s2sdk::GetEntityOwner(handle) == player.pawn_handle
        && s2sdk::GetClientWeapons(player.slot).iter().any(|current| *current == handle)
        && {
            let class = s2sdk::GetEntityClassname(handle);
            class.as_str().starts_with("weapon_")
        }
}

pub(super) fn heal(player: LivePlayer, base: i32, amount: funrounds_core::HealingAmount, cap: f32) -> bool {
    let slot = player.slot;
    if let Some(amount) = amount.amount(base)
        && let Some(target) = funrounds_core::healing_target(base, s2sdk::GetClientHealth(slot), amount, cap)
    {
        s2sdk::SetClientHealth(slot, target);
        return true;
    }
    false
}

pub(crate) fn execute(action: Action) -> Result<(), Fault> {
    match action {
        Action::Weapon {
            player, fired, switch_to, ..
        } => {
            if let Some(target) = switch_to {
                // SelectWeapon holsters and deploys; SwitchWeapon only changes the active handle.
                s2sdk::SelectWeapon(player.slot, target);
            } else {
                let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
                s2sdk::DropWeapon(player.slot, fired.handle, &zero, &zero);
            }
        }
        Action::Penalty { player, amount, burn, .. } => {
            let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
            crate::damage::with_internal_damage_context(
                crate::damage::InternalDamageContext {
                    victim: player.pawn_handle,
                    attacker: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    weapon: -1,
                    victim_slot: player.slot,
                    attacker_slot: player.slot,
                    headshot: false,
                    check_protection: true,
                    suppress_lifesteal: true,
                    random_heal: None,
                    death_weapon: Some(if burn { "hot_floor" } else { "dont_stop" }.into()),
                },
                || {
                    crate::damage::apply_native_damage(
                        crate::damage::NativeDamageCall {
                            victim: player.pawn_handle,
                            attacker: player.pawn_handle,
                            inflictor: player.pawn_handle,
                            force: &zero,
                            position: &zero,
                            amount,
                            damage_type: if burn { crate::damage::DMG_BURN } else { 0 },
                            weapon: -1,
                            skip_plugin_rules: true,
                        },
                        if burn { Mechanism::HotFloor } else { Mechanism::DontStop },
                        "movement penalty native damage rejected",
                    )
                },
            )?;
        }
    }
    Ok(())
}
