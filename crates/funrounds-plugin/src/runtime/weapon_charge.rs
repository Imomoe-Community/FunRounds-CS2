// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EngineAction, Runtime,
    leases::{Lease, Resource},
};
use crate::{
    RUNTIME, callbacks_active,
    capability::{Probe, imports},
    contain_failure,
    effects::weapon_rules::{AttackDeadline, PRIMARY, SECONDARY},
    fault::{Fault, Mechanism},
    game::{LivePlayer, live_entity_pointer},
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::v2::{Config, OptionalOverride, PoolEntry};
use funrounds_core::{ChargeGate, Phase, PlayerIdentity, WeaponCharge, WeaponChargeSettings, chargeable_firearm, item_id};
use plugify::{Str, Vec3};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, atomic::Ordering},
};

const IN_ATTACK: u64 = 1;
const IN_RELOAD: u64 = 1 << 13;
const WEAPON: &str = "CBasePlayerWeapon";
const CLIP: &str = "m_iClip1";
const CS_WEAPON: &str = "CCSWeaponBase";
const RELOAD: &str = "m_bInReload";
const BURST_MODE: &str = "m_bBurstMode";
const GUN: &str = "CCSWeaponBaseGun";
const BURST_REMAINING: &str = "m_iBurstShotsRemaining";
pub(crate) const CHARGE_PARTICLE: &str = funrounds_core::DEFAULT_CHARGE_PARTICLE;
pub(crate) const FIRE_PARTICLE: &str = funrounds_core::DEFAULT_FIRE_PARTICLE;
const MUZZLE_ATTACHMENTS: [&str; 2] = ["muzzle_flash", "muzzle"];
const ARC_LIFETIME: f32 = 0.35;

#[derive(Default)]
struct ParticleManifest {
    pending: Vec<String>,
    active: Vec<String>,
}

static PARTICLE_MANIFEST: Mutex<ParticleManifest> = Mutex::new(ParticleManifest {
    pending: Vec::new(),
    active: Vec::new(),
});

pub(crate) fn set_pending_particles(config: Option<&Config>, reload: bool) {
    let mut pending = Vec::new();
    if let Some(config) = config {
        for mode in config.active_modes() {
            let inline = mode
                .grants
                .iter()
                .flat_map(|channel| channel.payload.self_pool.iter().chain(&channel.payload.team_aura_pool))
                .chain(mode.world.boss_battle.iter().flat_map(|boss| &boss.boss_pool))
                .chain(mode.world.boss_evolution.iter().flat_map(|boss| &boss.boss_pool))
                .filter_map(|entry| match entry {
                    PoolEntry::Inline { pack, .. } => Some(pack.as_ref()),
                    _ => None,
                });
            for pack in [&mode.defaults_base, &mode.base]
                .into_iter()
                .chain(mode.teams.t.iter())
                .chain(mode.teams.ct.iter())
                .chain(inline)
                .chain(config.presets.values().map(|preset| &preset.pack))
            {
                if let OptionalOverride::Value(settings) = &pack.mechanisms.weapon_charge {
                    for particle in [&settings.charge_particle, &settings.fire_particle].into_iter().flatten() {
                        if !matches!(particle.as_str(), CHARGE_PARTICLE | FIRE_PARTICLE) && !pending.contains(particle) {
                            pending.push(particle.clone())
                        }
                    }
                }
            }
        }
    }
    let deferred = {
        let mut manifest = PARTICLE_MANIFEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let deferred = if reload {
            pending.iter().filter(|path| !manifest.active.contains(path)).cloned().collect()
        } else {
            Vec::new()
        };
        manifest.pending = pending;
        deferred
    };
    for path in deferred {
        crate::logging::emit!(
            Warn,
            "combat",
            "fr_reload weapon_charge particle {path} is not registered for this map; skipping it until the next map manifest"
        );
    }
}

pub(crate) fn clear_particle_manifest() {
    *PARTICLE_MANIFEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = ParticleManifest::default();
}

pub(crate) fn precache_stock() {
    for particle in [CHARGE_PARTICLE, FIRE_PARTICLE] {
        s2sdk::Precache(&Str::from_str(particle));
    }
}

pub(crate) fn precache_manifest() {
    precache_stock();
    let custom = PARTICLE_MANIFEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pending.clone();
    for particle in &custom {
        s2sdk::Precache(&Str::from_str(particle));
    }
    // S2SDK adds the queued resources to the map manifest after its listeners return.
    PARTICLE_MANIFEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).active = custom;
}

fn particle_available(resource: &str) -> bool {
    matches!(resource, CHARGE_PARTICLE | FIRE_PARTICLE)
        || PARTICLE_MANIFEST
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active
            .iter()
            .any(|path| path == resource)
}

fn feedback_available() -> bool {
    crate::RESOURCE_MANIFEST_CALLBACK_REGISTERED.load(Ordering::Acquire)
        && unsafe { s2sdk::__s2sdk_CreateEntityByName }.is_some()
        && unsafe { s2sdk::__s2sdk_DispatchSpawn2 }.is_some()
        && unsafe { s2sdk::__s2sdk_ScriptLookupAttachment }.is_some()
        && unsafe { s2sdk::__s2sdk_GetEntityAttachmentOrigin }.is_some()
        && unsafe { s2sdk::__s2sdk_GetEntityAttachmentAngles }.is_some()
        && unsafe { s2sdk::__s2sdk_TeleportEntity }.is_some()
        && unsafe { s2sdk::__s2sdk_GetEventFloat }.is_some()
        && unsafe { s2sdk::__s2sdk_SetEntityParentAttachment }.is_some()
        && unsafe { s2sdk::__s2sdk_SetEntityLocalOrigin }.is_some()
        && unsafe { s2sdk::__s2sdk_GetEntityParent }.is_some()
        && unsafe { s2sdk::__s2sdk_AcceptEntityInput }.is_some()
        && unsafe { s2sdk::__s2sdk_RemoveEntity }.is_some()
}

#[derive(Clone, Debug, PartialEq)]
enum Effect {
    Charge { resource: String, refresh: Option<f32> },
    Fire { resource: String, expires: f32, impact: Vec3 },
}

struct Feedback {
    effect: Effect,
    handle: Option<i32>,
}

impl Feedback {
    fn pending(&self, effect: &Effect) -> bool {
        self.handle.is_none() && self.effect == *effect
    }
}

#[derive(Clone)]
pub enum Action {
    Spawn(SpawnFeedback),
    Remove(i32),
}

#[derive(Clone)]
pub struct SpawnFeedback {
    target: Target,
    effect: Effect,
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        matches!(self, Self::Spawn(action) if slots.contains(&action.target.player.slot))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    gate: Lease,
    player: LivePlayer,
    weapon: i32,
    item: &'static str,
    base_item: &'static str,
}

#[derive(Default)]
pub(super) struct State {
    events_ready: bool,
    hook: Hook,
    command_fault: Option<Fault>,
    players: HashMap<i32, Session>,
    retire_feedback: Vec<i32>,
}

struct Session {
    target: Target,
    clock: WeaponCharge,
    raw_buttons: Option<u64>,
    primary: AttackDeadline,
    secondary: AttackDeadline,
    original_burst_mode: Option<i64>,
    open_clip: Option<i64>,
    fired: Option<Shot>,
    glow: Option<Feedback>,
    trailing_glow: Option<i32>,
    arcs: Vec<Feedback>,
    active_charge_sound: Option<(i32, String)>,
}

#[derive(Clone, Copy)]
struct Shot {
    tick: i32,
    impact: Option<Vec3>,
}

impl Shot {
    fn record_impact(&mut self, tick: i32, position: impl FnOnce() -> Option<Vec3>) {
        // The first same-tick impact sets the arc end; penetration and shotgun pellets
        // must not spawn additional arcs for the same weapon_fire.
        if self.tick == tick && self.impact.is_none() {
            self.impact = position();
        }
    }
}

fn read(ptr: usize, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(ptr, &Str::from_str(class), &Str::from_str(field), 0)
}

fn write(ptr: usize, class: &str, field: &str, value: i64) -> Result<(), String> {
    s2sdk::SetEntSchema2(ptr, &Str::from_str(class), &Str::from_str(field), value, true, 0);
    if read(ptr, class, field) == value {
        Ok(())
    } else {
        Err(format!("{class}.{field} write failed"))
    }
}

fn charge_item(classname: &str, definition: u16) -> Option<&'static str> {
    // Some firearms share an entity classname (including Deagle and R8).
    let name = crate::effects::equipment::give_name_for_original(classname, definition)?;
    item_id(&name).filter(|item| chargeable_firearm(item))
}

fn repeats_while_held(item: &str) -> bool {
    // The native primary gate checks IsInFullAutoMode once the pawn has fired.
    // These stock firearms have m_bIsFullAuto=false. FAMAS repeats with burst
    // disabled; Glock does not. The R8 is native full-auto for this gate.
    !matches!(
        item,
        "glock" | "hkp2000" | "usp_silencer" | "p250" | "fiveseven" | "tec9" | "deagle" | "elite" | "awp" | "ssg08" | "nova" | "mag7" | "sawedoff"
    )
}

impl Session {
    fn new(target: Target) -> Self {
        Self {
            target,
            clock: WeaponCharge::new(repeats_while_held(target.item)),
            raw_buttons: None,
            primary: AttackDeadline::default(),
            secondary: AttackDeadline::default(),
            original_burst_mode: None,
            open_clip: None,
            fired: None,
            glow: None,
            trailing_glow: None,
            arcs: Vec::new(),
            active_charge_sound: None,
        }
    }

    fn stop_charge_sound(&mut self) {
        if let Some((pawn, cue)) = self.active_charge_sound.take() {
            crate::sounds::stop(&cue, pawn);
        }
    }

    fn clear_glow(&mut self, removals: &mut Vec<i32>) {
        removals.extend(self.trailing_glow.take());
        removals.extend(self.glow.take().and_then(|feedback| feedback.handle));
    }

    fn clear_feedback(&mut self, removals: &mut Vec<i32>) {
        self.clear_glow(removals);
        removals.extend(self.arcs.drain(..).filter_map(|arc| arc.handle));
    }

    fn feedback(&self) -> impl Iterator<Item = &Feedback> {
        self.glow.iter().chain(&self.arcs)
    }

