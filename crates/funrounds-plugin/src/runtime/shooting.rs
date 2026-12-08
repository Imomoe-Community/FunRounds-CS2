// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FireReceipt {
    pub actor: recipes::Participant,
    pub serial: u64,
    pub weapon: i32,
    pub item_definition: u16,
    pub origin: plugify::Vec3,
    pub eye: plugify::Vec3,
    pub impact: Option<plugify::Vec3>,
}

#[derive(Default)]
struct FireBucket {
    discharges: usize,
    fires: Vec<FireReceipt>,
    nearest_impact: Option<plugify::Vec3>,
    impacts: usize,
}

impl FireBucket {
    fn impact(&mut self, point: plugify::Vec3) {
        if self.discharges != 1 || self.fires.len() != 1 {
            return;
        }
        let from = self.fires[0].eye;
        let range = |p: plugify::Vec3| (p.x - from.x).hypot(p.y - from.y).hypot(p.z - from.z);
        // Penetration can report the far contact before the near surface.
        if self.nearest_impact.is_none_or(|old| range(point) < range(old)) {
            self.nearest_impact = Some(point);
        }
    }

    fn finish(self) -> impl Iterator<Item = FireReceipt> {
        let impact = (self.discharges == 1).then_some(self.nearest_impact).flatten();
        self.fires.into_iter().map(move |mut fire| {
            fire.impact = impact;
            fire
        })
    }
}

#[derive(Clone)]
pub(crate) struct Shot {
    task: PlayerTask,
    player: LivePlayer,
    weapon: FiredWeapon,
    weapon_name: String,
    tick: i32,
    serial: u64,
}

#[derive(Clone)]
pub(crate) enum Action {
    Blast {
        shot: Shot,
        origin: plugify::Vec3,
        config: funrounds_core::ChickenBlastConfig,
    },
    Heal {
        shot: Shot,
        target: PlayerTask,
        player: LivePlayer,
        amount: i32,
        base: i32,
    },
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        match self {
            Self::Blast { shot, .. } => slots.contains(&shot.player.slot),
            Self::Heal { shot, player, .. } => slots.contains(&shot.player.slot) || slots.contains(&player.slot),
        }
    }
}

struct Heal {
    shot: Shot,
    target: PlayerTask,
    player: LivePlayer,
    damage: f64,
    settings: funrounds_core::FriendlyFireHealSettings,
}

pub(super) fn impact_position(event: usize) -> Option<plugify::Vec3> {
    let point = plugify::Vec3 {
        x: s2sdk::GetEventFloat(event, &Str::from_str("x")),
        y: s2sdk::GetEventFloat(event, &Str::from_str("y")),
        z: s2sdk::GetEventFloat(event, &Str::from_str("z")),
    };
    [point.x, point.y, point.z].into_iter().all(f32::is_finite).then_some(point)
}

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    shots: HashMap<i32, Shot>,
    cooldowns: HashMap<i32, (PlayerTask, f64)>,
    heals: Vec<Heal>,
    fire_buckets: HashMap<(i32, i32), FireBucket>,
}

pub(super) fn fire_source_probe(events: &EventCapabilities) -> crate::capability::Probe {
    let mut source = crate::capability::Probe::default();
    source.require(events.weapon_fire && events.combat_events, "events:weapon_fire/lifecycle");
    crate::capability::imports!(source; __s2sdk_GetGameTickCount, __s2sdk_GetGameTime, __s2sdk_GetClientActiveWeapon,
        __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname, __s2sdk_IsValidEntHandle);
    source.require(
        unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.is_some(),
        "GetWeaponItemDefinition",
    );
    source
}

