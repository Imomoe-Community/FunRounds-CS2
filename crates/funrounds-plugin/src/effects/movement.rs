// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

pub(super) fn self_push_suppressed(buttons: u64, flags: i32) -> bool {
    buttons & (4 | 0x10000) != 0 || flags & 2 != 0
}

pub(super) fn self_push_velocity(before: Vec3, angles: Vec3, force: f32, retention: f32) -> Vec3 {
    let pitch = angles.x.to_radians();
    let yaw = angles.y.to_radians();
    Vec3 {
        x: before.x * retention - pitch.cos() * yaw.cos() * force,
        y: before.y * retention - pitch.cos() * yaw.sin() * force,
        z: before.z * retention + pitch.sin() * force,
    }
}

pub(super) const MOVE_TYPE_CLASS: &str = "CBaseEntity";
pub(super) const MOVE_TYPE_FIELD: &str = "m_MoveType";
// SourceSDK's MOVETYPE_LADDER is 9; the generated Rust enum has a stale value of 8.
pub(super) const SOURCE2_MOVE_TYPE_LADDER: i64 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemporaryMovementOwner {
    WallHang,
    Grapple,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TemporaryMovement {
    pub(super) owner: TemporaryMovementOwner,
    pub(super) previous_gravity: f32,
    pub(super) releasing: bool,
    pub(super) installed_gravity: f32,
}

impl Effect {
    pub(super) fn update_fixed_gravity_after_ladder(&mut self) -> Result<(), Fault> {
        let LivePlayer { slot, pawn_handle, .. } = self.player;
        let gravity_fault = |detail: String| Fault::operation_for_slot("gravity.ladder", slot, format!("pawn={pawn_handle}: {detail}"));
        if self.temporary_movement.is_some_and(|state| state.releasing) {
            self.release_temporary_movement()?;
        }
        if let Some(temporary) = self.temporary_movement {
            if read_move_type(self.player).map_err(gravity_fault)? == SOURCE2_MOVE_TYPE_LADDER {
                self.was_on_ladder = true;
            }
            let current = s2sdk::GetClientGravity(self.player.slot);
            if speed_matches(current, temporary.installed_gravity) {
                return Ok(());
            }
            // Use the same ownership decision as explicit release: a ladder's
            // native reset must not revoke the mode's gravity for this life.
            self.release_temporary_movement()?;
        }
        if self.gravity_relinquished {
            return Ok(());
        }
        if self.gravity_written.is_none() {
            self.was_on_ladder = false;
            return Ok(());
        }

        let move_type = read_move_type(self.player).map_err(gravity_fault)?;
        let current_gravity = s2sdk::GetClientGravity(self.player.slot);
        if move_type == SOURCE2_MOVE_TYPE_LADDER {
            self.was_on_ladder = true;
            if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written)) && !speed_matches(current_gravity, 1.0) {
                self.gravity_written = None;
                self.gravity_relinquished = true;
                self.was_on_ladder = false;
            }
            return Ok(());
        }

        let left_ladder = std::mem::replace(&mut self.was_on_ladder, false);
        if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written)) {
            if left_ladder && speed_matches(current_gravity, 1.0) {
                let target = adjusted_movement(self.base_gravity(), self.round_movement.gravity);
                self.write_owned_gravity(target);
            } else {
                self.gravity_written = None;
                self.gravity_relinquished = true;
            }
        }
        Ok(())
    }

    pub(super) fn base_speed(&self) -> Result<f32, &'static str> {
        composed_speed(
            self.state.modifiers.speed,
            ghost_speed_multiplier(self.active_ghost(), self.player.slot),
            1.0,
        )
    }

    pub(super) fn base_gravity(&self) -> f32 {
        self.state.modifiers.gravity
    }

    #[cfg(test)]
    pub(crate) fn set_movement_mutators(&mut self, movement: funrounds_core::MovementScale, speed_owned: bool) -> Result<(), Fault> {
        let previous = std::mem::replace(&mut self.round_movement, movement);
        if previous.gravity != movement.gravity {
            let target = adjusted_movement(self.base_gravity(), movement.gravity);
            self.set_resting_gravity(target);
        }
        if previous.speed != movement.speed {
            self.overlay_speed_sync = true;
            self.update_classic_speed(None, speed_owned)?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn set_resting_gravity(&mut self, target: f32) {
        if self.gravity_relinquished {
            return;
        }
        if let Some(temporary) = &mut self.temporary_movement {
            // A role change during a pull changes the resting target, not the pull.
            temporary.previous_gravity = target;
            self.gravity_written = Some(target);
            return;
        }
        let current = s2sdk::GetClientGravity(self.player.slot);
        if speed_matches(current, self.gravity_written.unwrap_or(self.gravity)) || self.was_on_ladder && speed_matches(current, 1.0) {
            self.write_owned_gravity(target);
        } else {
            self.gravity_written = None;
            self.gravity_relinquished = true;
        }
    }

    pub(super) fn movement_fault(&self, operation: &'static str, detail: String) -> Fault {
        Fault::operation_for_slot(operation, self.player.slot, format!("pawn={} {detail}", self.player.pawn_handle))
    }

    pub(crate) fn personal_movement(&self) -> funrounds_core::MovementScale {
        funrounds_core::MovementScale {
            speed: self.round_movement.speed.map(|_| {
                if self.blocks_move_input {
                    return 0.0;
                }
                let current = s2sdk::GetClientSpeed(self.player.slot);
                self.speed_written
                    .filter(|_| !self.speed_relinquished && self.speed_owned_now(current))
                    .map_or(current, |write| write.value)
            }),
            gravity: self.round_movement.gravity.map(|_| s2sdk::GetClientGravity(self.player.slot)),
        }
    }

    pub(crate) fn sync_silent_footsteps(&mut self, suppress: bool) -> Result<(), Fault> {
        if self.footsteps_suppressed == suppress {
            return Ok(());
        }
        let pawn = self.player.pawn_handle;
        if unsafe { crate::imomoe_native_base::__imomoe_native_base_SetPlayerFootstepsSuppressed }.is_some_and(|set| unsafe { set(pawn, suppress) }) {
            self.footsteps_suppressed = suppress;
            return Ok(());
        }
        Err(Fault::operation_for_slot(
            "silent_footsteps",
            self.player.slot,
            format!("could not update footsteps target pawn={pawn}"),
        ))
    }

    pub fn update_classic(&mut self, player: LivePlayer, now: f32, speed_owned: bool) -> Result<(), Fault> {
        if player != self.player {
            return Err(Fault::cancelled("player identity changed before classic update"));
        }
        let slot = player.slot;
        let health_decay = self.state.mechanisms.health_decay;
        let health = if let Some(decay) = health_decay.filter(|_| now >= self.next_decay) {
            self.next_decay = now + decay.interval;
            let health = s2sdk::GetClientHealth(slot);
            let decayed = decay.decay(health, self.attributes.health);
            if decayed != health {
                s2sdk::SetClientHealth(slot, decayed);
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(Debug, "player", "classic decay slot={slot} before={health} after={decayed}");
                }
            }
            Some(decayed)
        } else {
            None
        };
        if let Some(bounce) = self.state.mechanisms.landing_bounce {
            let grounded = s2sdk::GetClientFlags(slot) & 1 != 0;
            if self.landed_grounded.replace(grounded) == Some(false) && grounded && bounce != 0.0 {
                let mut velocity = s2sdk::GetClientAbsVelocity(slot);
                velocity.z = bounce;
                s2sdk::SetClientAbsVelocity(slot, &velocity);
            }
        }
        self.update_classic_speed(health, speed_owned)
    }

    pub(super) fn speed_owned_now(&self, current: f32) -> bool {
        self.speed_written.map_or_else(
            || speed_matches(current, self.speed),
            |write| write.owns(current, f64::from(s2sdk::GetGameTime())),
        )
    }

    pub(super) fn owns_overlay_speed(&mut self) -> bool {
        if self.speed_relinquished {
            return false;
        }
        let overlay_speed = self.overlay_speed_sync
            || self.round_movement.speed.is_some()
            || self.state.mechanisms.low_hp_ramp.is_some()
            || self.devour_speed_scale.is_some();
        if overlay_speed && !self.speed_owned_now(s2sdk::GetClientSpeed(self.player.slot)) {
            self.speed_written = None;
            self.speed_relinquished = true;
        }
        !self.speed_relinquished
    }

    pub(super) fn update_classic_speed(&mut self, health: Option<i32>, speed_owned: bool) -> Result<(), Fault> {
        let slot = self.player.slot;
        if (self.overlay_speed_sync
            || self.round_movement.speed.is_some()
            || self.state.mechanisms.health_curve.as_ref().is_some_and(|curve| curve.speed)
            || self.state.mechanisms.low_hp_ramp.is_some()
            || self.movement_scale.is_some_and(|movement| movement.speed.is_some())
            || self.devour_speed_scale.is_some()
            || !speed_matches(self.base_speed, 1.0)
            || ghost_speed_multiplier(self.active_ghost(), slot) != 1.0
            || self.speed_written.is_some())
            && !speed_owned
        {
            let adjusted = self
                .effective_speed(health)
                .map_err(|detail| self.movement_fault("movement.speed", detail.into()))?;
            self.blocks_move_input = adjusted == 0.0;
            // Native zero speed also brakes external impulses; the command callback
            // handles zero by suppressing wish axes while preserving native momentum.
            if !self.blocks_move_input {
                if !self.owns_overlay_speed() {
                    return Ok(());
                }
                self.apply_speed(adjusted);
            }
            self.overlay_speed_sync = false;
        }
        Ok(())
    }

    pub(super) fn effective_speed(&self, health: Option<i32>) -> Result<f32, &'static str> {
        let curve = self.state.mechanisms.health_curve.as_ref().filter(|curve| curve.speed);
        let ramp = self.state.mechanisms.low_hp_ramp;
        let health_scale = if curve.is_some() || ramp.is_some() {
            let health = health.unwrap_or_else(|| s2sdk::GetClientHealth(self.player.slot));
            let base = self.attributes.health;
            curve.map_or(1.0, |curve| curve.curve.scaling(health, base).1)
                * ramp.map_or(1.0, |ramp| ramp.factors(i64::from(health), i64::from(base)).0)
        } else {
            1.0
        };
        let periodic_scale = self.movement_scale.and_then(|movement| movement.speed).unwrap_or(1.0);
        let speed = adjusted_movement(
            composed_speed(self.base_speed()?, health_scale, periodic_scale)?,
            self.round_movement.speed,
        ) * self.devour_speed_scale.unwrap_or(1.0);
        speed.is_finite().then_some(speed).ok_or("adjusted movement speed must be finite")
    }

    pub(super) fn apply_speed(&mut self, speed: f32) {
        let slot = self.player.slot;
        if !speed_matches(s2sdk::GetClientSpeed(slot), speed) {
            self.speed_written = Some(crate::game::VelocityWrite {
                value: speed,
                at: f64::from(s2sdk::GetGameTime()),
            });
            s2sdk::SetClientSpeed(slot, speed);
        }
    }

    pub fn update_periodic_movement(&mut self, movement: funrounds_core::MovementScale) -> Result<(), Fault> {
        if movement.gravity.is_some() && self.temporary_movement.is_none() && !self.gravity_relinquished {
            let on_ladder = self.was_on_ladder
                && read_move_type(self.player).map_err(|detail| self.movement_fault("periodic_gravity.apply", detail))? == SOURCE2_MOVE_TYPE_LADDER;
            let current_gravity = s2sdk::GetClientGravity(self.player.slot);
            if self.gravity_written.is_some_and(|written| !speed_matches(current_gravity, written))
                && !(self.was_on_ladder && speed_matches(current_gravity, 1.0))
            {
                self.gravity_written = None;
                self.gravity_relinquished = true;
            }
            if !on_ladder {
                self.was_on_ladder = false;
            }
        }
        let periodic_gravity = movement
            .gravity
            .map(|scale| composed_gravity(self.base_gravity(), scale))
            .transpose()
            .map_err(|error| Fault::mechanism(Mechanism::PeriodicGravity, error))?
            .filter(|_| self.temporary_movement.is_none() && !self.gravity_relinquished);
        if let Some(gravity) = periodic_gravity {
            self.write_owned_gravity(gravity);
        }
        self.movement_scale = Some(merge_movement_scale(self.movement_scale, movement));
        Ok(())
    }

    pub(crate) fn temporary_movement_owner(&self) -> Option<TemporaryMovementOwner> {
        self.temporary_movement.map(|state| state.owner)
    }

    pub(crate) fn movement_waits_for_release(&self, button_mask: u64) -> bool {
        self.movement_wait_for_release & button_mask != 0
    }

    pub(crate) fn observe_movement_buttons(&mut self, buttons: u64) {
        self.movement_wait_for_release &= buttons;
    }

    pub(crate) fn interrupt_temporary_movement(&mut self) -> Result<(), Fault> {
        let movement_buttons = (1 << 1) | (1 << 5);
        self.stop_temporary_movement(movement_buttons)
    }

    pub(crate) fn stop_temporary_movement(&mut self, wait_for_release: u64) -> Result<(), Fault> {
        self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & wait_for_release;
        self.release_temporary_movement()
    }

    pub(crate) fn acquire_temporary_movement(&mut self, owner: TemporaryMovementOwner, gravity: f32) -> Result<(), Fault> {
        let mechanism = match owner {
            TemporaryMovementOwner::WallHang => Mechanism::WallHang,
            TemporaryMovementOwner::Grapple => Mechanism::Grapple,
        };
        if !gravity.is_finite() {
            return Err(Fault::mechanism(mechanism, "temporary movement gravity is not finite"));
        }
        if let Some(existing) = self.temporary_movement {
            if existing.owner == owner && !existing.releasing {
                return Ok(());
            }
            self.release_temporary_movement()?;
        }
        if self.gravity_relinquished || LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("temporary movement pawn is stale or gravity ownership was relinquished"));
        }
        let previous = s2sdk::GetClientGravity(self.player.slot);
        if !previous.is_finite() {
            return Err(self.movement_fault("gravity.acquire", format!("{owner:?}: invalid snapshot {previous}")));
        }
        let lease = Lease {
            task: self.lease_task(),
            resource: Resource::Movement,
            owner: mechanism,
        };
        if !self.leases.claim(lease) {
            return Err(Fault::cancelled("previous movement owner is still active"));
        }
        if !speed_matches(previous, gravity) {
            s2sdk::SetClientGravity(self.player.slot, gravity);
        }
        self.temporary_movement = Some(TemporaryMovement {
            owner,
            previous_gravity: previous,
            releasing: false,
            installed_gravity: gravity,
        });
        Ok(())
    }

    pub(super) fn clear_temporary_movement(&mut self) {
        if let Some(lease) = self.leases.held(self.lease_task(), Resource::Movement) {
            self.leases.release(lease);
        }
        self.temporary_movement = None;
    }

    pub(crate) fn release_temporary_movement(&mut self) -> Result<(), Fault> {
        let Some(state) = &mut self.temporary_movement else { return Ok(()) };
        state.releasing = true;
        let state = *state;
        if live_entity_pointer(self.player.pawn_handle).is_none() {
            // The captured entity no longer exists; its old property cannot be reached or affect a new life.
            self.clear_temporary_movement();
            self.gravity_written = None;
            return Ok(());
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled(
                "captured movement pawn is still valid but no longer current; snapshot retained",
            ));
        }
        let current = s2sdk::GetClientGravity(self.player.slot);
        if !speed_matches(current, state.installed_gravity) {
            let ladder_reset = speed_matches(current, 1.0)
                && (self.was_on_ladder
                    || read_move_type(self.player).map_err(|error| self.movement_fault("gravity.release", error))? == SOURCE2_MOVE_TYPE_LADDER);
            if ladder_reset {
                self.was_on_ladder = true;
                self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & ((1 << 1) | (1 << 5));
            } else {
                // A second writer owns gravity now; do not reclaim it this life.
                self.clear_temporary_movement();
                self.gravity_written = None;
                self.gravity_relinquished = true;
                self.movement_wait_for_release |= s2sdk::GetClientButtons(self.player.slot, 0) & ((1 << 1) | (1 << 5));
                return Ok(());
            }
        }
        let resumed = state.previous_gravity;
        if !speed_matches(current, resumed) {
            s2sdk::SetClientGravity(self.player.slot, resumed);
        }
        self.clear_temporary_movement();
        Ok(())
    }

    pub(crate) fn update_wall_hang(&mut self, enabled: bool) -> Result<(), Fault> {
        const IN_JUMP: u64 = 1 << 1;
        const ON_GROUND: i32 = 1;
        let active_owner = self.temporary_movement_owner();
        if (!enabled && active_owner.is_none()) || active_owner == Some(TemporaryMovementOwner::Grapple) {
            return Ok(());
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return Err(Fault::cancelled("player identity changed before wall-hang update"));
        }
        let buttons = s2sdk::GetClientButtons(self.player.slot, 0);
        self.observe_movement_buttons(buttons);
        if !enabled {
            self.movement_wait_for_release |= buttons & IN_JUMP;
            self.release_temporary_movement()?;
            return Ok(());
        }
        let jump_held = wall_hang_jump_held(self.player)?;
        if !crate::imomoe_native_base::HasPlayerMovementHullSupport() {
            return Err(Fault::mechanism(Mechanism::WallHang, "native movement-hull support became unavailable"));
        }
        if self.movement_waits_for_release(IN_JUMP) {
            return Ok(());
        }
        let walk = s2sdk::GetEntityMoveType(self.player.pawn_handle) == s2sdk::MoveType::Walk;
        let airborne = s2sdk::GetClientFlags(self.player.slot) & ON_GROUND == 0;
        if !walk || !airborne || !jump_held {
            if active_owner == Some(TemporaryMovementOwner::WallHang) {
                if !walk && jump_held {
                    self.movement_wait_for_release |= IN_JUMP;
                }
                self.release_temporary_movement()?;
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(
                        Debug,
                        "player",
                        "wall_hang=released slot={} pawn={} reason={}",
                        self.player.slot,
                        self.player.pawn_handle,
                        if !walk {
                            "movement_type"
                        } else if !airborne {
                            "landed"
                        } else {
                            "jump_released"
                        },
                    );
                }
            }
            return Ok(());
        }
        let touching_world = wall_hang_world_contact(self.player)?;
        if active_owner == Some(TemporaryMovementOwner::WallHang) {
            if !touching_world {
                self.release_temporary_movement()?;
                if crate::logging::debug_enabled() {
                    crate::logging::emit!(
                        Debug,
                        "player",
                        "wall_hang=released slot={} pawn={} reason=contact_lost qualification_retained=1",
                        self.player.slot,
                        self.player.pawn_handle
                    );
                }
                return Ok(());
            }
            stop_temporary_player_velocity(self.player)?;
        } else if touching_world {
            self.acquire_temporary_movement(TemporaryMovementOwner::WallHang, 0.0)?;
            stop_temporary_player_velocity(self.player)?;
            if crate::logging::debug_enabled() {
                crate::logging::emit!(
                    Debug,
                    "player",
                    "wall_hang=latched slot={} pawn={} gravity=0",
                    self.player.slot,
                    self.player.pawn_handle
                );
            }
        }
        Ok(())
    }

    pub fn self_push(&mut self, player: LivePlayer, weapon: &str) -> Result<(), Fault> {
        if player != self.player || LivePlayer::resolve(player.slot) != Some(player) {
            return Err(Fault::cancelled("player identity changed before self-push"));
        }
        let name = if weapon.starts_with("weapon_") {
            weapon.to_owned()
        } else {
            format!("weapon_{weapon}")
        };
        let Some(settings) = self.state.mechanisms.self_push.as_ref().filter(|settings| settings.enabled) else {
            return Ok(());
        };
        let Some(force) = settings
            .weapon_impulses
            .as_ref()
            .and_then(|impulses| funrounds_core::item_id(weapon).and_then(|id| impulses.get(id).copied()))
            .or_else(|| funrounds_core::self_push_force(&name))
        else {
            return Ok(());
        };
        if settings.suppress_when_crouched_or_walking
            && self_push_suppressed(s2sdk::GetClientButtons(player.slot, 0), s2sdk::GetClientFlags(player.slot))
        {
            return Ok(());
        }
        let force = force * settings.impulse_scale;
        let retention = settings.velocity_retention;
        self.interrupt_temporary_movement()?;
        let before = s2sdk::GetClientAbsVelocity(player.slot);
        let angles = s2sdk::GetClientEyeAngles(player.slot);
        let velocity = self_push_velocity(before, angles, force, retention);
        s2sdk::SetClientAbsVelocity(player.slot, &velocity);
        if crate::logging::debug_enabled() {
            crate::logging::emit!(
                Debug,
                "player",
                "classic push slot={} weapon={name} force={force} before={before:?} target={velocity:?}",
                player.slot
            );
        }
        Ok(())
    }

    pub(super) fn restore_pawn_movement(&mut self) -> Result<(), Fault> {
        let temporary = self.release_temporary_movement();
        self.restore_owned_speed();
        self.restore_owned_gravity();
        temporary
    }

    pub(super) fn restore_owned_speed(&mut self) {
        let Some(speed) = owned_value_to_restore(Some(self.speed), self.player, LivePlayer::resolve_present(self.player.slot)) else {
            return;
        };
        if self.speed_written.is_none() || !self.speed_owned_now(s2sdk::GetClientSpeed(self.player.slot)) {
            self.speed_written = None;
            return;
        }
        s2sdk::SetClientSpeed(self.player.slot, speed);
        self.speed_written = None;
    }

    pub(super) fn write_owned_gravity(&mut self, gravity: f32) {
        if self.gravity_relinquished || self.temporary_movement.is_some() {
            return;
        }
        if !speed_matches(s2sdk::GetClientGravity(self.player.slot), gravity) {
            self.gravity_written = Some(gravity);
            s2sdk::SetClientGravity(self.player.slot, gravity);
        } else if self.gravity_written.is_some_and(|ours| !speed_matches(ours, gravity)) {
            self.gravity_written = None;
        }
    }

    pub(super) fn restore_owned_gravity(&mut self) {
        if self.temporary_movement.is_some() || self.gravity_relinquished {
            return;
        }
        if LivePlayer::resolve_present(self.player.slot) != Some(self.player) {
            return;
        }
        let Some(written) = self.gravity_written else { return };
        let current = s2sdk::GetClientGravity(self.player.slot);
        let ladder_reset_still_owned = self.was_on_ladder && speed_matches(current, 1.0);
        if !ladder_reset_still_owned && owned_float_to_restore(self.gravity, Some(written), current).is_none() {
            self.gravity_written = None;
            return;
        }
        s2sdk::SetClientGravity(self.player.slot, self.gravity);
        self.gravity_written = None;
        self.was_on_ladder = false;
    }
}

