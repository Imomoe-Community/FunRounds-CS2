// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    game::{self, LivePlayer},
    s2sdk,
};
use funrounds_core::PlayerTask;
use plugify::Str;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ForwardAction {
    pub task: PlayerTask,
    pub player: LivePlayer,
    pub trigger: i32,
    pub hostage: i32,
}

#[derive(Default)]
pub(crate) struct State {
    attempts: Vec<ForwardAction>,
    access: Option<Access>,
    unavailable_reason: String,
    failure: Option<String>,
}

impl State {
    pub fn new() -> Self {
        let mut probe = probe();
        let access = Access::resolve(&mut probe);
        let mut reasons = Vec::new();
        probe.record("hostage_rescue_compat", &mut reasons);
        Self {
            attempts: Vec::new(),
            access,
            unavailable_reason: reasons.join(";"),
            failure: None,
        }
    }

    pub fn available(&self) -> bool {
        self.access.is_some()
    }

    pub fn reserve(&mut self, action: ForwardAction) -> bool {
        if self.attempts.contains(&action) {
            return false;
        }
        self.attempts.push(action);
        true
    }

    pub fn clear_attempts(&mut self) {
        self.attempts.clear();
    }

    pub fn set_failure(&mut self, reason: impl Into<String>) {
        self.failure = Some(reason.into());
    }

    pub fn clear_failure(&mut self) {
        self.failure = None;
    }

    pub fn status(&self, enabled: bool, active_round: bool) -> (bool, String) {
        if !self.available() {
            return (false, self.unavailable_reason.clone());
        }
        if let Some(reason) = &self.failure {
            return (true, reason.clone());
        }
        if !enabled {
            return (true, "disabled by configuration".into());
        }
        if !active_round {
            return (true, "waiting for an active FunRounds round".into());
        }
        match self.enabled_rescue_zones() {
            Ok(zones) if !zones.is_empty() => (true, "ready".into()),
            Ok(_) => (true, "no enabled func_hostage_rescue on this map".into()),
            Err(reason) => (true, reason),
        }
    }

    pub fn enabled_rescue_zones(&self) -> Result<Vec<i32>, String> {
        self.access
            .as_ref()
            .ok_or_else(|| self.unavailable_reason.clone())?
            .enabled_rescue_zones()
    }

    pub fn eligible_hostage(&self, trigger: i32, player: LivePlayer) -> Option<i32> {
        self.access.as_ref()?.eligible_hostage(trigger, player)
    }
}

fn probe() -> Probe {
    let mut probe = crate::touch::probe();
    imports!(probe;
        __s2sdk_AcceptEntityInput,
        __s2sdk_FindConVar, __s2sdk_GetConVarValue,
        __s2sdk_GetGameRules,
        __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity, __s2sdk_GetEntityClassname,
        __s2sdk_GetEntityParent,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetSchemaOffset,
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetClientHealth,
        __s2sdk_GetClientPawn, __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetClientTeam,
    );
    probe
}

pub(crate) fn is_playing_team(team: i32) -> bool {
    matches!(team, 2 | 3)
}

pub(crate) fn is_custom_game(game_type: i32, game_mode: i32) -> bool {
    game_type == 3 && game_mode == 0
}

// Game-owned ConVars and schema layout are stable for this SDK provider's lifetime.
struct Access {
    game_type: u64,
    game_mode: u64,
    map_has_rescue_zone: usize,
    trigger_disabled: usize,
    hostage_services: usize,
    carried_hostage: usize,
    carried_prop: usize,
    rescued: usize,
    hostage_state: usize,
}

