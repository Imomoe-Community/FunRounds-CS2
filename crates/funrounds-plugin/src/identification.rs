// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    fault::{Fault, Mechanism},
    game::LivePlayer,
    parameters::{self, Parameters},
    s2sdk,
};
use plugify::Str;
use std::collections::BTreeMap;

const PLAYER_ID: &str = "mp_playerid";
const TEAM_OVERHEAD: &str = "sv_teamid_overhead";

pub(crate) fn owns(name: &str) -> bool {
    matches!(name, PLAYER_ID | TEAM_OVERHEAD)
}

pub(crate) fn global_probe() -> Probe {
    parameters::convar_probe([PLAYER_ID, TEAM_OVERHEAD])
}

pub(crate) fn opponent_probe() -> Probe {
    let mut probe = parameters::convar_probe([PLAYER_ID, "mp_teammates_are_enemies"]);
    imports!(probe; __s2sdk_SendConVarValue);
    probe
}

/// One owner for the replicated server rules and the stricter per-client rules.
#[derive(Default)]
pub(crate) struct Identification {
    server: Parameters,
    identification: IdentificationLease,
}

impl Identification {
    pub(crate) fn apply(&mut self, hide: Option<bool>) -> Result<(), Fault> {
        let Some(hide) = hide else { return self.clear() };
        self.server.set_number(PLAYER_ID, if hide { 2.0 } else { 0.0 })?;
        self.server.set_number(TEAM_OVERHEAD, if hide { 0.0 } else { 1.0 })
    }

    pub(crate) fn discard_map_state(&mut self) {
        // Controllers can be replaced during map load; the connection can persist.
        // Disconnect/connection replacement clears the old lease via remove_player.
        self.identification.discard_map_state();
    }

    pub(crate) fn remove_player(&mut self, slot: i32) -> Result<(), Fault> {
        if !self.identification.owned.contains_key(&slot) {
            return Ok(());
        }
        let handle = player_id_handle()?;
        let value = s2sdk::GetConVarValue(handle);
        self.identification
            .remove_player(slot, handle, value.as_str(), current_client_fingerprint(slot).map(|(_, client)| client))
    }

    pub(crate) fn on_disconnect(&mut self, slot: i32) {
        self.identification.owned.remove(&slot);
    }

    pub(crate) fn clear(&mut self) -> Result<(), Fault> {
        // Replicate the released global policy first, then restore each matched recipient to it.
        self.server
            .restore()
            .map_err(|error| Fault::mechanism(Mechanism::HidePlayerIdentification, error))?;
        self.sync_opponents(&[])
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.server.is_restored() && self.identification.is_empty()
    }

    pub(crate) fn sync_opponents(&mut self, sources: &[LivePlayer]) -> Result<(), Fault> {
        if self.identification.is_empty() && sources.is_empty() {
            return Ok(());
        }
        let handle = player_id_handle()?;
        let server_value = s2sdk::GetConVarValue(handle).to_string();
        let ghosts = sources
            .iter()
            .filter(|source| LivePlayer::resolve(source.slot) == Some(**source))
            .filter_map(|source| {
                let team = s2sdk::GetClientTeam(source.slot) as i32;
                matches!(team, 2 | 3).then_some((source.slot, team))
            })
            .collect::<Vec<_>>();
        let players = (0..s2sdk::GetMaxClients())
            .filter(|slot| !ghosts.is_empty() && s2sdk::IsClientInGame(*slot) && !s2sdk::IsFakeClient(*slot))
            .filter_map(|slot| {
                let steam_id = s2sdk::GetClientSteamID64(slot);
                if steam_id == 0 {
                    return None;
                }
                let player = LivePlayer::resolve(slot)?;
                let team = s2sdk::GetClientTeam(slot) as i32;
                matches!(team, 2 | 3).then_some((slot, team, player, steam_id))
            })
            .collect::<Vec<_>>();
        let present = (0..s2sdk::GetMaxClients())
            .filter_map(current_client_fingerprint)
            .collect::<BTreeMap<_, _>>();
        self.identification.sync(
            handle,
            &server_value,
            &ghosts,
            &players,
            &present,
            !ghosts.is_empty() && teammates_are_enemies()?,
        )
    }
}