pub(super) fn speed_matches(actual: f32, expected: f32) -> bool {
    actual.is_finite() && (actual - expected).abs() <= 0.0001
}

pub(super) fn ghost_targets_slot(ghost: funrounds_core::v2::GhostSettings, slot: i32) -> bool {
    let team = s2sdk::GetClientTeam(slot);
    matches!(team, s2sdk::CSTeam::T | s2sdk::CSTeam::CT) && ghost.team_filter.matches_cs_team(team == s2sdk::CSTeam::T)
}

pub(super) fn ghost_speed_multiplier(ghost: Option<funrounds_core::v2::GhostSettings>, slot: i32) -> f32 {
    ghost
        .filter(|settings| settings.speed_multiplier != 1.0 && ghost_targets_slot(*settings, slot))
        .map_or(1.0, |settings| settings.speed_multiplier)
}

pub(super) fn composed_speed(base: f32, health: f32, periodic: f32) -> Result<f32, &'static str> {
    let speed = base * health * periodic;
    if !speed.is_finite() || speed < 0.0 {
        return Err("combined movement speed must be finite and nonnegative");
    }
    Ok(speed)
}

pub(super) fn adjusted_movement(base: f32, draw: Option<f32>) -> f32 {
    draw.map_or(base, |value| ((f64::from(base) - 1.0) + f64::from(value)).max(0.0) as f32)
}