impl Access {
    fn resolve(probe: &mut Probe) -> Option<Self> {
        if !probe.available() {
            return None;
        }
        let mut convar = |name| {
            let handle = s2sdk::FindConVar(&Str::from_str(name));
            let valid = crate::parameters::valid_handle(handle);
            probe.require(valid, format!("convar:{name}"));
            handle
        };
        let game_type = convar("game_type");
        let game_mode = convar("game_mode");

        let mut offset = |class, field| {
            let offset = s2sdk::GetSchemaOffset(&Str::from_str(class), &Str::from_str(field));
            probe.require(offset >= 0, format!("schema:{class}.{field}"));
            offset as usize
        };
        let access = Self {
            game_type,
            game_mode,
            map_has_rescue_zone: offset("CCSGameRules", "m_bMapHasRescueZone"),
            trigger_disabled: offset("CBaseTrigger", "m_bDisabled"),
            hostage_services: offset("CCSPlayerPawn", "m_pHostageServices"),
            carried_hostage: offset("CCSPlayer_HostageServices", "m_hCarriedHostage"),
            carried_prop: offset("CCSPlayer_HostageServices", "m_hCarriedHostageProp"),
            rescued: offset("CHostage", "m_isRescued"),
            hostage_state: offset("CHostage", "m_nHostageState"),
        };
        probe.available().then_some(access)
    }

    fn custom_game(&self) -> Result<(), String> {
        let value = |handle| s2sdk::GetConVarValue(handle).as_str().parse::<i32>().ok();
        let game_type = value(self.game_type).ok_or_else(|| "game_type unavailable".to_string())?;
        let game_mode = value(self.game_mode).ok_or_else(|| "game_mode unavailable".to_string())?;
        if is_custom_game(game_type, game_mode) {
            Ok(())
        } else {
            Err(format!("requires game_type=3 game_mode=0; found {game_type}/{game_mode}"))
        }
    }

    fn rescue_flag(&self) -> Result<bool, String> {
        let rules = s2sdk::GetGameRules();
        if rules == 0 {
            return Err("CCSGameRules unavailable".into());
        }
        Ok(read::<u8>(rules, self.map_has_rescue_zone) != 0)
    }

    fn enabled_rescue_zones(&self) -> Result<Vec<i32>, String> {
        self.custom_game()?;
        if !self.rescue_flag()? {
            return Err("m_bMapHasRescueZone is false".into());
        }
        Ok(game::entity_handles("func_hostage_rescue")
            .into_iter()
            .filter(|&handle| entity_pointer(handle).is_some_and(|entity| read::<u8>(entity, self.trigger_disabled) == 0))
            .collect())
    }

    fn eligible_hostage(&self, trigger: i32, player: LivePlayer) -> Option<i32> {
        self.custom_game().ok()?;
        if !self.rescue_flag().ok()? {
            return None;
        }
        let trigger_pointer = entity_pointer(trigger)?;
        if s2sdk::GetEntityClassname(trigger).as_str() != "func_hostage_rescue" || read::<u8>(trigger_pointer, self.trigger_disabled) != 0 {
            return None;
        }
        let pawn = entity_pointer(player.pawn_handle)?;
        if s2sdk::GetEntityClassname(player.pawn_handle).as_str() != "player" {
            return None;
        }
        let services = read::<usize>(pawn, self.hostage_services);
        if services == 0 {
            return None;
        }
        let hostage_handle = read::<i32>(services, self.carried_hostage);
        let prop_handle = read::<i32>(services, self.carried_prop);
        let hostage = entity_pointer(hostage_handle)?;
        entity_pointer(prop_handle)?;
        if s2sdk::GetEntityClassname(hostage_handle).as_str() != "hostage_entity"
            || read::<u8>(hostage, self.rescued) != 0
            || read::<i32>(hostage, self.hostage_state) != 3
            || s2sdk::GetEntityParent(prop_handle) != player.pawn_handle
        {
            return None;
        }
        Some(hostage_handle)
    }
}

fn read<T: Copy>(entity: usize, offset: usize) -> T {
    // Callers pass live pointers of the probed class and the known field width.
    unsafe { (entity as *const u8).add(offset).cast::<T>().read_unaligned() }
}

