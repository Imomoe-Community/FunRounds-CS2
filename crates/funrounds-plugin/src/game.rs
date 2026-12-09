// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    imomoe_native_base, s2sdk,
};
use plugify::Str;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LivePlayer {
    pub slot: i32,
    pub controller_handle: i32,
    pub pawn_handle: i32,
}

/// Source 2 recovers a reduced velocity modifier toward one at 0.4/s.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VelocityWrite {
    pub value: f32,
    pub at: f64,
}

impl VelocityWrite {
    pub fn owns(self, actual: f32, now: f64) -> bool {
        let recovered = if self.value < 1.0 {
            (f64::from(self.value) + (now - self.at).max(0.0) * 0.4).min(1.0) as f32
        } else {
            self.value
        };
        actual == self.value || (actual - recovered).abs() <= 0.000_01
    }
}

pub(crate) fn player_name(slot: i32) -> String {
    if let Some(get) = unsafe { s2sdk::__s2sdk_GetClientName } {
        let display = unsafe { get(slot) }
            .as_str()
            .chars()
            .filter(|ch| !ch.is_control() && !matches!(ch, '\u{2028}' | '\u{2029}'))
            .collect::<String>();
        if !display.trim().is_empty() {
            return display;
        }
    }
    format!("#{slot}")
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct DamagePlayers {
    pub victim: Option<LivePlayer>,
    pub attacker: Option<LivePlayer>,
}

impl DamagePlayers {
    pub fn resolve(victim: i32, attacker: i32) -> Self {
        let victim_pointer = s2sdk::EntHandleToEntPointer(victim);
        let attacker_pointer = if attacker == victim {
            victim_pointer
        } else {
            s2sdk::EntHandleToEntPointer(attacker)
        };
        let candidates = (0..s2sdk::GetMaxClients()).filter_map(|slot| {
            if !s2sdk::IsClientInGame(slot) {
                return None;
            }
            let controller = s2sdk::PlayerSlotToEntHandle(slot);
            let pawn = s2sdk::GetClientPawn(slot);
            // Target pointers are only a filter. Confirm the full live pawn
            // handle below before attributing damage or reading its schema.
            if pawn == 0 || (controller != victim && controller != attacker && pawn != victim_pointer && pawn != attacker_pointer) {
                return None;
            }
            LivePlayer::from_slot_handles(slot, controller, pawn)
        });
        Self::from_players(victim, attacker, candidates, |player| {
            let pawn = if player.pawn_handle == victim {
                victim_pointer
            } else {
                attacker_pointer
            };
            LivePlayer::controller_at_pawn(pawn) == Some(player.controller_handle)
        })
    }

    fn from_players(victim: i32, attacker: i32, players: impl Iterator<Item = LivePlayer>, owns_pawn: impl Fn(LivePlayer) -> bool) -> Self {
        let mut result = Self::default();
        for player in players {
            // BOT takeover can leave multiple controllers pointing at one pawn.
            // Explicit controller attribution remains valid even for a dead source.
            let pawn_matches = (player.pawn_handle == victim || player.pawn_handle == attacker) && owns_pawn(player);
            if player.controller_handle == victim || (player.pawn_handle == victim && pawn_matches) {
                result.victim = Some(player);
            }
            if player.controller_handle == attacker || (player.pawn_handle == attacker && pawn_matches) {
                result.attacker = Some(player);
            }
            if result.victim.is_some() && result.attacker.is_some() {
                break;
            }
        }
        result
    }
}

pub(crate) fn entity_handles(classname: &str) -> Vec<i32> {
    let mut handles = Vec::new();
    let mut current = s2sdk::GetFirstActiveEntity();
    while s2sdk::IsValidEntHandle(current) {
        if s2sdk::GetEntityClassname(current).as_str() == classname {
            handles.push(current);
        }
        current = s2sdk::GetNextActiveEntity(current);
    }
    handles
}

// Callers have already matched the live player to their tracked identity.
// S2SDK returns an empty array both for an empty inventory and absent weapon services.
pub(crate) fn weapon_inventory(player: LivePlayer) -> Option<plugify::Arr<i32>> {
    let class = Str::from_str("CBasePlayerPawn");
    let field = Str::from_str("m_pWeaponServices");
    if s2sdk::GetSchemaOffset(&class, &field) < 0 {
        return None;
    }
    let pawn = live_entity_pointer(player.pawn_handle)?;
    let services = s2sdk::GetEntSchema2(pawn, &class, &field, 0);
    (services != 0).then(|| s2sdk::GetClientWeapons(player.slot))
}

pub(crate) fn live_entity_pointer(handle: i32) -> Option<usize> {
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let p = s2sdk::EntHandleToEntPointer(handle);
    (p != 0 && s2sdk::EntPointerToEntHandle(p) == handle).then_some(p)
}

/// Check liveness by exact entity handle even while neither controller has a forward link.
pub(crate) fn pawn_is_living(handle: i32) -> bool {
    live_entity_pointer(handle).is_some_and(|pawn| living_player_pawn(handle, pawn))
}

fn living_player_pawn(handle: i32, pawn: usize) -> bool {
    let class = Str::from_str("CBaseEntity");
    let field = Str::from_str("m_lifeState");
    s2sdk::GetEntityClassname(handle).as_str() == "player"
        && s2sdk::GetSchemaOffset(&class, &field) >= 0
        && s2sdk::GetEntSchema2(pawn, &class, &field, 0) == 0
}

// Flags_t::FL_FROZEN in the paired SDK. The caller keeps the full pawn handle
// and owns only this bit, never a snapshot of the other flags.
pub(crate) const FROZEN_VIEW: i64 = 1 << 5;
const FLAGS_CLASS: &str = "CBaseEntity";
const FLAGS_FIELD: &str = "m_fFlags";

#[derive(Default)]
pub(crate) struct FrozenView(bool);

impl FrozenView {
    pub(crate) fn active(pawn: i32) -> Option<bool> {
        live_entity_pointer(pawn).map(|ptr| Self::flags(ptr) & FROZEN_VIEW != 0)
    }

    pub(crate) fn acquire(&mut self, pawn: i32) -> Result<(), &'static str> {
        let ptr = live_entity_pointer(pawn).ok_or("freeze view pawn expired")?;
        let flags = Self::flags(ptr);
        if flags & FROZEN_VIEW == 0 {
            self.0 = true;
            Self::write(ptr, flags | FROZEN_VIEW)?;
        }
        Ok(())
    }

    pub(crate) fn restore(&mut self, pawn: i32) -> Result<(), &'static str> {
        if self.0
            && let Some(ptr) = live_entity_pointer(pawn)
        {
            let flags = Self::flags(ptr);
            if flags & FROZEN_VIEW != 0 {
                Self::write(ptr, flags & !FROZEN_VIEW)?;
            }
        }
        self.0 = false;
        Ok(())
    }

    fn flags(ptr: usize) -> i64 {
        s2sdk::GetEntSchema2(ptr, &Str::from_str(FLAGS_CLASS), &Str::from_str(FLAGS_FIELD), 0)
    }

    fn write(ptr: usize, flags: i64) -> Result<(), &'static str> {
        s2sdk::SetEntSchema2(ptr, &Str::from_str(FLAGS_CLASS), &Str::from_str(FLAGS_FIELD), flags, true, 0);
        if Self::flags(ptr) & FROZEN_VIEW == flags & FROZEN_VIEW {
            Ok(())
        } else {
            Err("could not write the pawn's frozen view bit")
        }
    }
}