pub(super) fn composed_gravity(base: f32, periodic: f32) -> Result<f32, &'static str> {
    let gravity = base * periodic;
    if !base.is_finite() || base <= 0.0 || !periodic.is_finite() || periodic <= 0.0 || !gravity.is_finite() || gravity <= 0.0 {
        return Err("combined movement gravity must be finite and positive");
    }
    Ok(gravity)
}

pub(super) fn merge_movement_scale(
    current: Option<funrounds_core::MovementScale>,
    update: funrounds_core::MovementScale,
) -> funrounds_core::MovementScale {
    let current = current.unwrap_or(funrounds_core::MovementScale { speed: None, gravity: None });
    funrounds_core::MovementScale {
        speed: update.speed.or(current.speed),
        gravity: update.gravity.or(current.gravity),
    }
}

pub(super) fn read_move_type(player: LivePlayer) -> Result<i64, String> {
    // Cleanup also reads the captured pawn after death, before it is removed.
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err("player identity changed before move-type access".into());
    }
    if s2sdk::GetSchemaOffset(&Str::from_str(MOVE_TYPE_CLASS), &Str::from_str(MOVE_TYPE_FIELD)) < 0 {
        return Err(format!("{MOVE_TYPE_CLASS}.{MOVE_TYPE_FIELD} schema unavailable"));
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err("player pawn handle changed before move-type access".into());
    }
    Ok(s2sdk::GetEntSchema2(
        pawn,
        &Str::from_str(MOVE_TYPE_CLASS),
        &Str::from_str(MOVE_TYPE_FIELD),
        0,
    ))
}