    fn finish_feedback(&mut self, effect: &Effect, handle: Option<i32>, removals: &mut Vec<i32>) {
        if matches!(effect, Effect::Charge { .. }) {
            if let Some(handle) = handle {
                self.glow.as_mut().expect("current charge glow").handle = Some(handle);
            } else {
                self.clear_glow(removals);
            }
        } else if let Some(index) = self.arcs.iter().position(|arc| arc.pending(effect)) {
            if let Some(handle) = handle {
                self.arcs[index].handle = Some(handle);
            } else {
                self.arcs.remove(index);
            }
        }
    }

    fn observe_command(&mut self, raw_buttons: u64, combat: bool, clip: i64, reloading: bool) -> u64 {
        self.raw_buttons = Some(raw_buttons);
        self.observe_clip(clip);
        let held = raw_buttons & IN_ATTACK != 0;
        let usable = combat && clip > 0 && !reloading && raw_buttons & IN_RELOAD == 0;
        // Observe every command edge, even when release and re-press both land
        // before PostSimulate. A sanitized engine button is never a release.
        self.clock.observe_trigger(held, usable);
        if !held || !usable {
            self.open_clip = None;
        }
        if self.open_clip.is_some() && self.fired.is_none() {
            0
        } else {
            IN_ATTACK
        }
    }

    fn observe_clip(&mut self, clip: i64) -> bool {
        let Some(open) = self.open_clip else { return false };
        if clip == open {
            return false;
        }
        self.open_clip = None;
        if clip < open {
            self.clock.observe_shot();
            return true;
        }
        // Ammo increased since admission: no charge survives a refill.
        self.clock.observe_trigger(true, false);
        false
    }

    fn record_fire(&mut self, tick: i32) {
        self.open_clip = None;
        self.clock.observe_shot();
        self.fired = Some(Shot { tick, impact: None });
    }

    fn update(&mut self, ptr: usize, now: f32, tick: i32, phase: Phase, settings: &WeaponChargeSettings) -> Result<Option<Effect>, String> {
        self.maintain_secondary(ptr, tick)?;
        let deadline = read(ptr, WEAPON, PRIMARY);
        // No command yet for this life/weapon: block client prediction without synthesizing a release.
        let Some(buttons) = self.raw_buttons else {
            self.apply_primary(ptr, tick, deadline, ChargeGate::Block);
            return Ok(None);
        };
        let clip = read(ptr, WEAPON, CLIP);
        let usable = super::active_combat_phase(phase) && clip > 0 && read(ptr, CS_WEAPON, RELOAD) == 0 && buttons & IN_RELOAD == 0;
        let ready = self.primary.native(deadline) <= i64::from(tick);
        let (gate, feedback) = self.advance(now, buttons & IN_ATTACK != 0, usable, ready, clip, settings);
        self.apply_primary(ptr, tick, deadline, gate);
        Ok(feedback)
    }

    fn advance(
        &mut self,
        now: f32,
        held: bool,
        usable: bool,
        ready: bool,
        clip: i64,
        settings: &WeaponChargeSettings,
    ) -> (ChargeGate, Option<Effect>) {
        let confirmed_fire = std::mem::take(&mut self.fired);
        // A clip decrement can also close the gate; only the event confirms
        // a shot for presentation.
        let clip_fired = self.observe_clip(clip);
        let was_charging = self.clock.is_charging();
        // Once admitted, let the engine finish the attack (including the R8
        // hammer) even if it moves its own deadline before consuming a round.
        let ready = ready || self.open_clip.is_some();
        let gate = if confirmed_fire.is_some() || clip_fired {
            self.clock.observe_trigger(held, usable);
            ChargeGate::Block
        } else {
            self.clock.update(f64::from(now), held, usable, ready, false, settings)
        };
        self.open_clip = (gate == ChargeGate::Open).then_some(clip);
        let feedback = if let Some(shot) = confirmed_fire {
            self.stop_charge_sound();
            if let Some(cue) = settings.fire_sound_cue.as_deref() {
                crate::sounds::spatial(cue, self.target.player.pawn_handle, 0.0);
            }
            shot.impact.and_then(|impact| {
                settings.fire_particle.as_ref().map(|resource| Effect::Fire {
                    resource: resource.clone(),
                    expires: now + ARC_LIFETIME,
                    impact,
                })
            })
        } else if !was_charging && self.clock.is_charging() {
            if let Some(cue) = settings.charge_sound_cue.as_deref() {
                self.stop_charge_sound();
                if crate::sounds::spatial(cue, self.target.player.pawn_handle, 0.0) {
                    self.active_charge_sound = Some((self.target.player.pawn_handle, cue.to_owned()));
                }
            }
            settings.charge_particle.as_ref().map(|resource| Effect::Charge {
                resource: resource.clone(),
                refresh: (settings.charge_particle_interval > 0.0).then_some(now + settings.charge_particle_interval),
            })
        } else {
            if !self.clock.is_charging() {
                self.stop_charge_sound();
            }
            None
        };
        (gate, feedback)
    }

    fn update_feedback(&mut self, enabled: bool, now: f32, next: Option<Effect>, interval: f32, removals: &mut Vec<i32>) {
        if !enabled || !now.is_finite() {
            self.clear_feedback(removals);
            return;
        }
        self.arcs.retain(|arc| {
            if matches!(arc.effect, Effect::Fire { expires, .. } if now >= expires) {
                removals.extend(arc.handle);
                false
            } else {
                true
            }
        });
        if !self.clock.is_charging() || matches!(next, Some(Effect::Charge { .. })) {
            self.clear_glow(removals);
        } else if let Some(Feedback {
            effect: Effect::Charge { refresh: Some(refresh), .. },
            handle,
        }) = &mut self.glow
            && now >= *refresh
        {
            removals.extend(self.trailing_glow.take());
            self.trailing_glow = handle.take();
            *refresh = now + interval;
        }
        match next {
            Some(effect @ Effect::Charge { .. }) => self.glow = Some(Feedback { effect, handle: None }),
            Some(effect @ Effect::Fire { .. }) => self.arcs.push(Feedback { effect, handle: None }),
            None => {}
        }
    }

    fn fault(&self, error: String) -> Fault {
        Fault::operation_for_slot(
            "weapon_charge.burst",
            self.target.player.slot,
            format!("weapon={}: {error}", self.target.weapon),
        )
    }

    fn maintain_secondary(&mut self, ptr: usize, tick: i32) -> Result<(), String> {
        match self.target.item {
            "famas" | "glock" => {
                self.secondary.block_rolling(ptr, SECONDARY, read(ptr, WEAPON, SECONDARY), tick);
                let mode = read(ptr, CS_WEAPON, BURST_MODE);
                if mode != 0 {
                    write(ptr, CS_WEAPON, BURST_MODE, 0)?;
                }
                self.original_burst_mode.get_or_insert(mode);
                // A queued native burst can fire without primary input.
                if read(ptr, GUN, BURST_REMAINING) != 0 {
                    write(ptr, GUN, BURST_REMAINING, 0)?;
                }
                Ok(())
            }
            "revolver" => {
                self.secondary.block_rolling(ptr, SECONDARY, read(ptr, WEAPON, SECONDARY), tick);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn release_burst_secondary_for_shot(&mut self, ptr: usize) {
        // The primary shot adds its cycle to the secondary deadline
        // after weapon_fire. Give it the native value, not our gate.
        self.secondary.restore(Some(ptr), SECONDARY);
    }

    fn block_primary(&mut self, ptr: usize, current: i64, tick: i32) {
        if self.target.item == "revolver" {
            // R8 attack timing does arithmetic on the existing deadline.
            self.primary.block_rolling(ptr, PRIMARY, current, tick)
        } else {
            self.primary.block(ptr, PRIMARY, current)
        }
    }

    fn apply_primary(&mut self, ptr: usize, tick: i32, deadline: i64, gate: ChargeGate) {
        match gate {
            ChargeGate::Block => self.block_primary(ptr, deadline, tick),
            ChargeGate::Open => self.primary.restore(Some(ptr), PRIMARY),
        }
    }

    fn restore(&mut self, ptr: Option<usize>) -> Result<(), String> {
        self.primary.restore(ptr, PRIMARY);
        self.secondary.restore(ptr, SECONDARY);
        if let (Some(original), Some(ptr)) = (self.original_burst_mode, ptr)
            && original != 0
            && read(ptr, CS_WEAPON, BURST_MODE) == 0
        {
            write(ptr, CS_WEAPON, BURST_MODE, original)?;
        }
        self.original_burst_mode = None;
        Ok(())
    }
}

impl State {
    pub(super) fn new(events_ready: bool) -> Self {
        Self {
            events_ready,
            ..Self::default()
        }
    }

    pub(super) fn raw_attack(&self, player: LivePlayer, task: funrounds_core::PlayerTask, weapon: i32) -> Option<bool> {
        let session = self.players.get(&player.slot)?;
        let target = session.target;
        if target.player != player || target.gate.task != task || target.weapon != weapon {
            return None;
        }
        Some(session.raw_buttons? & IN_ATTACK != 0)
    }

    pub(super) fn deadlines(&mut self, slot: i32, weapon: i32) -> [Option<&mut AttackDeadline>; 2] {
        match self.players.get_mut(&slot).filter(|session| session.target.weapon == weapon) {
            Some(session) => [Some(&mut session.primary), Some(&mut session.secondary)],
            None => [None, None],
        }
    }

    pub(super) fn owns_weapon(&self, weapon: i32) -> bool {
        self.players.values().any(|session| session.target.weapon == weapon)
    }

    fn release_matching(&mut self, mut matches: impl FnMut(&Session) -> bool) -> Result<(), Fault> {
        let mut failed = None;
        let removals = &mut self.retire_feedback;
        self.players.retain(|_, session| {
            if !matches(session) {
                return true;
            }
            session.stop_charge_sound();
            session.clear_feedback(removals);
            // The lease belongs to the complete weapon handle and its written
            // value; dropping the weapon must not carry the sentinel to its new owner.
            if let Err(error) = session.restore(live_entity_pointer(session.target.weapon)) {
                failed = Some(session.fault(error));
                return true;
            }
            false
        });
        failed.map_or(Ok(()), Err)
    }

    pub(super) fn cleanup(&mut self) -> Result<(), Fault> {
        self.command_fault = None;
        let detach = self.hook.apply(false);
        let release = self.release_matching(|_| true);
        detach.and(release)
    }

    pub(super) fn release_life(&mut self, identity: PlayerIdentity) -> Result<(), Fault> {
        self.release_matching(|session| session.target.gate.task.player == identity)
    }

    pub(super) fn release_slot(&mut self, slot: i32) -> Result<(), Fault> {
        self.release_matching(|session| session.target.player.slot == slot)
    }

    pub(super) fn yield_fire_gate(&mut self, slot: i32, weapon: i32) -> Result<(), Fault> {
        // A dropped gun may still carry the previous player's charge lease this tick.
        self.release_matching(|session| session.target.player.slot == slot || session.target.weapon == weapon)
    }

    pub(super) fn release_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        self.release_matching(|session| session.target.player.pawn_handle == pawn)
    }

    pub(super) fn is_clean(&self) -> bool {
        self.hook == Hook::Off && self.players.is_empty()
    }

    pub(super) fn discard_map(&mut self) {
        self.command_fault = None;
        self.players.clear();
        self.retire_feedback.clear();
    }

    pub(super) fn take_feedback_cleanup(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.retire_feedback)
    }

    pub(super) fn collect_feedback_actions(&mut self, actions: &mut Vec<EngineAction>) {
        actions.extend(
            self.take_feedback_cleanup()
                .into_iter()
                .map(|handle| EngineAction::WeaponChargeFeedback(Action::Remove(handle))),
        );
        actions.extend(self.players.values().flat_map(|session| {
            session.feedback().filter(|feedback| feedback.handle.is_none()).map(|feedback| {
                EngineAction::WeaponChargeFeedback(Action::Spawn(SpawnFeedback {
                    target: session.target,
                    effect: feedback.effect.clone(),
                }))
            })
        }));
    }
}

#[derive(Default, PartialEq, Eq)]
enum Hook {
    #[default]
    Off,
    Active,
    Cleanup,
}

impl Hook {
    fn apply(&mut self, enabled: bool) -> Result<(), Fault> {
        self.apply_with(enabled, |enabled| {
            unsafe { native::__imomoe_native_base_SetAttackInputFilterCallback }.is_some_and(|set| unsafe { set(enabled, filter_attack) })
        })
    }

