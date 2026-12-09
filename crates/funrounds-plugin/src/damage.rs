// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::s2sdk;
use funrounds_core::v2::{HeadshotsMode as Headshots, HeadshotsSettings};

pub type DamagePreCallback = crate::imomoe_native_base::DamagePreCallback;
pub const DMG_BULLET: u32 = 1 << 1;
pub const DMG_FALL: u32 = 1 << 5;
pub const DMG_BURN: u32 = 1 << 3;
pub const DMG_SLASH: u32 = 1 << 2;
pub const DMG_BLAST: u32 = 1 << 6;
pub const DMG_HEADSHOT: u32 = 1 << 25;
const DELAYED_DAMAGE_SECONDS: f32 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum InternalDamageKind {
    Replay,
    ParryReturn,
    Chicken(ChickenDamage),
}

#[derive(Clone)]
struct InternalDamage {
    kind: InternalDamageKind,
    victim: i32,
    attacker: i32,
    inflictor: i32,
    weapon: i32,
    victim_slot: i32,
    attacker_slot: i32,
    headshot: bool,
    check_protection: bool,
    suppress_lifesteal: bool,
    random_heal: Option<crate::runtime::RandomHealReceipt>,
    frame_token: Option<u64>,
    delayed_recipe: Option<crate::runtime::recipe_hurt::Contact>,
    death_weapon: Option<String>,
}

impl InternalDamage {
    fn new(context: InternalDamageContext, kind: InternalDamageKind) -> Self {
        Self {
            kind,
            victim: context.victim,
            attacker: context.attacker,
            inflictor: context.inflictor,
            weapon: context.weapon,
            victim_slot: context.victim_slot,
            attacker_slot: context.attacker_slot,
            headshot: context.headshot,
            check_protection: context.check_protection,
            suppress_lifesteal: context.suppress_lifesteal,
            random_heal: context.random_heal,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: context.death_weapon,
        }
    }
}

pub(crate) struct InternalDamageContext {
    pub victim: i32,
    pub attacker: i32,
    pub inflictor: i32,
    pub weapon: i32,
    pub victim_slot: i32,
    pub attacker_slot: i32,
    pub headshot: bool,
    // Replays already checked at settlement leave this false; suicide blast
    // checks in the native pre-hook, while its forced finish bypasses protection.
    pub check_protection: bool,
    pub suppress_lifesteal: bool,
    pub random_heal: Option<crate::runtime::RandomHealReceipt>,
    pub death_weapon: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChickenDamageKind {
    Eating,
    RiskFinish,
    Retaliation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChickenDamage {
    pub task: funrounds_core::PlayerTask,
    pub source: i32,
    pub kind: ChickenDamageKind,
}

pub(crate) fn with_chicken_damage<R>(context: InternalDamageContext, chicken: ChickenDamage, action: impl FnOnce() -> R) -> R {
    let _scope = InternalDamageGuard::enter(InternalDamage::new(context, InternalDamageKind::Chicken(chicken)));
    action()
}

pub(crate) fn take_chicken_death(victim: i32, attacker: i32) -> Option<ChickenDamage> {
    let frame = current_damage_frame_token().filter(|frame| *frame != 0)?;
    INTERNAL_DAMAGE.with(|active| {
        let mut active = active.borrow_mut();
        let expected = active.as_mut()?;
        let InternalDamageKind::Chicken(source) = expected.kind else {
            return None;
        };
        if expected.frame_token != Some(frame) || expected.victim_slot != victim || expected.attacker_slot != attacker {
            return None;
        }
        expected.kind = InternalDamageKind::Replay;
        Some(source)
    })
}

std::thread_local! {
    static INTERNAL_DAMAGE: std::cell::RefCell<Option<InternalDamage>> = const { std::cell::RefCell::new(None) };
}

struct InternalDamageGuard(Option<InternalDamage>);

impl InternalDamageGuard {
    fn enter(damage: InternalDamage) -> Self {
        Self(INTERNAL_DAMAGE.with(|active| active.replace(Some(damage))))
    }
}

pub(crate) fn with_internal_damage_context<R>(context: InternalDamageContext, action: impl FnOnce() -> R) -> R {
    let _scope = InternalDamageGuard::enter(InternalDamage::new(context, InternalDamageKind::Replay));
    action()
}

pub(crate) fn with_parry_return<R>(context: InternalDamageContext, action: impl FnOnce() -> R) -> R {
    let _scope = InternalDamageGuard::enter(InternalDamage::new(context, InternalDamageKind::ParryReturn));
    action()
}

impl Drop for InternalDamageGuard {
    fn drop(&mut self) {
        INTERNAL_DAMAGE.with(|active| active.replace(self.0.take()));
    }
}

fn internal_damage(damage: &Damage) -> Option<(bool, bool)> {
    if !damage.skip_plugin_rules {
        return None;
    }
    INTERNAL_DAMAGE.with(|active| {
        active.borrow_mut().as_mut().and_then(|expected| {
            let matches = damage.victim == expected.victim
                && damage.attacker == expected.attacker
                && damage.inflictor == expected.inflictor
                && damage.weapon == expected.weapon;
            if matches
                && (expected.suppress_lifesteal
                    || expected.death_weapon.is_some()
                    || expected.random_heal.is_some()
                    || expected.delayed_recipe.is_some())
            {
                expected.frame_token = current_damage_frame_token();
            }
            matches.then_some((expected.headshot, expected.check_protection))
        })
    })
}

pub(crate) fn internal_damage_attacker_slot(damage: &Damage) -> Option<i32> {
    if !damage.skip_plugin_rules {
        return None;
    }
    INTERNAL_DAMAGE.with(|active| {
        active.borrow().as_ref().and_then(|expected| {
            (damage.victim == expected.victim
                && damage.attacker == expected.attacker
                && damage.inflictor == expected.inflictor
                && damage.weapon == expected.weapon)
                .then_some(expected.attacker_slot)
        })
    })
}

pub fn internal_random_heal_hurt(victim: i32, attacker: i32) -> Option<crate::runtime::RandomHealReceipt> {
    let token = current_damage_frame_token().filter(|token| *token != 0)?;
    INTERNAL_DAMAGE.with(|active| {
        let mut active = active.borrow_mut();
        let expected = active.as_mut()?;
        if expected.victim_slot == victim && expected.attacker_slot == attacker && expected.frame_token == Some(token) {
            expected.random_heal.take().map(|mut receipt| {
                receipt.frame_token = token;
                receipt
            })
        } else {
            None
        }
    })
}

pub(crate) fn take_delayed_recipe_receipt(frame: u64, victim: i32, attacker: i32) -> Option<crate::runtime::recipe_hurt::Contact> {
    INTERNAL_DAMAGE.with(|active| {
        let mut active = active.borrow_mut();
        let expected = active.as_mut()?;
        if expected.frame_token == Some(frame) && expected.victim_slot == victim && expected.attacker_slot == attacker {
            expected.delayed_recipe.take()
        } else {
            None
        }
    })
}

pub fn internal_damage_hurt(victim: i32, attacker: i32) -> Result<bool, crate::fault::Fault> {
    INTERNAL_DAMAGE.with(|active| {
        let active = active.borrow();
        let Some(expected) = active
            .as_ref()
            .filter(|expected| expected.suppress_lifesteal && expected.victim_slot == victim && expected.attacker_slot == attacker)
        else {
            return Ok(false);
        };
        let Some(token) = current_damage_frame_token().filter(|token| *token != 0) else {
            return Err(crate::fault::Fault::mechanism(
                crate::fault::Mechanism::ReflectionLifestealFrame,
                "damage frame token unavailable during reflected player_hurt",
            ));
        };
        let Some(expected_token) = expected.frame_token else {
            return Err(crate::fault::Fault::mechanism(
                crate::fault::Mechanism::ReflectionLifestealFrame,
                "reflected damage did not register its native frame",
            ));
        };
        Ok(expected_token == token)
    })
}

pub fn internal_suicide_hurt(victim: i32, attacker: i32) -> bool {
    let token = current_damage_frame_token().filter(|token| *token != 0);
    INTERNAL_DAMAGE.with(|active| {
        active.borrow().as_ref().is_some_and(|expected| {
            expected.death_weapon.as_deref() == Some("c4")
                && expected.victim_slot == victim
                && expected.attacker_slot == attacker
                && token.is_some()
                && expected.frame_token == token
        })
    })
}

pub fn internal_damage_death_weapon(victim: i32, attacker: i32) -> Option<String> {
    let token = current_damage_frame_token().filter(|token| *token != 0)?;
    INTERNAL_DAMAGE.with(|active| {
        active.borrow().as_ref().and_then(|expected| {
            (expected.frame_token == Some(token) && expected.victim_slot == victim && expected.attacker_slot == attacker)
                .then(|| expected.death_weapon.clone())
                .flatten()
        })
    })
}

pub(crate) fn parry_return_frame(victim: i32, attacker: i32) -> bool {
    INTERNAL_DAMAGE.with(|active| {
        active.borrow().as_ref().is_some_and(|expected| {
            expected.kind == InternalDamageKind::ParryReturn
                && expected.victim_slot == victim
                && expected.attacker_slot == attacker
                && expected
                    .frame_token
                    .is_some_and(|token| token != 0 && current_damage_frame_token() == Some(token))
        })
    })
}

pub fn current_damage_frame_token() -> Option<u64> {
    #[cfg(test)]
    if let Some(token) = TEST_DAMAGE_FRAME_TOKEN.with(std::cell::Cell::get) {
        return Some(token);
    }
    unsafe { crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken }.map(|query| unsafe { query() })
}

pub fn damage_frame_token_available() -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken }.is_some()
}