fn player_id_handle() -> Result<u64, Fault> {
    let handle = s2sdk::FindConVar(&Str::from_str(PLAYER_ID));
    if !parameters::valid_handle(handle) {
        return Err(Fault::mechanism(Mechanism::GhostVisibility, "mp_playerid ConVar is unavailable"));
    }
    Ok(handle)
}

fn current_client_fingerprint(slot: i32) -> Option<(i32, ClientFingerprint)> {
    if !s2sdk::IsClientInGame(slot) {
        return None;
    }
    let controller = s2sdk::PlayerSlotToEntHandle(slot);
    let steam_id = s2sdk::GetClientSteamID64(slot);
    (steam_id != 0 && s2sdk::IsValidEntHandle(controller)).then_some((slot, ClientFingerprint { controller, steam_id }))
}

fn send_player_id_value(slot: i32, handle: u64, value: &str) -> Result<(), Fault> {
    let Some(send) = (unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_SendConVarValue).read() }) else {
        return Err(Fault::mechanism(Mechanism::GhostVisibility, "SendConVarValue import is unavailable"));
    };
    unsafe { send(slot, handle, &Str::from_str(value)) };
    Ok(())
}

#[derive(Default)]
struct IdentificationLease {
    owned: BTreeMap<i32, OwnedIdentification>,
}

#[derive(Clone, Copy)]
struct ClientFingerprint {
    controller: i32,
    steam_id: u64,
}

#[derive(Clone, Copy)]
struct OwnedIdentification {
    player: LivePlayer,
    steam_id: u64,
    needs_restore: bool,
    value: &'static str,
    server_value: &'static str,
}

impl IdentificationLease {
    fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }

    fn discard_map_state(&mut self) {
        for owned in self.owned.values_mut() {
            owned.needs_restore = true;
        }
    }

    fn remove_player(&mut self, slot: i32, handle: u64, server_value: &str, current: Option<ClientFingerprint>) -> Result<(), Fault> {
        if let Some(owned) = self.owned.get(&slot)
            && current.is_some_and(|client| {
                client.steam_id == owned.steam_id && (owned.needs_restore || client.controller == owned.player.controller_handle)
            })
        {
            send_player_id_value(slot, handle, server_value)?;
        }
        self.owned.remove(&slot);
        Ok(())
    }

    fn sync(
        &mut self,
        handle: u64,
        server_value: &str,
        ghosts: &[(i32, i32)],
        players: &[(i32, i32, LivePlayer, u64)],
        present: &BTreeMap<i32, ClientFingerprint>,
        ffa: bool,
    ) -> Result<(), Fault> {
        let desired = desired_identification_values(ghosts, players, ffa, server_value);
        let players_by_slot = players
            .iter()
            .map(|&(slot, _, player, steam_id)| (slot, (player, steam_id)))
            .collect::<BTreeMap<_, _>>();
        let mut next = BTreeMap::new();
        for (&slot, &owned) in &self.owned {
            let current = present.get(&slot).copied();
            if owned.needs_restore {
                match current {
                    Some(current) if current.steam_id == owned.steam_id && current.steam_id != 0 => {
                        send_player_id_value(slot, handle, server_value)?;
                    }
                    Some(_) => {}
                    None => {
                        next.insert(slot, owned);
                    }
                }
            } else if desired.contains_key(&slot)
                && players_by_slot
                    .get(&slot)
                    .is_some_and(|(player, steam_id)| player.controller_handle == owned.player.controller_handle && *steam_id == owned.steam_id)
            {
                let (player, steam_id) = players_by_slot[&slot];
                if desired.get(&slot) == Some(&owned.value) && owned.server_value == server_value.trim() {
                    next.insert(slot, OwnedIdentification { player, steam_id, ..owned });
                }
                // A changed restriction is replaced directly, without briefly restoring 0.
            } else if current.is_some_and(|current| current.controller == owned.player.controller_handle && current.steam_id == owned.steam_id) {
                send_player_id_value(slot, handle, server_value)?;
            }
        }
        for (slot, value) in desired {
            let (player, steam_id) = players_by_slot[&slot];
            if next.get(&slot).is_some_and(|owned| owned.player == player && owned.steam_id == steam_id) {
                continue;
            }
            send_player_id_value(slot, handle, value)?;
            next.insert(
                slot,
                OwnedIdentification {
                    player,
                    steam_id,
                    needs_restore: false,
                    value,
                    server_value: if server_value.trim() == "0" { "0" } else { "1" },
                },
            );
        }
        self.owned = next;
        Ok(())
    }
}

