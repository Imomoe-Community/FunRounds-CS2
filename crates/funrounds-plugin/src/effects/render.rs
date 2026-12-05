// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    fault::{Fault, Mechanism},
    game::LivePlayer,
    s2sdk,
};
use funrounds_core::{PlayerIdentity, RoundGeneration};
use plugify::Str;
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

const MODEL_CLASS: &str = "CBaseModelEntity";
const COLOR_FIELD: &str = "m_clrRender";
const MODE_FIELD: &str = "m_nRenderMode";
const COMBAT_CHARACTER: &str = "CBaseCombatCharacter";
const WEARABLES: &str = "m_hMyWearables";
const TRANSLUCENT_MODE: u8 = 4;
pub(super) const TRANSLUCENT_ALPHA: u8 = 127;

#[derive(Clone, Copy)]
struct RenderSnapshot {
    mode: u8,
    alpha: u8,
}

#[derive(Clone, Copy)]
struct OwnedRender {
    snapshot: RenderSnapshot,
    last_alpha: u8,
    applied: bool,
}

#[derive(Clone, Copy)]
struct RenderValues {
    mode: u8,
    color: u32,
}

pub(crate) struct BodyRender {
    pub(super) pawn: i32,
    owned: OwnedRender,
}

impl BodyRender {
    pub(super) fn capture_hidden(pawn: i32) -> Result<Self, String> {
        Ok(Self {
            pawn,
            owned: OwnedRender::capture(pawn, |_| Some(0))?,
        })
    }

    pub(super) fn hide(&mut self) -> Result<(), String> {
        self.owned.update(self.pawn, 0)
    }

    pub(crate) fn restore(&self) -> Result<(), String> {
        restore_entity(self.pawn, self.owned)
    }
}

pub(crate) struct Translucent {
    player: LivePlayer,
    identity: PlayerIdentity,
    round: RoundGeneration,
    body: Option<OwnedRender>,
    carried: HashMap<i32, OwnedRender>,
    visual_hidden_until: Option<f32>,
    stasis_tint: bool,
    body_mechanism: Mechanism,
}