pub(crate) fn inside_internal_damage() -> bool {
    INTERNAL_DAMAGE.with(|active| active.borrow().is_some())
}

#[cfg(test)]
thread_local! {
    static TEST_DAMAGE_FRAME_TOKEN: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_damage_frame_token<R>(token: u64, action: impl FnOnce() -> R) -> R {
    TEST_DAMAGE_FRAME_TOKEN.with(|active| {
        let previous = active.replace(Some(token));
        let result = action();
        active.set(previous);
        result
    })
}

// Internal native replays synchronously re-enter the damage hook; exact handles keep unrelated damage in scope.
pub fn apply_internal_damage(damage: &Damage, mark_headshot: &mut bool, protected: impl FnOnce() -> bool) -> Option<i32> {
    let (headshot, check_protection) = internal_damage(damage)?;
    if check_protection && protected() {
        return Some(1);
    }
    *mark_headshot = headshot;
    Some(0)
}

pub struct Damage {
    pub victim: i32,
    pub attacker: i32,
    pub inflictor: i32,
    pub weapon_kind: i32,
    pub hit_group: i32,
    pub traced_head: bool,
    pub amount: f32,
    pub damage_type: u32,
    pub weapon: i32,
    pub weapon_class: Option<String>,
    pub skip_plugin_rules: bool,
}

impl Damage {
    pub(crate) fn is_native_firearm(&self) -> bool {
        // Native classifies all six firearm types and resolves DMG_BULLET | DMG_BUCKSHOT from the engine schema.
        self.weapon_kind == 1 && !self.skip_plugin_rules
    }

    fn is_head_hit(&self, player_attributed: bool) -> bool {
        player_attributed
            && self.damage_type & (DMG_FALL | DMG_BURN | DMG_BLAST) == 0
            && (self.hit_group == 1 || (self.hit_group <= 0 && matches!(self.weapon_kind, 2 | 3) && self.traced_head))
    }

    pub(crate) fn has_head_contact(&self) -> bool {
        // The provider can report group 1 from DMG_HEADSHOT even without a head
        // hit. Only use that group on its own when it could not come from the flag.
        !self.skip_plugin_rules
            && self.damage_type & (DMG_FALL | DMG_BURN | DMG_BLAST) == 0
            && (self.hit_group <= 1 && self.traced_head || self.hit_group == 1 && self.damage_type & DMG_HEADSHOT == 0)
    }

    pub fn headshot_policy(&self, policy: impl Into<HeadshotsSettings>, player_attributed: bool, classic: bool) -> (i32, f32, bool) {
        let head = self.is_head_hit(player_attributed);
        let policy = policy.into();
        match policy.mode {
            Headshots::Normal => (0, 1.0, head),
            Headshots::Disabled => (i32::from(head), 1.0, false),
            // Inferno and owned afterburn are blocked even without an attacker.
            Headshots::Only if self.damage_type & DMG_BURN != 0 => (1, 1.0, false),
            Headshots::Only if !player_attributed || (classic && self.damage_type & DMG_FALL != 0) => (0, 1.0, false),
            Headshots::Only if head => (
                0,
                if matches!(self.weapon_kind, 2 | 3) && self.weapon_class.as_deref() != Some(crate::projectiles::KNIFE_WEAPON_CLASS) {
                    policy.melee_taser_multiplier
                } else {
                    1.0
                },
                true,
            ),
            Headshots::Only => (1, 1.0, false),
        }
    }
}

pub fn capture_weapon_class(weapon: i32, inflictor: i32, weapon_kind: i32) -> Option<String> {
    for handle in [weapon, inflictor] {
        if handle != -1 && s2sdk::IsValidEntHandle(handle) {
            let classname = s2sdk::GetEntityClassname(handle).to_string();
            if classname.starts_with("weapon_") || classname.ends_with("_projectile") {
                return Some(classname);
            }
        }
    }
    match weapon_kind {
        2 => Some("weapon_knife".into()),
        3 => Some("weapon_taser".into()),
        _ => None,
    }
}

pub fn weapon_scale_id(classname: &str) -> &str {
    let id = classname.strip_prefix("weapon_").unwrap_or(classname);
    let id = id.strip_suffix("_projectile").unwrap_or(id);
    if crate::projectiles::knife_fire_event(id) { "knife" } else { id }
}

impl Damage {
    pub fn is_native_he(&self) -> bool {
        !self.skip_plugin_rules
            && self.damage_type & DMG_FALL == 0
            && self.inflictor != -1
            && s2sdk::IsValidEntHandle(self.inflictor)
            && s2sdk::GetEntityClassname(self.inflictor).as_str() == "hegrenade_projectile"
    }
}

fn normalize_event_weapon(classname: &str) -> Option<String> {
    let classname = classname.strip_prefix("weapon_").unwrap_or(classname);
    let classname = classname.strip_suffix("_projectile").unwrap_or(classname);
    let classname = if classname == "knife_t" { "knife" } else { classname };
    (!classname.is_empty() && !classname.starts_with("cs_")).then(|| classname.to_owned())
}

pub fn event_weapon(classname: Option<&str>) -> Option<String> {
    classname.and_then(normalize_event_weapon)
}

pub struct Bridge {
    callback: DamagePreCallback,
}

impl Bridge {
    pub fn subscribe(callback: DamagePreCallback) -> Option<Self> {
        if !crate::imomoe_native_base::HasPlayerTakeDamagePre() {
            return None;
        }
        crate::imomoe_native_base::HookPlayerTakeDamagePre(callback).then_some(Self { callback })
    }

    pub fn unsubscribe(&self) -> bool {
        crate::imomoe_native_base::UnhookPlayerTakeDamagePre(self.callback)
    }
}

pub struct EntityBridge {
    callback: crate::imomoe_native_base::EntityDamagePreCallback,
}

impl EntityBridge {
    pub fn subscribe(callback: crate::imomoe_native_base::EntityDamagePreCallback) -> (Option<Self>, bool) {
        // These three imports were added after the supported 0.6.0 native ABI.
        // They are optional for existing installations, so check the whole new
        // surface before calling any generated wrapper (which expects imports).
        let imports_available = unsafe {
            std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre)
                .read()
                .is_some()
                && std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre)
                    .read()
                    .is_some()
                && std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre)
                    .read()
                    .is_some()
        };
        if !imports_available {
            return (None, false);
        }
        if !crate::imomoe_native_base::HasEntityTakeDamagePre() {
            return (None, false);
        }
        if crate::imomoe_native_base::HookEntityTakeDamagePre(callback) {
            (Some(Self { callback }), true)
        } else {
            // Registration may have left a partial shared detour; only a confirmed detach
            // permits a later start attempt.
            let detached = crate::imomoe_native_base::UnhookEntityTakeDamagePre(callback);
            ((!detached).then_some(Self { callback }), false)
        }
    }

    pub fn unsubscribe(&self) -> bool {
        crate::imomoe_native_base::UnhookEntityTakeDamagePre(self.callback)
    }
}