    fn apply_with(&mut self, enabled: bool, mut set: impl FnMut(bool) -> bool) -> Result<(), Fault> {
        let unconfirmed = || Fault::global("native weapon_charge attack input filter cleanup is unconfirmed");
        if *self == Self::Cleanup {
            if !set(false) {
                return Err(unconfirmed());
            }
            *self = Self::Off;
        }
        if enabled == (*self == Self::Active) {
            return Ok(());
        }
        *self = Self::Cleanup;
        if set(enabled) {
            *self = if enabled { Self::Active } else { Self::Off };
            return Ok(());
        }
        if enabled && set(false) {
            *self = Self::Off;
            return Err(Fault::mechanism(
                Mechanism::WeaponCharge,
                "could not activate the native attack input filter",
            ));
        }
        Err(unconfirmed())
    }
}

unsafe extern "C" fn filter_attack(pawn: i32, raw_buttons: u64) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return None;
        }
        let mut guard = RUNTIME.try_lock().ok()?;
        let runtime = guard.as_mut()?;
        runtime.on_game_thread().then(|| runtime.filter_charge_command(pawn, raw_buttons))
    }))
    .unwrap_or_else(|_| {
        contain_failure("weapon_charge attack input callback panic contained");
        None
    })
    .unwrap_or(0)
}

pub(super) fn capability(events_ready: bool, reasons: &mut Vec<String>) -> bool {
    let mut probe = Probe::default();
    probe.require(events_ready, "events:weapon_fire/player_spawn/player_death");
    let (query, set) = unsafe {
        (
            native::__imomoe_native_base_HasAttackInputFilterSupport,
            native::__imomoe_native_base_SetAttackInputFilterCallback,
        )
    };
    probe.require(query.is_some(), "import:HasAttackInputFilterSupport");
    probe.require(set.is_some(), "import:SetAttackInputFilterCallback");
    if let (Some(query), Some(_)) = (query, set) {
        probe.require(unsafe { query() }, "native:RunPlayerCommand selective attack input");
    }
    imports!(probe; __s2sdk_GetClientActiveWeapon, __s2sdk_GetGameTime, __s2sdk_GetGameTickCount,
        __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_EntPointerToEntHandle, __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2, __s2sdk_SetEntSchema2);
    probe.schema("CBasePlayerPawn", "m_hController");
    probe.schema(WEAPON, PRIMARY);
    probe.schema(WEAPON, SECONDARY);
    probe.schema(WEAPON, CLIP);
    probe.schema(CS_WEAPON, RELOAD);
    probe.schema(CS_WEAPON, BURST_MODE);
    probe.schema(GUN, BURST_REMAINING);
    probe.require(
        unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.is_some(),
        "import:GetWeaponItemDefinition",
    );
    probe.record("weapon_charge", reasons)
}

impl Runtime {
    pub(super) fn refresh_weapon_charge_capability(&mut self) {
        // The provider needs the server schema to be ready, including when it
        // is first queried before the map initializes.
        if self.weapon_charge.events_ready && self.faults.awaiting_weapon_charge_support() && capability(true, &mut Vec::new()) {
            self.faults.enable_weapon_charge();
            self.capability_reasons.retain(|reason| !reason.starts_with("weapon_charge:"));
            self.publish_capabilities();
        }
    }

    fn charge_enabled(&self) -> bool {
        self.classic_enabled()
            && self.faults.capabilities().weapon_charge
            && self.demands("weapon_charge")
            && (self.controller.phase() == Phase::Preparing || super::active_combat_phase(self.controller.phase()))
    }

    fn charge_settings(&self, player: LivePlayer) -> Option<&WeaponChargeSettings> {
        self.player_state(player)?.mechanisms.weapon_charge.as_ref()
    }

    pub(super) fn sync_weapon_charge_hook(&mut self) -> Result<(), Fault> {
        self.weapon_charge.hook.apply(self.charge_enabled())
    }

    pub(super) fn filter_charge_command(&mut self, pawn: i32, raw_buttons: u64) -> u64 {
        if self.weapon_charge.hook != Hook::Active || !self.charge_enabled() || self.weapon_charge.command_fault.is_some() {
            return 0;
        }
        match self.charge_command(pawn, raw_buttons) {
            Ok(mask) => mask,
            Err(fault) if matches!(fault.scope, crate::fault::Scope::Operation(_)) => {
                self.record_fault(fault);
                0
            }
            Err(fault) => {
                // Recover after RunCommand, outside the provider's detour stack.
                self.weapon_charge.command_fault = Some(fault);
                0
            }
        }
    }

    fn charge_command(&mut self, pawn: i32, raw_buttons: u64) -> Result<u64, Fault> {
        // NativeBase supplies the live full pawn handle. The reverse controller
        // link chooses the slot even during a BOT takeover.
        let controller = charge_controller(s2sdk::EntHandleToEntPointer(pawn));
        let Some(&slot) = self.controllers.iter().find_map(|(slot, handle)| (*handle == controller).then_some(slot)) else {
            return Ok(0);
        };
        let Some(player) = LivePlayer::resolve(slot).filter(|player| (player.pawn_handle, player.controller_handle) == (pawn, controller)) else {
            return Ok(0);
        };
        let now = s2sdk::GetGameTime();
        let Some((target, ptr)) = self.player_charge_target(player).filter(|(target, _)| !self.charge_yields(*target, now)) else {
            self.weapon_charge.release_slot(slot)?;
            return Ok(0);
        };
        if self.weapon_charge.players.get(&slot).is_none_or(|session| session.target != target) {
            self.yield_fire_rate_weapon(target.weapon);
            if let Err(fault) = self.weapon_charge.yield_fire_gate(slot, target.weapon) {
                if matches!(fault.scope, crate::fault::Scope::Operation(_)) {
                    self.record_fault(fault);
                    return Ok(IN_ATTACK);
                }
                return Err(fault);
            }
        }
        let session = self.weapon_charge.players.entry(slot).or_insert_with(|| Session::new(target));
        let tick = s2sdk::GetGameTickCount();
        // Clear queued burst fire and secure the secondary deadline before even
        // the first command on a firearm.
        if let Err(error) = session.maintain_secondary(ptr, tick) {
            let fault = session.fault(error);
            self.record_fault(fault);
            return Ok(IN_ATTACK);
        }
        let clip = read(ptr, WEAPON, CLIP);
        let reloading = read(ptr, CS_WEAPON, RELOAD) != 0;
        let mask = session.observe_command(raw_buttons, super::active_combat_phase(self.controller.phase()), clip, reloading);
        if mask != 0 {
            let start_reload = !reloading && (clip == 0 || (raw_buttons & IN_RELOAD != 0));
            if start_reload {
                session.primary.restore(Some(ptr), PRIMARY)
            } else {
                session.block_primary(ptr, read(ptr, WEAPON, PRIMARY), tick)
            }
        }
        Ok(mask)
    }

    fn charge_yields(&self, target: Target, now: f32) -> bool {
        let task = target.gate.task;
        self.mine_rooted(task)
            || self.effects.get(&target.player.slot).is_some_and(|effect| {
                effect.identity == task.player && effect.round == task.round && (effect.attack_hold(now) || effect.launcher.is_armed())
            })
    }

    pub(super) fn hud_charge(&self, player: LivePlayer, task: funrounds_core::PlayerTask, now: f32) -> Option<f64> {
        let settings = self.charge_settings(player)?;
        let charge = self.weapon_charge.players.get(&player.slot)?;
        if charge.target.gate.task != task || charge.target.weapon != s2sdk::GetClientActiveWeapon(player.slot) {
            return None;
        }
        charge.clock.remaining(f64::from(now), settings)
    }

    fn charge_target(&self, slot: i32) -> Option<(Target, usize)> {
        let player = LivePlayer::resolve(slot)?;
        if charge_controller(s2sdk::EntHandleToEntPointer(player.pawn_handle)) != player.controller_handle {
            return None;
        }
        self.player_charge_target(player)
    }