// Read the effective server rule, including inherited settings and external changes.
pub(crate) fn teammates_are_enemies() -> Result<bool, Fault> {
    let handle = s2sdk::FindConVar(&Str::from_str("mp_teammates_are_enemies"));
    if handle as u16 == u16::MAX {
        return Err(Fault::mechanism(Mechanism::GhostVisibility, "mp_teammates_are_enemies is unavailable"));
    }
    match s2sdk::GetConVarValue(handle).to_string().trim() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err(Fault::mechanism(Mechanism::GhostVisibility, "invalid mp_teammates_are_enemies value")),
    }
}

pub(crate) fn ghost_opponents(owner: i32, owner_team: i32, recipient: i32, recipient_team: i32, ffa: bool) -> bool {
    owner != recipient && matches!(owner_team, 2 | 3) && matches!(recipient_team, 2 | 3) && (ffa || owner_team != recipient_team)
}

fn desired_identification_values(
    ghosts: &[(i32, i32)],
    players: &[(i32, i32, LivePlayer, u64)],
    ffa: bool,
    server_value: &str,
) -> BTreeMap<i32, &'static str> {
    players
        .iter()
        .filter_map(|&(slot, team, _, steam_id)| {
            if steam_id == 0 {
                return None;
            }
            let opponents = ghosts
                .iter()
                .filter(|&&(owner, ghost_team)| ghost_opponents(owner, ghost_team, slot, team, ffa));
            // mp_playerid=1 still allows real-team names. Same-team hostiles need 2.
            let mut value = None;
            for &(_, ghost_team) in opponents {
                value = Some(if ghost_team == team { "2" } else { value.unwrap_or("1") });
            }
            let value = value?;
            let baseline = server_value.trim();
            ((baseline == "0") || (baseline == "1" && value == "2")).then_some((slot, value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    static MOCK_PLAYER_ID_CALLS: Mutex<Vec<(i32, u64, String)>> = Mutex::new(Vec::new());
    static GLOBALS: Mutex<[i32; 2]> = Mutex::new([0, 0]);

    #[test]
    fn global_identification_hides_shows_and_restores_only_owned_values() {
        unsafe extern "C" fn find(name: &Str) -> u64 {
            match name.as_str() {
                PLAYER_ID => 0,
                TEAM_OVERHEAD => 1,
                _ => u64::MAX,
            }
        }
        unsafe extern "C" fn get(handle: u64) -> Str {
            Str::from_str(&GLOBALS.lock().unwrap()[handle as usize].to_string())
        }
        unsafe extern "C" fn set(handle: u64, value: &Str, replicate: bool, _: bool) {
            assert!(!replicate);
            GLOBALS.lock().unwrap()[handle as usize] = value.as_str().parse().unwrap();
        }
        unsafe extern "C" fn one_slot() -> i32 {
            1
        }
        unsafe extern "C" fn log(_: &Str) {}

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let saved = unsafe {
            let saved = (
                s2sdk::__s2sdk_FindConVar,
                s2sdk::__s2sdk_GetConVarValue,
                s2sdk::__s2sdk_SetConVarValue,
                s2sdk::__s2sdk_PrintToServer,
                s2sdk::__s2sdk_GetMaxClients,
                s2sdk::__s2sdk_SendConVarValue,
            );
            s2sdk::__s2sdk_FindConVar = Some(find);
            s2sdk::__s2sdk_GetConVarValue = Some(get);
            s2sdk::__s2sdk_SetConVarValue = Some(set);
            s2sdk::__s2sdk_PrintToServer = Some(log);
            s2sdk::__s2sdk_GetMaxClients = Some(one_slot);
            s2sdk::__s2sdk_SendConVarValue = Some(mock_send);
            saved
        };

        MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
        let mut owner = Identification::default();
        *GLOBALS.lock().unwrap() = [1, 1];
        owner.apply(Some(true)).unwrap();
        assert_eq!(*GLOBALS.lock().unwrap(), [2, 0]);
        GLOBALS.lock().unwrap()[0] = 0; // external write while hidden
        owner.clear().unwrap();
        assert_eq!(*GLOBALS.lock().unwrap(), [0, 1]);
        assert_eq!(
            *MOCK_PLAYER_ID_CALLS.lock().unwrap(),
            [(0, 0, "2".into()), (0, 1, "0".into()), (0, 1, "1".into())]
        );
        assert!(owner.is_clean());

        *GLOBALS.lock().unwrap() = [2, 0];
        owner.apply(Some(false)).unwrap();
        assert_eq!(*GLOBALS.lock().unwrap(), [0, 1]);
        owner.apply(None).unwrap();
        assert_eq!(*GLOBALS.lock().unwrap(), [2, 0]);
        assert!(owner.is_clean());
        unsafe {
            (
                s2sdk::__s2sdk_FindConVar,
                s2sdk::__s2sdk_GetConVarValue,
                s2sdk::__s2sdk_SetConVarValue,
                s2sdk::__s2sdk_PrintToServer,
                s2sdk::__s2sdk_GetMaxClients,
                s2sdk::__s2sdk_SendConVarValue,
            ) = saved;
        }
    }

    unsafe extern "C" fn mock_send(slot: i32, handle: u64, value: &Str) {
        MOCK_PLAYER_ID_CALLS.lock().unwrap().push((slot, handle, value.as_str().to_owned()));
    }

    struct ResetGhostImports;
    impl Drop for ResetGhostImports {
        fn drop(&mut self) {
            unsafe { s2sdk::__s2sdk_SendConVarValue = None };
        }
    }
    fn install_mock_imports() {
        crate::test_support::init_plugify_strings();
        MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
        unsafe { s2sdk::__s2sdk_SendConVarValue = Some(mock_send) };
    }

    fn participant(slot: i32) -> LivePlayer {
        LivePlayer {
            slot,
            controller_handle: 100 + slot,
            pawn_handle: 200 + slot,
        }
    }
    fn current_clients(players: &[LivePlayer]) -> BTreeMap<i32, ClientFingerprint> {
        players
            .iter()
            .map(|player| {
                (
                    player.slot,
                    ClientFingerprint {
                        controller: player.controller_handle,
                        steam_id: 1000 + player.slot as u64,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn ffa_name_restriction_upgrades_one_to_two_and_restores_without_widening_server_policy() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut lease = IdentificationLease::default();
        let t = participant(0);
        let ct = participant(1);
        let players = [(0, 2, t, 1000), (1, 3, ct, 1001), (2, 3, participant(2), 1002)];
        let present = current_clients(&[t, ct, participant(2)]);
        let ghosts = [(0, 2), (1, 3)];
        assert_eq!(
            desired_identification_values(&ghosts, &players, true, "0"),
            BTreeMap::from([(0, "1"), (1, "1"), (2, "2")])
        );
        // One Ghost never hides its own name. Non-playing and unidentified connections are excluded.
        assert!(
            desired_identification_values(
                &[(0, 2)],
                &[(0, 2, t, 1000), (3, 1, participant(3), 1003), (4, 2, participant(4), 0)],
                true,
                "0"
            )
            .is_empty()
        );
        lease.sync(73, "0", &ghosts, &players, &present, false).unwrap();
        MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
        lease.sync(73, "0", &ghosts, &players, &present, true).unwrap();
        assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "2".into())]);
        // A global 0 -> 1 replication can overwrite our 2; reassert it on baseline changes.
        lease.sync(73, "1", &ghosts, &players, &present, true).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "2".into())));
        assert_eq!(lease.owned.len(), 1);
        lease.sync(73, "0", &ghosts, &players, &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "1".into())));
        lease.sync(73, "0", &[], &players, &present, false).unwrap();
        assert!(lease.is_empty());
        MOCK_PLAYER_ID_CALLS.lock().unwrap().clear();
        lease.sync(73, "1", &ghosts, &players, &present, true).unwrap();
        assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "2".into())]);
        lease.sync(73, "1", &[], &players, &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "1".into())));
        lease.sync(73, "2", &ghosts, &players, &present, true).unwrap();
        assert!(lease.is_empty());
    }

    #[test]
    fn identification_policy_uses_enemy_ghost_teams_and_never_observers() {
        let players = [
            (1, 2, participant(1), 1001),
            (2, 3, participant(2), 1002),
            (3, 1, participant(3), 1003),
            (4, 3, participant(4), 1004),
        ];
        assert_eq!(
            desired_identification_values(&[(1, 2)], &players[..3], false, "0")
                .into_keys()
                .collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(
            desired_identification_values(&[(2, 3)], &players[..3], false, "0")
                .into_keys()
                .collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(
            desired_identification_values(&[(1, 2), (2, 3)], &players[..3], false, "0")
                .into_keys()
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(
            desired_identification_values(&[], &players, false, "0")
                .into_keys()
                .collect::<Vec<_>>()
                .is_empty()
        );
        // The fourth entry represents a dead player and is omitted from the active-player input.
        assert!(
            !desired_identification_values(&[(1, 2)], &players[..3], false, "0")
                .into_keys()
                .collect::<Vec<_>>()
                .contains(&4)
        );
    }

    #[test]
    fn client_identification_override_restores_server_value_and_never_widens_value_two() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut lease = IdentificationLease::default();
        let t = participant(1);
        let ct = participant(2);
        let players = [(1, 2, t, 1001), (2, 3, ct, 1002)];
        let present = current_clients(&[t, ct]);

        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".to_owned())]);
        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().len(), 1);

        // A stricter server value wins and is restored to the affected client.
        lease.sync(73, "2", &[(1, 2)], &players, &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "2".to_owned())));
        assert!(lease.is_empty());
        lease.sync(73, "2", &[(1, 2)], &players, &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().len(), 2);
    }

    #[test]
    fn identification_mode_exit_restores_and_slot_reuse_never_receives_old_clients_restore() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut lease = IdentificationLease::default();
        let t = participant(1);
        let old_ct = participant(2);
        let players = [(1, 2, t, 1001), (2, 3, old_ct, 1002)];
        let present = current_clients(&[t, old_ct]);
        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        lease.sync(73, "0", &[], &[], &present, false).unwrap();
        assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".to_owned()), (2, 73, "0".to_owned())]);

        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        let replacement = LivePlayer {
            controller_handle: 999,
            pawn_handle: 998,
            ..old_ct
        };
        lease
            .sync(
                73,
                "0",
                &[],
                &[],
                &BTreeMap::from([
                    (
                        1,
                        ClientFingerprint {
                            controller: t.controller_handle,
                            steam_id: 1001,
                        },
                    ),
                    (
                        2,
                        ClientFingerprint {
                            controller: replacement.controller_handle,
                            steam_id: 2002,
                        },
                    ),
                ]),
                false,
            )
            .unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "1".to_owned())));
        assert!(lease.is_empty());

        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        lease.discard_map_state();
        let calls_before_map_discard = MOCK_PLAYER_ID_CALLS.lock().unwrap().len();
        lease.sync(73, "0", &[], &[], &BTreeMap::new(), false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().len(), calls_before_map_discard);
        assert!(!lease.is_empty());
        lease.sync(73, "0", &[], &[], &present, false).unwrap();
        assert_eq!(MOCK_PLAYER_ID_CALLS.lock().unwrap().last(), Some(&(2, 73, "0".to_owned())));
        assert!(lease.is_empty());
    }

    #[test]
    fn ghost_team_change_restores_the_old_enemy_and_masks_the_new_enemy() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut lease = IdentificationLease::default();
        let t = participant(1);
        let ct = participant(2);
        let players = [(1, 2, t, 1001), (2, 3, ct, 1002)];
        let present = current_clients(&[t, ct]);
        lease.sync(73, "0", &[(1, 2)], &players, &present, false).unwrap();
        lease.sync(73, "0", &[(2, 3)], &players, &present, false).unwrap();
        assert_eq!(
            *MOCK_PLAYER_ID_CALLS.lock().unwrap(),
            [(2, 73, "1".to_owned()), (2, 73, "0".to_owned()), (1, 73, "1".to_owned())]
        );
    }

    #[test]
    fn retiring_a_dead_players_effect_restores_names_before_forgetting_the_lease() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_mock_imports();
        let _reset = ResetGhostImports;
        let mut lease = IdentificationLease::default();
        let player = participant(2);
        let present = current_clients(&[player]);
        lease.sync(73, "0", &[(1, 2)], &[(2, 3, player, 1002)], &present, false).unwrap();
        lease.remove_player(2, 73, "0", present.get(&2).copied()).unwrap();
        assert_eq!(*MOCK_PLAYER_ID_CALLS.lock().unwrap(), [(2, 73, "1".into()), (2, 73, "0".into())]);
        assert!(lease.is_empty());
    }
}