pub fn reflection_available() -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon }.is_some()
}

pub(crate) struct NativeDamageCall<'a> {
    pub victim: i32,
    pub inflictor: i32,
    pub attacker: i32,
    pub force: &'a plugify::Vec3,
    pub position: &'a plugify::Vec3,
    pub amount: f32,
    pub damage_type: u32,
    pub weapon: i32,
    pub skip_plugin_rules: bool,
}

pub fn apply_native_damage(call: NativeDamageCall<'_>, mechanism: crate::fault::Mechanism, failure: &str) -> Result<i32, crate::fault::Fault> {
    if !reflection_available() {
        return Err(crate::fault::Fault::mechanism(
            mechanism,
            format!("{failure}: native damage API unavailable"),
        ));
    }
    let result = crate::imomoe_native_base::TakeEntityDamageWithWeapon(
        call.victim,
        call.inflictor,
        call.attacker,
        call.force,
        call.position,
        call.amount,
        call.damage_type as i32,
        call.weapon,
        call.skip_plugin_rules,
    );
    native_damage_result(result, mechanism, failure)
}

fn native_damage_result(result: i32, mechanism: crate::fault::Mechanism, failure: &str) -> Result<i32, crate::fault::Fault> {
    if result < 0 {
        Err(crate::fault::Fault::mechanism(mechanism, failure))
    } else {
        Ok(result)
    }
}