pub(super) fn probe(events: &EventCapabilities, caps: &mut funrounds_core::Capabilities, reasons: &mut Vec<String>) {
    let source = fire_source_probe(events);
    let mut heal = source.clone();
    heal.require(events.damage, "native:player_damage_pre");
    crate::capability::imports!(heal; __s2sdk_GetClientTeam, __s2sdk_FindConVar, __s2sdk_GetConVarValue,
        __s2sdk_GetClientHealth, __s2sdk_SetClientHealth);
    heal.require(teammates_are_friendly().is_ok(), "convar:mp_teammates_are_enemies (readable boolean)");
    caps.friendly_fire_heal = heal.record("friendly_fire_heal", reasons);
    let mut blast = source;
    blast.require(events.bullet_impact, "event:bullet_impact");
    blast.require(
        crate::KNIFE_DEATH_PRE_HOOKED.load(std::sync::atomic::Ordering::Acquire),
        "event:player_death_pre",
    );
    blast.require(events.damage && crate::damage::damage_frame_token_available(), "native:damage/frame");
    blast.require(crate::chicken_entities::available(), "env_explosion");
    crate::capability::imports!(blast; __s2sdk_GetEventFloat, __s2sdk_SetEventString, __s2sdk_AcceptEntityInput);
    caps.explosive_bullets = blast.record("explosive_bullets", reasons);
    caps.damage_multiplier = events.damage;
}

impl Runtime {
    pub(super) fn capture_fire_recipe(&mut self, slot: i32, event_weapon: &str) {
        if !crate::effects::firearm_event(event_weapon) || !(self.demands("recipe_on_fire") || self.demands("recipe_bullet_impact")) {
            return;
        }
        let tick = s2sdk::GetGameTickCount();
        self.shooting.fire_buckets.entry((slot, tick)).or_default().discharges += 1;
        let Some(actor) = recipes::Participant::resolve(self, slot) else {
            return;
        };
        let Some(weapon) = fired_weapon(actor.player, event_weapon) else {
            return;
        };
        let serial = if let Some(shot) = self
            .shooting
            .shots
            .get(&slot)
            .filter(|shot| shot.tick == tick && shot.weapon == weapon && shot.task == actor.task)
        {
            shot.serial
        } else {
            self.shooting.serial = self.shooting.serial.wrapping_add(1);
            self.shooting.serial
        };
        let origin = s2sdk::GetEntityAbsOrigin(actor.player.pawn_handle);
        let eye = s2sdk::GetClientEyePosition(slot);
        if ![origin.x, origin.y, origin.z, eye.x, eye.y, eye.z].into_iter().all(f32::is_finite) {
            return;
        }
        let fire = FireReceipt {
            actor,
            serial,
            weapon: weapon.handle,
            item_definition: weapon.item_definition,
            origin,
            eye,
            impact: None,
        };
        self.shooting
            .fire_buckets
            .get_mut(&(slot, tick))
            .expect("current firearm bucket")
            .fires
            .push(fire);
    }

    pub(super) fn take_fire_recipes(&mut self, tick: i32) -> Vec<FireReceipt> {
        let diagnostics = self.diagnostics();
        let mut fires = Vec::new();
        for ((slot, shot_tick), bucket) in self.shooting.fire_buckets.extract_if(|&(_, shot_tick), _| shot_tick < tick) {
            if diagnostics {
                crate::logging::emit!(
                    Debug,
                    "combat",
                    "recipe fire batch slot={slot} tick={} discharges={} verified={} impacts={} impact_eligible={}",
                    shot_tick,
                    bucket.discharges,
                    bucket.fires.len(),
                    bucket.impacts,
                    bucket.discharges == 1 && bucket.nearest_impact.is_some()
                );
            }
            fires.extend(bucket.finish());
        }
        fires.sort_by_key(|fire| fire.serial);
        fires
    }

    pub(super) fn revoke_explosive_bullets(&mut self, task: PlayerTask) {
        self.shooting.shots.remove(&task.player.slot);
        self.shooting.cooldowns.remove(&task.player.slot);
        self.engine_actions
            .retain(|action| !matches!(action, EngineAction::Shooting(Action::Blast { shot, .. }) if shot.task == task));
    }

    fn explosive_bullet_settings(&self, player: LivePlayer) -> Option<funrounds_core::ExplosiveBulletsSettings> {
        self.player_state(player)?.mechanisms.explosive_bullets
    }

    fn shooting_active(&self) -> bool {
        self.classic_enabled() && self.classic_round() && active_combat_phase(self.controller.phase())
    }

