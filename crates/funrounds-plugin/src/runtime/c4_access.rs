// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    imomoe_native_base as native,
};

type Switch = unsafe extern "C" fn(bool) -> bool;

pub(super) fn capabilities(reasons: &mut Vec<String>) -> (bool, bool) {
    let mut defuse = Probe::default();
    let mut plant = Probe::default();
    unsafe {
        let defuse_switch = native::__imomoe_native_base_SetC4DefuseAccess;
        let plant_switch = native::__imomoe_native_base_SetC4PlantBlocked;
        defuse.require(
            defuse_switch.is_some() && native::__imomoe_native_base_HasC4DefuseAccessSupport.is_some_and(|probe| probe()),
            "native:C4 defuse admission",
        );
        plant.require(
            plant_switch.is_some() && native::__imomoe_native_base_HasC4PlantBlockSupport.is_some_and(|probe| probe()),
            "native:C4 plant admission",
        );
    }
    (defuse.record("c4_defuse_access", reasons), plant.record("block_c4_plant", reasons))
}

#[derive(Default)]
pub(super) struct State {
    defuse: bool,
    plant: bool,
}

fn apply(owned: &mut bool, enabled: bool, switch: Option<Switch>, mechanism: Mechanism) -> Result<(), Fault> {
    if *owned == enabled {
        return Ok(());
    }
    if switch.is_some_and(|set| unsafe { set(enabled) }) {
        *owned = enabled;
        return Ok(());
    }
    // Failed activation can still own partially installed hooks or patches.
    *owned = true;
    Err(Fault::mechanism(
        mechanism,
        format!("could not {} native C4 policy", if enabled { "enable" } else { "restore" }),
    ))
}

impl State {
    pub(super) fn defuse(&mut self, enabled: bool) -> Result<(), Fault> {
        apply(
            &mut self.defuse,
            enabled,
            unsafe { native::__imomoe_native_base_SetC4DefuseAccess },
            Mechanism::C4DefuseAccess,
        )
    }

    pub(super) fn plant(&mut self, blocked: bool) -> Result<(), Fault> {
        apply(
            &mut self.plant,
            blocked,
            unsafe { native::__imomoe_native_base_SetC4PlantBlocked },
            Mechanism::C4PlantBlock,
        )
    }

    pub(super) fn plant_clean(&self) -> bool {
        !self.plant
    }

    pub(super) fn defuse_settled(&self, wanted: bool) -> bool {
        wanted || !self.defuse
    }

    pub(super) fn is_clean(&self) -> bool {
        !self.defuse && !self.plant
    }
}