impl Translucent {
    pub(crate) fn new(player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Self {
        Self {
            player,
            identity,
            round,
            body: None,
            carried: HashMap::new(),
            visual_hidden_until: None,
            stasis_tint: false,
            body_mechanism: Mechanism::Translucent,
        }
    }

    pub(crate) fn takeover(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        if self.round != round || self.identity.pawn_handle != identity.pawn_handle || player.pawn_handle as u32 != identity.pawn_handle {
            return Err(Fault::cancelled("translucent pawn or round changed during bot takeover"));
        }
        self.player = player;
        self.identity = identity;
        {
            self.visual_hidden_until = None;
            self.stasis_tint = false;
        }
        Ok(())
    }

    pub(crate) fn release_unowned_renderables(&mut self, round: RoundGeneration) -> Result<(), Fault> {
        if self.identity.slot != self.player.slot
            || self.identity.pawn_handle != self.player.pawn_handle as u32
            || self.round != round
            || LivePlayer::resolve(self.player.slot) != Some(self.player)
        {
            let restored = self.restore();
            return restored.map_err(|error| self.restore_fault(error));
        }

        if self.carried.is_empty() {
            return Ok(());
        }
        let owned = carried_renderables(self.player);
        let stale = self.carried.keys().copied().filter(|handle| !owned.contains(handle)).collect::<Vec<_>>();
        let mut errors = Vec::new();
        for handle in stale {
            let owned = self.carried[&handle];
            match restore_entity(handle, owned) {
                Ok(()) => {
                    self.carried.remove(&handle);
                }
                Err(error) => errors.push(error),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(translucent_fault(errors.join("; ")))
        }
    }

    pub(super) fn clear_visual_hidden(&mut self) {
        self.visual_hidden_until = None;
    }

    pub(super) fn visually_hidden(&self) -> bool {
        self.visual_hidden_until.is_some()
    }

    pub(super) fn hidden_until(&self) -> Option<f32> {
        self.visual_hidden_until
    }

    pub(super) fn grant_visual_hidden_until(&mut self, until: f32) {
        self.visual_hidden_until = Some(self.visual_hidden_until.map_or(until, |active| active.max(until)));
    }

    pub(super) fn visual_alpha(&mut self, now: f32, base: Option<u8>, current_owner: impl FnOnce() -> bool) -> Option<u8> {
        if self.visual_hidden_until.is_some_and(|until| now < until) && current_owner() {
            Some(0)
        } else {
            self.visual_hidden_until = None;
            base
        }
    }

    pub(super) fn set_stasis_tint(&mut self, active: bool) -> bool {
        let changed = self.stasis_tint != active;
        self.stasis_tint = active;
        changed
    }

    pub(super) fn has_stasis_tint(&self) -> bool {
        self.stasis_tint
    }

    pub(crate) fn update_alpha(&mut self, identity: PlayerIdentity, round: RoundGeneration, alpha: Option<u8>) -> Result<(), Fault> {
        if identity != self.identity || round != self.round || LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("translucent effect identity or round changed"));
        }
        if alpha.is_some() {
            self.body_mechanism = Mechanism::Translucent;
        } else if self.stasis_tint {
            self.body_mechanism = Mechanism::TemporalStasis;
        }
        let mechanism = self.body_mechanism;
        if let Some(body) = &mut self.body {
            if let Some(desired) = body_alpha(alpha, self.stasis_tint, body.snapshot.alpha) {
                // Stasis keeps its existing one-shot tint ownership: do not
                // reclaim a field an external writer changed while it holds.
                if alpha.is_some() || body.last_alpha != desired {
                    body.update(self.player.pawn_handle, desired)
                        .map_err(|error| Fault::mechanism(mechanism, error))?;
                }
            } else if self.stasis_tint {
                // Keep the first no-op sample for the whole channel. A later
                // external alpha must not become a new tint/restoration target.
                if body.last_alpha != body.snapshot.alpha {
                    restore_entity(self.player.pawn_handle, *body).map_err(|error| Fault::mechanism(mechanism, error))?;
                    body.last_alpha = body.snapshot.alpha;
                    body.applied = false;
                }
            } else {
                restore_entity(self.player.pawn_handle, *body).map_err(|error| Fault::mechanism(mechanism, error))?;
                self.body = None;
            }
        } else if alpha.is_some() || self.stasis_tint {
            self.body = Some(
                OwnedRender::capture(self.player.pawn_handle, |original| body_alpha(alpha, self.stasis_tint, original))
                    .map_err(|error| Fault::mechanism(mechanism, error))?,
            );
        }
        // Stasis tints only the body. World weapons and wearables follow visual alpha.
        if let Some(alpha) = alpha {
            for handle in carried_renderables(self.player) {
                match self.carried.entry(handle) {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(OwnedRender::capture(handle, |_| Some(alpha)).map_err(translucent_fault)?);
                    }
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        entry.get_mut().update(handle, alpha).map_err(translucent_fault)?;
                    }
                }
            }
        } else {
            let handles = self.carried.keys().copied().collect::<Vec<_>>();
            for handle in handles {
                restore_entity(handle, self.carried[&handle]).map_err(translucent_fault)?;
                self.carried.remove(&handle);
            }
        }
        Ok(())
    }

    pub(super) fn detach_body(&mut self) -> Option<BodyRender> {
        self.body.take().map(|owned| BodyRender {
            pawn: self.player.pawn_handle,
            owned,
        })
    }

    pub(super) fn restore_fault(&self, error: String) -> Fault {
        Fault::mechanism(
            if self.carried.is_empty() {
                self.body_mechanism
            } else {
                Mechanism::Translucent
            },
            error,
        )
    }

    pub(crate) fn restore(&mut self) -> Result<(), String> {
        self.visual_hidden_until = None;
        self.stasis_tint = false;
        self.restore_render_writes()
    }

    pub(super) fn restore_render_writes(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Some(snapshot) = self.body {
            match restore_entity(self.player.pawn_handle, snapshot) {
                Ok(()) => self.body = None,
                Err(error) => errors.push(error),
            }
        }
        let carried = self.carried.iter().map(|(handle, owned)| (*handle, *owned)).collect::<Vec<_>>();
        for (handle, owned) in carried {
            match restore_entity(handle, owned) {
                Ok(()) => {
                    self.carried.remove(&handle);
                }
                Err(error) => errors.push(error),
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }
}

fn body_alpha(base: Option<u8>, stasis: bool, original: u8) -> Option<u8> {
    base.or_else(|| (stasis && original > TRANSLUCENT_ALPHA).then_some(TRANSLUCENT_ALPHA))
}

pub(crate) fn body_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_IsValidEntHandle,
        __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2,
    );
    probe.schema(MODEL_CLASS, COLOR_FIELD);
    probe.schema(MODEL_CLASS, MODE_FIELD);
    probe
}

pub(crate) fn probe() -> Probe {
    let mut probe = body_probe();
    imports!(probe; __s2sdk_GetClientWeapons, __s2sdk_GetEntityOwner);
    probe
}
pub(super) fn carried_renderables(player: LivePlayer) -> HashSet<i32> {
    let mut carried = carried_weapons(player);
    extend_world_wearables(player, &mut carried);
    carried
}

