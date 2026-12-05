// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    s2sdk,
};
use funrounds_core::{Mode, TeamFilter};
use plugify::{Str, Vec3};
use rand::{SeedableRng, seq::IndexedRandom};

const DEATHMATCH_SPAWN: &str = "info_deathmatch_spawn";

pub(crate) fn capability_probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_FindEntityByClassname,
        __s2sdk_IsValidEntHandle,
        __s2sdk_GetEntityClassname,
        __s2sdk_GetEntityAbsOrigin,
        __s2sdk_GetEntityAngRotation,
        __s2sdk_TeleportEntity,
        __s2sdk_GetClientTeam,
        __s2sdk_IsClientAlive,
    );

    let has_support = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasPlayerRandomSpawnPointSupport).read() };
    let select = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SelectPlayerRandomSpawnPoint).read() };
    probe.require(has_support.is_some(), "native_import:HasPlayerRandomSpawnPointSupport");
    probe.require(select.is_some(), "native_import:SelectPlayerRandomSpawnPoint");
    if let (Some(has_support), Some(_)) = (has_support, select) {
        probe.require(unsafe { has_support() }, "native:player_random_spawn_point_selector");
    }
    probe
}

fn native_selector_supported() -> bool {
    let has_support = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasPlayerRandomSpawnPointSupport).read() };
    let select = unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SelectPlayerRandomSpawnPoint).read() };
    has_support.zip(select).is_some_and(|(has_support, _)| unsafe { has_support() })
}

fn team_matches(filter: TeamFilter, team: i32) -> bool {
    matches!(team, 2 | 3) && filter.matches(team)
}

fn mechanism(message: impl Into<String>) -> Fault {
    Fault::mechanism(Mechanism::RandomSpawn, message)
}

fn keep_engine_spawn(slot: i32) {
    crate::logging::emit!(
        Warn,
        "spawn",
        "random spawn unavailable slot={slot}; keeping engine spawn and continuing loadout"
    );
}

fn deathmatch_spawn_points() -> Result<Vec<i32>, Fault> {
    let classname = Str::from_str(DEATHMATCH_SPAWN);
    let mut start_from = -1;
    let mut points = Vec::new();
    loop {
        let handle = s2sdk::FindEntityByClassname(start_from, &classname);
        if handle == -1 {
            break;
        }
        if handle == start_from {
            return Err(mechanism(format!("entity enumeration repeated info_deathmatch_spawn handle {handle}")));
        }
        if !s2sdk::IsValidEntHandle(handle) {
            return Err(mechanism(format!(
                "entity enumeration returned invalid info_deathmatch_spawn handle {handle}"
            )));
        }
        if s2sdk::GetEntityClassname(handle).as_str() == DEATHMATCH_SPAWN {
            points.push(handle);
        }
        start_from = handle;
    }
    Ok(points)
}

/// Move an eligible live player to an engine deathmatch spawn point before loadout application.
/// If no point is available, keep the engine spawn without cancelling the loadout.
/// The caller supplies the action identity guard and must run this on the game thread.
pub(crate) fn apply(player: crate::game::LivePlayer, mode: &Mode, mut is_current: impl FnMut() -> bool) -> Result<(), Fault> {
    let Some(filter) = mode.random_spawn.filter(|filter| *filter != TeamFilter::None) else {
        return Ok(());
    };
    if !is_current() {
        return Err(Fault::cancelled("random spawn cancelled before player identity validation"));
    }
    let team = s2sdk::GetClientTeam(player.slot) as i32;
    if !team_matches(filter, team) {
        return Ok(());
    }
    if !s2sdk::IsClientAlive(player.slot) {
        return Err(Fault::cancelled("random spawn cancelled for a non-alive player"));
    }
    if !native_selector_supported() {
        return Err(mechanism("native deathmatch spawn selector is unavailable"));
    }

    let points = deathmatch_spawn_points()?;
    if !is_current() {
        return Err(Fault::cancelled("random spawn cancelled while enumerating map spawn points"));
    }
    let mut system_rng = rand::rngs::SysRng;
    let mut rng = rand::rngs::StdRng::try_from_rng(&mut system_rng)
        .map_err(|error| mechanism(format!("cannot initialize spawn selection randomness: {error}")))?;
    let Some(start_point) = points.choose(&mut rng).copied() else {
        keep_engine_spawn(player.slot);
        return Ok(());
    };

    if !is_current() {
        return Err(Fault::cancelled("random spawn cancelled before native selection"));
    }
    let selected = crate::imomoe_native_base::SelectPlayerRandomSpawnPoint(player.pawn_handle, start_point);
    if !is_current() {
        return Err(Fault::cancelled("random spawn cancelled after native selection"));
    }
    if selected == -1 {
        keep_engine_spawn(player.slot);
        return Ok(());
    }
    if !s2sdk::IsValidEntHandle(selected) || s2sdk::GetEntityClassname(selected).as_str() != DEATHMATCH_SPAWN {
        return Err(mechanism(format!(
            "native selector returned no valid info_deathmatch_spawn point (handle {selected})"
        )));
    }

    let origin = s2sdk::GetEntityAbsOrigin(selected);
    let angles = s2sdk::GetEntityAngRotation(selected);
    if !vector_is_finite(&origin) || !vector_is_finite(&angles) {
        return Err(mechanism(format!(
            "native selector returned non-finite position or direction for spawn point {selected}"
        )));
    }
    if !is_current() {
        return Err(Fault::cancelled("random spawn cancelled before teleport"));
    }
    let zero_velocity = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    s2sdk::TeleportEntity(player.pawn_handle, &origin, &angles, &zero_velocity);
    if !is_current() {
        return Err(Fault::cancelled("random spawn action became stale during teleport"));
    }
    Ok(())
}

