// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::s2sdk;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TransmitPair {
    pub recipient_slot: i32,
    pub entity_handle: i32,
}

impl TransmitPair {
    pub(crate) const fn new(recipient_slot: i32, entity_handle: i32) -> Self {
        Self {
            recipient_slot,
            entity_handle,
        }
    }
}

#[derive(Default, Debug)]
pub(crate) struct TransmitLease {
    owned: BTreeSet<TransmitPair>,
}

impl TransmitLease {
    // S2SDK exposes a shared hidden-pair set without owner counts. Claim only pairs
    // absent before this lease hides them; pre-existing entries stay untouched.
    pub(crate) fn sync(&mut self, desired: impl IntoIterator<Item = TransmitPair>) -> Result<(), String> {
        let desired = desired.into_iter().collect::<BTreeSet<_>>();
        if desired.is_empty() && self.owned.is_empty() {
            return Ok(());
        }

        let Some(get_hidden) = (unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_GetHiddenTransmitEntities).read() }) else {
            return Err("GetHiddenTransmitEntities import is unavailable".into());
        };
        let Some(hide) = (unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_HideTransmitEntity).read() }) else {
            return Err("HideTransmitEntity import is unavailable".into());
        };
        let Some(show) = (unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_ShowTransmitEntity).read() }) else {
            return Err("ShowTransmitEntity import is unavailable".into());
        };

        let slots = desired
            .iter()
            .chain(self.owned.iter())
            .map(|pair| pair.recipient_slot)
            .collect::<BTreeSet<_>>();
        let mut hidden = BTreeMap::new();
        for slot in slots {
            hidden.insert(slot, unsafe { get_hidden(slot) }.iter().copied().collect::<BTreeSet<_>>());
        }

        let (to_hide, to_show) = reconcile(&mut self.owned, &desired, &mut hidden);
        for pair in to_hide {
            unsafe { hide(pair.recipient_slot, pair.entity_handle) };
        }
        for pair in to_show {
            unsafe { show(pair.recipient_slot, pair.entity_handle) };
        }
        Ok(())
    }

    pub(crate) fn clear(&mut self) -> Result<(), String> {
        self.sync(std::iter::empty())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }
}