pub(crate) fn engine_removal_acknowledged(handle: i32) -> bool {
    if !s2sdk::IsValidEntHandle(handle) {
        return true;
    }
    let Some(offset) = (unsafe { s2sdk::__s2sdk_GetSchemaOffset }) else {
        return false;
    };
    if unsafe { offset(&Str::from_str("CEntityInstance"), &Str::from_str("m_pEntity")) } < 0
        || unsafe { offset(&Str::from_str("CEntityIdentity"), &Str::from_str("m_flags")) } < 0
    {
        return false;
    }
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if entity == 0 {
        return false;
    }
    let identity = s2sdk::GetEntSchema2(entity, &Str::from_str("CEntityInstance"), &Str::from_str("m_pEntity"), 0) as usize;
    if identity == 0 {
        return false;
    }
    let flags = s2sdk::GetEntSchema2(identity, &Str::from_str("CEntityIdentity"), &Str::from_str("m_flags"), 0);
    // Kill queues native deletion; the same full handle can survive until a later frame.
    flags & (1 << 9) != 0 && s2sdk::IsValidEntHandle(handle) && s2sdk::EntHandleToEntPointer(handle) == entity
}

impl LivePlayer {
    pub(crate) fn add_health(self, amount: i32) -> i32 {
        let current = s2sdk::GetClientHealth(self.slot);
        let target = funrounds_core::capped_growth(current, i64::from(current) + i64::from(amount), funrounds_core::MAX_SETTLED_HEALTH);
        s2sdk::SetClientHealth(self.slot, target);
        target
    }