    fn shot_current(&self, shot: &Shot) -> bool {
        self.shooting_active() && self.owned_live_task_player(shot.task) == Some(shot.player)
    }

    pub(super) fn capture_shot(&mut self, slot: i32, event_weapon: &str) {
        self.shooting.shots.remove(&slot);
        let Some(player) = LivePlayer::resolve(slot) else { return };
        if !self.shooting_active()
            || (self.explosive_bullet_settings(player).is_none() && !self.demands("friendly_fire_heal") && !self.demands("recipe_on_hurt"))
        {
            return;
        }
        let Some(task) = self.combat_task(player) else { return };
        let Some(weapon) = fired_weapon(player, event_weapon) else { return };
        let weapon_name =
            crate::effects::equipment::give_name_for_original(&weapon.classname, weapon.item_definition).expect("verified firearm definition");
        self.shooting.serial = self.shooting.serial.wrapping_add(1);
        self.shooting.shots.insert(
            player.slot,
            Shot {
                task,
                player,
                weapon,
                weapon_name,
                tick: s2sdk::GetGameTickCount(),
                serial: self.shooting.serial,
            },
        );
    }

    pub(super) fn recipe_shot(&self, attacker: LivePlayer, weapon: i32) -> Option<u64> {
        let shot = self.shooting.shots.get(&attacker.slot)?;
        (shot.player == attacker && shot.weapon.handle == weapon && shot.tick == s2sdk::GetGameTickCount() && self.shot_current(shot))
            .then_some(shot.serial)
    }

    pub(super) fn bullet_impact(&mut self, event: usize) {
        let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
        if super::native_weapon_shot::take_impact(slot, event) {
            return;
        }
        if self.controller.capabilities().recipe_bullet_impact
            && let Some(bucket) = self.shooting.fire_buckets.get_mut(&(slot, s2sdk::GetGameTickCount()))
        {
            bucket.impacts += 1;
            if let Some(point) = impact_position(event) {
                bucket.impact(point);
            }
        }
        self.observe_charged_impact(slot, event);
        let Some(shot) = self.shooting.shots.get(&slot).cloned() else { return };
        // Impacts are synchronous with the matching weapon_fire batch. Never
        // carry a recent shot into a later tick or resolve a replacement weapon.
        if shot.tick != s2sdk::GetGameTickCount() || !self.shot_current(&shot) {
            return;
        }
        let Some(settings) = self.explosive_bullet_settings(shot.player) else {
            return;
        };
        let now = f64::from(s2sdk::GetGameTime());
        if self
            .shooting
            .cooldowns
            .get(&slot)
            .is_some_and(|(task, ready)| *task == shot.task && now < *ready)
        {
            return;
        }
        let Some(origin) = impact_position(event) else { return };
        let config = funrounds_core::ChickenBlastConfig {
            damage: f32::from(settings.damage.sample(&mut self.rng)),
            radius: f32::from(settings.radius.sample(&mut self.rng)),
        };
        self.engine_actions.push(EngineAction::Shooting(Action::Blast {
            shot: shot.clone(),
            origin,
            config,
        }));
        self.shooting
            .cooldowns
            .insert(slot, (shot.task, now + f64::from(settings.cooldown_seconds)));
    }

