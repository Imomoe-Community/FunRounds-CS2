// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::render::{self, BodyRender};
use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    s2sdk,
};
use plugify::Str;

const RAGDOLL_CLASS: &str = "CBaseAnimGraph";
const RAGDOLL_ENABLED: &str = "m_bRagdollEnabled";

pub(crate) fn probe() -> Probe {
    let mut probe = render::probe();
    probe.schema(RAGDOLL_CLASS, RAGDOLL_ENABLED);
    probe
}

// CS2 arms the client ragdoll after calling player_death. Hold its gate only
// through the death stack; the non-ragdoll client also needs the dead body hidden.
#[derive(Default)]
pub(crate) struct DeathPresentation {
    suppressed_pawns: Vec<(i32, Mechanism)>,
    hidden_bodies: Vec<(BodyRender, Mechanism)>,
}

impl DeathPresentation {
    pub(super) fn retain_body(&mut self, body: BodyRender, mechanism: Mechanism) {
        self.hidden_bodies.retain(|(old, _)| s2sdk::IsValidEntHandle(old.pawn));
        self.hidden_bodies.push((body, mechanism));
    }

    pub(crate) fn has_body(&self, pawn: i32) -> bool {
        self.hidden_bodies.iter().any(|(body, _)| body.pawn == pawn)
    }

    pub(crate) fn hide_body(&mut self, pawn: i32, mechanism: Mechanism) -> Result<(), Fault> {
        if let Some((body, _)) = self.hidden_bodies.iter_mut().find(|(body, _)| body.pawn == pawn) {
            return body.hide().map_err(|error| Fault::mechanism(mechanism, error));
        }
        let body = BodyRender::capture_hidden(pawn).map_err(|error| Fault::mechanism(mechanism, error))?;
        self.retain_body(body, mechanism);
        Ok(())
    }

    pub(crate) fn restore_bodies(&mut self, release: impl Fn(i32) -> bool) -> Result<(), Fault> {
        let mut fault = None;
        self.hidden_bodies.retain(|(body, mechanism)| {
            if !s2sdk::IsValidEntHandle(body.pawn) {
                return false;
            }
            if !release(body.pawn) {
                return true;
            }
            match body.restore() {
                Ok(()) => false,
                Err(error) => {
                    fault.get_or_insert_with(|| Fault::mechanism(*mechanism, error));
                    true
                }
            }
        });
        fault.map_or(Ok(()), Err)
    }

    pub(crate) fn suppress_ragdoll(&mut self, pawn: i32, mechanism: Mechanism) -> Result<(), Fault> {
        let Some(entity) = render::entity_pointer(pawn).ok() else {
            return Ok(());
        };
        let class = Str::from_str(RAGDOLL_CLASS);
        let field = Str::from_str(RAGDOLL_ENABLED);
        if s2sdk::GetEntSchema2(entity, &class, &field, 0) == 0 {
            return Ok(());
        }
        s2sdk::SetEntSchema2(entity, &class, &field, 0, true, 0);
        if s2sdk::GetEntSchema2(entity, &class, &field, 0) != 0 {
            return Err(Fault::mechanism(mechanism, format!("could not suppress client ragdoll for pawn {pawn}")));
        }
        self.suppressed_pawns.push((pawn, mechanism));
        Ok(())
    }

    pub(crate) fn restore_ragdoll_gates(&mut self) -> Result<(), Fault> {
        if self.suppressed_pawns.is_empty() {
            return Ok(());
        }
        let class = Str::from_str(RAGDOLL_CLASS);
        let field = Str::from_str(RAGDOLL_ENABLED);
        self.suppressed_pawns.retain(|&(pawn, _)| {
            let Some(entity) = render::entity_pointer(pawn).ok() else { return false };
            if s2sdk::GetEntSchema2(entity, &class, &field, 0) != 0 {
                return false;
            }
            s2sdk::SetEntSchema2(entity, &class, &field, 1, true, 0);
            s2sdk::GetEntSchema2(entity, &class, &field, 0) == 0
        });
        self.suppressed_pawns.first().map_or(Ok(()), |&(pawn, mechanism)| {
            Err(Fault::mechanism(
                mechanism,
                format!("could not restore the client ragdoll gate for pawn {pawn}"),
            ))
        })
    }

    pub(crate) fn discard_map(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_clean(&self, round_transition: bool) -> bool {
        self.hidden_bodies.is_empty() && (round_transition || self.suppressed_pawns.is_empty())
    }
}