fn reconcile(
    owned: &mut BTreeSet<TransmitPair>,
    desired: &BTreeSet<TransmitPair>,
    hidden: &mut BTreeMap<i32, BTreeSet<i32>>,
) -> (Vec<TransmitPair>, Vec<TransmitPair>) {
    // The SDK clears its transmit list at round start. Reclaim our desired pairs
    // after that reset, but never claim a pair already hidden by another consumer.
    owned.retain(|pair| {
        hidden
            .get(&pair.recipient_slot)
            .is_some_and(|entities| entities.contains(&pair.entity_handle))
    });

    let to_show = owned.difference(desired).copied().collect::<Vec<_>>();
    for pair in &to_show {
        if let Some(entities) = hidden.get_mut(&pair.recipient_slot) {
            entities.remove(&pair.entity_handle);
        }
        owned.remove(pair);
    }

    let mut to_hide = Vec::new();
    let candidates = desired.difference(owned).copied().collect::<Vec<_>>();
    for pair in candidates {
        let was_hidden = hidden
            .get(&pair.recipient_slot)
            .is_some_and(|entities| entities.contains(&pair.entity_handle));
        if was_hidden {
            continue;
        }
        to_hide.push(pair);
        owned.insert(pair);
        hidden.entry(pair.recipient_slot).or_default().insert(pair.entity_handle);
    }
    (to_hide, to_show)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugify::Arr;
    use std::sync::Mutex;

    static MOCK_HIDDEN: Mutex<Option<BTreeMap<i32, BTreeSet<i32>>>> = Mutex::new(None);

    unsafe extern "C" fn mock_get_hidden(slot: i32) -> Arr<i32> {
        let handles: Vec<i32> = MOCK_HIDDEN
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|hidden| hidden.get(&slot))
            .map(|entities| entities.iter().copied().collect())
            .unwrap_or_default();
        Arr::from(handles)
    }

    unsafe extern "C" fn mock_hide(slot: i32, handle: i32) {
        MOCK_HIDDEN.lock().unwrap().as_mut().unwrap().entry(slot).or_default().insert(handle);
    }

    unsafe extern "C" fn mock_show(slot: i32, handle: i32) {
        if let Some(entities) = MOCK_HIDDEN.lock().unwrap().as_mut().unwrap().get_mut(&slot) {
            entities.remove(&handle);
        }
    }

    struct ResetImports;

    impl Drop for ResetImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetHiddenTransmitEntities = None;
                s2sdk::__s2sdk_HideTransmitEntity = None;
                s2sdk::__s2sdk_ShowTransmitEntity = None;
            }
            *MOCK_HIDDEN.lock().unwrap() = None;
        }
    }

    fn pair(slot: i32, entity: i32) -> TransmitPair {
        TransmitPair::new(slot, entity)
    }

    #[test]
    fn hides_only_pairs_not_already_hidden_and_shows_only_pairs_owned_by_this_lease() {
        let existing = pair(3, 0x8000_0011u32 as i32);
        let ours = pair(3, 0x8000_0022u32 as i32);
        let mut owned = BTreeSet::new();
        let mut hidden = BTreeMap::from([(3, BTreeSet::from([existing.entity_handle]))]);

        let (hide, show) = reconcile(&mut owned, &BTreeSet::from([existing, ours]), &mut hidden);
        assert_eq!(hide, [ours]);
        assert!(show.is_empty());
        assert_eq!(owned, BTreeSet::from([ours]));

        let (hide, show) = reconcile(&mut owned, &BTreeSet::new(), &mut hidden);
        assert!(hide.is_empty());
        assert_eq!(show, [ours]);
        assert_eq!(owned, BTreeSet::new());
        assert!(hidden[&3].contains(&existing.entity_handle));
    }

    #[test]
    fn a_sdk_round_reset_reacquires_desired_pairs_without_restoring_stale_entries() {
        let ghost = pair(4, 0x8000_0033u32 as i32);
        let mut owned = BTreeSet::from([ghost]);
        let mut hidden = BTreeMap::from([(4, BTreeSet::new())]);

        let (hide, show) = reconcile(&mut owned, &BTreeSet::from([ghost]), &mut hidden);
        assert_eq!(hide, [ghost]);
        assert!(show.is_empty());
        assert_eq!(owned, BTreeSet::from([ghost]));
    }

    #[test]
    fn disconnect_or_pose_change_releases_only_this_lease_current_pairs() {
        let ghost = pair(4, 0x8000_0044u32 as i32);
        let still_hidden_by_other = pair(4, 0x8000_0055u32 as i32);
        let mut owned = BTreeSet::from([ghost]);
        let mut hidden = BTreeMap::from([(4, BTreeSet::from([ghost.entity_handle, still_hidden_by_other.entity_handle]))]);

        let (hide, show) = reconcile(&mut owned, &BTreeSet::new(), &mut hidden);
        assert!(hide.is_empty());
        assert_eq!(show, [ghost]);
        assert!(owned.is_empty());
        assert!(!hidden[&4].contains(&ghost.entity_handle));
        assert!(hidden[&4].contains(&still_hidden_by_other.entity_handle));
    }

    #[test]
    fn slot_reuse_and_new_enemies_follow_the_current_desired_set() {
        let old = pair(3, 0x8000_0066u32 as i32);
        let new = pair(3, 0x8000_0077u32 as i32);
        let mut owned = BTreeSet::from([old]);
        let mut hidden = BTreeMap::from([(3, BTreeSet::from([old.entity_handle]))]);

        let (hide, show) = reconcile(&mut owned, &BTreeSet::from([new]), &mut hidden);
        assert_eq!(hide, [new]);
        assert_eq!(show, [old]);
        assert_eq!(owned, BTreeSet::from([new]));
    }

    #[test]
    fn transmit_lease_calls_sdk_imports_and_restores_only_its_new_pairs() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_int32_vectors();
        let existing = pair(2, 0x8000_0088u32 as i32);
        let ours = pair(2, 0x8000_0099u32 as i32);
        *MOCK_HIDDEN.lock().unwrap() = Some(BTreeMap::from([(2, BTreeSet::from([existing.entity_handle]))]));
        unsafe {
            s2sdk::__s2sdk_GetHiddenTransmitEntities = Some(mock_get_hidden);
            s2sdk::__s2sdk_HideTransmitEntity = Some(mock_hide);
            s2sdk::__s2sdk_ShowTransmitEntity = Some(mock_show);
        }
        let _reset = ResetImports;

        let mut lease = TransmitLease::default();
        lease.sync([existing, ours]).unwrap();
        assert_eq!(
            MOCK_HIDDEN.lock().unwrap().as_ref().unwrap()[&2],
            BTreeSet::from([existing.entity_handle, ours.entity_handle])
        );

        // The SDK clears all hidden pairs at round start; the next sync reapplies
        // the currently desired ghost state instead of trusting stale local state.
        *MOCK_HIDDEN.lock().unwrap() = Some(BTreeMap::new());
        lease.sync([ours]).unwrap();
        assert_eq!(MOCK_HIDDEN.lock().unwrap().as_ref().unwrap()[&2], BTreeSet::from([ours.entity_handle]));

        lease.clear().unwrap();
        assert!(MOCK_HIDDEN.lock().unwrap().as_ref().unwrap().get(&2).is_none_or(BTreeSet::is_empty));
        assert!(lease.is_empty());
    }
}