fn entity_pointer(handle: i32) -> Option<usize> {
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    (pointer != 0 && s2sdk::EntPointerToEntHandle(pointer) == handle).then_some(pointer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, Config, PlayerTracker, RoundController};
    use rand::SeedableRng;

    fn action(task: PlayerTask) -> ForwardAction {
        ForwardAction {
            task,
            player: LivePlayer {
                slot: 2,
                controller_handle: 0x20,
                pawn_handle: 0x100,
            },
            trigger: 0x30,
            hostage: 0x40,
        }
    }

    #[test]
    fn only_classic_custom_game_and_playing_teams_qualify() {
        assert!(is_custom_game(3, 0));
        assert!(!is_custom_game(0, 0));
        assert!(!is_custom_game(3, 1));
        assert!(is_playing_team(2));
        assert!(is_playing_team(3));
        assert!(!is_playing_team(1));
        assert!(!is_playing_team(0));
    }

    #[test]
    fn startup_accepts_convar_index_zero_and_rejects_the_sdk_sentinel() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        unsafe extern "C" fn convar(name: &Str) -> u64 {
            if name.as_str() == "game_type" { 0 } else { 1 }
        }
        unsafe extern "C" fn missing(name: &Str) -> u64 {
            if name.as_str() == "game_type" { 0 } else { 0x1234_ffff }
        }
        unsafe extern "C" fn schema(_: &Str, _: &Str) -> i32 {
            0
        }
        unsafe extern "C" fn value(handle: u64) -> Str {
            Str::from_str(if handle == 0 { "3" } else { "0" })
        }
        let previous = unsafe {
            let saved = (s2sdk::__s2sdk_FindConVar, s2sdk::__s2sdk_GetSchemaOffset, s2sdk::__s2sdk_GetConVarValue);
            s2sdk::__s2sdk_FindConVar = Some(convar);
            s2sdk::__s2sdk_GetSchemaOffset = Some(schema);
            s2sdk::__s2sdk_GetConVarValue = Some(value);
            saved
        };
        let access = Access::resolve(&mut Probe::default()).unwrap();
        unsafe { s2sdk::__s2sdk_FindConVar = Some(missing) };
        // An admitted cache reads live values without calling FindConVar again.
        let game = access.custom_game();
        let mut probe = Probe::default();
        let rejected = Access::resolve(&mut probe).is_none();
        unsafe {
            s2sdk::__s2sdk_FindConVar = previous.0;
            s2sdk::__s2sdk_GetSchemaOffset = previous.1;
            s2sdk::__s2sdk_GetConVarValue = previous.2;
        }
        assert!(game.is_ok());
        assert!(rejected);
        let mut reasons = Vec::new();
        assert!(!probe.record("hostage", &mut reasons));
        assert_eq!(reasons, ["hostage:[convar:game_mode]"]);
    }

    #[test]
    fn state_deduplicates_same_attempt_but_allows_a_new_life_and_round_reset() {
        let mut controller = RoundController::new(
            Some(
                Config::parse(
                    r#"{
    "modes": [
        {
            "id": "test",
            "enabled": true,
            "name": "Test",
            "description": "Attempt state test"
        }
    ]
}"#,
                )
                .unwrap(),
            ),
            Capabilities::default(),
        )
        .unwrap();
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let round_key = controller.round_key(1);
        assert!(controller.start_round(round_key, false, &mut rng));
        let round = controller.generation();
        let mut players = PlayerTracker::default();
        assert!(players.connect(2));
        let first = players.spawn(2, 1, 0x100).unwrap();
        let first_task = PlayerTask { round, player: first };
        let second = players.spawn(2, 2, 0x200).unwrap();
        let second_task = PlayerTask { round, player: second };
        assert!(!players.validates(first_task, round, first.pawn_handle));
        assert!(players.validates(second_task, round, second.pawn_handle));

        let mut state = State::default();
        let first = action(first_task);
        assert!(state.reserve(first));
        assert!(!state.reserve(first));
        assert!(state.reserve(action(second_task)));
        state.clear_attempts();
        assert!(state.reserve(first));
    }
}
