// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::{MovementScale, Mutator, MutatorDraw, MutatorFailure, MutatorRule, MutatorSkip};
use rand::prelude::IteratorRandom;

const SOLO_HEAD_SCALE: f32 = 1.5;
const GROUND_ACCELERATION: f32 = 10.0;

pub(super) struct State {
    round: RoundGeneration,
    all: MutatorDraw<Pick>,
    solo: MutatorDraw<(PlayerIdentity, Pick)>,
    pending: Vec<Notice>,
    pub(super) needs_input_gate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Flag,
    Number { value: f32, changed: bool },
}

impl Pick {
    fn player(multiplier: Option<f32>) -> Self {
        multiplier.map_or(Self::Flag, |value| Self::Number {
            value,
            changed: value != 1.0,
        })
    }

    fn changed(self) -> bool {
        !matches!(self, Self::Number { changed: false, .. })
    }

    fn value(self) -> Option<f32> {
        match self {
            Self::Flag => None,
            Self::Number { value, .. } => Some(value),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Notice {
    ability: Mutator,
    target: Option<PlayerIdentity>,
}

impl State {
    fn all_has(&self, mutator: Mutator) -> bool {
        self.all.picked(mutator).is_some()
    }

    pub(super) fn heads(&self) -> Option<composed::RoundHeads> {
        if self.all_has(Mutator::BigHead) {
            Some(composed::RoundHeads::All)
        } else {
            self.solo.picked(Mutator::BigHead).map(|&(player, _)| composed::RoundHeads::Solo {
                player,
                scale: SOLO_HEAD_SCALE,
            })
        }
    }

    fn self_push_for(&self, player: PlayerIdentity) -> bool {
        self.solo
            .picked(Mutator::SelfPush)
            .is_some_and(|(chosen, _)| chosen.same_connection(player))
    }

    fn movement(&self, player: PlayerIdentity) -> MovementScale {
        let scale = |ability| {
            self.solo
                .picked(ability)
                .filter(|(id, _)| id.same_connection(player))
                .and_then(|(_, pick)| pick.value())
                .or_else(|| self.all.picked(ability).and_then(|pick| pick.value()))
                .filter(|&v| v != 1.0)
        };
        MovementScale {
            speed: scale(Mutator::Speed),
            gravity: scale(Mutator::Gravity),
        }
    }

    pub(super) fn applied_notices(&mut self, effect: &Effect, mode: &funrounds_core::Mode, out: &mut Vec<Notice>) {
        self.pending.retain(|notice| {
            if notice.target.is_none_or(|p| p.same_connection(effect.identity)) && effect.movement_mutator_applied(mode, notice.ability) {
                out.push(*notice);
                false
            } else {
                true
            }
        });
    }

    fn status(&self) -> String {
        format!(
            "mutators.all={} mutators.solo={}",
            draw_status(&self.all, |mutator, value| pick_label(mutator, value.value())),
            draw_status(&self.solo, |mutator, (player, value)| format!(
                "{}@slot{}",
                pick_label(mutator, value.value()),
                player.slot
            )),
        )
    }
}

fn pick_label(mutator: Mutator, value: Option<f32>) -> String {
    value.map_or_else(|| mutator.to_string(), |value| format!("{mutator}={value}"))
}

fn draw_status<T>(draw: &MutatorDraw<T>, label: impl Fn(Mutator, &T) -> String) -> String {
    match draw {
        MutatorDraw::Disabled => "disabled".into(),
        MutatorDraw::Miss => "chance_miss".into(),
        MutatorDraw::EmptyPool => "empty_pool".into(),
        MutatorDraw::Rolled { picked, skipped } => format!(
            "[{}] skipped=[{}]",
            picked.iter().map(|(ability, value)| label(*ability, value)).collect::<Vec<_>>().join(","),
            skipped
                .iter()
                .map(|(ability, reason)| format!("{ability}:{reason}"))
                .collect::<Vec<_>>()
                .join(","),
        ),
    }
}

fn select<R: rand::Rng>(
    rules: &funrounds_core::Mutators,
    round: RoundGeneration,
    rng: &mut R,
    mut check: impl FnMut(Mutator) -> Result<(), MutatorSkip>,
    mut solo: impl FnMut(Mutator, &mut R) -> Result<PlayerIdentity, MutatorSkip>,
    mut prepare_value: impl FnMut(Mutator, Option<f32>) -> Result<Pick, MutatorFailure<Fault>>,
) -> Result<State, Fault> {
    let all = MutatorRule::try_draw(rules.all.as_ref(), rng, |ability, rng| {
        check(ability)?;
        let value = rules.all.as_ref().and_then(|rule| rule.sample_value(ability, rng));
        prepare_value(ability, value)
    })?;
    let solo = MutatorRule::try_draw(rules.solo.as_ref(), rng, |ability, rng| {
        check(ability)?;
        if all.picked(ability).is_some_and(|pick| pick.changed()) {
            return Err(MutatorSkip::AllConflict.into());
        }
        let target = solo(ability, rng)?;
        let value = rules.solo.as_ref().and_then(|rule| rule.sample_value(ability, rng));
        Ok((target, prepare_value(ability, value)?))
    })?;
    let mut pending = Vec::new();
    if let MutatorDraw::Rolled { picked, .. } = &all {
        pending.extend(
            picked
                .iter()
                .filter(|(_, pick)| pick.changed())
                .map(|&(ability, _)| Notice { ability, target: None }),
        );
    }
    if let MutatorDraw::Rolled { picked, .. } = &solo {
        pending.extend(
            picked
                .iter()
                .filter(|(_, (_, pick))| pick.changed())
                .map(|&(ability, (player, _))| Notice {
                    ability,
                    target: Some(player),
                }),
        );
    }
    Ok(State {
        round,
        all,
        solo,
        pending,
        needs_input_gate: false,
    })
}

// The draw can become zero later, when a Boss or ghost grant changes the base.
fn speed_can_stop(mode: &funrounds_core::Mode, draw: f32) -> bool {
    let can_stop = |role: funrounds_core::PlayerCapabilities| {
        let ghost = role.ghost.or(mode.ghost).filter(|ghost| ghost.team != funrounds_core::TeamFilter::None);
        let base = role.speed.unwrap_or(mode.speed) * ghost.map_or(1.0, |g| g.speed_multiplier.min(1.0));
        f64::from(base) + f64::from(draw) <= 1.0
    };
    can_stop(Default::default()) || mode.grants(can_stop)
}

impl Runtime {
    pub(super) fn prepare_mutators(&mut self) -> Result<Option<State>, Fault> {
        if self.round.is_none() || !self.classic_enabled() || self.controller.phase() != Phase::Preparing {
            return Ok(None);
        }
        let round = self.controller.generation();
        if self.mutators.as_ref().is_some_and(|state| state.round == round) {
            return Ok(None);
        }
        let Some(mode) = self.controller.current_mode() else { return Ok(None) };
        if mode.mutators.all.is_none() && mode.mutators.solo.is_none() {
            return Ok(None);
        }
        // No draws from the gameplay RNG, including when falling short of count.
        let mut rng = match StdRng::try_from_rng(&mut rand::rngs::SysRng) {
            Ok(rng) => rng,
            Err(error) => {
                crate::logging::emit!(Warn, "mutators", "mutators: could not initialize round randomness: {error}");
                return Ok(None);
            }
        };
        let caps = self.controller.capabilities();
        let parameters = &mut self.parameters;
        let mut needs_input_gate = false;
        let pose = &mut self.pose_motion;
        let mut state = select(
            &mode.mutators,
            round,
            &mut rng,
            |ability| {
                ability.availability(mode, caps)?;
                if ability == Mutator::BigHead && !composed::big_head_supported() {
                    return Err(MutatorSkip::DependencyUnavailable);
                }
                Ok(())
            },
            |_, rng| {
                (0..s2sdk::GetMaxClients())
                    .filter_map(|slot| {
                        let player = LivePlayer::resolve(slot)?;
                        let identity = self.players.connection_identity(slot)?;
                        if self.controllers.get(&slot) != Some(&player.controller_handle) || !playing_pawn(player) {
                            return None;
                        }
                        Some(identity)
                    })
                    .choose(rng)
                    .ok_or(MutatorSkip::NoEligiblePlayer)
            },
            |ability, value| {
                let shared = match ability {
                    Mutator::GroundAcceleration => Some(
                        parameters
                            .write_number(parameters::GROUND_ACCELERATE, GROUND_ACCELERATION)
                            .map(|()| Pick::Flag),
                    ),
                    Mutator::Friction => Some(
                        parameters
                            .write_coefficient(parameters::GROUND_FRICTION, value.expect("configured friction coefficient"))
                            .map(|(before, actual)| Pick::Number {
                                value: actual as f32,
                                changed: actual != before,
                            }),
                    ),
                    _ => None,
                };
                if let Some(write) = shared {
                    return write.map_err(|error| match error {
                        parameters::WriteFailure::Rejected(reason) => {
                            crate::logging::emit!(Warn, "mutators", "mutators.all {ability}: {reason}");
                            MutatorFailure::Skip(MutatorSkip::ApplyFailed)
                        }
                        parameters::WriteFailure::CleanupPending(reason) => MutatorFailure::Abort(Fault::round(reason)),
                    });
                }
                if ability == Mutator::Speed && value.is_some_and(|draw| speed_can_stop(mode, draw)) && !needs_input_gate {
                    let supported = unsafe {
                        std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SetPoseMoveAssist)
                            .read()
                            .is_some()
                            && crate::imomoe_native_base::__imomoe_native_base_HasPoseMoveSupport.is_some_and(|probe| probe())
                    };
                    if !supported {
                        return Err(MutatorSkip::DependencyUnavailable.into());
                    }
                    if let Err(error) = pose.apply_pose(true) {
                        if error.scope == Scope::Global {
                            return Err(MutatorFailure::Abort(error));
                        }
                        crate::logging::emit!(Warn, "mutators", "speed input hook unavailable: {error}");
                        return Err(MutatorSkip::ApplyFailed.into());
                    }
                    needs_input_gate = true;
                }
                Ok(Pick::player(value))
            },
        )?;
        state.needs_input_gate = needs_input_gate;
        Ok(Some(state))
    }

    pub(super) fn publish_mutators(&mut self, mut state: State) {
        crate::logging::emit!(Info, "mutators", "{}", state.status());
        // Movement is announced on a committed player write, not on a draw that
        // might still be waiting for a pawn (or be rejected for that life).
        state.pending.retain(|notice| {
            if !matches!(notice.ability, Mutator::Speed | Mutator::Gravity) {
                self.announce_mutator(*notice);
                false
            } else {
                true
            }
        });
        self.mutators = Some(state);
        for slot in self.effects.keys().copied().collect::<Vec<_>>() {
            self.sync_movement_mutators(slot);
        }
    }

    pub(super) fn sync_movement_mutators(&mut self, slot: i32) {
        let Some(state) = self.mutators.as_mut() else { return };
        let Some(effect) = self.effects.get_mut(&slot).filter(|e| !e.has_pending_loadout() && e.round == state.round) else {
            return;
        };
        let Some(mode) = self.controller.current_mode() else { return };
        let Some(player) = LivePlayer::resolve(slot).filter(|p| {
            self.players.identity(slot) == Some(effect.identity)
                && p.pawn_handle as u32 == effect.identity.pawn_handle
                && self.controllers.get(&slot) == Some(&p.controller_handle)
                && playing_pawn(*p)
        }) else {
            return;
        };
        let speed_owned = self.suicides.active(player) || self.chrono.stasis.owns_speed(player);
        let movement = effect.set_movement_mutators(mode, state.movement(effect.identity), speed_owned);
        let mut notices = Vec::new();
        state.applied_notices(effect, mode, &mut notices);
        if let Err(error) = movement {
            self.record_fault(error);
        }
        for notice in notices {
            self.announce_mutator(notice);
        }
    }

    pub(super) fn announce_mutator(&self, notice: Notice) {
        use Mutator::*;
        if let Some(target) = notice.target {
            let personal = match notice.ability {
                BigHead => "mutator.you.big_head",
                SelfPush => "mutator.you.self_push",
                Speed => "mutator.you.speed",
                Gravity => "mutator.you.gravity",
                GroundAcceleration | Friction => return,
            };
            let name = crate::game::player_name(target.slot);
            let prefix = crate::i18n::ChatPrefix::default();
            for slot in 0..s2sdk::GetMaxClients() {
                if s2sdk::IsClientInGame(slot) {
                    let message = if slot == target.slot {
                        self.text(slot, personal, &[])
                    } else {
                        self.text(slot, "mutator.other", &[("player", &name)])
                    };
                    crate::i18n::send_chat_with_prefix(slot, &message, &prefix);
                }
            }
        } else {
            let key = match notice.ability {
                BigHead => "mutator.all.big_head",
                GroundAcceleration => "mutator.all.acceleration",
                Friction => "mutator.all.friction",
                Speed => "mutator.all.speed",
                Gravity => "mutator.all.gravity",
                SelfPush => return,
            };
            self.broadcast(key, &[]);
        }
    }

    pub(super) fn mutator_self_push(&self, player: LivePlayer, identity: Option<PlayerIdentity>) -> bool {
        identity.is_some_and(|identity| {
            self.mutators
                .as_ref()
                .is_some_and(|state| state.round == self.controller.generation() && state.self_push_for(identity))
                && playing_pawn(player)
        })
    }

    pub(super) fn mutator_status(&self) -> String {
        self.mutators
            .as_ref()
            .map_or_else(|| "mutators.all=inactive mutators.solo=inactive".into(), State::status)
    }
}

pub(super) fn playing_pawn(player: LivePlayer) -> bool {
    matches!(s2sdk::GetClientTeam(player.slot), s2sdk::CSTeam::T | s2sdk::CSTeam::CT) && player.pawn_controller().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_global_draw_keeps_its_slot_and_does_not_veto_a_personal_speed() {
        use funrounds_core::{Config, PlayerTracker};
        use rand::SeedableRng;
        let config = Config::parse(
            r#"{"mutator_pools":{"s":["speed"]},"modes":[{"id":"a","name":"A","description":"A","enabled":true,
            "mutators":{"all":{"pool":"s","speed":1},"solo":{"pool":"s","speed":0}}}]}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        let mut players = PlayerTracker::default();
        players.connect(2);
        let player = players.spawn(2, 1, 20).unwrap();
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
        let mut rng = StdRng::seed_from_u64(9);
        let selected = select(
            &mode.mutators,
            round,
            &mut rng,
            |_| Ok(()),
            |_, _| Ok(player),
            |_, value| Ok(Pick::player(value)),
        )
        .unwrap();
        assert_eq!(selected.all.picked(Mutator::Speed), Some(&Pick::player(Some(1.))));
        assert_eq!(selected.movement(player).speed, Some(0.));
        assert_eq!(selected.pending.len(), 1);
        assert_eq!(selected.pending[0].target, Some(player));
        let unavailable = select(
            &mode.mutators,
            round,
            &mut rng,
            |_| Ok(()),
            |_, _| Ok(player),
            |_, draw| {
                if draw.is_some_and(|v| speed_can_stop(mode, v)) {
                    Err(MutatorSkip::DependencyUnavailable.into())
                } else {
                    Ok(Pick::player(draw))
                }
            },
        )
        .unwrap();
        assert_eq!(unavailable.all.picked(Mutator::Speed), Some(&Pick::player(Some(1.))));
        assert!(unavailable.movement(player).speed.is_none() && unavailable.pending.is_empty());
    }

