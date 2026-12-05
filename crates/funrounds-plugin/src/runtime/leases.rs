// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Exclusive player resources. Callers validate the current PlayerTask before claiming
//! and return captured engine state before handing a resource to another owner.
//! A lease authorizes writes; it is not a snapshot or a request to restore properties.

use crate::fault::Mechanism;
use funrounds_core::PlayerTask;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "legacy key consumers migrate at their dispatch seams")]
pub(crate) enum InputKey {
    Inspect,
    Use,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resource {
    Camera,
    Movement,
    #[allow(dead_code, reason = "legacy key consumers migrate at their dispatch seams")]
    InputKey(InputKey),
    RenderTransmit,
    FireGate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lease {
    pub task: PlayerTask,
    pub resource: Resource,
    pub owner: Mechanism,
}

#[derive(Default)]
pub(crate) struct Leases(Vec<Lease>);

impl Leases {
    /// Same owner and life can renew. To preempt, restore then release the incumbent.
    pub(crate) fn claim(&mut self, lease: Lease) -> bool {
        if let Some(current) = self
            .0
            .iter()
            .find(|current| current.task.player.slot == lease.task.player.slot && current.resource == lease.resource)
        {
            return *current == lease;
        }
        self.0.push(lease);
        true
    }

    pub(crate) fn held(&self, task: PlayerTask, resource: Resource) -> Option<Lease> {
        self.0.iter().copied().find(|lease| lease.task == task && lease.resource == resource)
    }

    pub(crate) fn release(&mut self, lease: Lease) {
        self.0.retain(|current| *current != lease);
    }

    pub(crate) fn release_owner(&mut self, task: PlayerTask, owner: Mechanism) {
        self.0.retain(|lease| lease.task != task || lease.owner != owner);
    }

    /// Invalidate the exact life (or round). A late event for the old task cannot
    /// release a different pawn using the same slot.
    pub(crate) fn retire(&mut self, task: PlayerTask) {
        self.0.retain(|lease| lease.task != task);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, PlayerTracker, RoundController};

    fn lease(task: PlayerTask, resource: Resource, owner: Mechanism) -> Lease {
        Lease { task, resource, owner }
    }

    fn first_life() -> (RoundController, PlayerTracker, PlayerTask) {
        let round = RoundController::new(None, Capabilities::default()).unwrap();
        let mut players = PlayerTracker::default();
        players.connect(2);
        let player = players.spawn(2, 1, 0x10005).unwrap();
        let task = PlayerTask {
            round: round.generation(),
            player,
        };
        (round, players, task)
    }

    #[test]
    fn another_owner_must_wait_for_release_before_preempting() {
        let (_, _, task) = first_life();
        let mut leases = Leases::default();
        let third = lease(task, Resource::Camera, Mechanism::ThirdPerson);
        let chicken = lease(task, Resource::Camera, Mechanism::ChickenPose);
        assert!(leases.claim(third));
        assert!(leases.claim(third));
        assert!(!leases.claim(chicken));
        leases.release(third);
        assert!(leases.claim(chicken));
        leases.release(third);
        assert_eq!(leases.held(task, Resource::Camera), Some(chicken));
    }

    #[test]
    fn retirement_and_late_cleanup_cannot_touch_a_new_pawn_or_round() {
        let (mut round, mut players, task) = first_life();
        let mut leases = Leases::default();
        let old = lease(task, Resource::Movement, Mechanism::Grapple);
        let next = PlayerTask {
            player: players.spawn(2, 2, 0x20005).unwrap(),
            ..task
        };
        let new = Lease { task: next, ..old };
        assert!(leases.claim(old));
        assert!(leases.held(next, Resource::Movement).is_none());
        assert!(!leases.claim(new));
        leases.retire(task);
        assert!(leases.claim(new));
        leases.release(old);
        leases.retire(task);
        assert_eq!(leases.held(next, Resource::Movement), Some(new));

        round.reset();
        let next_round = PlayerTask {
            round: round.generation(),
            ..next
        };
        assert!(leases.held(next_round, Resource::Movement).is_none());
        leases.retire(next);
        assert!(leases.claim(Lease { task: next_round, ..new }));
    }

    #[test]
    fn owner_cleanup_leaves_other_owners_resources_and_slots_alone() {
        let (_, mut players, task) = first_life();
        players.connect(3);
        let other = PlayerTask {
            player: players.spawn(3, 1, 0x10006).unwrap(),
            ..task
        };
        let mut leases = Leases::default();
        let inspect = lease(task, Resource::InputKey(InputKey::Inspect), Mechanism::Chrono);
        let use_key = lease(task, Resource::InputKey(InputKey::Use), Mechanism::Grapple);
        let render = lease(task, Resource::RenderTransmit, Mechanism::Chrono);
        let other_fire_gate = lease(other, Resource::FireGate, Mechanism::Chrono);
        for value in [inspect, use_key, render, other_fire_gate] {
            assert!(leases.claim(value));
        }
        leases.release_owner(task, Mechanism::Chrono);
        assert!(leases.held(task, inspect.resource).is_none());
        assert!(leases.held(task, render.resource).is_none());
        assert_eq!(leases.held(task, use_key.resource), Some(use_key));
        assert_eq!(leases.held(other, other_fire_gate.resource), Some(other_fire_gate));
    }
}