pub(super) fn wall_hang_jump_held(player: LivePlayer) -> Result<bool, Fault> {
    const IN_JUMP: i64 = 1 << 1;
    let fail = |reason: &str| Fault::mechanism(Mechanism::WallHang, reason);
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed before jump state read"));
    }
    for (class, field) in [
        ("CBasePlayerPawn", "m_pMovementServices"),
        ("CPlayer_MovementServices", "m_nQueuedButtonDownMask"),
        ("CPlayer_MovementServices", "m_nQueuedButtonChangeMask"),
        ("CPlayer_MovementServices", "m_nButtons"),
        ("CInButtonState", "m_pButtonStates"),
    ] {
        if s2sdk::GetSchemaOffset(&Str::from_str(class), &Str::from_str(field)) < 0 {
            return Err(fail("live player jump-input schema unavailable"));
        }
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return Err(Fault::cancelled("player pawn handle changed before jump state read"));
    }
    let movement = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_pMovementServices"), 0) as usize;
    if movement == 0 {
        return Err(fail("live player movement services unavailable"));
    }
    let button_state = s2sdk::GetEntSchema2(movement, &Str::from_str("CPlayer_MovementServices"), &Str::from_str("m_nButtons"), 0) as usize;
    if button_state == 0 {
        return Err(fail("live player button state unavailable"));
    }
    let queued_down = s2sdk::GetEntSchema2(
        movement,
        &Str::from_str("CPlayer_MovementServices"),
        &Str::from_str("m_nQueuedButtonDownMask"),
        0,
    );
    let queued_change = s2sdk::GetEntSchema2(
        movement,
        &Str::from_str("CPlayer_MovementServices"),
        &Str::from_str("m_nQueuedButtonChangeMask"),
        0,
    );
    let down = s2sdk::GetEntSchema2(button_state, &Str::from_str("CInButtonState"), &Str::from_str("m_pButtonStates"), 0);
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed while reading jump input"));
    }
    let held = if queued_change & IN_JUMP != 0 {
        queued_down & IN_JUMP != 0
    } else {
        down & IN_JUMP != 0
    };
    Ok(held)
}