    fn item_services(self) -> Result<usize, String> {
        if Self::resolve(self.slot) != Some(self) {
            return Err("player identity changed before helmet access".into());
        }
        let class = Str::from_str("CBasePlayerPawn");
        let field = Str::from_str("m_pItemServices");
        if s2sdk::GetSchemaOffset(&class, &field) < 0
            || s2sdk::GetSchemaOffset(&Str::from_str("CCSPlayer_ItemServices"), &Str::from_str("m_bHasHelmet")) < 0
        {
            return Err("helmet schema unavailable".into());
        }
        let pawn = s2sdk::EntHandleToEntPointer(self.pawn_handle);
        let services = s2sdk::GetEntSchema2(pawn, &class, &field, 0) as usize;
        if services == 0 {
            Err("player item services unavailable".into())
        } else {
            Ok(services)
        }
    }

    pub fn helmet(self) -> Result<bool, String> {
        Ok(s2sdk::GetEntSchema2(
            self.item_services()?,
            &Str::from_str("CCSPlayer_ItemServices"),
            &Str::from_str("m_bHasHelmet"),
            0,
        ) != 0)
    }

    pub fn set_helmet(self, helmet: bool) -> Result<(), String> {
        s2sdk::SetEntSchema2(
            self.item_services()?,
            &Str::from_str("CCSPlayer_ItemServices"),
            &Str::from_str("m_bHasHelmet"),
            i64::from(helmet),
            true,
            0,
        );
        Ok(())
    }

    // Call only on the game thread. Keep handles rather than borrowed engine pointers.
    pub fn resolve(slot: i32) -> Option<Self> {
        if !Self::slot_in_game(slot) {
            return None;
        }
        if s2sdk::IsClientAlive(slot) {
            return Self::resolve_handles(slot).map(|(player, _)| player);
        }
        // IsClientAlive follows m_hPlayerPawn, while GetClientPawn/Health follow
        // current m_hPawn. A post-match unspawned pawn can still have positive HP;
        // takeover requires a live pawn owned by this exact slot controller.
        if s2sdk::GetClientHealth(slot) <= 0 {
            return None;
        }
        let (player, pawn) = Self::resolve_handles(slot)?;
        (living_player_pawn(player.pawn_handle, pawn) && Self::controller_at_pawn(pawn) == Some(player.controller_handle)).then_some(player)
    }

    // Death cleanup needs the current pawn identity without treating a dead player as active.
    pub fn resolve_present(slot: i32) -> Option<Self> {
        if !Self::slot_in_game(slot) {
            return None;
        }
        Self::resolve_handles(slot).map(|(player, _)| player)
    }

