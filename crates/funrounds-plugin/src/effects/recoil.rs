// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    fault::{Fault, Mechanism},
    game::LivePlayer,
    s2sdk,
};
use plugify::Str;

const SHAKE_MESSAGE: &str = "CUserMessageShake";
const SHAKE_START_COMMAND: u32 = 0;
const SHAKE_FREQUENCY: f32 = 12.0;
const SHAKE_DURATION: f32 = 0.2;
const NON_FIREARM_WEAPONS: &[&str] = &[
    "weapon_c4",
    "weapon_knife",
    "weapon_knife_t",
    "weapon_decoy",
    "weapon_flashbang",
    "weapon_hegrenade",
    "weapon_incgrenade",
    "weapon_molotov",
    "weapon_smokegrenade",
];

impl super::Effect {
    pub fn observe_ammo(&self, handle: i32) -> Result<String, String> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player)
            || !s2sdk::GetClientWeapons(self.player.slot).iter().any(|weapon| *weapon == handle)
        {
            return Err("shot weapon no longer belongs to the original player".into());
        }
        let classname = s2sdk::GetEntityClassname(handle).to_string();
        let pointer = weapon_pointer(handle, &classname)?;
        let (clip, reserve) = ammo_counts(pointer);
        Ok(format!(
            "post-shot ammo slot={} weapon={classname} handle={handle} clip={} reserve_primary={} tick={} time={}",
            self.player.slot,
            display_count(clip),
            display_count(reserve),
            s2sdk::GetGameTickCount(),
            s2sdk::GetGameTime()
        ))
    }

    pub fn weapon_fire(&mut self, player: LivePlayer) -> Result<Option<String>, Fault> {
        if player != self.player || LivePlayer::resolve(player.slot) != Some(player) {
            return Err(Fault::cancelled("player identity changed before shooting effects"));
        }
        let handle = s2sdk::GetClientActiveWeapon(player.slot);
        if !s2sdk::IsValidEntHandle(handle) || !s2sdk::GetClientWeapons(player.slot).iter().any(|weapon| *weapon == handle) {
            return Err(Fault::cancelled("weapon_fire had no validated active weapon"));
        }
        let classname = s2sdk::GetEntityClassname(handle).to_string();
        let weapon = weapon_pointer(handle, &classname).map_err(Fault::cancelled)?;
        let shake = if let Some(view) = self.state.modifiers.recoil_view_scale.filter(|_| is_firearm(&classname)) {
            let amplitude = shake_amplitude(view);
            send_recoil_shake(player.slot, amplitude)?;
            Some(amplitude)
        } else {
            None
        };
        Ok(crate::logging::debug_enabled().then(|| {
            let (clip, reserve) = ammo_counts(weapon);
            let shake = shake.map_or_else(|| "none".to_owned(), |amplitude| format!("requested:{amplitude:.3}"));
            format!(
                "weapon_fire mode={} slot={} weapon={} handle={} clip={} reserve_primary={} tick={} time={} view_shake={shake}",
                self.mode_id,
                player.slot,
                classname,
                handle,
                display_count(clip),
                display_count(reserve),
                s2sdk::GetGameTickCount(),
                s2sdk::GetGameTime(),
            )
        }))
    }
}

fn weapon_pointer(handle: i32, classname: &str) -> Result<usize, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("invalid weapon handle={handle}"));
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle || s2sdk::GetEntityClassname(handle).to_string() != classname {
        return Err(format!("weapon handle changed before schema access: {classname} handle={handle}"));
    }
    Ok(pointer)
}

pub(super) fn is_firearm(classname: &str) -> bool {
    classname.starts_with("weapon_") && !crate::projectiles::knife_fire_event(classname) && !NON_FIREARM_WEAPONS.contains(&classname)
}

pub(crate) fn firearm_event(weapon: &str) -> bool {
    if weapon.is_empty() {
        return false;
    }
    let classname = if weapon.starts_with("weapon_") {
        weapon.to_owned()
    } else {
        format!("weapon_{weapon}")
    };
    is_firearm(&classname)
}