fn vector_is_finite(vector: &Vec3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering},
    };

    const SPAWN_A: i32 = 0x1122_3344;
    const SPAWN_B: i32 = 0x2233_4455;
    const TEAM_SPAWN: i32 = 0x3344_5566;
    const PAWN: i32 = 0x4455_6677;
    const SLOT: i32 = 2;

    static TEAM: AtomicI32 = AtomicI32::new(2);
    static ALIVE: AtomicBool = AtomicBool::new(true);
    static NO_SPAWN_POINTS: AtomicBool = AtomicBool::new(false);
    // 0 returns the supplied DM point; 1 returns the native no-result sentinel; 2 simulates a team fallback.
    static SELECTOR_RESULT: AtomicI32 = AtomicI32::new(0);
    static SELECTOR_PAWN: AtomicI32 = AtomicI32::new(-1);
    static SELECTOR_START: AtomicI32 = AtomicI32::new(-1);
    static TELEPORTS: Mutex<Vec<TeleportRecord>> = Mutex::new(Vec::new());

    #[derive(Debug, PartialEq)]
    struct TeleportRecord {
        pawn: i32,
        origin: [f32; 3],
        angles: [f32; 3],
        velocity: [f32; 3],
    }

    unsafe extern "C" fn team(_: i32) -> crate::s2sdk::CSTeam {
        match TEAM.load(Ordering::Relaxed) {
            2 => crate::s2sdk::CSTeam::T,
            3 => crate::s2sdk::CSTeam::CT,
            _ => crate::s2sdk::CSTeam::None,
        }
    }

    unsafe extern "C" fn alive(_: i32) -> bool {
        ALIVE.load(Ordering::Relaxed)
    }

    unsafe extern "C" fn find_entity(start_from: i32, _: &Str) -> i32 {
        if NO_SPAWN_POINTS.load(Ordering::Relaxed) {
            return -1;
        }
        match start_from {
            -1 => SPAWN_A,
            SPAWN_A => SPAWN_B,
            SPAWN_B => -1,
            _ => -1,
        }
    }

    unsafe extern "C" fn valid(handle: i32) -> bool {
        matches!(handle, SPAWN_A | SPAWN_B | TEAM_SPAWN | PAWN)
    }

    unsafe extern "C" fn classname(handle: i32) -> Str {
        let value = match handle {
            SPAWN_A | SPAWN_B => DEATHMATCH_SPAWN,
            TEAM_SPAWN => "info_player_terrorist",
            PAWN => "player_pawn",
            _ => "unknown",
        };
        Str::from_str(value)
    }

    unsafe extern "C" fn origin(handle: i32) -> Vec3 {
        match handle {
            SPAWN_A => Vec3 { x: 10.0, y: 20.0, z: 30.0 },
            SPAWN_B => Vec3 { x: 40.0, y: 50.0, z: 60.0 },
            _ => Vec3 { x: f32::NAN, y: 0.0, z: 0.0 },
        }
    }

    unsafe extern "C" fn angles(handle: i32) -> Vec3 {
        match handle {
            SPAWN_A => Vec3 { x: 1.0, y: 90.0, z: 0.0 },
            SPAWN_B => Vec3 { x: 2.0, y: 180.0, z: 0.0 },
            _ => Vec3 { x: f32::NAN, y: 0.0, z: 0.0 },
        }
    }

    unsafe extern "C" fn teleport(pawn: i32, origin: &Vec3, angles: &Vec3, velocity: &Vec3) {
        TELEPORTS.lock().unwrap().push(TeleportRecord {
            pawn,
            origin: [origin.x, origin.y, origin.z],
            angles: [angles.x, angles.y, angles.z],
            velocity: [velocity.x, velocity.y, velocity.z],
        });
    }

    unsafe extern "C" fn has_support() -> bool {
        true
    }

    unsafe extern "C" fn print(_: &Str) {}

    unsafe extern "C" fn select_spawn(pawn: i32, start_point: i32) -> i32 {
        SELECTOR_PAWN.store(pawn, Ordering::Relaxed);
        SELECTOR_START.store(start_point, Ordering::Relaxed);
        match SELECTOR_RESULT.load(Ordering::Relaxed) {
            0 => start_point,
            1 => -1,
            _ => TEAM_SPAWN,
        }
    }

    fn install_imports() {
        TELEPORTS.lock().unwrap().clear();
        TEAM.store(2, Ordering::Relaxed);
        ALIVE.store(true, Ordering::Relaxed);
        NO_SPAWN_POINTS.store(false, Ordering::Relaxed);
        SELECTOR_RESULT.store(0, Ordering::Relaxed);
        SELECTOR_PAWN.store(-1, Ordering::Relaxed);
        SELECTOR_START.store(-1, Ordering::Relaxed);
        unsafe {
            crate::s2sdk::__s2sdk_PrintToServer = Some(print);
            crate::s2sdk::__s2sdk_GetClientTeam = Some(team);
            crate::s2sdk::__s2sdk_IsClientAlive = Some(alive);
            crate::s2sdk::__s2sdk_FindEntityByClassname = Some(find_entity);
            crate::s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            crate::s2sdk::__s2sdk_GetEntityClassname = Some(classname);
            crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(origin);
            crate::s2sdk::__s2sdk_GetEntityAngRotation = Some(angles);
            crate::s2sdk::__s2sdk_TeleportEntity = Some(teleport);
            crate::imomoe_native_base::__imomoe_native_base_HasPlayerRandomSpawnPointSupport = Some(has_support);
            crate::imomoe_native_base::__imomoe_native_base_SelectPlayerRandomSpawnPoint = Some(select_spawn);
        }
    }

    fn clear_imports() {
        unsafe {
            crate::s2sdk::__s2sdk_PrintToServer = None;
            crate::s2sdk::__s2sdk_GetClientTeam = None;
            crate::s2sdk::__s2sdk_IsClientAlive = None;
            crate::s2sdk::__s2sdk_FindEntityByClassname = None;
            crate::s2sdk::__s2sdk_IsValidEntHandle = None;
            crate::s2sdk::__s2sdk_GetEntityClassname = None;
            crate::s2sdk::__s2sdk_GetEntityAbsOrigin = None;
            crate::s2sdk::__s2sdk_GetEntityAngRotation = None;
            crate::s2sdk::__s2sdk_TeleportEntity = None;
            crate::imomoe_native_base::__imomoe_native_base_HasPlayerRandomSpawnPointSupport = None;
            crate::imomoe_native_base::__imomoe_native_base_SelectPlayerRandomSpawnPoint = None;
        }
    }

    struct ResetImports;

    impl Drop for ResetImports {
        fn drop(&mut self) {
            clear_imports();
        }
    }

    fn configured_mode(source: &str) -> Mode {
        funrounds_core::Config::parse(source).unwrap().modes.remove(0)
    }

    fn random_spawn_mode() -> Mode {
        configured_mode(
            r#"{
    "modes": [
        {
            "id": "random-spawn",
            "enabled": true,
            "name": "Random spawn",
            "description": "Map-defined deathmatch spawn points",
            "rules": {
                "random_spawn": "all"
            }
        }
    ]
}"#,
        )
    }

    fn player() -> crate::game::LivePlayer {
        crate::game::LivePlayer {
            slot: SLOT,
            controller_handle: 0x5566_7788,
            pawn_handle: PAWN,
        }
    }

    #[test]
    fn random_spawn_team_filter_only_selects_matching_live_teams() {
        assert!(team_matches(TeamFilter::All, 2));
        assert!(team_matches(TeamFilter::All, 3));
        assert!(team_matches(TeamFilter::Terrorists, 2));
        assert!(!team_matches(TeamFilter::Terrorists, 3));
        assert!(team_matches(TeamFilter::CounterTerrorists, 3));
        assert!(!team_matches(TeamFilter::CounterTerrorists, 2));
        assert!(!team_matches(TeamFilter::None, 2));
        assert!(!team_matches(TeamFilter::None, 3));
        assert!(!team_matches(TeamFilter::All, 1));
        assert!(!team_matches(TeamFilter::All, 0));
    }

    #[test]
    fn random_spawn_none_filter_is_a_noop_without_querying_new_imports() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        clear_imports();
        let _reset = ResetImports;
        let mode = configured_mode(
            r#"{
    "modes": [
        {
            "id": "spawn-disabled",
            "enabled": true,
            "name": "Spawn disabled",
            "description": "None means no players use deathmatch spawn points",
            "rules": {
                "random_spawn": "none"
            }
        }
    ]
}"#,
        );
        assert!(apply(player(), &mode, || panic!("disabled random spawn queried player action state")).is_ok());
    }

    #[test]
    fn non_matching_team_filter_does_not_call_the_native_selector() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = ResetImports;
        TEAM.store(3, Ordering::Relaxed);
        let mode = configured_mode(
            r#"{
    "modes": [
        {
            "id": "terrorist-spawn",
            "enabled": true,
            "name": "T spawn",
            "description": "Counter-terrorists are not selected",
            "rules": {
                "random_spawn": "terrorists"
            }
        }
    ]
}"#,
        );
        assert!(apply(player(), &mode, || true).is_ok());
        assert_eq!(SELECTOR_PAWN.load(Ordering::Relaxed), -1);
        assert!(TELEPORTS.lock().unwrap().is_empty());
    }

    #[test]
    fn map_without_deathmatch_spawn_points_keeps_engine_spawn_and_allows_loadout() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = ResetImports;
        NO_SPAWN_POINTS.store(true, Ordering::Relaxed);
        assert!(apply(player(), &random_spawn_mode(), || true).is_ok());
        assert_eq!(SELECTOR_PAWN.load(Ordering::Relaxed), -1);
        assert!(TELEPORTS.lock().unwrap().is_empty());
    }
    #[test]
    fn legacy_mode_without_random_spawn_does_not_call_new_imports() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        clear_imports();
        let _reset = ResetImports;
        let mode = configured_mode(
            r#"{
    "modes": [
        {
            "id": "legacy",
            "enabled": true,
            "name": "Legacy",
            "description": "No random spawn capability"
        }
    ]
}"#,
        );
        assert!(apply(player(), &mode, || panic!("legacy mode queried player action state")).is_ok());
    }

    #[test]
    fn stale_life_after_native_selection_is_cancelled_without_teleport() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = ResetImports;
        let mut checks = 0;
        let result = apply(player(), &random_spawn_mode(), || {
            checks += 1;
            checks < 4
        });
        assert_eq!(result.unwrap_err().scope, crate::fault::Scope::Cancelled);
        assert!(TELEPORTS.lock().unwrap().is_empty());
        assert_eq!(SELECTOR_PAWN.load(Ordering::Relaxed), PAWN);
    }

    #[test]
    fn native_dm_result_teleports_to_its_position_and_direction_with_zero_velocity() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = ResetImports;
        assert!(apply(player(), &random_spawn_mode(), || true).is_ok());
        let start = SELECTOR_START.load(Ordering::Relaxed);
        assert!(
            matches!(start, SPAWN_A | SPAWN_B),
            "selector must receive a full map point handle, got {start}"
        );
        assert_eq!(SELECTOR_PAWN.load(Ordering::Relaxed), PAWN);
        let teleports = TELEPORTS.lock().unwrap();
        assert_eq!(teleports.len(), 1);
        let expected = if start == SPAWN_A {
            ([10.0, 20.0, 30.0], [1.0, 90.0, 0.0])
        } else {
            ([40.0, 50.0, 60.0], [2.0, 180.0, 0.0])
        };
        assert_eq!(teleports[0].pawn, PAWN);
        assert_eq!(teleports[0].origin, expected.0);
        assert_eq!(teleports[0].angles, expected.1);
        assert_eq!(teleports[0].velocity, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn native_no_result_keeps_engine_spawn_but_wrong_class_remains_a_fault() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = ResetImports;
        SELECTOR_RESULT.store(1, Ordering::Relaxed);
        assert!(apply(player(), &random_spawn_mode(), || true).is_ok());
        assert_eq!(SELECTOR_PAWN.load(Ordering::Relaxed), PAWN);
        assert!(TELEPORTS.lock().unwrap().is_empty());
        SELECTOR_RESULT.store(2, Ordering::Relaxed);
        let error = apply(player(), &random_spawn_mode(), || true).unwrap_err();
        assert_eq!(error.scope, crate::fault::Scope::Mechanism(Mechanism::RandomSpawn));
        assert!(TELEPORTS.lock().unwrap().is_empty());
    }

    #[test]
    fn random_spawn_probe_treats_native_imports_as_optional_to_plugin_startup() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        clear_imports();
        let _reset = ResetImports;
        let mut reasons = Vec::new();
        assert!(!capability_probe().record("random_spawn", &mut reasons));
        assert!(
            reasons
                .iter()
                .any(|reason| reason.contains("native_import:HasPlayerRandomSpawnPointSupport"))
        );
        assert!(reasons.iter().any(|reason| reason.contains("native_import:SelectPlayerRandomSpawnPoint")));
    }

    #[test]
    fn random_spawn_convar_and_selector_are_independent_and_none_restores_host_value() {
        static CONVAR: AtomicI32 = AtomicI32::new(2);
        static WRITES: AtomicI32 = AtomicI32::new(0);
        unsafe extern "C" fn find(name: &Str) -> u64 {
            if name.as_str() == "mp_randomspawn" { 0 } else { u64::from(u16::MAX) }
        }
        unsafe extern "C" fn get(_: u64) -> Str {
            Str::from_str(&CONVAR.load(Ordering::Relaxed).to_string())
        }
        unsafe extern "C" fn set(_: u64, value: &Str, _: bool, _: bool) {
            WRITES.fetch_add(1, Ordering::Relaxed);
            CONVAR.store(value.as_str().parse().unwrap(), Ordering::Relaxed);
        }
        unsafe extern "C" fn no_user_message(_: &Str) -> i16 {
            0
        }
        struct ResetConVars;
        impl Drop for ResetConVars {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_FindConVar = None;
                    s2sdk::__s2sdk_GetConVarValue = None;
                    s2sdk::__s2sdk_SetConVarValue = None;
                    s2sdk::__s2sdk_UserMessageFindMessageIdByName = None;
                }
            }
        }
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_imports();
        let _reset = (ResetImports, ResetConVars);
        unsafe { s2sdk::__s2sdk_UserMessageFindMessageIdByName = Some(no_user_message) };
        let probe = || crate::parameters::capabilities(false, false, &mut Vec::new());
        let caps = probe();
        assert!(!caps.random_spawn_convar && caps.random_spawn);
        unsafe {
            s2sdk::__s2sdk_FindConVar = Some(find);
            s2sdk::__s2sdk_GetConVarValue = Some(get);
            s2sdk::__s2sdk_SetConVarValue = Some(set);
            crate::imomoe_native_base::__imomoe_native_base_SelectPlayerRandomSpawnPoint = None;
        }
        let caps = probe();
        assert!(caps.random_spawn_convar && !caps.random_spawn);

        CONVAR.store(2, Ordering::Relaxed);
        WRITES.store(0, Ordering::Relaxed);
        let mut mode = random_spawn_mode();
        let mut parameters = crate::parameters::Parameters::default();
        mode.random_spawn = None;
        parameters.apply(&mode).unwrap();
        assert_eq!(WRITES.load(Ordering::Relaxed), 0);
        mode.random_spawn = Some(TeamFilter::None);
        parameters.apply(&mode).unwrap();
        assert_eq!(CONVAR.load(Ordering::Relaxed), 0);
        assert!(apply(player(), &mode, || true).is_ok(), "none must not call the absent selector");
        parameters.restore().unwrap();
        assert_eq!(CONVAR.load(Ordering::Relaxed), 2);
        assert_eq!(WRITES.load(Ordering::Relaxed), 2);
    }
}