    pub(crate) fn convert_friendly_shot(&mut self, damage: &crate::damage::Damage, players: &game::DamagePlayers) -> bool {
        if !self.shooting_active()
            || damage.skip_plugin_rules
            || damage.weapon_kind != 1
            || damage.damage_type & (crate::damage::DMG_BULLET | 0x1000000) == 0
            || damage.damage_type & (crate::damage::DMG_BLAST | crate::damage::DMG_BURN | crate::damage::DMG_SLASH) != 0
            || !damage.amount.is_finite()
            || damage.amount <= 0.0
        {
            return false;
        }
        let Some(settings) = players
            .attacker
            .and_then(|player| self.player_state(player))
            .and_then(|state| state.mechanisms.friendly_fire_heal)
        else {
            return false;
        };
        let (Some(attacker), Some(victim)) = (players.attacker, players.victim) else {
            return false;
        };
        match friendly(attacker, victim) {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                self.handle_fault(Fault::mechanism(Mechanism::FriendlyFireHeal, error));
                return false;
            }
        }
        let Some(shot) = self.shooting.shots.get(&attacker.slot).cloned() else {
            return false;
        };
        if !self.shot_current(&shot)
            || shot.tick != s2sdk::GetGameTickCount()
            || damage.weapon != shot.weapon.handle
            || damage.inflictor != attacker.pawn_handle
        {
            return false;
        }
        let Some(target) = self.combat_task(victim) else { return false };
        if let Some(heal) = self
            .shooting
            .heals
            .iter_mut()
            .find(|h| h.shot.serial == shot.serial && h.shot.task == shot.task && h.target == target)
        {
            heal.damage += f64::from(damage.amount);
        } else {
            self.shooting.heals.push(Heal {
                shot,
                target,
                player: victim,
                damage: f64::from(damage.amount),
                settings,
            });
        }
        true
    }

    pub(super) fn settle_shooting(&mut self, tick: i32) {
        for heal in std::mem::take(&mut self.shooting.heals) {
            if tick == heal.shot.tick {
                self.shooting.heals.push(heal);
                continue;
            }
            if tick <= heal.shot.tick || !self.shot_current(&heal.shot) || self.owned_live_task_player(heal.target) != Some(heal.player) {
                continue;
            }
            let is_friendly = match friendly(heal.shot.player, heal.player) {
                Ok(is_friendly) => is_friendly,
                Err(error) => {
                    self.handle_fault(Fault::mechanism(Mechanism::FriendlyFireHeal, error));
                    return;
                }
            };
            if is_friendly
                && let Some(effect) = self
                    .effects
                    .get(&heal.player.slot)
                    .filter(|e| e.identity == heal.target.player && !e.has_pending_loadout())
            {
                self.engine_actions.push(EngineAction::Shooting(Action::Heal {
                    amount: heal.settings.healing(heal.damage),
                    base: effect.attributes.health,
                    shot: heal.shot,
                    target: heal.target,
                    player: heal.player,
                }));
            }
        }
        self.shooting.shots.retain(|_, shot| shot.tick == tick);
    }

    pub(super) fn shooting_action_valid(&self, action: &Action) -> bool {
        match action {
            Action::Blast { shot, .. } => self.shot_current(shot) && self.explosive_bullet_settings(shot.player).is_some(),
            Action::Heal { shot, target, player, .. } => {
                self.shot_current(shot)
                    && self.owned_live_task_player(*target) == Some(*player)
                    && friendly(shot.player, *player).is_ok_and(|friendly| friendly)
                    && self
                        .player_state(shot.player)
                        .is_some_and(|state| state.mechanisms.friendly_fire_heal.is_some())
            }
        }
    }
}

pub(super) fn teammates_are_friendly() -> Result<bool, &'static str> {
    let find = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_FindConVar).read() }.ok_or("FindConVar import unavailable")?;
    let handle = unsafe { find(&Str::from_str("mp_teammates_are_enemies")) };
    if !crate::parameters::valid_handle(handle) {
        return Err("mp_teammates_are_enemies is unavailable");
    }
    let get = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetConVarValue).read() }.ok_or("GetConVarValue import unavailable")?;
    let value = unsafe { get(handle) }.to_string();
    match crate::parameters::parsed_value(&value) {
        Some(0.0) => Ok(true),
        Some(1.0) => Ok(false),
        _ => Err("mp_teammates_are_enemies has an invalid boolean value"),
    }
}

fn friendly(attacker: LivePlayer, victim: LivePlayer) -> Result<bool, &'static str> {
    let team = s2sdk::GetClientTeam(attacker.slot) as i32;
    if attacker == victim || !matches!(team, 2 | 3) || s2sdk::GetClientTeam(victim.slot) as i32 != team {
        return Ok(false);
    }
    teammates_are_friendly()
}

