// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

const MAX_HEALTH_CLASS: &str = "CBaseEntity";
const MAX_HEALTH_FIELD: &str = "m_iMaxHealth";

#[derive(Clone, Copy)]
pub(super) struct VitalRestore<T> {
    pub(super) original: T,
    // A committed life resets to its snapshot once. Writes and retries only restore the value we observed.
    pub(super) written: Option<T>,
}

impl<T> VitalRestore<T> {
    pub(super) fn snapshot(original: T) -> Self {
        Self { original, written: None }
    }

    pub(super) fn owned(original: T, written: T) -> Self {
        Self {
            original,
            written: Some(written),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct VitalRestores {
    pub(super) health: Option<VitalRestore<i32>>,
    pub(super) armor: Option<VitalRestore<i32>>,
    pub(super) helmet: Option<VitalRestore<bool>>,
}

pub(super) struct OverlayRollback {
    pub(super) rejected: funrounds_core::v2::ResolvedPlayerState,
    pub(super) vitals: Option<OverlayVitals>,
}

pub(super) struct OverlayVitals {
    pub(super) health: Option<VitalRestore<i32>>,
    pub(super) native_max_health: Option<VitalRestore<i32>>,
    pub(super) armor: Option<VitalRestore<i32>>,
    pub(super) helmet: Option<VitalRestore<bool>>,
    pub(super) restores: Option<VitalRestores>,
    pub(super) max_health: Option<i32>,
    pub(super) max_health_restore: Option<VitalRestore<i32>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OwnedRgb {
    pub(super) original: [f32; 3],
    pub(super) written: [Option<f32>; 3],
}

impl Effect {
    pub(crate) fn recompose_state(
        &mut self,
        state: funrounds_core::v2::ResolvedPlayerState,
        layers: crate::runtime::player_overlay::LifeLayers,
        now: f32,
    ) -> PlayerResult<()> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before overlay composition"));
        }
        self.retry_overlay_recomposition()?;
        let fail = |detail| PlayerFailure::failed("player.overlay", detail);
        let old = &self.state.modifiers;
        let new = &state.modifiers;
        let player = self.player;
        let mut vitals = OverlayVitals {
            health: (old.health != new.health).then(|| VitalRestore::snapshot(s2sdk::GetClientHealth(player.slot))),
            native_max_health: if old.health != new.health {
                Some(VitalRestore::snapshot(read_max_health(player).map_err(fail)?))
            } else {
                None
            },
            armor: (old.armor != new.armor).then(|| VitalRestore::snapshot(s2sdk::GetClientArmor(player.slot))),
            helmet: if old.helmet != new.helmet {
                Some(VitalRestore::snapshot(player.helmet().map_err(fail)?))
            } else {
                None
            },
            restores: self.vital_restores,
            max_health: self.max_health,
            max_health_restore: self.max_health_restore,
        };
        let prior = std::mem::replace(&mut self.state, state);
        if let Err(error) = self.apply_overlay_vitals(&mut vitals).and_then(|()| self.apply_recomposition(&prior)) {
            let rejected = std::mem::replace(&mut self.state, prior);
            self.unfinished_recomposition = Some(Box::new(OverlayRollback {
                rejected,
                vitals: Some(vitals),
            }));
            return Err(error);
        }
        if prior.mechanisms.health_decay != self.state.mechanisms.health_decay {
            self.next_decay = self.state.mechanisms.health_decay.map_or(f32::INFINITY, |policy| now + policy.interval);
        }
        if prior.mechanisms.grenade_launcher != self.state.mechanisms.grenade_launcher {
            self.disarm_launcher();
        }
        if prior.mechanisms.potato_mine != self.state.mechanisms.potato_mine && self.potato_mine.is_some() {
            self.mine_retiring = true;
        }
        self.layers = layers;
        Ok(())
    }

    pub(crate) fn overlay_recovery_pending(&self) -> bool {
        self.overlay_body_restore_pending || self.unfinished_recomposition.is_some()
    }

    pub(crate) fn retry_overlay_recomposition(&mut self) -> PlayerResult<()> {
        if let Some(mut rollback) = self.unfinished_recomposition.take() {
            // Roll back the pawn's actual vitals, not the configured spawn attributes.
            let result = (|| {
                if let Some(vitals) = &mut rollback.vitals {
                    self.restore_overlay_vitals(vitals)?;
                    rollback.vitals = None;
                }
                self.apply_recomposition(&rollback.rejected)
            })();
            if let Err(error) = result {
                self.unfinished_recomposition = Some(rollback);
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn restore_overlay_vitals(&mut self, vitals: &mut OverlayVitals) -> PlayerResult<()> {
        let player = self.player;
        let fail = |detail| PlayerFailure::failed("player.overlay.restore", detail);
        // A max-health restore may clamp HP, so establish ownership of the current HP first.
        if let Some(health) = &mut vitals.health
            && health.written != Some(s2sdk::GetClientHealth(player.slot))
        {
            vitals.health = None;
        }
        restore_overlay_value(
            &mut vitals.native_max_health,
            || read_max_health(player),
            |value| write_max_health(player, value),
        )
        .map_err(fail)?;
        restore_overlay_value(
            &mut vitals.health,
            || Ok(s2sdk::GetClientHealth(player.slot)),
            |value| {
                s2sdk::SetClientHealth(player.slot, value);
                Ok(())
            },
        )
        .map_err(fail)?;
        restore_overlay_value(
            &mut vitals.armor,
            || Ok(s2sdk::GetClientArmor(player.slot)),
            |value| {
                s2sdk::SetClientArmor(player.slot, value);
                Ok(())
            },
        )
        .map_err(fail)?;
        restore_overlay_value(&mut vitals.helmet, || player.helmet(), |value| player.set_helmet(value)).map_err(fail)?;
        self.vital_restores = vitals.restores;
        self.max_health = vitals.max_health;
        self.max_health_restore = vitals.max_health_restore;
        Ok(())
    }

    pub(super) fn apply_overlay_vitals(&mut self, vitals: &mut OverlayVitals) -> PlayerResult<()> {
        let fail = |detail| PlayerFailure::failed("player.overlay", detail);
        let player = self.player;
        if let Some(max_health) = &mut vitals.native_max_health {
            let desired = self.state.modifiers.health;
            let expected = if desired > self.attributes.health {
                self.write_owned_max_health(desired).map_err(fail)?;
                desired
            } else {
                let restore = self.max_health_restore.filter(|lease| lease.written == Some(max_health.original));
                self.restore_owned_max_health().map_err(fail)?;
                restore.map_or(max_health.original, |lease| lease.original)
            };
            let actual = read_max_health(player).map_err(fail)?;
            if actual != expected {
                return Err(fail("max health forward write failed readback".into()));
            }
            if actual != max_health.original {
                max_health.written = Some(actual);
                if let Some(health) = &mut vitals.health {
                    let after = s2sdk::GetClientHealth(player.slot);
                    if after < health.original && after == health.original.min(actual) {
                        health.written = Some(after);
                    }
                }
            }
        }
        if let Some(armor) = &mut vitals.armor {
            let writes = self.vital_restores.get_or_insert_with(VitalRestores::default);
            let read = || Ok(s2sdk::GetClientArmor(player.slot));
            update_owned_vital(&mut writes.armor, self.state.modifiers.armor, read, |value| {
                write_overlay_value(armor, value, read, |value| {
                    s2sdk::SetClientArmor(player.slot, value);
                    Ok(())
                })
            })?;
        }
        if let Some(helmet) = &mut vitals.helmet {
            let writes = self.vital_restores.get_or_insert_with(VitalRestores::default);
            let read = || player.helmet();
            update_owned_vital(&mut writes.helmet, self.state.modifiers.helmet, read, |value| {
                write_overlay_value(helmet, value, read, |value| player.set_helmet(value))
            })?;
        }
        Ok(())
    }

    pub(super) fn apply_recomposition(&mut self, previous: &funrounds_core::v2::ResolvedPlayerState) -> PlayerResult<()> {
        let fail = |detail| PlayerFailure::failed("player.overlay", detail);
        let player = self.player;
        if previous.modifiers.speed != self.state.modifiers.speed
            || previous.visual.ghost != self.state.visual.ghost
            || previous.mechanisms.health_curve != self.state.mechanisms.health_curve
            || previous.mechanisms.low_hp_ramp != self.state.mechanisms.low_hp_ramp
        {
            self.base_speed = self.state.modifiers.speed;
            self.overlay_speed_sync = true;
            self.update_classic_speed(None, false).map_err(|error| fail(error.to_string()))?;
        }
        if previous.modifiers.gravity != self.state.modifiers.gravity {
            self.write_owned_gravity(self.state.modifiers.gravity);
        }
        if previous.visual.rgba != self.state.visual.rgba {
            if self.state.visual.rgba.is_some() && self.color.is_none() {
                let color = s2sdk::GetClientRenderColor(player.slot);
                self.color = Some(OwnedRgb {
                    original: [color.x, color.y, color.z],
                    written: [None; 3],
                });
            }
            if let Some(rgba) = self.state.visual.rgba {
                self.write_owned_rgb([f32::from(rgba[0]), f32::from(rgba[1]), f32::from(rgba[2])]);
            } else {
                self.restore_owned_color();
            }
        }
        if previous.visual != self.state.visual {
            self.view.reconfigure(player, self.round, self.state.visual)?;
            if self.state.visual.ghost.is_some() {
                self.translucent
                    .get_or_insert_with(|| render::Translucent::new(player, self.identity, self.round));
            }
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, equipment: &[String], current: impl Fn() -> bool) -> PlayerResult<()> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before applying effects"));
        }
        ensure_equipment_action_current(&current)?;
        self.drawn_loadout_weapons = equipment.to_vec();
        self.vital_restores = Some(VitalRestores::default());
        let loadout = self.state.loadout.clone();
        let mode_id = self.mode_id.clone();
        self.replace_equipment_inner(equipment, &loadout, &mode_id, &current)?;
        if self.pending_loadout.is_some() {
            return Ok(());
        }
        self.apply_loadout_properties(&current)
    }

    pub(super) fn apply_loadout_properties(&mut self, current: &impl Fn() -> bool) -> PlayerResult<()> {
        ensure_equipment_action_current(current)?;
        let fail = |detail| PlayerFailure::failed("loadout.birth", detail);
        if self.state.modifiers.health > self.attributes.health {
            let max_health = self.state.modifiers.health;
            self.write_owned_max_health(max_health).map_err(fail)?;
            ensure_equipment_action_current(current)?;
        }
        let player = self.player;
        let writes = self.vital_restores.as_mut().expect("birth writes were reserved before loadout");
        write_birth_value(
            &mut writes.health,
            self.state.modifiers.health,
            current,
            || Ok(s2sdk::GetClientHealth(player.slot)),
            |value| {
                s2sdk::SetClientHealth(player.slot, value);
                Ok(())
            },
        )?;
        write_birth_value(
            &mut writes.armor,
            self.state.modifiers.armor,
            current,
            || Ok(s2sdk::GetClientArmor(player.slot)),
            |value| {
                s2sdk::SetClientArmor(player.slot, value);
                Ok(())
            },
        )?;
        write_birth_value(
            &mut writes.helmet,
            self.state.modifiers.helmet,
            current,
            || player.helmet(),
            |value| player.set_helmet(value),
        )?;
        let speed = self.base_speed().map_err(|error| fail(error.into()))?;
        self.blocks_move_input = speed == 0.0;
        if !self.blocks_move_input {
            self.apply_speed(speed);
        }
        ensure_equipment_action_current(current)?;
        self.write_owned_gravity(self.state.modifiers.gravity);
        ensure_equipment_action_current(current)?;
        if let (Some(_), Some(rgba)) = (&self.color, self.state.visual.rgba) {
            self.write_owned_rgb([f32::from(rgba[0]), f32::from(rgba[1]), f32::from(rgba[2])]);
            ensure_equipment_action_current(current)?;
        }
        self.view.apply(player, self.round, self.state.visual)?;
        ensure_equipment_action_current(current)
    }

    pub(crate) fn commit_birth(&mut self) {
        self.birth_ground_knives = self.state.loadout.knives.saturating_sub(1);
        self.vital_restores = None;
        self.replacement = None;
    }

    pub(crate) fn abort_birth(&mut self, refills: &mut equipment::EquipmentLifecycle, current: bool) {
        self.retirement = Retirement::AbortedBirth { connection: self.identity };
        self.cancel_loadout(refills, current);
    }

    pub(crate) fn birth_aborted(&self) -> bool {
        self.aborted_birth_connection().is_some()
    }

    pub(crate) fn aborted_birth_connection(&self) -> Option<PlayerIdentity> {
        match self.retirement {
            Retirement::AbortedBirth { connection } => Some(connection),
            _ => None,
        }
    }

    pub(crate) fn rebind_aborted_birth_pawn(&mut self, player: LivePlayer, task: PlayerTask) -> bool {
        if !self.birth_aborted() || self.round != task.round || self.identity.pawn_handle != task.player.pawn_handle {
            return false;
        }
        self.player = player;
        self.identity = task.player;
        self.view.rebind_pawn(player, task.player);
        true
    }

    pub(crate) fn has_aborted_birth_vitals(&self) -> bool {
        self.birth_aborted() && (self.max_health_restore.is_some() || self.has_vital_restores())
    }

    pub(super) fn has_vital_restores(&self) -> bool {
        self.vital_restores
            .as_ref()
            .is_some_and(|writes| writes.health.is_some() || writes.armor.is_some() || writes.helmet.is_some())
    }

    pub(crate) fn owns_aborted_birth_fov(&self, controller: i32) -> bool {
        self.birth_aborted() && self.view.owns_controller_fov(controller)
    }

    pub(crate) fn restore_aborted_birth(
        &mut self,
        refills: &mut equipment::EquipmentLifecycle,
        current: bool,
        same_connection: bool,
    ) -> Result<(), Fault> {
        self.weapon_rules.restore(self.player, &mut refills.ammo_recovery);
        if !current {
            // Only entity receipts can survive the old life. FOV belongs to the controller until that connection ends.
            self.vital_restores = None;
            self.max_health_restore = None;
            self.cancel_loadout(refills, false);
            let scope = Scope::Operation("loadout.birth_rollback");
            let presentation = self.restore_presentation(scope);
            let local = self.view.restore_after_life(same_connection);
            return self.finish_player_restore(scope, local, presentation);
        }
        self.restore_owned_speed();
        self.restore_owned_gravity();
        self.restore_owned_color();
        let results = [
            self.restore_vital_values(),
            self.restore_owned_max_health(),
            self.view.restore_for_owner(same_connection, true),
        ];
        let scope = Scope::Operation("loadout.birth_rollback");
        let presentation = self.restore_presentation(scope);
        self.finish_player_restore(scope, finish_rollback(results.into_iter()), presentation)
    }

    pub(super) fn restore_vital_values(&mut self) -> Result<(), String> {
        let Some(writes) = &mut self.vital_restores else { return Ok(()) };
        let player = self.player;
        let results = [
            restore_vital_value(
                &mut writes.health,
                || Ok(s2sdk::GetClientHealth(player.slot)),
                |value| {
                    s2sdk::SetClientHealth(player.slot, value);
                    Ok(())
                },
            ),
            restore_vital_value(
                &mut writes.armor,
                || Ok(s2sdk::GetClientArmor(player.slot)),
                |value| {
                    s2sdk::SetClientArmor(player.slot, value);
                    Ok(())
                },
            ),
            restore_vital_value(&mut writes.helmet, || player.helmet(), |value| player.set_helmet(value)),
        ];
        finish_rollback(results.into_iter())
    }

    pub fn lifesteal(
        &mut self,
        player: LivePlayer,
        health_damage: i32,
        armor_damage: i32,
        energy_shield: bool,
        settings: funrounds_core::v2::mechanisms::LifestealSettings,
    ) -> PlayerResult<()> {
        if player != self.player || LivePlayer::resolve_present(player.slot) != Some(player) {
            return Err(PlayerFailure::stale("player identity changed before lifesteal"));
        }
        let fail = |detail| PlayerFailure::failed("combat.lifesteal", detail);
        let cap = settings.max_health_cap.map_or(funrounds_core::LIFESTEAL_MAX_HEALTH, |cap| {
            cap.min(funrounds_core::MAX_SETTLED_HEALTH as u32) as i32
        });
        if settings.health_ratio > 0.0 {
            self.write_owned_max_health(cap).map_err(fail)?;
            let health = s2sdk::GetClientHealth(player.slot);
            let gain = (f64::from(health_damage.max(0)) * f64::from(settings.health_ratio)).round() as i64;
            s2sdk::SetClientHealth(
                player.slot,
                funrounds_core::capped_growth(health, i64::from(health).saturating_add(gain), cap),
            );
        }
        if energy_shield || settings.armor_ratio == 0.0 {
            return Ok(());
        }
        let armor = s2sdk::GetClientArmor(player.slot);
        let gain = (f64::from(armor_damage.max(0)) * f64::from(settings.armor_ratio)).round() as i64;
        if armor < 1 && gain > 0 && settings.grant_assaultsuit_on_armor_steal {
            let _ = s2sdk::GiveNamedItem(player.slot, &Str::from_str("item_assaultsuit"));
            if s2sdk::GetClientArmor(player.slot) < 1 || !player.helmet().map_err(fail)? {
                return Err(fail("item_assaultsuit did not enable armor and helmet for lifesteal".into()));
            }
        }
        let restored_armor = funrounds_core::capped_growth(armor, i64::from(armor).saturating_add(gain), funrounds_core::MAX_NATIVE_ARMOR);
        s2sdk::SetClientArmor(player.slot, restored_armor);
        Ok(())
    }

    pub fn random_damage_heal(player: LivePlayer, amount: i32) -> PlayerResult<()> {
        if LivePlayer::resolve(player.slot) != Some(player) {
            return Err(PlayerFailure::stale("attacker changed before random-damage healing"));
        }
        player.add_health(amount);
        Ok(())
    }

    pub(crate) fn restore_pawn_properties(&mut self, keep_life_vitals: bool) -> Result<(), Fault> {
        if !keep_life_vitals {
            self.vital_restores = None;
        }
        let movement = self.restore_pawn_movement();
        let footsteps = self.sync_silent_footsteps(false);
        let vitals = finish_rollback([self.restore_owned_max_health(), self.restore_vital_values()].into_iter())
            .map_err(|detail| PlayerFailure::failed("player_effect.vitals_restore", detail).into_fault(self.identity));
        match (vitals, movement) {
            (Err(vitals), Err(movement)) => Err(vitals.context(movement)),
            (vitals, movement) => vitals.and(movement).and(footsteps),
        }
    }

    pub(super) fn write_owned_max_health(&mut self, max_health: i32) -> Result<(), String> {
        let before = read_max_health(self.player)?;
        let original = *self.max_health.get_or_insert(before);
        if before != max_health {
            write_max_health(self.player, max_health)?;
            self.max_health_restore = Some(VitalRestore::owned(original, max_health));
        } else if self.max_health_restore.is_some_and(|receipt| receipt.written != Some(before)) {
            self.max_health_restore = None;
        }
        Ok(())
    }

    pub(super) fn restore_owned_max_health(&mut self) -> Result<(), String> {
        let player = self.player;
        if self.max_health_restore.is_some() && LivePlayer::resolve_present(player.slot) != Some(player) {
            self.max_health_restore = None;
        }
        restore_vital_value(
            &mut self.max_health_restore,
            || read_max_health(player),
            |value| write_max_health(player, value),
        )
    }

    pub(super) fn write_owned_rgb(&mut self, rgb: [f32; 3]) {
        let Some(color) = self.color.as_mut() else { return };
        let before = s2sdk::GetClientRenderColor(self.player.slot);
        let current = [before.x, before.y, before.z];
        for i in 0..3 {
            if current[i] != rgb[i] {
                color.written[i] = Some(rgb[i]);
            } else if color.written[i] != Some(current[i]) {
                color.written[i] = None;
            }
        }
        if current != rgb {
            s2sdk::SetClientRenderColor(
                self.player.slot,
                &Vec4 {
                    x: rgb[0],
                    y: rgb[1],
                    z: rgb[2],
                    w: before.w,
                },
            );
        }
    }

    pub(super) fn restore_owned_color(&mut self) {
        let Some(color) = self.color.as_mut() else { return };
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return;
        }
        let current = s2sdk::GetClientRenderColor(self.player.slot);
        let channels = [current.x, current.y, current.z];
        let restore = owned_rgb_to_restore(color.original, std::mem::take(&mut color.written), channels);
        if restore.iter().any(Option::is_some) {
            s2sdk::SetClientRenderColor(
                self.player.slot,
                &Vec4 {
                    x: restore[0].unwrap_or(current.x),
                    y: restore[1].unwrap_or(current.y),
                    z: restore[2].unwrap_or(current.z),
                    w: current.w,
                },
            );
        }
    }
}

pub(super) fn ensure_equipment_action_current(current: &impl Fn() -> bool) -> PlayerResult<()> {
    if current() {
        Ok(())
    } else {
        Err(PlayerFailure::stale("equipment action became stale during engine call"))
    }
}

pub(super) fn commit_equipment_receipt<T>(receipt: &mut Option<T>, current: &impl Fn() -> bool) -> PlayerResult<()> {
    ensure_equipment_action_current(current)?;
    *receipt = None;
    Ok(())
}

pub(super) fn run_equipment_action<T>(current: &impl Fn() -> bool, action: impl FnOnce() -> T) -> PlayerResult<T> {
    ensure_equipment_action_current(current)?;
    let result = action();
    ensure_equipment_action_current(current)?;
    Ok(result)
}

pub(super) fn write_birth_value<T: Copy + Eq>(
    written: &mut Option<VitalRestore<T>>,
    target: T,
    current: &impl Fn() -> bool,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> PlayerResult<()> {
    let fail = |detail| PlayerFailure::failed("loadout.birth", detail);
    ensure_equipment_action_current(current)?;
    let original = read().map_err(fail)?;
    if original != target {
        write(target).map_err(fail)?;
        *written = Some(VitalRestore::owned(original, target));
        ensure_equipment_action_current(current)?;
        let observed = read().map_err(fail)?;
        if observed != target {
            // A mismatched value isn't ours to restore; only confirmed birth writes keep a lease.
            *written = None;
            return Err(fail("native birth vital write failed readback".into()));
        }
    }
    ensure_equipment_action_current(current)
}

pub(super) fn write_overlay_value<T: Copy + Eq>(
    transaction: &mut VitalRestore<T>,
    target: T,
    read: impl FnOnce() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    write(target)?;
    // Keep the attempted value only if confirmed or if the read itself fails.
    transaction.written = Some(target);
    if read()? != target {
        transaction.written = None;
        return Err("native vital write failed readback".into());
    }
    Ok(())
}

pub(super) fn restore_overlay_value<T: Copy + Eq>(
    transaction: &mut Option<VitalRestore<T>>,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(receipt) = transaction
        && let Some(written) = receipt.written
        && read()? == written
        && written != receipt.original
    {
        write(receipt.original)?;
        if read()? == written {
            return Err("native vital rollback failed readback".into());
        }
    }
    *transaction = None;
    Ok(())
}

pub(super) fn update_owned_vital<T: Copy + Eq>(
    receipt: &mut Option<VitalRestore<T>>,
    target: T,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> PlayerResult<()> {
    let fail = |detail| PlayerFailure::failed("player.overlay", detail);
    let current = read().map_err(fail)?;
    if let Some(owned) = receipt.as_mut() {
        if owned.written == Some(current) {
            if target == owned.original {
                write(target).map_err(fail)?;
                *receipt = None;
            } else if target != current {
                write(target).map_err(fail)?;
                owned.written = Some(target);
            }
            return Ok(());
        }
        // Another system changed the value; relinquish it rather than overwriting that change.
        *receipt = None;
    }
    if current != target {
        write(target).map_err(fail)?;
        *receipt = Some(VitalRestore::owned(current, target));
    }
    Ok(())
}

pub(super) fn restore_vital_value<T: Copy + Eq>(
    written: &mut Option<VitalRestore<T>>,
    read: impl Fn() -> Result<T, String>,
    write: impl FnOnce(T) -> Result<(), String>,
) -> Result<(), String> {
    let Some(receipt) = written.as_mut() else { return Ok(()) };
    let before = read()?;
    if before != receipt.original && receipt.written.is_none_or(|value| value == before) {
        receipt.written = Some(before);
        write(receipt.original)?;
        // Retain ownership if the native setter left our value in place.
        // Any other value either confirms restoration or belongs to a newer writer.
        if read()? == before {
            return Err("vital restoration did not confirm by native readback".into());
        }
    }
    *written = None;
    Ok(())
}

pub(super) fn owned_float_to_restore(original: f32, written: Option<f32>, current: f32) -> Option<f32> {
    written.filter(|written| speed_matches(current, *written)).map(|_| original)
}

pub(super) fn owned_rgb_to_restore(original: [f32; 3], written: [Option<f32>; 3], current: [f32; 3]) -> [Option<f32>; 3] {
    std::array::from_fn(|index| {
        written[index]
            .filter(|written| speed_matches(current[index], *written))
            .map(|_| original[index])
    })
}

fn max_health_pawn(player: LivePlayer) -> Result<usize, String> {
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err("player identity changed before max health access".into());
    }
    if s2sdk::GetSchemaOffset(&Str::from_str(MAX_HEALTH_CLASS), &Str::from_str(MAX_HEALTH_FIELD)) < 0 {
        return Err(format!("{MAX_HEALTH_CLASS}.{MAX_HEALTH_FIELD} schema unavailable"));
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err("player pawn handle changed before max health access".into());
    }
    Ok(pawn)
}

pub(crate) fn read_max_health(player: LivePlayer) -> Result<i32, String> {
    let pawn = max_health_pawn(player)?;
    let max_health = s2sdk::GetEntSchema2(pawn, &Str::from_str(MAX_HEALTH_CLASS), &Str::from_str(MAX_HEALTH_FIELD), 0);
    i32::try_from(max_health).map_err(|_| format!("invalid {MAX_HEALTH_CLASS}.{MAX_HEALTH_FIELD} value: {max_health}"))
}

pub(super) fn write_max_health(player: LivePlayer, max_health: i32) -> Result<(), String> {
    let pawn = max_health_pawn(player)?;
    s2sdk::SetEntSchema2(
        pawn,
        &Str::from_str(MAX_HEALTH_CLASS),
        &Str::from_str(MAX_HEALTH_FIELD),
        i64::from(max_health),
        true,
        0,
    );
    Ok(())
}

pub(super) fn owned_value_to_restore<T>(value: Option<T>, expected: LivePlayer, current: Option<LivePlayer>) -> Option<T> {
    if current == Some(expected) { value } else { None }
}
pub(super) fn finish_rollback(steps: impl Iterator<Item = Result<(), String>>) -> Result<(), String> {
    let errors = steps.filter_map(Result::err).collect::<Vec<_>>();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}
