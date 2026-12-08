// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, parameters};
use crate::{fault::Fault, game::LivePlayer, s2sdk};
use funrounds_core::v2::{self, CapabilityPack, MutatorKey};
use funrounds_core::{Phase, RoundGeneration};
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::collections::BTreeSet;

pub(super) struct State {
    pub(super) round: RoundGeneration,
    player_layers: Vec<CapabilityPack>,
    occupied_world_keys: BTreeSet<MutatorKey>,
    indeterminate_world_keys: BTreeSet<MutatorKey>,
}

impl State {
    pub(super) fn player_layers(&self) -> &[CapabilityPack] {
        &self.player_layers
    }

    pub(super) fn occupied_world_keys(&self) -> &BTreeSet<MutatorKey> {
        &self.occupied_world_keys
    }

    pub(super) fn indeterminate_world_keys(&self) -> &BTreeSet<MutatorKey> {
        &self.indeterminate_world_keys
    }
}

impl Runtime {
    /// Draw the mode's unified v2 world/player pool. Core admission keeps the
    /// occupied/indeterminate-key distinction and retries clean rejections.
    pub(super) fn prepare_v2_world_mutators(&mut self) -> Result<Option<State>, Fault> {
        if self.round.is_none() || self.controller.phase() != Phase::Preparing {
            return Ok(None);
        }
        let Some(mode) = self.controller.current_mode() else { return Ok(None) };
        let Some(settings) = mode.world.mutators.as_ref() else { return Ok(None) };
        let Some(config) = self.controller.config() else { return Ok(None) };
        let mut rng = match StdRng::try_from_rng(&mut rand::rngs::SysRng) {
            Ok(rng) => rng,
            Err(error) => {
                crate::logging::emit!(Warn, "mutators", "v2 world mutator draw failed: {error}");
                return Ok(None);
            }
        };
        let mut warnings = Vec::new();
        let parameters = &mut self.parameters;
        let outcome = v2::draw_world_mutators(
            settings,
            config,
            |entry| {
                let admission = v2::WorldMutatorAdmission::admit_for_mode(mode, entry);
                if admission == v2::WorldMutatorAdmission::Reject {
                    return admission;
                }
                match entry {
                    v2::SampledWorldMutator::World(preset) => match parameters.apply_world_preset(preset) {
                        parameters::PresetWriteOutcome::Applied => admission,
                        parameters::PresetWriteOutcome::Rejected(reason) => {
                            warnings.push(format!("{} rejected: {reason}", preset.id));
                            v2::WorldMutatorAdmission::Reject
                        }
                        parameters::PresetWriteOutcome::Indeterminate(reason) => {
                            warnings.push(format!("{} outcome indeterminate: {reason}", preset.id));
                            v2::WorldMutatorAdmission::Admit {
                                occupancy: v2::WorldMutatorOccupancy::Indeterminate,
                            }
                        }
                    },
                    v2::SampledWorldMutator::Player(_) => admission,
                }
            },
            &mut rng,
        );
        for warning in warnings {
            crate::logging::emit!(Warn, "mutators", "v2 world preset admission: {warning}");
        }
        let mut world_layers = Vec::new();
        for entry in outcome.selected {
            match entry {
                v2::SampledWorldMutator::Player(entry) => world_layers.push(*entry.pack),
                v2::SampledWorldMutator::World(_) => {}
            }
        }
        Ok(Some(State {
            round: self.controller.generation(),
            player_layers: world_layers,
            occupied_world_keys: outcome.occupied_keys,
            indeterminate_world_keys: outcome.indeterminate_keys,
        }))
    }
}

pub(super) fn playing_pawn(player: LivePlayer) -> bool {
    matches!(s2sdk::GetClientTeam(player.slot), s2sdk::CSTeam::T | s2sdk::CSTeam::CT) && player.pawn_controller().is_some()
}