    #[test]
    fn mutator_priority_filters_only_the_conflicting_or_unavailable_pick() {
        use funrounds_core::{Config, PlayerTracker};
        use rand::{SeedableRng, rngs::StdRng};
        let mut players = PlayerTracker::default();
        players.connect(2);
        let player = players.spawn(2, 1, 200).unwrap();
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
        let mut rng = StdRng::seed_from_u64(71);
        let config = Config::parse(
            r#"{"defaults":{"mutators":{"all":{"count":2},"solo":{"count":2}}},
            "modes":[{"id":"test","enabled":true,"name":"Test","description":"Test"}]}"#,
        )
        .unwrap();
        let rules = &config.modes[0].mutators;

        let selected = select(
            rules,
            round,
            &mut rng,
            |ability| {
                if ability == Mutator::GroundAcceleration {
                    Err(MutatorSkip::DependencyUnavailable)
                } else {
                    Ok(())
                }
            },
            |ability, _| {
                assert_eq!(ability, Mutator::SelfPush);
                Ok(player)
            },
            |_, value| Ok(Pick::player(value)),
        )
        .unwrap();
        assert_eq!(
            selected.status(),
            "mutators.all=[big_head] skipped=[ground_acceleration:dependency_unavailable] mutators.solo=[self_push@slot2] skipped=[big_head:all_conflict]"
        );
    }
}
