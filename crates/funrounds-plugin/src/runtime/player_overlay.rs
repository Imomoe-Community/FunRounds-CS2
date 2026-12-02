// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::Runtime;
use crate::{fault::Fault, game::LivePlayer};
use funrounds_core::{PlayerCapabilities, PlayerTask};

impl Runtime {
    /// Change only this life. The existing Effect remains the sole owner of shared
    /// movement and render properties, including any round-wide contribution.
    pub(super) fn set_player_overlay(&mut self, task: PlayerTask, overlay: PlayerCapabilities, now: f32) -> Result<(), Fault> {
        let Some(player) = LivePlayer::resolve_present(task.player.slot) else {
            return Ok(());
        };
        if self.combat_task(player) != Some(task) {
            return Ok(());
        }
        let Some(mode) = self.controller.current_mode() else { return Ok(()) };
        let previous = self.player_overlay(player);
        if previous == overlay {
            return Ok(());
        }
        let revoke_knives = previous.throwing_knives && !overlay.throwing_knives && !mode.throwing_knives;
        let revoke_blast = previous.explosive_bullets.is_some() && overlay.explosive_bullets.is_none() && mode.explosive_bullets.is_none();
        let change_grapple = previous.grapple != overlay.grapple;
        let new_grapple = mode.grapple.is_none() && previous.grapple.is_none() && overlay.grapple.is_some();
        let release_ghost = previous.ghost.is_some() && overlay.ghost.is_none() && mode.ghost.is_none();

        if revoke_knives {
            self.projectiles.retire_ordinary_knives(task.player);
        }
        if revoke_blast {
            self.revoke_explosive_bullets(task);
        }
        if change_grapple {
            self.cancel_grapple_player(player.slot);
        }
        let Some(mode) = self.controller.current_mode() else { return Ok(()) };
        let Some(effect) = self
            .effects
            .get_mut(&player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round)
        else {
            return Ok(());
        };
        effect.set_overlay(mode, overlay, now, self.suicides.active(player) || self.chrono.stasis.owns_speed(player))?;
        if release_ghost {
            self.ghost.remove_player(player.slot)?;
            self.identification.remove_player(player.slot)?;
        }
        if new_grapple {
            self.say(player.slot, "movement.grapple_help", &[]);
        }
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "player",
                "player_overlay slot={} pawn={} active={}",
                player.slot,
                player.pawn_handle,
                overlay != PlayerCapabilities::default(),
            );
        }
        Ok(())
    }
}