fn wall_hang_world_contact(player: LivePlayer) -> Result<bool, Fault> {
    const SWEEP_DISTANCE: f32 = 2.0;
    const INSET: f32 = 0.5;
    const DIAGONAL: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const DIRECTIONS: [(f32, f32); 8] = [
        (1.0, 0.0),
        (DIAGONAL, DIAGONAL),
        (0.0, 1.0),
        (-DIAGONAL, DIAGONAL),
        (-1.0, 0.0),
        (-DIAGONAL, -DIAGONAL),
        (0.0, -1.0),
        (DIAGONAL, -DIAGONAL),
    ];
    let skip = |reason| {
        crate::logging::warning("movement", i64::from(player.slot), "wall_hang_contact", reason);
        Ok(false)
    };
    if LivePlayer::resolve_present(player.slot) != Some(player)
        || !s2sdk::IsValidEntHandle(player.pawn_handle)
        || s2sdk::EntHandleToEntPointer(player.pawn_handle) == 0
    {
        return Err(Fault::cancelled("wall-hang pawn identity changed before hull query"));
    }
    for (class, field) in [
        ("CBaseEntity", "m_pCollision"),
        ("CCollisionProperty", "m_vecMins"),
        ("CCollisionProperty", "m_vecMaxs"),
    ] {
        if s2sdk::GetSchemaOffset(&Str::from_str(class), &Str::from_str(field)) < 0 {
            return Err(Fault::mechanism(Mechanism::WallHang, "live pawn collision-hull schema unavailable"));
        }
    }
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    let collision = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    if collision == 0 {
        return skip("live pawn collision property unavailable");
    }
    let entity_mins = s2sdk::GetEntSchemaVector3D2(collision, &Str::from_str("CCollisionProperty"), &Str::from_str("m_vecMins"), 0);
    let entity_maxs = s2sdk::GetEntSchemaVector3D2(collision, &Str::from_str("CCollisionProperty"), &Str::from_str("m_vecMaxs"), 0);
    if ![entity_mins.x, entity_mins.y, entity_mins.z, entity_maxs.x, entity_maxs.y, entity_maxs.z]
        .iter()
        .all(|value| value.is_finite())
        || entity_maxs.x <= entity_mins.x
        || entity_maxs.y <= entity_mins.y
        || entity_maxs.z - entity_mins.z < 24.0
    {
        return skip("live pawn collision hull is malformed");
    }
    let mins = Vec3 {
        x: entity_mins.x + INSET,
        y: entity_mins.y + INSET,
        z: entity_mins.z + INSET,
    };
    let maxs = Vec3 {
        x: entity_maxs.x - INSET,
        y: entity_maxs.y - INSET,
        z: entity_maxs.z - INSET,
    };
    if maxs.x <= mins.x || maxs.y <= mins.y || maxs.z <= mins.z {
        return skip("live pawn collision hull is too small for the movement trace");
    }
    let origin = s2sdk::GetClientAbsOrigin(player.slot);
    if ![origin.x, origin.y, origin.z].iter().all(|value| value.is_finite()) {
        return skip("live player origin is not finite");
    }
    let mut best_gap = f32::INFINITY;
    for (x, y) in DIRECTIONS {
        let start = origin;
        let end = Vec3 {
            x: origin.x + x * SWEEP_DISTANCE,
            y: origin.y + y * SWEEP_DISTANCE,
            z: origin.z,
        };
        let mut position = Vec3::default();
        let mut fraction = f32::NAN;
        let mut hit = false;
        let mut hit_handle = -1;
        let mut start_solid = false;
        let mut normal = Vec3::default();
        if !crate::imomoe_native_base::TracePlayerMovementHull(
            player.pawn_handle,
            &start,
            &end,
            &mins,
            &maxs,
            &mut position,
            &mut fraction,
            &mut hit,
            &mut hit_handle,
            &mut start_solid,
            &mut normal,
        ) {
            return skip("native player movement-hull query failed");
        }
        if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
            return skip("native movement-hull query returned a malformed fraction");
        }
        if !hit || start_solid || !s2sdk::IsValidEntHandle(hit_handle) {
            continue;
        }
        if hit_handle != s2sdk::EntIndexToEntHandle(0) || s2sdk::GetEntityClassname(hit_handle).as_str() != "worldent" {
            continue;
        }
        let normal_length = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
        if !normal_length.is_finite() || !(0.8..=1.2).contains(&normal_length) {
            return skip("native movement-hull query returned a malformed world normal");
        }
        let gap = fraction * SWEEP_DISTANCE;
        if funrounds_core::wall_hang_contact_eligible(true, true, true, true, start_solid, gap, normal.z) {
            best_gap = best_gap.min(gap);
        }
    }
    Ok(best_gap.is_finite())
}

fn stop_temporary_player_velocity(player: LivePlayer) -> Result<(), Fault> {
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed before temporary movement velocity clamp"));
    }
    let zero = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    s2sdk::SetEntityAbsVelocity(player.pawn_handle, &zero);
    Ok(())
}