pub fn finish_self_damage(pawn: i32) -> Result<i32, crate::fault::Fault> {
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    with_internal_damage_context(
        InternalDamageContext {
            victim: pawn,
            attacker: pawn,
            inflictor: pawn,
            weapon: -1,
            victim_slot: -1,
            attacker_slot: -1,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: None,
        },
        || {
            apply_native_damage(
                NativeDamageCall {
                    victim: pawn,
                    inflictor: pawn,
                    attacker: pawn,
                    force: &zero,
                    position: &zero,
                    amount: 1.0,
                    damage_type: 0x0200_0000,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                crate::fault::Mechanism::NativeSelfDamage,
                "native self-damage finish rejected after identity validation",
            )
        },
    )
}

pub fn delayed_damage_eligible(target_slot: i32, source_slot: i32, damage_type: u32, amount: f32) -> bool {
    target_slot != source_slot && damage_type & DMG_FALL == 0 && amount.is_finite() && amount > 0.0
}

#[derive(Clone)]
pub struct DelayedDamage {
    pub target: funrounds_core::PlayerTask,
    pub source: funrounds_core::PlayerTask,
    pub target_live: crate::game::LivePlayer,
    pub source_live: crate::game::LivePlayer,
    pub inflictor: i32,
    pub weapon: i32,
    pub weapon_class: Option<String>,
    pub amount: f32,
    pub damage_type: u32,
    pub(crate) weapon_kind: i32,
    pub(crate) hit_group: i32,
    pub headshot: bool,
    pub random_heal: i32,
    pub(crate) recipe_receipt: Option<crate::runtime::recipe_hurt::Receipt>,
    due_at: f32,
}

#[derive(Clone, Copy)]
pub struct DamageOutcome {
    pub amount: f32,
    pub headshot: bool,
}

fn native_handles(inflictor: i32, source_pawn: i32, weapon: i32, mut is_valid: impl FnMut(i32) -> bool) -> Option<(i32, i32)> {
    let inflictor = if inflictor != -1 && is_valid(inflictor) {
        inflictor
    } else if source_pawn != -1 && is_valid(source_pawn) {
        source_pawn
    } else {
        return None;
    };
    let weapon = if weapon != -1 && is_valid(weapon) { weapon } else { -1 };
    Some((inflictor, weapon))
}

impl DelayedDamage {
    pub fn new(
        target: funrounds_core::PlayerTask,
        source: funrounds_core::PlayerTask,
        target_live: crate::game::LivePlayer,
        source_live: crate::game::LivePlayer,
        damage: &Damage,
        outcome: DamageOutcome,
        now: f32,
    ) -> Self {
        Self {
            target,
            source,
            target_live,
            source_live,
            inflictor: damage.inflictor,
            weapon: damage.weapon,
            weapon_class: damage.weapon_class.clone(),
            amount: outcome.amount,
            damage_type: damage.damage_type,
            weapon_kind: damage.weapon_kind,
            hit_group: damage.hit_group,
            headshot: outcome.headshot,
            random_heal: 0,
            recipe_receipt: None,
            due_at: now + DELAYED_DAMAGE_SECONDS,
        }
    }

    pub fn native_handles(&self, is_valid: impl FnMut(i32) -> bool) -> Option<(i32, i32)> {
        native_handles(self.inflictor, self.source_live.pawn_handle, self.weapon, is_valid)
    }

    pub fn set_due(&mut self, due: f32) {
        self.due_at = due;
    }

    pub fn is_due(&self, now: f32) -> bool {
        now >= self.due_at
    }

    pub fn set_random_heal(&mut self, amount: i32) {
        self.random_heal = amount.max(0);
    }

    pub fn validates_players(
        &self,
        round: funrounds_core::RoundGeneration,
        players: &funrounds_core::PlayerTracker,
        target_live: Option<crate::game::LivePlayer>,
        source_live: Option<crate::game::LivePlayer>,
    ) -> bool {
        target_live == Some(self.target_live)
            && source_live == Some(self.source_live)
            && players.validates(self.target, round, self.target_live.pawn_handle as u32)
            && players.validates_damage_source(self.source, round, self.source_live.pawn_handle as u32)
    }

    pub fn execute(self, is_valid: impl FnMut(i32) -> bool) -> Result<(), crate::fault::Fault> {
        let Some((inflictor, weapon)) = self.native_handles(is_valid) else {
            return Err(crate::fault::Fault::cancelled(
                "delayed damage has no valid native inflictor after identity validation",
            ));
        };
        let mut replay = InternalDamage::new(
            InternalDamageContext {
                victim: self.target_live.pawn_handle,
                attacker: self.source_live.pawn_handle,
                inflictor,
                weapon,
                victim_slot: self.target.player.slot,
                attacker_slot: self.source.player.slot,
                headshot: self.headshot,
                check_protection: false,
                suppress_lifesteal: false,
                random_heal: (self.random_heal > 0).then_some(crate::runtime::RandomHealReceipt {
                    target: self.target,
                    source: self.source,
                    target_live: self.target_live,
                    source_live: self.source_live,
                    frame_token: 0,
                    amount: self.random_heal,
                }),
                death_weapon: event_weapon(self.weapon_class.as_deref()),
            },
            InternalDamageKind::Replay,
        );
        replay.delayed_recipe = self.recipe_receipt.map(crate::runtime::recipe_hurt::Contact::capture);
        let _guard = InternalDamageGuard::enter(replay);
        let result = {
            apply_native_damage(
                NativeDamageCall {
                    victim: self.target_live.pawn_handle,
                    inflictor,
                    attacker: self.source_live.pawn_handle,
                    force: &plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                    position: &plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                    amount: self.amount,
                    damage_type: self.damage_type,
                    weapon,
                    skip_plugin_rules: true,
                },
                crate::fault::Mechanism::DelayedDamage,
                "native delayed damage rejected after identity validation",
            )
        };
        result
            .map(|_| ())
            .map_err(|fault| fault.context(format!("target slot={} source slot={}", self.target.player.slot, self.source.player.slot)))
    }
}

#[derive(Clone)]
pub struct Reflection {
    pub target: funrounds_core::PlayerTask,
    pub source: funrounds_core::PlayerTask,
    pub target_live: crate::game::LivePlayer,
    pub source_live: crate::game::LivePlayer,
    pub inflictor: i32,
    pub weapon: i32,
    pub weapon_class: Option<String>,
    pub amount: f32,
    pub damage_type: u32,
    pub tick: i32,
    pub suppress_lifesteal: bool,
}

impl Reflection {
    pub fn native_handles(&self, is_valid: impl FnMut(i32) -> bool) -> Option<(i32, i32)> {
        native_handles(self.inflictor, self.source_live.pawn_handle, self.weapon, is_valid)
    }

    pub fn execute(&self, is_valid: impl FnMut(i32) -> bool) -> Result<(), crate::fault::Fault> {
        let Some((inflictor, weapon)) = self.native_handles(is_valid) else {
            return Err(crate::fault::Fault::cancelled(
                "reflection has no valid native inflictor after identity validation",
            ));
        };
        let result = with_internal_damage_context(
            InternalDamageContext {
                victim: self.target_live.pawn_handle,
                attacker: self.source_live.pawn_handle,
                inflictor,
                weapon,
                victim_slot: self.target.player.slot,
                attacker_slot: self.source.player.slot,
                headshot: false,
                check_protection: false,
                suppress_lifesteal: self.suppress_lifesteal,
                random_heal: None,
                death_weapon: event_weapon(self.weapon_class.as_deref()),
            },
            || {
                apply_native_damage(
                    NativeDamageCall {
                        victim: self.target_live.pawn_handle,
                        inflictor,
                        attacker: self.source_live.pawn_handle,
                        force: &plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                        position: &plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 },
                        amount: self.amount,
                        damage_type: self.damage_type,
                        weapon,
                        skip_plugin_rules: true,
                    },
                    crate::fault::Mechanism::Reflection,
                    "native reflected damage rejected after identity validation",
                )
            },
        );
        result.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_damage_result_treats_zero_as_success_and_negative_values_as_failure() {
        assert_eq!(
            super::native_damage_result(0, crate::fault::Mechanism::NativeSelfDamage, "damage failed"),
            Ok(0),
        );
        assert_eq!(
            super::native_damage_result(17, crate::fault::Mechanism::NativeSelfDamage, "damage failed"),
            Ok(17),
        );
        assert_eq!(
            super::native_damage_result(-1, crate::fault::Mechanism::NativeSelfDamage, "damage failed")
                .unwrap_err()
                .scope,
            crate::fault::Scope::Mechanism(crate::fault::Mechanism::NativeSelfDamage),
        );
    }

    use super::*;
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

    #[test]
    fn suicide_blast_blocks_before_native_damage_but_forced_finish_bypasses_protection() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        static PROTECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        static HEALTH: AtomicI32 = AtomicI32::new(100);
        static ARMOR: AtomicI32 = AtomicI32::new(50);
        static CHECKS: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn take(
            victim: i32,
            inflictor: i32,
            attacker: i32,
            _: &plugify::Vec3,
            _: &plugify::Vec3,
            amount: f32,
            kind: i32,
            weapon: i32,
            skip: bool,
        ) -> i32 {
            let replay = Damage {
                victim,
                attacker,
                inflictor,
                weapon,
                weapon_kind: 0,
                hit_group: -1,
                traced_head: false,
                amount,
                damage_type: kind as u32,
                weapon_class: None,
                skip_plugin_rules: skip,
            };
            with_test_damage_frame_token(601, || {
                let decision = apply_internal_damage(&replay, &mut false, || {
                    CHECKS.fetch_add(1, Ordering::Relaxed);
                    PROTECTED.load(Ordering::Relaxed)
                });
                if decision == Some(1) {
                    return 0;
                }
                assert_eq!(decision, Some(0));
                HEALTH.store((HEALTH.load(Ordering::Relaxed) - amount as i32).max(0), Ordering::Relaxed);
                ARMOR.store(0, Ordering::Relaxed);
                assert_eq!(
                    internal_damage_death_weapon(if victim == attacker { 0 } else { 1 }, 0).as_deref(),
                    Some("c4")
                );
                amount as i32
            })
        }
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(take);
        }
        let source = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 100,
            pawn_handle: 42,
        };
        let target = crate::game::LivePlayer {
            slot: 1,
            controller_handle: 101,
            pawn_handle: 43,
        };
        HEALTH.store(100, Ordering::Relaxed);
        ARMOR.store(50, Ordering::Relaxed);
        CHECKS.store(0, Ordering::Relaxed);
        PROTECTED.store(true, Ordering::Relaxed);
        crate::suicide::hit(source, target, 1000.0, false).unwrap();
        assert_eq!((HEALTH.load(Ordering::Relaxed), ARMOR.load(Ordering::Relaxed)), (100, 50));
        assert_eq!(CHECKS.load(Ordering::Relaxed), 1);
        crate::suicide::hit(source, source, 1000.0, true).unwrap();
        assert_eq!(HEALTH.load(Ordering::Relaxed), 0);
        assert_eq!(CHECKS.load(Ordering::Relaxed), 1);
        HEALTH.store(100, Ordering::Relaxed);
        PROTECTED.store(false, Ordering::Relaxed);
        crate::suicide::hit(source, target, 25.0, false).unwrap();
        assert_eq!(HEALTH.load(Ordering::Relaxed), 75);
        assert_eq!(CHECKS.load(Ordering::Relaxed), 2);
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
        }
    }

    fn damage_input(inflictor: i32, weapon: i32, damage_type: u32, amount: f32) -> Damage {
        Damage {
            victim: 43,
            attacker: 42,
            inflictor,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount,
            damage_type,
            weapon,
            weapon_class: None,
            skip_plugin_rules: false,
        }
    }

    unsafe extern "C" fn valid_handle(handle: i32) -> bool {
        handle != -1
    }

    #[test]
    fn suicide_and_random_heal_events_require_the_exact_native_frame_and_consume_healing_once() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let _scope = InternalDamageGuard::enter(InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: false,
            random_heal: Some(crate::runtime::RandomHealReceipt {
                target,
                source,
                target_live: live(1, 43),
                source_live: live(0, 42),
                frame_token: 0,
                amount: 17,
            }),
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("c4".into()),
        });
        let mut input = damage_input(77, 98, DMG_BLAST, 20.0);
        input.skip_plugin_rules = true;
        with_test_damage_frame_token(101, || {
            assert_eq!(apply_internal_damage(&input, &mut false, || false), Some(0));
            assert!(internal_suicide_hurt(1, 0));
            assert!(!internal_suicide_hurt(2, 0));
            with_test_damage_frame_token(102, || {
                assert!(!internal_suicide_hurt(1, 0));
                assert!(internal_random_heal_hurt(1, 0).is_none());
            });
            assert!(players.death(0));
            let respawned_source = players.spawn(0, 2, 42).unwrap();
            let receipt = internal_random_heal_hurt(1, 0).unwrap();
            assert_eq!(receipt.amount, 17);
            assert_eq!(receipt.frame_token, 101);
            assert_eq!(receipt.source, source);
            assert_ne!(receipt.source.player, respawned_source);
            assert!(!players.validates(receipt.source, round, receipt.source_live.pawn_handle as u32));
            assert!(players.validates_damage_source(receipt.target, round, receipt.target_live.pawn_handle as u32));
            assert!(players.death(1));
            players.spawn(1, 2, 43).unwrap();
            assert!(!players.validates_damage_source(receipt.target, round, receipt.target_live.pawn_handle as u32));
            assert!(internal_random_heal_hurt(1, 0).is_none());
            assert!(!internal_damage_hurt(1, 0).unwrap());
            assert_eq!(internal_damage_death_weapon(1, 0).as_deref(), Some("c4"));
        });
    }

    #[test]
    fn internal_damage_hook_matches_exact_handles_and_applies_the_saved_headshot() {
        let context = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: true,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("taser".into()),
        };
        let _guard = InternalDamageGuard::enter(context);
        let mut skipped = damage_input(77, 99, 4, 17.2);
        skipped.skip_plugin_rules = true;
        let mut mark_headshot = false;

        assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), None);
        assert!(!mark_headshot);

        skipped.weapon = 98;
        with_test_damage_frame_token(50, || {
            assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), Some(0));
            assert!(mark_headshot);
            assert!(internal_damage_hurt(1, 0).unwrap());

            skipped.skip_plugin_rules = false;
            assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), None);
            assert!(!internal_damage_hurt(2, 0).unwrap());
        });

        drop(_guard);
        skipped.skip_plugin_rules = true;
        assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), None);
        assert!(!internal_damage_hurt(1, 0).unwrap());
    }

    #[test]
    fn internal_damage_observer_lookup_requires_the_exact_scoped_handles() {
        let expected = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 6,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: false,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: None,
        };
        let _guard = InternalDamageGuard::enter(expected);
        let mut replay = damage_input(77, 98, 0, 20.0);
        replay.skip_plugin_rules = true;
        assert_eq!(internal_damage_attacker_slot(&replay), Some(6));

        replay.weapon = 99;
        assert_eq!(internal_damage_attacker_slot(&replay), None);
        replay.weapon = 98;
        replay.skip_plugin_rules = false;
        assert_eq!(internal_damage_attacker_slot(&replay), None);
    }

    #[test]
    fn internal_damage_context_restores_outer_marker_after_nested_scope() {
        let outer = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("taser".into()),
        };
        let inner = InternalDamage {
            weapon: 99,
            headshot: true,
            check_protection: false,
            suppress_lifesteal: false,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: None,
            ..outer.clone()
        };
        let _outer_guard = InternalDamageGuard::enter(outer);
        with_test_damage_frame_token(101, || {
            {
                let _inner_guard = InternalDamageGuard::enter(inner);
                let mut skipped = damage_input(77, 99, 4, 17.2);
                skipped.skip_plugin_rules = true;
                let mut mark_headshot = false;
                with_test_damage_frame_token(202, || {
                    assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), Some(0));
                    assert!(mark_headshot);
                    assert!(!internal_damage_hurt(1, 0).unwrap());
                });
            }

            let mut skipped = damage_input(77, 98, 4, 17.2);
            skipped.skip_plugin_rules = true;
            let mut mark_headshot = true;
            assert_eq!(apply_internal_damage(&skipped, &mut mark_headshot, || false), Some(0));
            assert!(!mark_headshot);
            assert!(internal_damage_hurt(1, 0).unwrap());
        });
    }

    #[test]
    fn same_triple_nested_hurt_is_not_suppressed_on_a_different_damage_frame() {
        let context = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("taser".into()),
        };
        let _guard = InternalDamageGuard::enter(context);
        let mut replay = damage_input(77, 98, 4, 17.2);
        replay.skip_plugin_rules = true;
        with_test_damage_frame_token(301, || {
            let mut mark_headshot = false;
            assert_eq!(apply_internal_damage(&replay, &mut mark_headshot, || false), Some(0));
            assert!(!mark_headshot);
            assert!(internal_damage_hurt(1, 0).unwrap());
            with_test_damage_frame_token(302, || {
                // Same victim, attacker, and weapon; the nested ordinary hit has its own native frame.
                assert!(!internal_damage_hurt(1, 0).unwrap());
            });
            assert!(internal_damage_hurt(1, 0).unwrap());
        });
    }

    #[test]
    fn reflection_hurt_without_an_exact_native_frame_fails_closed() {
        let context = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: 98,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("taser".into()),
        };
        let _guard = InternalDamageGuard::enter(context);
        let error = internal_damage_hurt(1, 0).unwrap_err();
        assert_eq!(
            error.scope,
            crate::fault::Scope::Mechanism(crate::fault::Mechanism::ReflectionLifestealFrame)
        );
    }

    #[test]
    fn delayed_replay_restores_native_weapon_name_for_death_events() {
        let context = InternalDamage {
            kind: InternalDamageKind::Replay,
            victim: 43,
            attacker: 42,
            inflictor: 77,
            weapon: -1,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: true,
            check_protection: false,
            suppress_lifesteal: false,
            random_heal: None,
            frame_token: None,
            delayed_recipe: None,
            death_weapon: Some("knife".into()),
        };
        let _guard = InternalDamageGuard::enter(context);
        let mut damage = damage_input(77, -1, 4, 17.2);
        damage.skip_plugin_rules = true;
        with_test_damage_frame_token(401, || {
            let mut headshot = false;
            assert_eq!(apply_internal_damage(&damage, &mut headshot, || false), Some(0));
            assert!(headshot);
            assert_eq!(internal_damage_death_weapon(1, 0).as_deref(), Some("knife"));
            assert_eq!(internal_damage_death_weapon(2, 0), None);
            with_test_damage_frame_token(402, || assert_eq!(internal_damage_death_weapon(1, 0), None));
        });
    }

    #[test]
    fn saved_weapon_class_maps_to_native_event_weapon_names() {
        assert_eq!(event_weapon(Some("weapon_knife_projectile")).as_deref(), Some("knife"));
        assert_eq!(event_weapon(Some("weapon_knife_t")).as_deref(), Some("knife"));
        assert_eq!(event_weapon(Some("weapon_taser")).as_deref(), Some("taser"));
        assert_eq!(event_weapon(Some("weapon_ak47")).as_deref(), Some("ak47"));
        assert_eq!(event_weapon(None), None);
    }

    #[test]
    fn parry_return_uses_only_its_exact_frame_for_hurt_and_death() {
        let context = InternalDamageContext {
            victim: 43,
            attacker: 42,
            inflictor: 42,
            weapon: -1,
            victim_slot: 1,
            attacker_slot: 0,
            headshot: false,
            check_protection: true,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("nova".into()),
        };
        let mut input = damage_input(42, -1, 1, 17.2);
        with_parry_return(context, || {
            with_test_damage_frame_token(501, || {
                assert_eq!(apply_internal_damage(&input, &mut false, || false), None);
                input.skip_plugin_rules = true;
                let mut headshot = true;
                assert_eq!(apply_internal_damage(&input, &mut headshot, || false), Some(0));
                assert!(!headshot);
                assert!(parry_return_frame(1, 0));
                assert!(!parry_return_frame(2, 0));
                assert!(internal_damage_hurt(1, 0).unwrap());
                assert_eq!(internal_damage_death_weapon(1, 0).as_deref(), Some("nova"));
                assert!(internal_random_heal_hurt(1, 0).is_none());
                with_test_damage_frame_token(502, || assert!(!parry_return_frame(1, 0)));
                assert_eq!(apply_internal_damage(&input, &mut false, || true), Some(1));
            });
        });
    }

    #[test]
    fn skip_rules_without_an_exact_internal_scope_continue_plugin_rules() {
        let mut damage = damage_input(77, 98, 4, 17.2);
        let mut mark_headshot = false;

        assert_eq!(apply_internal_damage(&damage, &mut mark_headshot, || false), None);
        assert!(!mark_headshot);

        damage.skip_plugin_rules = true;
        assert_eq!(apply_internal_damage(&damage, &mut mark_headshot, || false), None);
        assert!(!mark_headshot);
    }

    #[test]
    fn delayed_damage_stores_the_final_headshot_decision() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let mut damage = damage_input(77, 98, 4, 17.2);
        damage.weapon_kind = 1;
        damage.hit_group = 1;

        let head = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: true,
            },
            10.0,
        );
        assert!(head.headshot);

        damage.hit_group = 2;
        let body = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: false,
            },
            10.0,
        );
        assert!(!body.headshot);

        damage.weapon_kind = 2;
        damage.traced_head = true;
        let traced_head = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: true,
            },
            10.0,
        );
        assert!(traced_head.headshot);
    }

    #[test]
    fn secondary_damage_preserves_all_sources_and_skips_only_its_own_rule_pass() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        type Call = (i32, i32, i32, f32, i32, i32, bool, bool);
        static CALLS: std::sync::Mutex<Vec<Call>> = std::sync::Mutex::new(Vec::new());
        static RESULT: AtomicI32 = AtomicI32::new(1);
        static HEALS: std::sync::Mutex<Vec<(funrounds_core::PlayerTask, funrounds_core::PlayerTask, i32)>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn take(
            victim: i32,
            inflictor: i32,
            attacker: i32,
            _: &plugify::Vec3,
            _: &plugify::Vec3,
            amount: f32,
            kind: i32,
            weapon: i32,
            skip: bool,
        ) -> i32 {
            let replay = Damage {
                victim,
                attacker,
                inflictor,
                weapon_kind: 0,
                hit_group: -1,
                traced_head: false,
                amount,
                damage_type: kind as u32,
                weapon,
                weapon_class: None,
                skip_plugin_rules: skip,
            };
            let mut mark_headshot = false;
            with_test_damage_frame_token(501, || {
                apply_internal_damage(&replay, &mut mark_headshot, || false);
                if let Some(receipt) = internal_random_heal_hurt(1, 0) {
                    HEALS.lock().unwrap().push((receipt.source, receipt.target, receipt.amount));
                }
                assert!(internal_random_heal_hurt(1, 0).is_none());
            });
            CALLS
                .lock()
                .unwrap()
                .push((victim, inflictor, attacker, amount, kind, weapon, skip, mark_headshot));
            RESULT.load(Ordering::Relaxed)
        }
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let reflection = Reflection {
            source,
            target,
            source_live: crate::game::LivePlayer {
                slot: 0,
                controller_handle: 100,
                pawn_handle: 42,
            },
            target_live: crate::game::LivePlayer {
                slot: 1,
                controller_handle: 101,
                pawn_handle: 43,
            },
            inflictor: 88,
            weapon: 99,
            weapon_class: Some("weapon_taser".into()),
            amount: 81.7,
            damage_type: 2 | 0x0200_0000,
            tick: 5,
            suppress_lifesteal: true,
        };
        let mut damage = damage_input(77, 98, 4, 17.2);
        damage.weapon_kind = 1;
        damage.hit_group = 1;
        let mut delayed = DelayedDamage::new(
            target,
            source,
            reflection.target_live,
            reflection.source_live,
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: true,
            },
            10.0,
        );
        assert_eq!(delayed.native_handles(|handle| handle == 42), Some((42, -1)));
        assert_eq!(reflection.native_handles(|handle| handle == 42), Some((42, -1)));
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid_handle);
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(take);
        }
        reflection.clone().execute(|handle| handle != -1).unwrap();
        reflection.clone().execute(|handle| handle == 42).unwrap();
        delayed.set_random_heal(17);
        delayed.execute(|handle| handle != -1).unwrap();
        assert_eq!(*HEALS.lock().unwrap(), [(source, target, 17)]);
        damage.hit_group = 2;
        DelayedDamage::new(
            target,
            source,
            reflection.target_live,
            reflection.source_live,
            &damage,
            DamageOutcome {
                amount: 18.0,
                headshot: false,
            },
            10.0,
        )
        .execute(|handle| handle != -1)
        .unwrap();
        assert_eq!(finish_self_damage(43), Ok(1));
        DelayedDamage::new(
            target,
            source,
            reflection.target_live,
            reflection.source_live,
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: false,
            },
            10.0,
        )
        .execute(|handle| handle == 42)
        .unwrap();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = None;
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
        }
        assert_eq!(
            *CALLS.lock().unwrap(),
            [
                (43, 88, 42, 81.7, 2 | 0x0200_0000, 99, true, false),
                (43, 42, 42, 81.7, 2 | 0x0200_0000, -1, true, false),
                (43, 77, 42, 17.2, 4, 98, true, true),
                (43, 77, 42, 18.0, 4, 98, true, false),
                (43, 43, 43, 1.0, 0x0200_0000, -1, true, false),
                (43, 42, 42, 17.2, 4, -1, true, false)
            ]
        );
        RESULT.store(-1, Ordering::Relaxed);
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(take);
        }
        let fault = finish_self_damage(43).unwrap_err();
        assert_eq!(fault.scope, crate::fault::Scope::Mechanism(crate::fault::Mechanism::NativeSelfDamage));
        let fault = DelayedDamage::new(
            target,
            source,
            reflection.target_live,
            reflection.source_live,
            &damage,
            DamageOutcome {
                amount: 17.2,
                headshot: false,
            },
            10.0,
        )
        .execute(|handle| handle != -1)
        .unwrap_err();
        assert_eq!(fault.scope, crate::fault::Scope::Mechanism(crate::fault::Mechanism::DelayedDamage));
        RESULT.store(1, Ordering::Relaxed);
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
        }
    }

    #[test]
    fn delayed_damage_deadlines_are_independent_game_time_deadlines() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let context = damage_input(90, 91, 2, 25.0);
        let first = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &context,
            DamageOutcome {
                amount: 25.0,
                headshot: false,
            },
            0.0,
        );
        let second = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &context,
            DamageOutcome {
                amount: 30.0,
                headshot: false,
            },
            0.5,
        );

        assert!(!first.is_due(2.999));
        assert!(first.is_due(3.0));
        assert!(!second.is_due(3.0));
        assert!(second.is_due(3.5));
        assert_eq!((first.amount, second.amount), (25.0, 30.0));
    }

    #[test]
    fn delayed_damage_retains_a_dead_source_but_rejects_changed_lives_and_rounds() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let target_live = live(1, 43);
        let source_live = live(0, 42);
        let context = damage_input(90, 91, 2, 25.0);
        let delayed = DelayedDamage::new(
            target,
            source,
            target_live,
            source_live,
            &context,
            DamageOutcome {
                amount: 25.0,
                headshot: false,
            },
            0.0,
        );

        assert!(delayed.validates_players(round, &players, Some(target_live), Some(source_live)));
        assert!(players.death(0));
        assert!(delayed.validates_players(round, &players, Some(target_live), Some(source_live)));
        let dead_source = DelayedDamage::new(
            target,
            players.damage_source_task(0, round, source_live.pawn_handle as u32).unwrap(),
            target_live,
            source_live,
            &context,
            DamageOutcome {
                amount: 25.0,
                headshot: false,
            },
            0.0,
        );
        assert!(dead_source.validates_players(round, &players, Some(target_live), Some(source_live)));
        players.spawn(0, 2, 44);
        assert!(!delayed.validates_players(round, &players, Some(target_live), Some(source_live)));
        assert!(!dead_source.validates_players(round, &players, Some(target_live), Some(source_live)));
        assert!(!delayed.validates_players(round, &players, Some(target_live), Some(live(0, 44))));
    }

    #[test]
    fn delayed_damage_cancels_when_target_dies_or_respawns() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let target_live = live(1, 43);
        let source_live = live(0, 42);
        let context = damage_input(90, 91, 2, 25.0);
        let delayed = DelayedDamage::new(
            target,
            source,
            target_live,
            source_live,
            &context,
            DamageOutcome {
                amount: 25.0,
                headshot: false,
            },
            0.0,
        );

        assert!(delayed.validates_players(round, &players, Some(target_live), Some(source_live)));
        assert!(players.death(1));
        assert!(!delayed.validates_players(round, &players, Some(target_live), Some(source_live)));
        players.spawn(1, 2, 45);
        assert!(!delayed.validates_players(round, &players, Some(live(1, 45)), Some(source_live)));
    }

    #[test]
    fn delayed_damage_cancels_on_round_change() {
        let mut players = funrounds_core::PlayerTracker::default();
        let mut rounds = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default()).unwrap();
        let round = rounds.generation();
        players.connect(0);
        players.connect(1);
        let source = funrounds_core::PlayerTask {
            round,
            player: players.spawn(0, 1, 42).unwrap(),
        };
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };
        let live = |slot, pawn_handle| crate::game::LivePlayer {
            slot,
            controller_handle: slot + 100,
            pawn_handle,
        };
        let context = damage_input(90, 91, 2, 25.0);
        let delayed = DelayedDamage::new(
            target,
            source,
            live(1, 43),
            live(0, 42),
            &context,
            DamageOutcome {
                amount: 25.0,
                headshot: false,
            },
            0.0,
        );
        rounds.reset();
        assert!(!delayed.validates_players(rounds.generation(), &players, Some(live(1, 43)), Some(live(0, 42))));
    }

    #[test]
    fn delayed_damage_excludes_self_fall_non_finite_and_zero_damage() {
        assert!(delayed_damage_eligible(1, 2, 2, 4.0));
        assert!(!delayed_damage_eligible(1, 1, 2, 4.0));
        assert!(!delayed_damage_eligible(1, 2, 32, 4.0));
        assert!(!delayed_damage_eligible(1, 2, 2, 0.0));
        assert!(!delayed_damage_eligible(1, 2, 2, f32::INFINITY));
    }

    #[test]
    fn headshot_rules_prefer_reported_head_and_body_groups_over_the_view_trace() {
        let mut damage = Damage {
            victim: 42,
            attacker: 43,
            inflictor: 43,
            weapon_kind: 1,
            hit_group: 1,
            traced_head: false,
            amount: 50.0,
            damage_type: 2,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        assert!(damage.is_head_hit(true));
        assert!(!damage.is_head_hit(false));
        damage.hit_group = 2;
        assert!(!damage.is_head_hit(true));
        for kind in [2, 3] {
            damage.weapon_kind = kind;
            damage.hit_group = 1;
            assert!(damage.is_head_hit(true));
            damage.traced_head = true;
            damage.hit_group = 2;
            assert!(!damage.is_head_hit(true));
            damage.hit_group = -1;
            assert!(damage.is_head_hit(true));
            damage.traced_head = false;
        }
        damage.weapon_kind = 0;
        damage.hit_group = 1;
        assert!(damage.is_head_hit(true));
        damage.hit_group = -1;
        assert!(!damage.is_head_hit(true));
    }

    #[test]
    fn classic_headshot_modes_allow_native_self_attributed_fall_without_scaling() {
        let mut damage = Damage {
            victim: 42,
            attacker: 42,
            inflictor: 42,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount: 450.0,
            damage_type: 32,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        let (action, special, mark) = damage.headshot_policy(Headshots::Only, true, true);
        assert_eq!((action, special, mark), (0, 1.0, false));
        assert_eq!(special, 1.0);
        assert_eq!(damage.headshot_policy(Headshots::Only, true, false).0, 1);
        damage.damage_type = 2;
        damage.weapon_kind = 1;
        damage.hit_group = 2;
        assert_eq!(damage.headshot_policy(Headshots::Only, true, true).0, 1);
        damage.hit_group = 1;
        assert_eq!(damage.headshot_policy(Headshots::Only, true, true), (0, 1.0, true));
    }

    static HAS_HOOK: AtomicU32 = AtomicU32::new(1);
    static HOOK_RESULT: AtomicU32 = AtomicU32::new(1);
    static HOOK_CALLS: AtomicU32 = AtomicU32::new(0);
    static UNHOOK_CALLS: AtomicU32 = AtomicU32::new(0);
    static ENTITY_HAS_CALLS: AtomicU32 = AtomicU32::new(0);
    static ENTITY_HOOK_CALLS: AtomicU32 = AtomicU32::new(0);
    static ENTITY_UNHOOK_CALLS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn damage_callback(
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: bool,
        _: f32,
        _: u32,
        _: &mut f32,
        _: &mut bool,
        _: i32,
        _: bool,
    ) -> i32 {
        0
    }
    unsafe extern "C" fn has_damage_hook() -> bool {
        HAS_HOOK.load(Ordering::Relaxed) != 0
    }
    unsafe extern "C" fn hook_damage(_: DamagePreCallback) -> bool {
        HOOK_CALLS.fetch_add(1, Ordering::Relaxed);
        HOOK_RESULT.load(Ordering::Relaxed) != 0
    }
    unsafe extern "C" fn unhook_damage(_: DamagePreCallback) -> bool {
        UNHOOK_CALLS.fetch_add(1, Ordering::Relaxed);
        true
    }
    unsafe extern "C" fn has_entity_damage_hook() -> bool {
        ENTITY_HAS_CALLS.fetch_add(1, Ordering::Relaxed);
        true
    }
    unsafe extern "C" fn hook_entity_damage(_: crate::imomoe_native_base::EntityDamagePreCallback) -> bool {
        ENTITY_HOOK_CALLS.fetch_add(1, Ordering::Relaxed);
        true
    }
    unsafe extern "C" fn unhook_entity_damage(_: crate::imomoe_native_base::EntityDamagePreCallback) -> bool {
        ENTITY_UNHOOK_CALLS.fetch_add(1, Ordering::Relaxed);
        true
    }

    #[test]
    fn entity_bridge_treats_missing_post_060_imports_as_optional() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        ENTITY_HAS_CALLS.store(0, Ordering::Relaxed);
        ENTITY_HOOK_CALLS.store(0, Ordering::Relaxed);
        ENTITY_UNHOOK_CALLS.store(0, Ordering::Relaxed);

        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre = Some(has_entity_damage_hook);
            crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre = Some(hook_entity_damage);
            crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre = Some(unhook_entity_damage);
        }

        // Native 0.6.0 providers predating this optional bridge expose none of
        // these three imports. Startup still subscribes this bridge when no
        // chicken capability is configured, so absence must be a clean no-op.
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre = None;
        }
        assert!(EntityBridge::subscribe(entity_damage_callback).0.is_none());
        assert_eq!(ENTITY_HAS_CALLS.load(Ordering::Relaxed), 0);
        assert_eq!(ENTITY_HOOK_CALLS.load(Ordering::Relaxed), 0);
        assert_eq!(ENTITY_UNHOOK_CALLS.load(Ordering::Relaxed), 0);

        // Partial compatibility is unsafe too: never call Has/Hook/Unhook
        // unless the complete optional surface is imported.
        for missing in 0..3 {
            unsafe {
                crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre = Some(has_entity_damage_hook);
                crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre = Some(hook_entity_damage);
                crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre = Some(unhook_entity_damage);
                match missing {
                    0 => crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre = None,
                    1 => crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre = None,
                    _ => crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre = None,
                }
            }
            assert!(EntityBridge::subscribe(entity_damage_callback).0.is_none());
        }
        assert_eq!(ENTITY_HAS_CALLS.load(Ordering::Relaxed), 0);
        assert_eq!(ENTITY_HOOK_CALLS.load(Ordering::Relaxed), 0);
        assert_eq!(ENTITY_UNHOOK_CALLS.load(Ordering::Relaxed), 0);

        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_HasEntityTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_HookEntityTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_UnhookEntityTakeDamagePre = None;
        }
    }

    unsafe extern "C" fn entity_damage_callback(_: i32, _: i32, _: i32, _: i32, _: f32, _: u32, _: bool) -> i32 {
        0
    }

    #[test]
    fn bridge_requires_native_capability_and_owns_successful_subscription() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        HOOK_CALLS.store(0, Ordering::Relaxed);
        UNHOOK_CALLS.store(0, Ordering::Relaxed);
        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_HasPlayerTakeDamagePre = Some(has_damage_hook);
            crate::imomoe_native_base::__imomoe_native_base_HookPlayerTakeDamagePre = Some(hook_damage);
            crate::imomoe_native_base::__imomoe_native_base_UnhookPlayerTakeDamagePre = Some(unhook_damage);
        }

        HAS_HOOK.store(0, Ordering::Relaxed);
        assert!(Bridge::subscribe(damage_callback).is_none());
        assert_eq!(HOOK_CALLS.load(Ordering::Relaxed), 0);

        HAS_HOOK.store(1, Ordering::Relaxed);
        HOOK_RESULT.store(0, Ordering::Relaxed);
        assert!(Bridge::subscribe(damage_callback).is_none());
        assert_eq!(HOOK_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(UNHOOK_CALLS.load(Ordering::Relaxed), 0);

        HOOK_RESULT.store(1, Ordering::Relaxed);
        let bridge = Bridge::subscribe(damage_callback).unwrap();
        assert_eq!(HOOK_CALLS.load(Ordering::Relaxed), 2);
        assert!(bridge.unsubscribe());
        assert_eq!(UNHOOK_CALLS.load(Ordering::Relaxed), 1);

        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_HasPlayerTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_HookPlayerTakeDamagePre = None;
            crate::imomoe_native_base::__imomoe_native_base_UnhookPlayerTakeDamagePre = None;
        }
    }

    #[test]
    fn real_head_contacts_are_marked_in_normal_without_the_only_multiplier() {
        for (weapon_kind, hit_group, traced_head, damage_type, only_scale) in [
            (1, 1, false, DMG_BULLET, 1.0),
            (2, 0, true, DMG_SLASH, 1.5),
            (3, 1, false, 0, 1.5),
            (0, 1, false, 0, 1.0), // Standard grenade contact confirmed at the head hitbox.
        ] {
            let mut hit = Damage {
                victim: 42,
                attacker: 43,
                inflictor: 43,
                weapon_kind,
                hit_group,
                traced_head,
                amount: 50.0,
                damage_type,
                weapon: -1,
                weapon_class: None,
                skip_plugin_rules: false,
            };
            assert!(hit.has_head_contact());
            assert_eq!(hit.headshot_policy(Headshots::Normal, true, true), (0, 1.0, true));
            assert_eq!(hit.headshot_policy(Headshots::Only, true, true), (0, only_scale, true));
            assert_eq!(hit.headshot_policy(Headshots::Disabled, true, true), (1, 1.0, false));
            assert_eq!(hit.headshot_policy(Headshots::Only, false, true), (0, 1.0, false));
            hit.hit_group = 2;
            assert!(!hit.has_head_contact());
            assert_eq!(hit.headshot_policy(Headshots::Normal, true, true), (0, 1.0, false));
            assert_eq!(hit.headshot_policy(Headshots::Only, true, true), (1, 1.0, false));
            assert_eq!(hit.headshot_policy(Headshots::Disabled, true, true), (0, 1.0, false));
        }
    }

    #[test]
    fn throwing_knife_headshots_do_not_stack_melee_taser_multiplier_in_headshots_only() {
        let hit = Damage {
            victim: 42,
            attacker: 43,
            inflictor: 44,
            weapon_kind: 2,
            hit_group: 1,
            traced_head: true,
            amount: 250.0,
            damage_type: DMG_SLASH,
            weapon: -1,
            weapon_class: Some(crate::projectiles::KNIFE_WEAPON_CLASS.into()),
            skip_plugin_rules: false,
        };
        assert_eq!(hit.headshot_policy(Headshots::Normal, true, true), (0, 1.0, true));
        assert_eq!(hit.headshot_policy(Headshots::Only, true, true), (0, 1.0, true));
        assert_eq!(hit.headshot_policy(Headshots::Disabled, true, true), (1, 1.0, false));
    }

    #[test]
    fn presentation_headshot_flag_does_not_establish_head_contact() {
        let mut hit = Damage {
            victim: 42,
            attacker: 43,
            inflictor: 43,
            weapon_kind: 1,
            hit_group: 1,
            traced_head: false,
            amount: 50.0,
            damage_type: DMG_BULLET | DMG_HEADSHOT,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        assert!(!hit.has_head_contact());
        hit.traced_head = true;
        assert!(hit.has_head_contact());
        hit.skip_plugin_rules = true;
        assert!(!hit.has_head_contact());
    }

    #[test]
    fn headshot_only_blocks_native_and_afterburn_fire_but_keeps_unattributed_blasts() {
        let damage = |damage_type| Damage {
            victim: 10,
            attacker: -1,
            inflictor: 20,
            weapon_kind: 0,
            hit_group: 1,
            traced_head: true,
            amount: 8.0,
            damage_type,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        // Both the native inferno and a product-owned entityflame arrive through
        // this headshot-only decision with DMG_BURN; neither needs an attacker.
        assert_eq!(damage(DMG_BURN).headshot_policy(Headshots::Only, false, true), (1, 1.0, false));
        assert_eq!(damage(DMG_BURN).headshot_policy(Headshots::Only, true, true), (1, 1.0, false));
        assert_eq!(damage(DMG_BLAST).headshot_policy(Headshots::Only, false, true), (0, 1.0, false));
        for indirect in [DMG_BURN, DMG_BLAST, DMG_FALL] {
            assert_eq!(damage(indirect).headshot_policy(Headshots::Normal, true, true), (0, 1.0, false));
        }
    }
}