fn carried_weapons(player: LivePlayer) -> HashSet<i32> {
    let inventory = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<HashSet<_>>();
    inventory
        .iter()
        .copied()
        .filter(|handle| {
            s2sdk::IsValidEntHandle(*handle)
                && entity_pointer(*handle).is_ok()
                && is_carried_by(*handle, s2sdk::GetEntityOwner(*handle), player.pawn_handle, &inventory)
        })
        .collect()
}

fn extend_world_wearables(player: LivePlayer, carried: &mut HashSet<i32>) {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    let (Some(size), Some(at), Some(offset)) = (unsafe {
        (
            s2sdk::__s2sdk_GetEntSchemaArraySize2,
            s2sdk::__s2sdk_GetEntSchemaEnt2,
            s2sdk::__s2sdk_GetSchemaOffset,
        )
    }) else {
        return;
    };
    let class = Str::from_str(COMBAT_CHARACTER);
    let field = Str::from_str(WEARABLES);
    if !AVAILABLE.get_or_init(|| unsafe { offset(&class, &field) } >= 0) {
        return;
    }
    let Ok(pawn) = entity_pointer(player.pawn_handle) else { return };
    // The engine's typed vector contains world CEconWearable handles. The pawn's
    // embedded econ item and first-person viewmodels are different representations.
    for index in 0..unsafe { size(pawn, &class, &field) } {
        let handle = unsafe { at(pawn, &class, &field, index) };
        if entity_pointer(handle).is_ok() && s2sdk::GetEntityOwner(handle) == player.pawn_handle {
            carried.insert(handle);
        }
    }
}

impl OwnedRender {
    fn capture(handle: i32, desired: impl FnOnce(u8) -> Option<u8>) -> Result<Self, String> {
        let pointer = entity_pointer(handle)?;
        let current = read_values(pointer, handle)?;
        let original = alpha(current.color);
        let mut owned = Self {
            snapshot: RenderSnapshot {
                mode: current.mode,
                alpha: original,
            },
            last_alpha: original,
            applied: false,
        };
        if let Some(desired) = desired(original) {
            owned.apply(pointer, current, desired);
        }
        Ok(owned)
    }

    fn update(&mut self, handle: i32, desired: u8) -> Result<(), String> {
        let pointer = entity_pointer(handle)?;
        self.apply(pointer, read_values(pointer, handle)?, desired);
        Ok(())
    }

    fn apply(&mut self, pointer: usize, current: RenderValues, desired: u8) {
        if alpha(current.color) != desired {
            write_color(pointer, set_alpha(current.color, desired));
            self.last_alpha = desired;
            self.applied = true;
        }
        if current.mode != TRANSLUCENT_MODE {
            write_mode(pointer, TRANSLUCENT_MODE);
            self.applied = true;
        }
    }
}

fn restore_entity(handle: i32, owned: OwnedRender) -> Result<(), String> {
    if !owned.applied {
        return Ok(());
    }
    let Some(pointer) = entity_pointer_for_restore(handle)? else {
        return Ok(());
    };
    let current = read_values(pointer, handle)?;
    let (mode, color) = values_to_restore(owned, current);
    if let Some(mode) = mode
        && mode != current.mode
    {
        write_mode(pointer, mode);
    }
    if let Some(color) = color
        && color != current.color
    {
        write_color(pointer, color);
    }
    Ok(())
}

fn values_to_restore(owned: OwnedRender, current: RenderValues) -> (Option<u8>, Option<u32>) {
    if !owned.applied {
        return (None, None);
    }
    let snapshot = owned.snapshot;
    let mode = (current.mode == TRANSLUCENT_MODE).then_some(snapshot.mode);
    let current_alpha = alpha(current.color);
    let owns_alpha = current_alpha == owned.last_alpha;
    let color = owns_alpha.then_some(set_alpha(current.color, snapshot.alpha));
    (mode, color)
}

fn decode_render_mode(value: i64) -> Result<u8, ()> {
    i8::try_from(value).map(|value| value as u8).map_err(|_| ())
}

fn decode_render_color(value: i64) -> Result<u32, ()> {
    i32::try_from(value).map(|value| value as u32).map_err(|_| ())
}