    fn player_charge_target(&self, player: LivePlayer) -> Option<(Target, usize)> {
        self.charge_settings(player)?;
        let slot = player.slot;
        let task = self.combat_task(player)?;
        let weapon = s2sdk::GetClientActiveWeapon(slot);
        let ptr = live_entity_pointer(weapon)?;
        if s2sdk::GetEntityOwner(weapon) != player.pawn_handle {
            return None;
        }
        if let Some(session) = self.weapon_charge.players.get(&slot)
            && session.target.player == player
            && session.target.weapon == weapon
            && session.target.gate.task == task
        {
            return Some((session.target, ptr));
        }
        let name = s2sdk::GetEntityClassname(weapon);
        let definition = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }?;
        let item = charge_item(name.as_str(), unsafe { definition(weapon) })?;
        let base_item = item_id(name.as_str())?;
        // Legacy FireGate seam: chargeable firearms and Chrono's Zeus have disjoint admissions.
        Some((
            Target {
                gate: Lease {
                    task,
                    resource: Resource::FireGate,
                    owner: Mechanism::WeaponCharge,
                },
                player,
                weapon,
                item,
                base_item,
            },
            ptr,
        ))
    }

    pub(super) fn observe_charged_fire(&mut self, slot: i32, weapon: &str) {
        if !self.weapon_charge.players.contains_key(&slot) {
            return;
        }
        let target = self.charge_target(slot);
        if let Some(session) = self.weapon_charge.players.get_mut(&slot)
            && let Some((target, ptr)) = target
            && session.target == target
            && session.open_clip.is_some()
            && item_id(weapon).is_some_and(|item| item == session.target.item || item == session.target.base_item)
        {
            // Close immediately; another RunCommand may precede PostSimulate.
            session.record_fire(s2sdk::GetGameTickCount());
            if matches!(session.target.item, "famas" | "glock") {
                session.release_burst_secondary_for_shot(ptr);
            }
        }
    }

    pub(super) fn observe_charged_impact(&mut self, slot: i32, event: usize) {
        if !LivePlayer::resolve(slot)
            .and_then(|player| self.charge_settings(player))
            .is_some_and(|settings| settings.particle_feedback && settings.fire_particle.is_some())
            || unsafe { s2sdk::__s2sdk_GetEventFloat }.is_none()
        {
            return;
        }
        if let Some(session) = self.weapon_charge.players.get_mut(&slot)
            && let Some(shot) = session.fired.as_mut()
        {
            shot.record_impact(s2sdk::GetGameTickCount(), || {
                if s2sdk::GetClientActiveWeapon(slot) != session.target.weapon {
                    return None;
                }
                super::shooting::impact_position(event)
            });
        }
    }

    pub(super) fn charge_feedback_current(&self, action: &Action) -> bool {
        let Action::Spawn(action) = action else { return true };
        self.classic_enabled()
            && super::active_combat_phase(self.controller.phase())
            && self.faults.capabilities().weapon_charge
            && self
                .weapon_charge
                .players
                .get(&action.target.player.slot)
                .is_some_and(|session| session.target == action.target && session.feedback().any(|feedback| feedback.pending(&action.effect)))
            && self
                .charge_target(action.target.player.slot)
                .is_some_and(|(target, _)| target == action.target)
    }

    fn finish_charge_feedback(&mut self, action: &SpawnFeedback, handle: Option<i32>) -> bool {
        if !self.charge_feedback_current(&Action::Spawn(action.clone())) {
            return false;
        }
        let session = self.weapon_charge.players.get_mut(&action.target.player.slot).expect("current session");
        session.finish_feedback(&action.effect, handle, &mut self.weapon_charge.retire_feedback);
        true
    }

    pub(super) fn update_weapon_charge(&mut self, now: f32, tick: i32) -> Result<(), Fault> {
        if let Some(fault) = self.weapon_charge.command_fault.take() {
            return Err(fault);
        }
        let phase = self.controller.phase();
        if !self.charge_enabled() || tick < 0 {
            return self.weapon_charge.cleanup();
        }
        self.sync_weapon_charge_hook()?;
        let targets: HashMap<_, _> = self
            .controllers
            .keys()
            .copied()
            .filter_map(|slot| self.charge_target(slot).map(|target| (slot, target)))
            .filter(|(_, (target, _))| !self.charge_yields(*target, now))
            .collect();
        let release = self.weapon_charge.release_matching(|session| {
            targets
                .get(&session.target.player.slot)
                .is_none_or(|(target, _)| *target != session.target)
        });
        let release_failed = release.is_err();
        if let Err(fault) = release {
            self.record_fault(fault);
        }
        for (slot, (target, ptr)) in targets {
            // A failed restore retains the old session. Neither its slot nor its
            // full weapon handle can be given to a different session yet.
            if release_failed
                && self
                    .weapon_charge
                    .players
                    .values()
                    .any(|session| session.target != target && (session.target.player.slot == slot || session.target.weapon == target.weapon))
            {
                continue;
            }
            let Some(settings) = self.charge_settings(target.player).cloned() else {
                continue;
            };
            let feedback_enabled = settings.particle_feedback && feedback_available();
            if !self.weapon_charge.players.contains_key(&slot) {
                self.yield_fire_rate_weapon(target.weapon);
            }
            let session = self.weapon_charge.players.entry(slot).or_insert_with(|| Session::new(target));
            let feedback = match session.update(ptr, now, tick, phase, &settings) {
                Ok(feedback) => feedback,
                Err(error) => {
                    let fault = session.fault(error);
                    self.record_fault(fault);
                    continue;
                }
            };
            session.update_feedback(
                feedback_enabled,
                now,
                feedback,
                settings.charge_particle_interval,
                &mut self.weapon_charge.retire_feedback,
            );
        }
        Ok(())
    }
}

fn charge_controller(pawn: usize) -> i32 {
    s2sdk::GetEntSchemaEnt2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_hController"), 0)
}