    /// Live interaction callbacks carry a pawn, not a controller. During BOT takeover,
    /// stale slots may still expose that pawn, so its reverse controller link decides ownership.
    pub(crate) fn resolve_pawn_owner(pawn_handle: i32) -> Option<Self> {
        let pawn = live_entity_pointer(pawn_handle)?;
        let mut slots = (0..s2sdk::GetMaxClients())
            .filter(|&slot| s2sdk::IsClientInGame(slot) && s2sdk::GetClientPawn(slot) == pawn)
            .peekable();
        // Callers may pass arbitrary entities (e.g. from damage). Match an
        // actual slot's current pawn before reading CBasePlayerPawn schema.
        slots.peek()?;
        let controller_handle = Self::controller_at_pawn(pawn)?;
        let slot = slots.find(|&slot| s2sdk::PlayerSlotToEntHandle(slot) == controller_handle)?;
        let player = Self {
            slot,
            controller_handle,
            pawn_handle,
        };
        (s2sdk::IsClientAlive(slot) || (s2sdk::GetClientHealth(slot) > 0 && living_player_pawn(player.pawn_handle, pawn))).then_some(player)
    }

    fn slot_in_game(slot: i32) -> bool {
        slot >= 0 && slot < s2sdk::GetMaxClients() && s2sdk::IsClientInGame(slot)
    }

    fn resolve_handles(slot: i32) -> Option<(Self, usize)> {
        let controller_handle = s2sdk::PlayerSlotToEntHandle(slot);
        let pawn = s2sdk::GetClientPawn(slot);
        Some((Self::from_slot_handles(slot, controller_handle, pawn)?, pawn))
    }

    fn from_slot_handles(slot: i32, controller_handle: i32, pawn: usize) -> Option<Self> {
        if pawn == 0 || !s2sdk::IsValidEntHandle(controller_handle) {
            return None;
        }
        let pawn_handle = s2sdk::EntPointerToEntHandle(pawn);
        if !s2sdk::IsValidEntHandle(pawn_handle) || s2sdk::EntHandleToEntPointer(pawn_handle) != pawn {
            return None;
        }
        Some(Self {
            slot,
            controller_handle,
            pawn_handle,
        })
    }

    pub fn pawn_controller(self) -> Option<i32> {
        self.pawn_controller_handle().filter(|&controller| controller == self.controller_handle)
    }

    pub(crate) fn pawn_controller_handle(self) -> Option<i32> {
        if !Self::slot_in_game(self.slot) {
            return None;
        }
        let (player, pawn) = Self::resolve_handles(self.slot)?;
        if player != self {
            return None;
        }
        Self::controller_at_pawn(pawn)
    }

    fn controller_at_pawn(pawn: usize) -> Option<i32> {
        let class = Str::from_str("CBasePlayerPawn");
        let field = Str::from_str("m_hController");
        if s2sdk::GetSchemaOffset(&class, &field) < 0 {
            return None;
        }
        let controller = s2sdk::GetEntSchemaEnt2(pawn, &class, &field, 0);
        s2sdk::IsValidEntHandle(controller).then_some(controller)
    }
}

pub fn bot_takeover_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetClientHealth, __s2sdk_GetEntityClassname,
        __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetClientPawn, __s2sdk_IsValidEntHandle,
        __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2, __s2sdk_GetSchemaOffset,
    );
    probe.schema("CBaseEntity", "m_lifeState");
    probe.schema("CBasePlayerPawn", "m_hController");
    probe
}

pub fn warmup() -> Option<bool> {
    let rules = s2sdk::GetGameRules();
    let class = Str::from_str("CCSGameRules");
    let field = Str::from_str("m_bWarmupPeriod");
    if rules == 0 || s2sdk::GetSchemaOffset(&class, &field) < 0 {
        return None;
    }
    Some(s2sdk::GetEntSchema2(rules, &class, &field, 0) != 0)
}