fn read_values(pointer: usize, handle: i32) -> Result<RenderValues, String> {
    let mode = s2sdk::GetEntSchema2(pointer, &Str::from_str(MODEL_CLASS), &Str::from_str(MODE_FIELD), 0);
    let mode = decode_render_mode(mode).map_err(|()| format!("invalid {MODEL_CLASS}.{MODE_FIELD} for handle {handle}"))?;
    let color = s2sdk::GetEntSchema2(pointer, &Str::from_str(MODEL_CLASS), &Str::from_str(COLOR_FIELD), 0);
    let color = decode_render_color(color).map_err(|()| format!("invalid {MODEL_CLASS}.{COLOR_FIELD} for handle {handle}"))?;
    Ok(RenderValues { mode, color })
}

fn write_mode(pointer: usize, value: u8) {
    s2sdk::SetEntSchema2(
        pointer,
        &Str::from_str(MODEL_CLASS),
        &Str::from_str(MODE_FIELD),
        i64::from(value as i8),
        true,
        0,
    );
}

fn write_color(pointer: usize, value: u32) {
    s2sdk::SetEntSchema2(
        pointer,
        &Str::from_str(MODEL_CLASS),
        &Str::from_str(COLOR_FIELD),
        i64::from(value as i32),
        true,
        0,
    );
}

pub(super) fn entity_pointer(handle: i32) -> Result<usize, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("render entity handle {handle} is invalid"));
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
        Err(format!("render entity handle {handle} changed before access"))
    } else {
        Ok(pointer)
    }
}

fn entity_pointer_for_restore(handle: i32) -> Result<Option<usize>, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Ok(None);
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 {
        return Err(format!("render entity handle {handle} could not be resolved for restoration"));
    }
    Ok((s2sdk::EntPointerToEntHandle(pointer) == handle).then_some(pointer))
}

fn alpha(color: u32) -> u8 {
    (color >> 24) as u8
}

fn set_alpha(color: u32, alpha: u8) -> u32 {
    (color & 0x00ff_ffff) | (u32::from(alpha) << 24)
}

fn translucent_fault(error: impl Into<String>) -> Fault {
    Fault::mechanism(Mechanism::Translucent, error)
}