fn ammo_counts(weapon: usize) -> (Option<i64>, Option<i64>) {
    let class = Str::from_str("CBasePlayerWeapon");
    if s2sdk::GetSchemaOffset(&class, &Str::from_str("m_iClip1")) < 0 || s2sdk::GetSchemaOffset(&class, &Str::from_str("m_pReserveAmmo")) < 0 {
        return (None, None);
    }
    (
        Some(s2sdk::GetEntSchema2(weapon, &class, &Str::from_str("m_iClip1"), 0)),
        Some(s2sdk::GetEntSchema2(weapon, &class, &Str::from_str("m_pReserveAmmo"), 0)),
    )
}

fn display_count(value: Option<i64>) -> String {
    value.map_or_else(|| "unavailable".into(), |count| count.to_string())
}

fn shake_amplitude(recoil_view: f32) -> f32 {
    recoil_view / 10.0
}

fn send_recoil_shake(slot: i32, amplitude: f32) -> Result<(), Fault> {
    let failed = |reason| Fault::operation_for_slot("recoil.shake", slot, reason);
    let message_id = s2sdk::UserMessageFindMessageIdByName(&Str::from_str(SHAKE_MESSAGE));
    if message_id <= 0 {
        return Err(Fault::mechanism(
            Mechanism::RecoilView,
            format!("{SHAKE_MESSAGE} user message unavailable"),
        ));
    }
    let message = s2sdk::UserMessageCreateFromId(message_id);
    if message == 0 {
        return Err(failed(format!("could not create {SHAKE_MESSAGE} user message")));
    }
    let result = (|| {
        if s2sdk::UserMessageGetMessageID(message) != message_id {
            return Err(failed(format!("created user message ID changed for {SHAKE_MESSAGE}")));
        }
        if !s2sdk::PbSetUInt32(message, &Str::from_str("command"), SHAKE_START_COMMAND)
            || !s2sdk::PbSetFloat(message, &Str::from_str("amplitude"), amplitude)
            || !s2sdk::PbSetFloat(message, &Str::from_str("frequency"), SHAKE_FREQUENCY)
            || !s2sdk::PbSetFloat(message, &Str::from_str("duration"), SHAKE_DURATION)
        {
            return Err(failed(format!("could not populate {SHAKE_MESSAGE} payload")));
        }
        s2sdk::UserMessageAddRecipient(message, slot);
        s2sdk::UserMessageSend(message);
        Ok(())
    })();
    s2sdk::UserMessageDestroy(message);
    result
}

pub(crate) fn recoil_shake_probe() -> crate::capability::Probe {
    let mut probe = crate::capability::Probe::default();
    probe.require(
        s2sdk::UserMessageFindMessageIdByName(&Str::from_str(SHAKE_MESSAGE)) > 0,
        format!("usermessage:{SHAKE_MESSAGE}"),
    );
    probe
}

#[cfg(test)]
mod tests {
    #[test]
    fn shooting_events_accept_both_gun_names_but_not_throwing_or_objectives() {
        for name in ["ak47", "weapon_ssg08", "mag7", "weapon_taser"] {
            assert!(super::firearm_event(name));
        }
        for name in ["hegrenade", "weapon_smokegrenade", "knife", "knife_t", "c4", ""] {
            assert!(!super::firearm_event(name));
        }
    }
    #[test]
    fn firearms_include_shotguns_and_exclude_objectives_and_grenades() {
        for name in ["weapon_mag7", "weapon_nova", "weapon_sawedoff", "weapon_xm1014"] {
            assert!(super::is_firearm(name), "{name} is a firearm");
        }
        for name in ["weapon_c4", "weapon_knife", "weapon_hegrenade", "weapon_smokegrenade"] {
            assert!(!super::is_firearm(name), "{name} is not a firearm");
        }
    }

    #[test]
    fn legacy_recoil_view_one_hundred_maps_to_a_strong_ten_unit_shake() {
        assert_eq!(super::shake_amplitude(100.0), 10.0);
        assert_eq!(super::SHAKE_START_COMMAND, 0);
    }
}