pub fn round_duration() -> Result<f32, String> {
    let rules = s2sdk::GetGameRules();
    let class = Str::from_str("CCSGameRules");
    let field = Str::from_str("m_iRoundTime");
    if rules == 0 || s2sdk::GetSchemaOffset(&class, &field) < 0 {
        return Err("effective round duration unavailable".into());
    }
    let seconds = s2sdk::GetEntSchema2(rules, &class, &field, 0);
    if seconds <= 0 {
        return Err("effective round duration must be positive".into());
    }
    Ok(seconds as f32)
}

pub fn team_score_probe() -> crate::capability::Probe {
    let mut probe = crate::capability::Probe::default();
    let finish = unsafe { imomoe_native_base::__imomoe_native_base_FinishNativeTeamRound };
    probe.require(
        finish.is_some() && unsafe { imomoe_native_base::__imomoe_native_base_HasNativeRoundScoreSupport.is_some_and(|query| query()) },
        "native:team-round settlement",
    );
    probe.schema("CTeam", "m_iScore");
    probe.schema("CBaseEntity", "m_iTeamNum");
    probe
}

fn winning_team(reason: s2sdk::CSRoundEndReason) -> Option<i32> {
    match reason {
        s2sdk::CSRoundEndReason::TerroristWin => Some(2),
        s2sdk::CSRoundEndReason::CTWin => Some(3),
        _ => None,
    }
}

pub fn finish_team_round(reason: s2sdk::CSRoundEndReason) -> Result<(), String> {
    const RESTART_DELAY: f32 = 3.0;
    let Some(team) = winning_team(reason) else {
        s2sdk::TerminateRound(RESTART_DELAY, reason);
        return Ok(());
    };
    // TerminateRound alone announces a win without advancing the native score or round.
    if !unsafe { imomoe_native_base::__imomoe_native_base_FinishNativeTeamRound.is_some_and(|finish| finish(team, RESTART_DELAY)) } {
        return Err(format!("native round settlement unavailable for team={team}"));
    }
    for handle in entity_handles("cs_team_manager") {
        let pointer = s2sdk::EntHandleToEntPointer(handle);
        if s2sdk::GetEntSchema2(pointer, &Str::from_str("CBaseEntity"), &Str::from_str("m_iTeamNum"), 0) != i64::from(team) {
            continue;
        }
        let score = s2sdk::GetEntSchema2(pointer, &Str::from_str("CTeam"), &Str::from_str("m_iScore"), 0);
        crate::logging::emit!(Info, "round", "native round win team={team} score={score}");
        break;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_participants_resolve_controller_or_pawn_once_including_self_damage() {
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x80001002_u32 as i32,
            pawn_handle: 0x81002002_u32 as i32,
        };
        let attacker = LivePlayer {
            slot: 5,
            controller_handle: 0x80001005_u32 as i32,
            pawn_handle: 0x81002005_u32 as i32,
        };
        let mut visited = Vec::new();
        let players = DamagePlayers::from_players(
            victim.controller_handle,
            attacker.pawn_handle,
            [attacker, victim, victim].into_iter().inspect(|player| visited.push(player.slot)),
            |_| true,
        );
        assert_eq!(
            players,
            DamagePlayers {
                victim: Some(victim),
                attacker: Some(attacker)
            }
        );
        assert_eq!(visited, [5, 2]);
        let players = DamagePlayers::from_players(victim.pawn_handle, victim.controller_handle, [victim].into_iter(), |_| true);
        assert_eq!(players.victim, players.attacker);
        assert_eq!(players.victim, Some(victim));
    }

    #[test]
    fn damage_attribution_accepts_present_dead_players_but_not_old_reused_slot_handles() {
        let present = LivePlayer {
            slot: 2,
            controller_handle: 0x21002,
            pawn_handle: 0x22002,
        };
        // The input is resolve_present, deliberately independent of alive state.
        assert_eq!(
            DamagePlayers::from_players(present.pawn_handle, present.controller_handle, [present].into_iter(), |_| true).attacker,
            Some(present)
        );
        let previous = LivePlayer {
            controller_handle: 0x11002,
            pawn_handle: 0x12002,
            ..present
        };
        let players = DamagePlayers::from_players(present.pawn_handle, previous.controller_handle, [present].into_iter(), |_| true);
        assert_eq!(players.victim, Some(present));
        assert_eq!(players.attacker, None);
        assert_eq!(
            DamagePlayers::from_players(-1, previous.pawn_handle, [present].into_iter(), |_| true),
            DamagePlayers::default()
        );
    }

    #[test]
    fn damage_attribution_uses_the_pawns_owner_not_takeover_alias_order() {
        let human = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        };
        let bot = LivePlayer {
            slot: 5,
            controller_handle: 105,
            pawn_handle: 200,
        };
        let other = LivePlayer {
            slot: 6,
            controller_handle: 106,
            pawn_handle: 300,
        };
        for players in [[human, bot, other], [bot, human, other], [other, bot, human]] {
            let owns_pawn = |player: LivePlayer| player != bot;
            let damage = DamagePlayers::from_players(200, 300, players.into_iter(), owns_pawn);
            assert_eq!(damage.victim, Some(human));
            assert_eq!(damage.attacker, Some(other));
            let damage = DamagePlayers::from_players(200, 200, players.into_iter(), owns_pawn);
            assert_eq!(damage.victim, Some(human));
            assert_eq!(damage.attacker, Some(human));
            // A controller supplied by the engine is still an explicit source.
            assert_eq!(DamagePlayers::from_players(200, 105, players.into_iter(), owns_pawn).attacker, Some(bot));
        }
    }

    #[test]
    fn native_round_score_counts_wins_not_team_kills() {
        assert_eq!(winning_team(s2sdk::CSRoundEndReason::TerroristWin), Some(2));
        assert_eq!(winning_team(s2sdk::CSRoundEndReason::CTWin), Some(3));
        assert_eq!(winning_team(s2sdk::CSRoundEndReason::Draw), None);
    }
}