pub(crate) fn execute(action: Action) {
    let spawn = match action {
        Action::Spawn(spawn) => spawn,
        Action::Remove(handle) => return crate::suicide::remove_feedback(handle),
    };
    if !crate::engine_action_current(&EngineAction::WeaponChargeFeedback(Action::Spawn(spawn.clone()))) {
        return;
    }
    let player = spawn.target.player;
    let weapon = spawn.target.weapon;
    let (resource, endpoint) = match &spawn.effect {
        Effect::Charge { resource, .. } => (resource.as_str(), None),
        Effect::Fire { resource, impact, .. } => (resource.as_str(), Some(*impact)),
    };
    let handle = if !particle_available(resource) {
        None
    } else if let Some((attachment, index)) = MUZZLE_ATTACHMENTS.into_iter().map(Str::from_str).find_map(|name| {
        let index = s2sdk::ScriptLookupAttachment(weapon, &name);
        (index > 0).then_some((name, index))
    }) {
        match crate::suicide::spawn_feedback(player.pawn_handle, resource, endpoint, |effect| {
            if s2sdk::GetEntityOwner(weapon) != player.pawn_handle || s2sdk::GetClientActiveWeapon(player.slot) != weapon {
                return false;
            }
            if endpoint.is_some() {
                // Freeze the shot's muzzle position: moving the rifle after firing must not drag the arc.
                let origin = s2sdk::GetEntityAttachmentOrigin(weapon, index);
                let angles = s2sdk::GetEntityAttachmentAngles(weapon, index);
                s2sdk::TeleportEntity(effect, &origin, &angles, &Vec3::default());
                s2sdk::IsValidEntHandle(effect)
            } else {
                s2sdk::SetEntityParentAttachment(effect, weapon, &attachment);
                s2sdk::SetEntityLocalOrigin(effect, &Vec3::default());
                s2sdk::IsValidEntHandle(effect) && s2sdk::GetEntityParent(effect) == weapon
            }
        }) {
            Ok(handle) => Some(handle),
            Err(error) => {
                crate::logging::emit!(Warn, "combat", "weapon_charge particle {resource}: {error}");
                None
            }
        }
    } else {
        crate::logging::emit!(Warn, "combat", "weapon_charge particle: {} has no muzzle attachment", spawn.target.item);
        None
    };
    let tracked = crate::RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| crate::callbacks_active() && runtime.finish_charge_feedback(&spawn, handle));
    if !tracked && let Some(handle) = handle {
        crate::suicide::remove_feedback(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::PlayerTracker;
    use funrounds_core::v2::RoundController;
    use rand::{SeedableRng, rngs::StdRng};
    static FIELDS: Mutex<[i64; 4]> = Mutex::new([0; 4]);
    static AMMO: Mutex<(i64, bool)> = Mutex::new((0, false));

    #[test]
    fn input_hook_registers_once_and_detaches_once_per_activation() {
        let mut hook = Hook::default();
        let mut calls = Vec::new();
        for enabled in [false, true, true, false, false, true, false] {
            hook.apply_with(enabled, |value| {
                calls.push(value);
                true
            })
            .unwrap();
        }
        assert_eq!(calls, [true, false, true, false]);
        assert!(hook == Hook::Off);
    }

    #[test]
    fn input_hook_rolls_back_attach_and_retains_failed_detach_for_cleanup() {
        use crate::fault::Scope;

        let mut hook = Hook::default();
        let mut calls = Vec::new();
        let error = hook
            .apply_with(true, |value| {
                calls.push(value);
                !value
            })
            .unwrap_err();
        assert_eq!(calls, [true, false]);
        assert_eq!(error.scope, Scope::Mechanism(Mechanism::WeaponCharge));
        assert!(hook == Hook::Off);

        hook.apply_with(true, |value| value).unwrap();
        assert_eq!(hook.apply_with(false, |_| false).unwrap_err().scope, Scope::Global);
        assert!(hook == Hook::Cleanup);
        hook.apply_with(false, |value| !value).unwrap();
        assert!(hook == Hook::Off);
    }

    #[test]
    fn weapon_definition_distinguishes_chargeable_firearms_from_aliases() {
        assert_eq!(charge_item("weapon_deagle", 1), Some("deagle"));
        assert_eq!(charge_item("weapon_deagle", 64), Some("revolver"));
        assert_eq!(charge_item("weapon_famas", 10), Some("famas"));
        assert_eq!(charge_item("weapon_glock", 4), Some("glock"));
        assert_eq!(charge_item("weapon_m4a1", 60), Some("m4a1_silencer"));
    }

    #[test]
    fn stock_non_automatic_firearms_require_release() {
        for item in [
            "glock",
            "hkp2000",
            "usp_silencer",
            "p250",
            "fiveseven",
            "tec9",
            "deagle",
            "elite",
            "awp",
            "ssg08",
            "nova",
            "mag7",
            "sawedoff",
        ] {
            assert!(!repeats_while_held(item), "{item}");
        }
        for item in ["famas", "ak47", "m4a1", "cz75a", "revolver", "xm1014", "mp9", "negev", "scar20", "g3sg1"] {
            assert!(repeats_while_held(item), "{item}");
        }
    }

    fn field_index(class: &Str, field: &Str) -> Option<usize> {
        match (class.as_str(), field.as_str()) {
            (WEAPON, PRIMARY) => Some(0),
            (WEAPON, SECONDARY) => Some(1),
            (CS_WEAPON, BURST_MODE) => Some(2),
            (GUN, BURST_REMAINING) => Some(3),
            _ => None,
        }
    }

    unsafe extern "C" fn get(_: usize, class: &Str, field: &Str, _: i32) -> i64 {
        match (class.as_str(), field.as_str()) {
            (WEAPON, CLIP) => AMMO.lock().unwrap().0,
            (CS_WEAPON, RELOAD) => i64::from(AMMO.lock().unwrap().1),
            _ => field_index(class, field).map_or(-1, |i| FIELDS.lock().unwrap()[i]),
        }
    }

    unsafe extern "C" fn set(_: usize, class: &Str, field: &Str, value: i64, _: bool, _: i32) {
        if let Some(i) = field_index(class, field) {
            FIELDS.lock().unwrap()[i] = value;
        }
    }

    struct Imports(Option<s2sdk::_GetEntSchema2>, Option<s2sdk::_SetEntSchema2>);

    fn schema_imports() -> Imports {
        crate::test_support::init_plugify_strings();
        unsafe {
            let restore = Imports(s2sdk::__s2sdk_GetEntSchema2, s2sdk::__s2sdk_SetEntSchema2);
            s2sdk::__s2sdk_GetEntSchema2 = Some(get);
            s2sdk::__s2sdk_SetEntSchema2 = Some(set);
            restore
        }
    }

    impl Drop for Imports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetEntSchema2 = self.0;
                s2sdk::__s2sdk_SetEntSchema2 = self.1;
            }
        }
    }

    fn target() -> Target {
        let mut players = PlayerTracker::default();
        players.connect(0);
        Target {
            gate: Lease {
                task: funrounds_core::PlayerTask {
                    player: players.spawn(0, 1, 5).unwrap(),
                    round: RoundController::new(None, Default::default()).unwrap().generation(),
                },
                resource: Resource::FireGate,
                owner: Mechanism::WeaponCharge,
            },
            player: LivePlayer {
                slot: 0,
                pawn_handle: 5,
                controller_handle: 7,
            },
            weapon: 12,
            item: "ak47",
            base_item: "ak47",
        }
    }

    fn tick_with(
        session: &mut Session,
        now: f32,
        held: bool,
        clip: i64,
        available: bool,
        settings: &WeaponChargeSettings,
        removals: &mut Vec<i32>,
    ) -> ChargeGate {
        let (gate, next) = session.advance(now, held, clip > 0, true, clip, settings);
        session.update_feedback(available, now, next, settings.charge_particle_interval, removals);
        gate
    }

    fn tick(session: &mut Session, now: f32, held: bool, clip: i64, available: bool, removals: &mut Vec<i32>) -> ChargeGate {
        let settings = WeaponChargeSettings {
            charge_sound_cue: None,
            fire_sound_cue: None,
            ..WeaponChargeSettings::default()
        };
        tick_with(session, now, held, clip, available, &settings, removals)
    }

    #[test]
    fn charge_glow_refreshes_and_cancel_retires_both_pulses() {
        let mut session = Session::new(target());
        let mut removals = Vec::new();

        assert_eq!(tick(&mut session, 0.0, false, 30, true, &mut removals), ChargeGate::Block);
        assert!(session.glow.is_none());
        assert_eq!(tick(&mut session, 1.0, true, 30, true, &mut removals), ChargeGate::Block);
        let charge = session.glow.as_mut().unwrap();
        assert!(matches!(charge.effect, Effect::Charge { .. }));
        charge.handle = Some(110);
        assert_eq!(tick(&mut session, 1.05, true, 30, true, &mut removals), ChargeGate::Block);
        assert_eq!(session.glow.as_ref().unwrap().handle, Some(110));
        tick(&mut session, 1.15, true, 30, true, &mut removals);
        assert!(session.glow.as_ref().unwrap().handle.is_none());
        assert!(removals.is_empty());
        session.glow.as_mut().unwrap().handle = Some(111);
        tick(&mut session, 1.3, true, 30, true, &mut removals);
        assert_eq!(removals, [110]);
        session.glow.as_mut().unwrap().handle = Some(112);
        assert_eq!(tick(&mut session, 1.4, false, 30, true, &mut removals), ChargeGate::Block);
        assert!(session.glow.is_none());
        assert_eq!(removals, [110, 111, 112]);

        tick(&mut session, 1.5, true, 30, true, &mut removals);
        session.glow.as_mut().unwrap().handle = Some(113);
        session.trailing_glow = Some(114);
        session.observe_command(0, true, 30, false);
        session.observe_command(IN_ATTACK, true, 30, false);
        tick(&mut session, 1.55, true, 30, true, &mut removals);
        assert_eq!(
            removals,
            [110, 111, 112, 114, 113],
            "same-frame release and re-press retires both old pulses"
        );
        assert!(session.glow.as_ref().is_some_and(|glow| glow.handle.is_none()));
    }

    #[test]
    fn confirmed_fire_arc_outlives_the_start_of_the_next_charge() {
        let mut session = Session::new(target());
        let mut removals = Vec::new();
        tick(&mut session, 1.9, false, 30, true, &mut removals);
        tick(&mut session, 2.0, true, 30, true, &mut removals);
        assert_eq!(tick(&mut session, 2.5, true, 30, true, &mut removals), ChargeGate::Open);
        // Clip fallback closes the gate without inventing a shot effect.
        assert_eq!(tick(&mut session, 2.6, true, 29, true, &mut removals), ChargeGate::Block);
        assert!(session.feedback().next().is_none());

        tick(&mut session, 3.0, false, 29, true, &mut removals);
        tick(&mut session, 4.0, true, 29, true, &mut removals);
        assert_eq!(tick(&mut session, 4.5, true, 29, true, &mut removals), ChargeGate::Open);
        let mut shot = Shot { tick: 290, impact: None };
        let impact = Vec3::new(150.0, 10.0, 40.0);
        shot.record_impact(291, || panic!("stale impact was sampled"));
        shot.record_impact(290, || Some(impact));
        shot.record_impact(290, || panic!("second impact was sampled"));
        session.record_fire(shot.tick);
        session.fired = Some(shot);
        assert_eq!(tick(&mut session, 4.6, true, 28, true, &mut removals), ChargeGate::Block);
        let fire = &session.arcs[0];
        assert!(matches!(fire.effect, Effect::Fire { impact: end, .. } if end == impact));
        let arc = fire.effect.clone();
        assert_eq!(tick(&mut session, 4.9, true, 28, true, &mut removals), ChargeGate::Block);
        let glow = session.glow.as_ref().unwrap().effect.clone();
        assert!(matches!(glow, Effect::Charge { .. }));
        session.finish_feedback(&arc, Some(111), &mut removals);
        session.finish_feedback(&glow, Some(112), &mut removals);
        assert_eq!(session.arcs[0].handle, Some(111));
        assert!(removals.is_empty());
        assert_eq!(tick(&mut session, 4.96, true, 28, true, &mut removals), ChargeGate::Block);
        assert!(session.arcs.is_empty());
        assert_eq!(session.glow.as_ref().unwrap().handle, Some(112));
        assert_eq!(removals, [111]);
        assert_eq!(tick(&mut session, 5.45, true, 28, true, &mut removals), ChargeGate::Open);
        session.record_fire(430);
        assert_eq!(tick(&mut session, 5.5, true, 27, true, &mut removals), ChargeGate::Block);
        assert!(session.feedback().next().is_none());
        assert_eq!(removals, [111, 112]);
    }

    #[test]
    fn raw_attack_stays_blocked_through_empty_clip_reload_and_refill() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        let _sounds = sound_imports();
        let settings = WeaponChargeSettings {
            particle_feedback: true,
            ..WeaponChargeSettings::default()
        };
        for item in ["ak47", "revolver", "famas", "glock", "nova", "xm1014", "mag7", "sawedoff"] {
            let mut session = Session::new(Target { item, ..target() });
            *FIELDS.lock().unwrap() = [90, 92, 1, 2];
            SOUND_EVENTS.lock().unwrap().clear();
            let mut removals = Vec::new();
            let blocked_for = |native: i64| {
                let primary = read(1, WEAPON, PRIMARY);
                if item == "revolver" {
                    assert!(primary > native && primary < i64::from(i32::MAX), "{item}: {primary} vs {native}");
                } else {
                    assert_eq!(primary, i64::from(i32::MAX), "{item}");
                }
            };
            let mut frame = |session: &mut Session, tick, buttons, clip, reloading| {
                charge_frame(session, tick, buttons, clip, reloading, &settings, &mut removals)
            };
            frame(&mut session, 100, 0, 1, false);
            blocked_for(90);
            assert_eq!(frame(&mut session, 101, IN_ATTACK, 1, false), IN_ATTACK, "{item}: charging");
            blocked_for(90);
            assert_eq!(frame(&mut session, 133, IN_ATTACK, 1, false), IN_ATTACK, "{item}: opens after command");
            assert_eq!(read(1, WEAPON, PRIMARY), 90, "{item}: native primary on open");
            assert_eq!(session.open_clip, Some(1), "{item}");
            session.glow.as_mut().unwrap().handle = Some(111);
            assert_eq!(session.observe_command(IN_ATTACK, true, 1, false), 0, "{item}: admitted");
            session.record_fire(134);
            session.fired.as_mut().unwrap().impact = Some(Vec3::new(1.0, 2.0, 3.0));
            assert_eq!(
                session.observe_command(IN_ATTACK, true, 1, false),
                IN_ATTACK,
                "{item}: next command before post-sim"
            );
            FIELDS.lock().unwrap()[0] = 145; // Native shot cooldown.
            assert_eq!(frame(&mut session, 134, IN_ATTACK, 0, false), IN_ATTACK);
            blocked_for(145);
            assert_eq!(session.primary.native(read(1, WEAPON, PRIMARY)), 145, "{item}: saves native cooldown");
            assert!(session.open_clip.is_none() && session.glow.is_none() && session.active_charge_sound.is_none());
            assert!(matches!(session.arcs[0].effect, Effect::Fire { .. }));
            assert_eq!(
                SOUND_EVENTS.lock().unwrap().iter().map(|event| event.0).collect::<Vec<_>>(),
                ["play", "stop", "play"]
            );
            // Simulate CS2 starting reload on RunCommand and writing reload's primary deadline.
            session.primary.restore(Some(1), PRIMARY);
            assert_eq!(read(1, WEAPON, PRIMARY), 145, "{item}: transient yield for reload start");
            FIELDS.lock().unwrap()[0] = 199;
            assert_eq!(frame(&mut session, 150, IN_ATTACK, 0, true), IN_ATTACK);
            blocked_for(199);
            assert_eq!(
                session.primary.native(read(1, WEAPON, PRIMARY)),
                199,
                "{item}: reloading preserves native"
            );
            // Shell-by-shell clip increment during reload still keeps PRIMARY blocked in client snapshot.
            assert_eq!(frame(&mut session, 190, IN_ATTACK, 1, true), IN_ATTACK);
            blocked_for(199);
            FIELDS.lock().unwrap()[0] = 200; // FinishReload overwrites native primary deadline.
            assert_eq!(frame(&mut session, 200, IN_ATTACK, 1, false), IN_ATTACK);
            blocked_for(200);
            assert_eq!(session.primary.native(read(1, WEAPON, PRIMARY)), 200, "{item}: captures FinishReload");
            if matches!(item, "revolver" | "famas" | "glock") {
                assert!(read(1, WEAPON, SECONDARY) > 200);
            }
            if matches!(item, "famas" | "glock") {
                assert_eq!(read(1, CS_WEAPON, BURST_MODE), 0);
                assert_eq!(read(1, GUN, BURST_REMAINING), 0);
            }
            assert!(session.glow.is_none(), "{item}: completed with attack held");
            assert_eq!(frame(&mut session, 240, IN_ATTACK, 1, false), IN_ATTACK);
            blocked_for(200);
            assert!(session.glow.is_none(), "{item}: still held");
            assert_eq!(session.observe_command(0, true, 1, false), IN_ATTACK); // Real release; no intervening post-sim.
            assert_eq!(frame(&mut session, 242, IN_ATTACK, 1, false), IN_ATTACK);
            blocked_for(200);
            assert!(session.glow.is_some(), "{item}: fresh press");
            frame(&mut session, 274, IN_ATTACK, 1, false);
            assert_eq!(read(1, WEAPON, PRIMARY), 200, "{item}: native primary on fresh open");
            assert_eq!(session.observe_command(IN_ATTACK, true, 1, false), 0, "{item}: fresh charge completed");
            session.restore(Some(1)).unwrap();
            assert_eq!(read(1, WEAPON, PRIMARY), 200);
            assert_eq!(removals, [111]);
        }
    }

    fn charge_frame(
        session: &mut Session,
        tick: i32,
        buttons: u64,
        clip: i64,
        reloading: bool,
        settings: &WeaponChargeSettings,
        removals: &mut Vec<i32>,
    ) -> u64 {
        *AMMO.lock().unwrap() = (clip, reloading);
        let now = tick as f32 / 64.0;
        session.maintain_secondary(1, tick).unwrap();
        let mask = session.observe_command(buttons, true, clip, reloading);
        let effect = session.update(1, now, tick, Phase::Running, settings).unwrap();
        session.update_feedback(true, now, effect, settings.charge_particle_interval, removals);
        mask
    }

    #[test]
    fn warmup_charges_but_formal_freeze_time_only_holds_the_gate() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        *AMMO.lock().unwrap() = (30, false);
        let settings = WeaponChargeSettings {
            charge_sound_cue: None,
            ..Default::default()
        };
        for (phase, expected, expected_primary) in [(Phase::Warmup, 0, 90), (Phase::Preparing, IN_ATTACK, i64::from(i32::MAX))] {
            *FIELDS.lock().unwrap() = [90, 92, 0, 0];
            let mut session = Session::new(target());
            for (tick, time, buttons) in [(100, 1.0, 0), (101, 1.125, IN_ATTACK), (141, 1.75, IN_ATTACK)] {
                session.observe_command(buttons, super::super::active_combat_phase(phase), 30, false);
                session.update(1, time, tick, phase, &settings).unwrap();
            }
            assert_eq!(
                session.observe_command(IN_ATTACK, super::super::active_combat_phase(phase), 30, false),
                expected
            );
            assert_eq!(read(1, WEAPON, PRIMARY), expected_primary);
            session.restore(Some(1)).unwrap();
            assert_eq!(read(1, WEAPON, PRIMARY), 90);
        }
    }

    #[test]
    fn single_shot_manual_reload_cancels_pending_charge_or_admitted_shot_without_fire_feedback() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        let _sounds = sound_imports();
        let settings = WeaponChargeSettings::default();
        for reload_tick in [102, 134] {
            *FIELDS.lock().unwrap() = [90, 92, 0, 0];
            SOUND_EVENTS.lock().unwrap().clear();
            let mut session = Session::new(target());
            let mut removals = Vec::new();
            let mut frame = |session: &mut Session, tick, buttons, clip, reloading| {
                charge_frame(session, tick, buttons, clip, reloading, &settings, &mut removals)
            };
            frame(&mut session, 100, 0, 1, false);
            frame(&mut session, 101, IN_ATTACK, 1, false);
            if reload_tick == 134 {
                frame(&mut session, 133, IN_ATTACK, 1, false);
            }
            assert_eq!(session.open_clip.is_some(), reload_tick == 134);
            session.glow.as_mut().unwrap().handle = Some(111);
            // R cancels even an admitted shot before ItemPostFrame can see LMB, and post-sim keeps PRIMARY blocked.
            assert_eq!(frame(&mut session, reload_tick, IN_ATTACK | IN_RELOAD, 1, false), IN_ATTACK);
            assert_eq!(read(1, WEAPON, PRIMARY), i64::from(i32::MAX));
            assert!(session.open_clip.is_none() && session.feedback().next().is_none() && session.active_charge_sound.is_none());
            assert_eq!(
                SOUND_EVENTS.lock().unwrap().iter().map(|event| event.0).collect::<Vec<_>>(),
                ["play", "stop"]
            );
            assert_eq!(frame(&mut session, 200, IN_ATTACK, 1, false), IN_ATTACK);
            assert_eq!(read(1, WEAPON, PRIMARY), i64::from(i32::MAX));
            assert!(session.glow.is_none());
            session.restore(Some(1)).unwrap();
            assert_eq!(read(1, WEAPON, PRIMARY), 90);
            assert_eq!(removals, [111]);
        }
    }

    #[test]
    fn uncommanded_update_blocks_primary_prediction_without_synthesizing_release() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        *AMMO.lock().unwrap() = (1, false);
        *FIELDS.lock().unwrap() = [90, 92, 0, 0];
        let settings = WeaponChargeSettings {
            charge_sound_cue: None,
            ..Default::default()
        };
        let mut session = Session::new(Target {
            item: "awp",
            base_item: "awp",
            ..target()
        });
        assert!(session.update(1, 1.0, 100, Phase::Running, &settings).unwrap().is_none());
        assert_eq!(read(1, WEAPON, PRIMARY), i64::from(i32::MAX));
        // Repeated short taps before full charge always keep PRIMARY blocked.
        for (tick, buttons) in [(101, IN_ATTACK), (110, 0), (112, IN_ATTACK), (120, 0), (122, IN_ATTACK), (130, 0)] {
            assert_eq!(session.observe_command(buttons, true, 1, false), IN_ATTACK);
            session.update(1, tick as f32 / 64.0, tick, Phase::Running, &settings).unwrap();
            assert_eq!(read(1, WEAPON, PRIMARY), i64::from(i32::MAX));
        }
        session.restore(Some(1)).unwrap();
        assert_eq!(*FIELDS.lock().unwrap(), [90, 92, 0, 0]);
    }

    #[test]
    fn unavailable_feedback_does_not_change_the_native_charge_gate() {
        let mut session = Session::new(target());
        let mut removals = Vec::new();
        tick(&mut session, 0.0, false, 30, false, &mut removals);
        assert_eq!(tick(&mut session, 1.0, true, 30, false, &mut removals), ChargeGate::Block);
        assert_eq!(tick(&mut session, 1.5, true, 30, false, &mut removals), ChargeGate::Open);
        session.record_fire(103);
        session.fired.as_mut().unwrap().impact = Some(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(tick(&mut session, 1.6, true, 29, false, &mut removals), ChargeGate::Block);
        assert!(session.feedback().next().is_none());
        assert!(removals.is_empty());
    }

    #[test]
    fn releasing_a_weapon_lease_retires_glow_and_arcs_and_cancels_pending_feedback() {
        unsafe extern "C" fn missing(_: i32) -> bool {
            false
        }
        struct Restore(Option<s2sdk::_IsValidEntHandle>);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe { s2sdk::__s2sdk_IsValidEntHandle = self.0 };
            }
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _import = unsafe {
            let restore = Restore(s2sdk::__s2sdk_IsValidEntHandle);
            s2sdk::__s2sdk_IsValidEntHandle = Some(missing);
            restore
        };
        let mut state = State::default();
        let target = target();
        for handle in [None, Some(112)] {
            let mut session = Session::new(target);
            session.glow = Some(Feedback {
                effect: Effect::Charge {
                    resource: CHARGE_PARTICLE.to_owned(),
                    refresh: Some(1.1),
                },
                handle,
            });
            session.arcs.push(Feedback {
                effect: Effect::Fire {
                    resource: FIRE_PARTICLE.to_owned(),
                    expires: 1.35,
                    impact: Vec3::new(1.0, 2.0, 3.0),
                },
                handle: Some(113),
            });
            state.players.insert(target.player.slot, session);
            if handle.is_some() {
                state.yield_fire_gate(target.player.slot + 1, target.weapon).unwrap();
            } else {
                state.release_life(target.gate.task.player).unwrap();
            }

            let mut actions = Vec::new();
            state.collect_feedback_actions(&mut actions);
            let retired: Vec<_> = actions
                .iter()
                .map(|action| match action {
                    EngineAction::WeaponChargeFeedback(Action::Remove(handle)) => *handle,
                    _ => panic!("released lease still has pending actions"),
                })
                .collect();
            assert_eq!(retired, handle.into_iter().chain([113]).collect::<Vec<_>>());
            assert!(state.is_clean());
        }
    }

    #[test]
    fn a_new_weapon_does_not_treat_filtered_attack_as_a_release() {
        let mut session = Session::new(target());
        let mut removals = Vec::new();
        for now in [1.0, 2.0] {
            assert_eq!(session.observe_command(IN_ATTACK, true, 5, false), IN_ATTACK);
            assert_eq!(tick(&mut session, now, true, 5, true, &mut removals), ChargeGate::Block);
            assert!(!session.clock.is_charging());
        }
        session.observe_command(0, true, 5, false);
        session.observe_command(IN_ATTACK, true, 5, false);
        assert_eq!(tick(&mut session, 2.1, true, 5, true, &mut removals), ChargeGate::Block);
        assert!(session.clock.is_charging());
    }

    #[test]
    fn a_live_reload_revokes_an_admitted_shot_before_post_simulate() {
        let mut session = Session::new(Target { item: "xm1014", ..target() });
        let mut removals = Vec::new();
        tick(&mut session, 1.0, false, 2, false, &mut removals);
        tick(&mut session, 1.1, true, 2, false, &mut removals);
        assert_eq!(tick(&mut session, 1.65, true, 2, false, &mut removals), ChargeGate::Open);
        assert_eq!(session.observe_command(IN_ATTACK, true, 2, true), IN_ATTACK);
        assert_eq!(session.observe_command(IN_ATTACK, true, 2, false), IN_ATTACK);
        assert_eq!(tick(&mut session, 2.0, true, 2, false, &mut removals), ChargeGate::Block);
        assert!(!session.clock.is_charging());
    }

    #[test]
    fn burst_lease_cancels_pending_rounds_before_opening_and_only_restores_the_mode() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        for item in ["famas", "glock"] {
            let mut session = Session::new(Target { item, ..target() });
            for original_mode in [1, 0] {
                *FIELDS.lock().unwrap() = [100, 105, original_mode, original_mode * 2];
                session.maintain_secondary(1, 90).unwrap();
                let blocked = read(1, WEAPON, SECONDARY);
                assert!((110..i64::from(i32::MAX)).contains(&blocked));
                assert_eq!(*FIELDS.lock().unwrap(), [100, blocked, 0, 0]);
                session.maintain_secondary(1, 110).unwrap();
                assert_eq!(*FIELDS.lock().unwrap(), [100, blocked, 0, 0]);
                session.restore(Some(1)).unwrap();
                assert_eq!(*FIELDS.lock().unwrap(), [100, 105, original_mode, 0]);
            }
        }
    }

    #[test]
    fn burst_holster_after_shooting_keeps_the_native_cooldown_and_clears_the_lease() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        let settings = WeaponChargeSettings::default();
        for item in ["famas", "glock"] {
            let target = Target { item, ..target() };
            for newer_native in [None, Some(165)] {
                let mut session = Session::new(target);
                *FIELDS.lock().unwrap() = [100, 105, 1, 2];
                session.maintain_secondary(1, 90).unwrap();
                session.advance(1.0, false, true, true, 10, &settings);
                session.advance(2.0, true, true, true, 10, &settings);
                let (gate, _) = session.advance(2.5, true, true, true, 10, &settings);
                assert_eq!(gate, ChargeGate::Open);

                // In weapon_fire, return the unmodified clock before the engine adds
                // its cycle. The next frame will see the real post-shot deadlines.
                session.release_burst_secondary_for_shot(1);
                assert_eq!(read(1, WEAPON, SECONDARY), 105);
                let cycle = 7;
                let native_secondary = 105 + cycle;
                *FIELDS.lock().unwrap() = [110 + cycle, native_secondary, 0, 0];
                session.maintain_secondary(1, 111).unwrap();
                let (gate, _) = session.advance(2.6, true, true, false, 9, &settings);
                assert_eq!(gate, ChargeGate::Block);
                let (gate, _) = session.advance(3.0, true, true, true, 9, &settings);
                assert_eq!(gate, ChargeGate::Block);
                let (gate, _) = session.advance(3.5, true, true, true, 9, &settings);
                assert_eq!(gate, if item == "famas" { ChargeGate::Open } else { ChargeGate::Block });
                session.maintain_secondary(1, 140).unwrap();
                assert_eq!(read(1, CS_WEAPON, BURST_MODE), 0);
                assert_eq!(read(1, GUN, BURST_REMAINING), 0);
                if let Some(replacement) = newer_native {
                    FIELDS.lock().unwrap()[1] = replacement;
                }
                session.restore(Some(1)).unwrap();

                let expected = [110 + cycle, newer_native.unwrap_or(native_secondary), 1, 0];
                assert_eq!(*FIELDS.lock().unwrap(), expected);
                // A later lease of the same weapon must acquire clean, native timing.
                let mut next = Session::new(target);
                next.maintain_secondary(1, 140).unwrap();
                next.restore(Some(1)).unwrap();
                assert_eq!(*FIELDS.lock().unwrap(), expected);
            }
        }
    }

    #[test]
    fn revolver_keeps_primary_input_open_through_the_hammer_and_secondary_blocked() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = schema_imports();
        let mut session = Session::new(Target {
            item: "revolver",
            base_item: "deagle",
            ..target()
        });
        *FIELDS.lock().unwrap() = [90, 92, 0, 0];
        let frame = |session: &mut Session, tick: i32, held, clip| {
            let p = read(1, WEAPON, PRIMARY);
            let ready = session.primary.native(p) <= i64::from(tick);
            session.maintain_secondary(1, tick).unwrap();
            let (gate, _) = session.advance(tick as f32 / 64.0, held, true, ready, clip, &WeaponChargeSettings::default());
            session.apply_primary(1, tick, p, gate);
            gate
        };
        assert_eq!(frame(&mut session, 100, false, 8), ChargeGate::Block);
        let [p, s, _, _] = *FIELDS.lock().unwrap();
        assert!((100..i64::from(i32::MAX)).contains(&p) && (100..i64::from(i32::MAX)).contains(&s));
        assert_eq!(frame(&mut session, 101, true, 8), ChargeGate::Block);
        assert_eq!(frame(&mut session, 133, true, 8), ChargeGate::Open);
        assert_eq!(*FIELDS.lock().unwrap(), [90, s, 0, 0]);
        // Native hammer preparation (not a shot) can advance both clocks.
        *FIELDS.lock().unwrap() = [145, 150, 0, 0];
        assert_eq!(session.observe_command(IN_ATTACK, true, 8, false), 0);
        assert_eq!(frame(&mut session, 134, true, 8), ChargeGate::Open);
        assert_eq!(session.observe_command(IN_ATTACK, true, 8, false), 0);
        assert_eq!(read(1, WEAPON, PRIMARY), 145);
        assert!(read(1, WEAPON, SECONDARY) > 150);
        assert_eq!(frame(&mut session, 135, false, 8), ChargeGate::Block);
        assert!(read(1, WEAPON, PRIMARY) > 145);
        assert_eq!(frame(&mut session, 136, true, 8), ChargeGate::Block);
        assert_eq!(frame(&mut session, 168, true, 8), ChargeGate::Open);
        assert_eq!(read(1, WEAPON, PRIMARY), 145);
        // A shot consumes a cartridge, and both clocks now hold native cooldowns.
        *FIELDS.lock().unwrap() = [213, 224, 0, 0];
        assert_eq!(frame(&mut session, 181, true, 7), ChargeGate::Block);
        let [p, s, _, _] = *FIELDS.lock().unwrap();
        assert!(p > 213 && s > 224);
        assert_eq!(frame(&mut session, 182, true, 7), ChargeGate::Block);
        assert_eq!(frame(&mut session, 213, true, 7), ChargeGate::Block);
        assert_eq!(frame(&mut session, 214, true, 7), ChargeGate::Open);
        assert_eq!(read(1, WEAPON, PRIMARY), 213);
        assert_eq!(read(1, WEAPON, SECONDARY), s);
        *FIELDS.lock().unwrap() = [230, s, 0, 0];
        assert_eq!(frame(&mut session, 215, true, 7), ChargeGate::Open);
        *FIELDS.lock().unwrap() = [265, 270, 0, 0];
        assert_eq!(frame(&mut session, 231, true, 6), ChargeGate::Block);
        assert!(read(1, WEAPON, PRIMARY) > 265 && read(1, WEAPON, SECONDARY) > 270);
        session.restore(Some(1)).unwrap();
        assert_eq!(*FIELDS.lock().unwrap(), [265, 270, 0, 0]);
    }

    #[test]
    fn custom_particles_support_single_spawn_interval_zero_and_independent_disabling() {
        let mut session = Session::new(target());
        let mut removals = Vec::new();
        let settings = WeaponChargeSettings {
            hold_seconds: 0.5,
            particle_feedback: true,
            charge_particle: Some("particles/custom/tesla_charge.vpcf".to_owned()),
            fire_particle: None,
            charge_particle_interval: 0.0,
            charge_sound_cue: None,
            fire_sound_cue: None,
        };

        tick_with(&mut session, 0.0, false, 30, true, &settings, &mut removals);
        tick_with(&mut session, 1.0, true, 30, true, &settings, &mut removals);
        assert!(matches!(
            session.glow.as_ref().map(|f| &f.effect),
            Some(Effect::Charge { resource, refresh: None }) if resource == "particles/custom/tesla_charge.vpcf"
        ));
        session.glow.as_mut().unwrap().handle = Some(200);
        // Zero interval never re-emits the charge particle while holding.
        tick_with(&mut session, 1.4, true, 30, true, &settings, &mut removals);
        assert_eq!(session.glow.as_ref().unwrap().handle, Some(200));
        assert!(removals.is_empty());
        assert_eq!(tick_with(&mut session, 1.6, true, 30, true, &settings, &mut removals), ChargeGate::Open);
        session.record_fire(120);
        session.fired.as_mut().unwrap().impact = Some(Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(tick_with(&mut session, 1.65, true, 29, true, &settings, &mut removals), ChargeGate::Block);
        // Fire particle disabled while charge particle is cleanly retired.
        assert!(session.feedback().next().is_none());
        assert_eq!(removals, [200]);

        let fire_only = WeaponChargeSettings {
            charge_particle: None,
            fire_particle: Some("particles/custom/rail_fire.vpcf".to_owned()),
            ..settings
        };
        tick_with(&mut session, 2.0, false, 29, true, &fire_only, &mut removals);
        tick_with(&mut session, 2.1, true, 29, true, &fire_only, &mut removals);
        assert!(session.feedback().next().is_none());
        assert_eq!(tick_with(&mut session, 2.7, true, 29, true, &fire_only, &mut removals), ChargeGate::Open);
        session.record_fire(190);
        session.fired.as_mut().unwrap().impact = Some(Vec3::new(50.0, 60.0, 70.0));
        tick_with(&mut session, 2.75, true, 28, true, &fire_only, &mut removals);
        assert!(matches!(
            session.arcs.first().map(|f| &f.effect),
            Some(Effect::Fire { resource, .. }) if resource == "particles/custom/rail_fire.vpcf"
        ));
    }

    static SOUND_EVENTS: Mutex<Vec<(&'static str, String, i32, bool)>> = Mutex::new(Vec::new());

    fn sound_imports() -> impl Drop {
        unsafe extern "C" fn mock_spatial(cue: &Str, handle: i32, _cap: f32, tactical: bool) -> bool {
            SOUND_EVENTS.lock().unwrap().push(("play", cue.to_string(), handle, tactical));
            true
        }
        unsafe extern "C" fn mock_stop(cue: &Str, handle: i32) -> bool {
            SOUND_EVENTS.lock().unwrap().push(("stop", cue.to_string(), handle, false));
            true
        }
        unsafe extern "C" fn missing(_: i32) -> bool {
            false
        }
        struct Restore(
            Option<unsafe extern "C" fn(&Str, i32, f32, bool) -> bool>,
            Option<unsafe extern "C" fn(&Str, i32) -> bool>,
            Option<s2sdk::_IsValidEntHandle>,
        );
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    crate::sounds::__imomoe_sounds_PlaySpatialCue = self.0;
                    crate::sounds::__imomoe_sounds_StopCue = self.1;
                    s2sdk::__s2sdk_IsValidEntHandle = self.2;
                }
            }
        }

        crate::test_support::init_plugify_strings();
        unsafe {
            let saved = Restore(
                crate::sounds::__imomoe_sounds_PlaySpatialCue,
                crate::sounds::__imomoe_sounds_StopCue,
                s2sdk::__s2sdk_IsValidEntHandle,
            );
            crate::sounds::__imomoe_sounds_PlaySpatialCue = Some(mock_spatial);
            crate::sounds::__imomoe_sounds_StopCue = Some(mock_stop);
            s2sdk::__s2sdk_IsValidEntHandle = Some(missing);
            saved
        }
    }

    #[test]
    fn sound_cues_play_and_stop_for_cancel_release_and_fire_with_tactical_or_flavor_routing() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _sounds = sound_imports();
        SOUND_EVENTS.lock().unwrap().clear();
        let settings = WeaponChargeSettings {
            charge_sound_cue: Some("funrounds.tactical.tesla_charge".to_owned()),
            fire_sound_cue: Some("funrounds.flavor.tesla_fire".to_owned()),
            ..WeaponChargeSettings::default()
        };
        let mut removals = Vec::new();
        let mut session = Session::new(target());
        // 1. Charge then cancel early -> starts tactical cue, stops it on release, no fire cue.
        tick_with(&mut session, 0.0, false, 30, false, &settings, &mut removals);
        tick_with(&mut session, 1.0, true, 30, false, &settings, &mut removals);
        tick_with(&mut session, 1.2, false, 30, false, &settings, &mut removals);
        // 2. Full charge then confirmed fire -> stops charge cue, plays flavor fire cue.
        tick_with(&mut session, 2.0, true, 30, false, &settings, &mut removals);
        assert_eq!(tick_with(&mut session, 2.6, true, 30, false, &settings, &mut removals), ChargeGate::Open);
        session.record_fire(180);
        tick_with(&mut session, 2.65, true, 29, false, &settings, &mut removals);
        // 3. Still held after the shot -> plays a fresh charge cue until released.
        assert_eq!(tick_with(&mut session, 2.7, true, 29, false, &settings, &mut removals), ChargeGate::Block);
        tick_with(&mut session, 2.8, false, 29, false, &settings, &mut removals);
        // 4. Releasing lease mid-charge -> stops active charge cue.
        let mut state = State::default();
        let t = target();
        let mut leased = Session::new(t);
        tick_with(&mut leased, 3.0, false, 29, false, &settings, &mut removals);
        tick_with(&mut leased, 3.1, true, 29, false, &settings, &mut removals);
        state.players.insert(t.player.slot, leased);
        state.release_life(t.gate.task.player).unwrap();

        let recorded = SOUND_EVENTS.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                ("play", "funrounds.tactical.tesla_charge".to_owned(), 5, true),
                ("stop", "funrounds.tactical.tesla_charge".to_owned(), 5, false),
                ("play", "funrounds.tactical.tesla_charge".to_owned(), 5, true),
                ("stop", "funrounds.tactical.tesla_charge".to_owned(), 5, false),
                ("play", "funrounds.flavor.tesla_fire".to_owned(), 5, false),
                ("play", "funrounds.tactical.tesla_charge".to_owned(), 5, true),
                ("stop", "funrounds.tactical.tesla_charge".to_owned(), 5, false),
                ("play", "funrounds.tactical.tesla_charge".to_owned(), 5, true),
                ("stop", "funrounds.tactical.tesla_charge".to_owned(), 5, false),
            ]
        );
    }

    #[test]
    fn reloaded_particles_wait_for_the_next_manifest_without_delaying_round_settings() {
        static PRECACHED: Mutex<Vec<String>> = Mutex::new(Vec::new());
        unsafe extern "C" fn record_precache(resource: &Str) {
            PRECACHED.lock().unwrap().push(resource.to_string());
        }
        static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
        unsafe extern "C" fn record_warning(message: &Str) {
            WARNINGS.lock().unwrap().push(message.to_string());
        }
        struct Restore(Option<s2sdk::_Precache>, Option<s2sdk::_PrintToServer>);
        impl Drop for Restore {
            fn drop(&mut self) {
                clear_particle_manifest();
                unsafe {
                    s2sdk::__s2sdk_Precache = self.0;
                    s2sdk::__s2sdk_PrintToServer = self.1;
                }
            }
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        PRECACHED.lock().unwrap().clear();
        WARNINGS.lock().unwrap().clear();
        let _restore = unsafe {
            let saved = Restore(s2sdk::__s2sdk_Precache, s2sdk::__s2sdk_PrintToServer);
            s2sdk::__s2sdk_Precache = Some(record_precache);
            s2sdk::__s2sdk_PrintToServer = Some(record_warning);
            saved
        };
        let config = crate::runtime::parse_test_config(
            r#"{
                "modes": [
                    {
                        "id": "tesla",
                        "enabled": true,
                        "name": "Tesla",
                        "description": "Tesla",
                        "abilities": {
                            "weapon_charge": {
                                "particle_feedback": true,
                                "charge_particle": "particles/custom/tesla_charge.vpcf",
                                "fire_particle": "particles/custom/tesla_fire.vpcf"
                            }
                        }
                    },
                    {
                        "id": "tesla2",
                        "enabled": true,
                        "name": "Tesla2",
                        "description": "Tesla2",
                        "abilities": {
                            "weapon_charge": {
                                "charge_particle": "particles/custom/tesla_charge.vpcf"
                            }
                        }
                    }
                ]
            }"#,
        )
        .unwrap();
        let custom_charge = "particles/custom/tesla_charge.vpcf";
        let custom_fire = "particles/custom/tesla_fire.vpcf";
        let new_fire = "particles/custom/rail_fire.vpcf";
        set_pending_particles(Some(&config), false);
        precache_stock();
        assert!(!particle_available(custom_charge));
        PRECACHED.lock().unwrap().clear();
        precache_manifest();
        assert_eq!(
            PRECACHED.lock().unwrap().as_slice(),
            [CHARGE_PARTICLE, FIRE_PARTICLE, custom_charge, custom_fire,]
        );
        assert!(particle_available(custom_charge));
        assert!(particle_available(custom_fire));

        let mut candidate = config.clone();
        let funrounds_core::v2::OptionalOverride::Value(settings) = &mut candidate.modes[0].base.mechanisms.weapon_charge else {
            panic!("weapon charge fixture");
        };
        settings.hold_seconds = 1.25;
        settings.fire_particle = Some(new_fire.to_owned());
        let mut rounds = RoundController::new(
            Some(config),
            funrounds_core::Capabilities {
                health: true,
                armor: true,
                helmet: true,
                gravity: true,
                speed: true,
                bomb_tracking: true,
                weapon_charge: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut rng = StdRng::seed_from_u64(1);
        rounds.start_round(rounds.round_key(1), false, &mut rng);
        set_pending_particles(Some(&candidate), true);
        rounds.queue_config(candidate);
        rounds.force_next(funrounds_core::NextMode::Id("tesla".into())).unwrap();
        rounds.start_round(rounds.round_key(2), false, &mut rng);
        let funrounds_core::v2::OptionalOverride::Value(settings) = rounds.current_mode().unwrap().base.mechanisms.weapon_charge.as_ref() else {
            panic!("weapon charge fixture");
        };
        assert_eq!(settings.hold_seconds, 1.25);
        let configured_fire = settings.fire_particle.as_deref().unwrap();
        assert_eq!(configured_fire, new_fire);
        assert!(!particle_available(configured_fire));
        assert!(!PRECACHED.lock().unwrap().iter().any(|resource| resource == new_fire));
        assert!(particle_available(custom_charge));
        assert!(particle_available(custom_fire));
        crate::logging::poll();
        let warnings = WARNINGS.lock().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(new_fire));
        assert!(warnings[0].contains("next map manifest"));
        drop(warnings);

        PRECACHED.lock().unwrap().clear();
        precache_manifest();
        assert!(PRECACHED.lock().unwrap().iter().any(|resource| resource == new_fire));
        assert!(particle_available(configured_fire));
    }
}