pub(crate) fn execute(action: Action) -> Result<(), Fault> {
    match action {
        Action::Heal { player, amount, base, .. } => {
            super::composed::heal(player, base, funrounds_core::HealingAmount::Fixed(amount), 1.0);
            Ok(())
        }
        Action::Blast { shot, origin, config } => {
            let (effect, _) = crate::chicken_entities::prepare_explosion(
                shot.player.pawn_handle,
                Some(shot.player.pawn_handle),
                origin,
                config,
                crate::chicken_entities::BlastInflictor::Explosion,
            )
            .map_err(|e| Fault::mechanism(Mechanism::ExplosiveBullets, e))?;
            let _entity = BlastEntity(effect);
            let _scope = BlastScope::enter(effect, shot.clone());
            let action = EngineAction::Shooting(Action::Blast {
                shot: shot.clone(),
                origin,
                config,
            });
            if !crate::engine_action_current(&action) {
                return Ok(());
            }
            let sound_source =
                match crate::suicide::spawn_blast_feedback_at(shot.player.pawn_handle, origin, crate::chicken_entities::EXPLOSION_PARTICLE) {
                    Ok(Some(feedback)) => {
                        let tracked =
                            crate::RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut().is_some_and(|runtime| {
                                runtime.action_valid(&action) && runtime.track_suicide_feedback(feedback, s2sdk::GetGameTime())
                            });
                        if tracked {
                            feedback
                        } else {
                            crate::suicide::remove_feedback(feedback);
                            effect
                        }
                    }
                    Ok(None) => effect,
                    Err(error) => {
                        crate::logging::warning("combat", i64::from(shot.player.slot), "explosive_bullet_feedback", &error);
                        effect
                    }
                };
            if crate::engine_action_current(&action) {
                crate::sounds::tactical("funrounds.tactical.explosive_bullet", sound_source, config.radius);
                crate::chicken_entities::detonate(effect, shot.player.pawn_handle);
            }
            Ok(())
        }
    }
}

struct BlastContext {
    effect: i32,
    shot: Shot,
    receipt: Option<(i32, u64)>,
}
thread_local! { static BLAST: std::cell::RefCell<Option<BlastContext>> = const { std::cell::RefCell::new(None) }; }
pub(super) fn inside_blast() -> bool {
    BLAST.with(|blast| blast.borrow().is_some())
}

struct BlastScope(Option<BlastContext>);
impl BlastScope {
    fn enter(effect: i32, shot: Shot) -> Self {
        Self(BLAST.with(|b| b.replace(Some(BlastContext { effect, shot, receipt: None }))))
    }
}
impl Drop for BlastScope {
    fn drop(&mut self) {
        BLAST.with(|b| b.replace(self.0.take()));
    }
}

pub(crate) fn attribute_damage(damage: &mut crate::damage::Damage) {
    BLAST.with(|b| {
        let mut b = b.borrow_mut();
        let Some(source) = b
            .as_mut()
            .filter(|b| damage.inflictor == b.effect && damage.attacker == b.shot.player.pawn_handle)
        else {
            return;
        };
        damage.weapon_class = Some(source.shot.weapon_name.clone());
        let weapon = &source.shot.weapon;
        damage.weapon = if s2sdk::IsValidEntHandle(weapon.handle)
            && s2sdk::GetEntityClassname(weapon.handle).as_str() == weapon.classname
            && unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.is_some_and(|read| unsafe { read(weapon.handle) } == weapon.item_definition)
        {
            weapon.handle
        } else {
            -1
        };
        source.receipt = crate::damage::current_damage_frame_token()
            .filter(|t| *t != 0)
            .map(|t| (damage.victim, t));
    });
}

pub(crate) fn death_weapon(victim: i32, attacker: i32) -> Option<String> {
    BLAST.with(|b| {
        let b = b.borrow();
        let source = b.as_ref()?;
        let token = crate::damage::current_damage_frame_token()?;
        (attacker == source.shot.player.slot && source.receipt == Some((s2sdk::EntPointerToEntHandle(s2sdk::GetClientPawn(victim)), token))).then(
            || {
                source
                    .shot
                    .weapon_name
                    .strip_prefix("weapon_")
                    .unwrap_or(&source.shot.weapon_name)
                    .to_owned()
            },
        )
    })
}