#[cfg(test)]
mod removal_tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Scene {
        removed: bool,
        marked: bool,
        retained: bool,
        transfer: bool,
        missing_schema: bool,
        pointer_changed: bool,
        reads: usize,
        owner: i32,
        removes: usize,
    }
    thread_local! { static SCENE: RefCell<Scene> = RefCell::default(); }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        SCENE.with(|state| handle != 30 || !state.borrow().removed)
    }
    unsafe extern "C" fn pointer(handle: i32) -> usize {
        SCENE.with(|state| {
            let mut state = state.borrow_mut();
            if handle == 30 {
                state.reads += 1;
                if state.pointer_changed && state.reads > 1 {
                    return 99;
                }
            }
            handle as usize
        })
    }
    unsafe extern "C" fn offset(_: &Str, _: &Str) -> i32 {
        SCENE.with(|state| if state.borrow().missing_schema { -1 } else { 0 })
    }
    unsafe extern "C" fn schema(_: usize, _: &Str, field: &Str, _: i32) -> i64 {
        if field.as_str() == "m_pEntity" {
            40
        } else {
            SCENE.with(|state| if state.borrow().marked { 1 << 9 } else { 0 })
        }
    }
    unsafe extern "C" fn max_clients() -> i32 {
        1
    }
    unsafe extern "C" fn present(_: i32) -> bool {
        true
    }
    unsafe extern "C" fn controller(_: i32) -> i32 {
        10
    }
    unsafe extern "C" fn pawn(_: i32) -> usize {
        20
    }
    unsafe extern "C" fn handle(pointer: usize) -> i32 {
        pointer as i32
    }
    unsafe extern "C" fn classname(_: i32) -> Str {
        Str::from_str("weapon_c4")
    }
    unsafe extern "C" fn owner(_: i32) -> i32 {
        SCENE.with(|state| state.borrow().owner)
    }
    unsafe extern "C" fn weapons(_: i32) -> plugify::Arr<i32> {
        SCENE.with(|state| plugify::Arr::from(if state.borrow().retained { vec![30] } else { vec![] }))
    }
    unsafe extern "C" fn detach(_: i32, _: i32) {
        SCENE.with(|state| {
            let mut state = state.borrow_mut();
            state.owner = if state.transfer { 50 } else { -1 };
        });
    }
    unsafe extern "C" fn remove(_: i32) {
        SCENE.with(|state| state.borrow_mut().removes += 1);
    }

    #[test]
    fn deletion_acknowledgement_requires_invalid_or_marked_same_full_handle() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(schema);
        }
        for (scene, expected) in [
            (
                Scene {
                    removed: true,
                    ..Scene::default()
                },
                true,
            ),
            (
                Scene {
                    marked: true,
                    ..Scene::default()
                },
                true,
            ),
            (Scene::default(), false),
            (
                Scene {
                    marked: true,
                    missing_schema: true,
                    ..Scene::default()
                },
                false,
            ),
            (
                Scene {
                    marked: true,
                    pointer_changed: true,
                    ..Scene::default()
                },
                false,
            ),
        ] {
            SCENE.set(scene);
            assert_eq!(engine_removal_acknowledged(30), expected);
        }
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_GetSchemaOffset = None;
            s2sdk::__s2sdk_GetEntSchema2 = None;
        }
    }

    #[test]
    fn c4_cleanup_rejects_retained_inventory_and_transferred_ownership() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(pointer);
            s2sdk::__s2sdk_GetSchemaOffset = Some(offset);
            s2sdk::__s2sdk_GetEntSchema2 = Some(schema);
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(present);
            s2sdk::__s2sdk_IsClientAlive = Some(present);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
            s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(handle);
            s2sdk::__s2sdk_GetEntityClassname = Some(classname);
            s2sdk::__s2sdk_GetEntityOwner = Some(owner);
            s2sdk::__s2sdk_GetClientWeapons = Some(weapons);
            s2sdk::__s2sdk_RemoveWeapon = Some(detach);
            s2sdk::__s2sdk_RemoveEntity = Some(remove);
        }
        let player = LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        for (scene, success, removes) in [
            (
                Scene {
                    owner: 20,
                    marked: true,
                    ..Scene::default()
                },
                true,
                1,
            ),
            (
                Scene {
                    owner: 20,
                    ..Scene::default()
                },
                false,
                1,
            ),
            (
                Scene {
                    owner: 20,
                    marked: true,
                    retained: true,
                    ..Scene::default()
                },
                false,
                0,
            ),
            (
                Scene {
                    owner: 50,
                    ..Scene::default()
                },
                false,
                0,
            ),
            (
                Scene {
                    owner: 20,
                    transfer: true,
                    ..Scene::default()
                },
                false,
                0,
            ),
        ] {
            SCENE.set(scene);
            assert_eq!(crate::runtime::suicide::remove_native_c4(player, &[30]).is_ok(), success);
            SCENE.with(|state| assert_eq!(state.borrow().removes, removes));
        }
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_GetSchemaOffset = None;
            s2sdk::__s2sdk_GetEntSchema2 = None;
            s2sdk::__s2sdk_GetMaxClients = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsClientAlive = None;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            s2sdk::__s2sdk_GetClientPawn = None;
            s2sdk::__s2sdk_EntPointerToEntHandle = None;
            s2sdk::__s2sdk_GetEntityClassname = None;
            s2sdk::__s2sdk_GetEntityOwner = None;
            s2sdk::__s2sdk_GetClientWeapons = None;
            s2sdk::__s2sdk_RemoveWeapon = None;
            s2sdk::__s2sdk_RemoveEntity = None;
        }
    }
}