fn is_carried_by(handle: i32, owner: i32, player_pawn: i32, inventory: &HashSet<i32>) -> bool {
    inventory.contains(&handle) && owner == player_pawn
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_render() -> (Translucent, funrounds_core::PlayerTracker) {
        use funrounds_core::{PlayerTracker, RoundController};
        let mut tracker = PlayerTracker::default();
        assert!(tracker.connect(0));
        let identity = tracker.spawn(0, 1, 300).unwrap();
        let round = RoundController::new(None, Default::default()).unwrap().generation();
        let player = LivePlayer {
            slot: 0,
            controller_handle: 100,
            pawn_handle: 300,
        };
        (Translucent::new(player, identity, round), tracker)
    }

    #[test]
    fn visual_invisibility_expires_to_the_current_base_or_restoration() {
        let (mut render, _) = probe_render();
        render.grant_visual_hidden_until(5.0);
        assert_eq!(render.visual_alpha(4.99, Some(127), || true), Some(0));
        assert_eq!(render.visual_alpha(5.0, Some(127), || true), Some(127));
        // An old deadline does not return, even if the clock subsequently resets.
        assert_eq!(render.visual_alpha(0.0, None, || true), None);
        render.grant_visual_hidden_until(7.0);
        assert_eq!(render.visual_alpha(6.0, None, || true), Some(0));
        assert_eq!(render.visual_alpha(6.0, Some(127), || false), Some(127));
        assert_eq!(render.visual_alpha(6.1, None, || true), None);
        assert_eq!(render.visual_alpha(7.0, None, || true), None);
    }

    #[test]
    fn stasis_and_hidden_demands_end_independently() {
        let (mut render, _) = probe_render();
        render.set_stasis_tint(true);
        render.grant_visual_hidden_until(5.0);
        assert_eq!(
            body_alpha(render.visual_alpha(4.0, None, || true), render.has_stasis_tint(), 213),
            Some(0)
        );
        assert_eq!(
            body_alpha(render.visual_alpha(5.0, None, || true), render.has_stasis_tint(), 213),
            Some(127)
        );
        render.set_stasis_tint(false);
        assert_eq!(body_alpha(None, render.has_stasis_tint(), 213), None);
        render.grant_visual_hidden_until(9.0);
        render.set_stasis_tint(true);
        render.set_stasis_tint(false);
        assert_eq!(
            body_alpha(render.visual_alpha(8.0, None, || true), render.has_stasis_tint(), 213),
            Some(0)
        );
        assert_eq!(body_alpha(render.visual_alpha(9.0, None, || true), render.has_stasis_tint(), 213), None);
        assert_eq!(body_alpha(None, true, 80), None);
        assert_eq!(body_alpha(Some(127), true, 213), Some(127));
    }

    #[test]
    fn visual_invisibility_ends_at_takeover_and_retirement_even_on_the_same_pawn() {
        let (mut render, mut tracker) = probe_render();
        assert!(tracker.connect(1));
        let successor = tracker.spawn(1, 1, 300).unwrap();
        render.grant_visual_hidden_until(5.0);
        render
            .takeover(
                LivePlayer {
                    slot: 1,
                    controller_handle: 101,
                    pawn_handle: 300,
                },
                successor,
                render.round,
            )
            .unwrap();
        assert_eq!(render.visual_alpha(4.0, None, || true), None);
        render.grant_visual_hidden_until(7.0);
        render.restore().unwrap();
        assert_eq!(render.visual_alpha(6.0, None, || true), None);
    }

    #[test]
    fn alpha_updates_and_restores_only_the_alpha_byte() {
        let original = 0xff12_3456;
        let translucent = set_alpha(original, TRANSLUCENT_ALPHA);
        assert_eq!(translucent, 0x7f12_3456);
        assert_eq!(set_alpha(translucent, alpha(original)), original);
    }

    #[test]
    fn restoration_reverts_only_fields_still_at_the_translucent_values() {
        let snapshot = RenderSnapshot { mode: 2, alpha: 255 };
        let owned = OwnedRender {
            snapshot,
            last_alpha: TRANSLUCENT_ALPHA,
            applied: true,
        };
        let unchanged = RenderValues {
            mode: TRANSLUCENT_MODE,
            color: 0x7f01_0203,
        };
        assert_eq!(values_to_restore(owned, unchanged), (Some(2), Some(0xff01_0203)));

        let externally_changed = RenderValues { mode: 1, color: 0x5001_0203 };
        assert_eq!(values_to_restore(owned, externally_changed), (None, None));

        let alpha_changed = RenderValues {
            mode: TRANSLUCENT_MODE,
            color: 0x5001_0203,
        };
        assert_eq!(values_to_restore(owned, alpha_changed), (Some(2), None));
    }

    #[test]
    fn sampled_only_tint_does_not_restore_external_alpha_or_mode() {
        let sampled = OwnedRender {
            snapshot: RenderSnapshot { mode: 0, alpha: 80 },
            last_alpha: 80,
            applied: false,
        };
        assert_eq!(body_alpha(None, true, sampled.snapshot.alpha), None);
        assert_eq!(values_to_restore(sampled, RenderValues { mode: 4, color: 0xdc01_0203 }), (None, None));
    }

    #[test]
    fn dynamic_alpha_restores_only_the_last_ghost_value() {
        let owned = OwnedRender {
            snapshot: RenderSnapshot { mode: 2, alpha: 255 },
            last_alpha: 0,
            applied: true,
        };
        let current = RenderValues {
            mode: TRANSLUCENT_MODE,
            color: 0x0001_0203,
        };
        assert_eq!(values_to_restore(owned, current), (Some(2), Some(0xff01_0203)));
        assert_eq!(
            values_to_restore(
                owned,
                RenderValues {
                    color: 0x0d01_0203,
                    ..current
                }
            ),
            (Some(2), None)
        );
    }

    #[test]
    fn schema_integer_reads_preserve_signed_render_bits() {
        // S2SDK 3.0.0 reads m_nRenderMode as int8_t and m_clrRender as int32_t,
        // sign-extending both values into GetEntSchema2's i64 result.
        assert_eq!(decode_render_mode(4), Ok(4));
        assert_eq!(decode_render_mode(-56), Ok(200));
        assert_eq!(decode_render_mode(-128), Ok(128));
        assert_eq!(decode_render_mode(-1), Ok(u8::MAX));
        assert_eq!(decode_render_mode(128), Err(()));
        assert_eq!(decode_render_color(-1), Ok(u32::MAX));
        assert_eq!(decode_render_color(i64::from(i32::MIN)), Ok(0x8000_0000));
        assert_eq!(decode_render_color(i64::from(i32::MAX)), Ok(0x7fff_ffff));
        assert_eq!(decode_render_color(i64::from(u32::MAX)), Err(()));
    }

    #[test]
    fn transferred_or_dropped_handles_leave_the_previous_owner_inventory() {
        let handle = 0x1234;
        let old_pawn = 0x1001;
        let inventory = HashSet::from([handle]);
        assert!(is_carried_by(handle, old_pawn, old_pawn, &inventory));
        assert!(!is_carried_by(handle, old_pawn, old_pawn, &HashSet::new()));
        assert!(!is_carried_by(handle, 0x1002, old_pawn, &inventory));
    }
}