struct BlastEntity(i32);
impl Drop for BlastEntity {
    fn drop(&mut self) {
        crate::chicken_entities::remove(self.0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    #[test]
    fn only_identified_discharge_gets_nearest_impact_even_when_far_arrives_first() {
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(0);
        let player = players.spawn(0, 1, 101).unwrap();
        let round = funrounds_core::v2::RoundController::new(None, Default::default()).unwrap().generation();
        let fire = FireReceipt {
            actor: recipes::Participant {
                player: LivePlayer {
                    slot: 0,
                    pawn_handle: 101,
                    controller_handle: 102,
                },
                task: PlayerTask { player, round },
            },
            serial: 1,
            weapon: 103,
            item_definition: 0,
            origin: plugify::Vec3::default(),
            eye: plugify::Vec3::default(),
            impact: None,
        };
        let far = plugify::Vec3::from([200., 0., 0.]);
        let near = plugify::Vec3::from([100., 0., 0.]);
        let mut bucket = FireBucket {
            discharges: 1,
            fires: vec![fire],
            ..Default::default()
        };
        bucket.impact(far);
        bucket.impact(near);
        bucket.impact(far);
        assert_eq!(bucket.finish().collect::<Vec<_>>(), [FireReceipt { impact: Some(near), ..fire }]);

        let mut ambiguous = FireBucket {
            discharges: 1,
            fires: vec![fire],
            ..Default::default()
        };
        ambiguous.impact(near);
        ambiguous.discharges += 1; // a replacement or otherwise unresolved weapon also poisons attribution
        ambiguous.impact(far);
        assert_eq!(ambiguous.finish().collect::<Vec<_>>(), [fire]);
    }
    static WEAPON_GONE: AtomicBool = AtomicBool::new(false);
    static FRAME: AtomicU64 = AtomicU64::new(401);
    static FFA_VALUE: AtomicU64 = AtomicU64::new(0);
    static FFA_HANDLE: AtomicU64 = AtomicU64::new(0);
    unsafe extern "C" fn convar(_: &Str) -> u64 {
        FFA_HANDLE.load(Ordering::Relaxed) // ConVar access index zero is valid.
    }
    unsafe extern "C" fn convar_value(_: u64) -> Str {
        Str::from_str(["false", "true", "0", "1", "0.0", "1.0", "2", "maybe"][FFA_VALUE.load(Ordering::Relaxed) as usize])
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle != -1 && !(handle == 123 && WEAPON_GONE.load(Ordering::Relaxed))
    }
    unsafe extern "C" fn class(_: i32) -> Str {
        Str::from_str("weapon_deagle")
    }
    unsafe extern "C" fn definition(_: i32) -> u16 {
        64
    }
    unsafe extern "C" fn frame() -> u64 {
        FRAME.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn pawn(_: i32) -> usize {
        200
    }
    unsafe extern "C" fn handle(pointer: usize) -> i32 {
        pointer as i32
    }
    struct Imports;
    impl Drop for Imports {
        fn drop(&mut self) {
            unsafe {
                crate::s2sdk::__s2sdk_IsValidEntHandle = None;
                crate::s2sdk::__s2sdk_GetEntityClassname = None;
                crate::effects::__s2sdk_GetWeaponItemDefinition = None;
                crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = None;
                crate::s2sdk::__s2sdk_GetClientPawn = None;
                crate::s2sdk::__s2sdk_EntPointerToEntHandle = None;
                crate::s2sdk::__s2sdk_FindConVar = None;
                crate::s2sdk::__s2sdk_GetConVarValue = None;
            }
        }
    }
    #[test]
    fn teammate_relation_accepts_sdk_boolean_and_numeric_convars_at_access_index_zero() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = Imports;
        FFA_VALUE.store(0, Ordering::Relaxed);
        FFA_HANDLE.store(0, Ordering::Relaxed);
        unsafe {
            crate::s2sdk::__s2sdk_FindConVar = Some(convar);
            crate::s2sdk::__s2sdk_GetConVarValue = Some(convar_value);
        }
        for (index, friendly) in [true, false, true, false, true, false].into_iter().enumerate() {
            FFA_VALUE.store(index as u64, Ordering::Relaxed);
            assert_eq!(teammates_are_friendly().unwrap(), friendly);
        }
        FFA_VALUE.store(6, Ordering::Relaxed);
        assert!(teammates_are_friendly().is_err(), "non-boolean numeric values are not a team policy");
        FFA_VALUE.store(7, Ordering::Relaxed);
        assert!(teammates_are_friendly().is_err(), "unrecognized strings do not guess team relation");
        FFA_HANDLE.store(u16::MAX as u64, Ordering::Relaxed);
        assert!(teammates_are_friendly().is_err(), "missing ConVar is a recoverable error");
        FFA_HANDLE.store(0, Ordering::Relaxed);
        unsafe { crate::s2sdk::__s2sdk_FindConVar = None };
        assert!(teammates_are_friendly().is_err(), "missing import does not panic");
        unsafe { crate::s2sdk::__s2sdk_FindConVar = Some(convar) };
        unsafe { crate::s2sdk::__s2sdk_GetConVarValue = None };
        assert!(teammates_are_friendly().is_err(), "missing value import does not panic");
        FFA_VALUE.store(0, Ordering::Relaxed);
        FFA_HANDLE.store(0, Ordering::Relaxed);
    }
    #[test]
    fn blast_attribution_keeps_shared_classname_identity_after_weapon_deletion_and_matches_the_damage_frame() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = Imports;
        unsafe {
            crate::s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            crate::s2sdk::__s2sdk_GetEntityClassname = Some(class);
            crate::effects::__s2sdk_GetWeaponItemDefinition = Some(definition);
            crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = Some(frame);
            crate::s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            crate::s2sdk::__s2sdk_EntPointerToEntHandle = Some(handle);
        }
        WEAPON_GONE.store(false, Ordering::Relaxed);
        FRAME.store(401, Ordering::Relaxed);
        let mut players = PlayerTracker::default();
        players.connect(2);
        let identity = players.spawn(2, 1, 200).unwrap();
        let round = RoundController::new(None, funrounds_core::Capabilities::default()).unwrap().generation();
        let shot = Shot {
            task: PlayerTask { player: identity, round },
            player: LivePlayer {
                slot: 2,
                controller_handle: 102,
                pawn_handle: 200,
            },
            weapon: FiredWeapon {
                handle: 123,
                classname: "weapon_deagle".into(),
                item_definition: 64,
            },
            weapon_name: crate::effects::equipment::give_name_for_original("weapon_deagle", 64).unwrap(),
            tick: 1,
            serial: 1,
        };
        let mut damage = crate::damage::Damage {
            victim: 200,
            attacker: 200,
            inflictor: 2048,
            weapon: -1,
            amount: 100.0,
            damage_type: crate::damage::DMG_BLAST,
            weapon_kind: 0,
            hit_group: 0,
            traced_head: false,
            skip_plugin_rules: false,
            weapon_class: None,
        };
        {
            let _scope = BlastScope::enter(2048, shot);
            attribute_damage(&mut damage);
            assert_eq!(damage.weapon, 123);
            assert_eq!(damage.weapon_class.as_deref(), Some("weapon_revolver"));
            assert_eq!(death_weapon(2, 2).as_deref(), Some("revolver"));
            WEAPON_GONE.store(true, Ordering::Relaxed);
            attribute_damage(&mut damage);
            assert_eq!(damage.weapon, -1, "a removed handle is never reused as a new gun");
            assert_eq!(damage.weapon_class.as_deref(), Some("weapon_revolver"));
            assert_eq!(death_weapon(2, 2).as_deref(), Some("revolver"));
            FRAME.store(402, Ordering::Relaxed);
            assert_eq!(death_weapon(2, 2), None);
        }
        assert_eq!(death_weapon(2, 2), None);
    }
}
