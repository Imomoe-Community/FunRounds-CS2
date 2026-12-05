// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{imomoe_native_base, runtime::EngineAction, s2sdk};
use funrounds_core::{NextMode, Phase};
use s2sdk::CSTeam;
use std::sync::{Mutex, atomic::Ordering::Relaxed};

const SOURCE: &str = r#"{"boss_abilities":{"speed":{"speed":1}},"modes":[
    {"id":"composed","enabled":true,"name":"A","description":"A"},
    {"id":"boss","enabled":true,"name":"B","description":"B","abilities":{"boss_battle":{"count":3,"post_boss_outcome":"ct_win"}}}]}"#;
const HOST: [i32; 4] = [0, 1, 1, 1];
const BATTLE: [i32; 4] = [1, 0, 0, 0];

struct World {
    present: [bool; 2],
    alive: [bool; 2],
    teams: [CSTeam; 2],
    vars: [i32; 4],
    var_writes: Vec<(u64, i32)>,
    switches: Vec<(i32, CSTeam)>,
    respawns: Vec<i32>,
    winners: Vec<i32>,
    movement: Option<imomoe_native_base::PlayerMovementEligibility>,
    hook_calls: Vec<bool>,
    reject_attach: bool,
    reject_detach: bool,
}

impl World {
    const fn new() -> Self {
        Self {
            present: [true; 2],
            alive: [true; 2],
            teams: [CSTeam::T; 2],
            vars: HOST,
            var_writes: Vec::new(),
            switches: Vec::new(),
            respawns: Vec::new(),
            winners: Vec::new(),
            movement: None,
            hook_calls: Vec::new(),
            reject_attach: false,
            reject_detach: false,
        }
    }
}

static WORLD: Mutex<World> = Mutex::new(World::new());

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    f(&mut WORLD.lock().unwrap())
}

fn index(slot: i32) -> usize {
    usize::from(slot == 5)
}

unsafe extern "C" fn in_game(slot: i32) -> bool {
    matches!(slot, 2 | 5) && world(|w| w.present[index(slot)])
}
unsafe extern "C" fn alive(slot: i32) -> bool {
    world(|w| w.alive[index(slot)])
}
unsafe extern "C" fn health(slot: i32) -> i32 {
    if world(|w| w.alive[index(slot)]) {
        unsafe { takeover_health(slot) }
    } else {
        0
    }
}
unsafe extern "C" fn team(slot: i32) -> CSTeam {
    world(|w| w.teams[index(slot)])
}
unsafe extern "C" fn switch(slot: i32, team: CSTeam) {
    world(|w| {
        w.teams[index(slot)] = team;
        w.switches.push((slot, team));
    });
}
unsafe extern "C" fn respawn(slot: i32) {
    world(|w| {
        w.alive[index(slot)] = true;
        w.respawns.push(slot);
    });
}
unsafe extern "C" fn finish(team: i32, _: f32) -> bool {
    world(|w| w.winners.push(team));
    true
}
unsafe extern "C" fn event_player(event: usize, key: &plugify::Str) -> i32 {
    if key.as_str() == "attacker" { -1 } else { event as i32 }
}
unsafe extern "C" fn fake(_: i32) -> bool {
    true
}
unsafe extern "C" fn console(_: i32, _: &plugify::Str) {}
unsafe extern "C" fn first_entity() -> i32 {
    -1
}
unsafe extern "C" fn player_name(slot: i32) -> plugify::Str {
    plugify::Str::from_str(&format!("Player{slot}"))
}
unsafe extern "C" fn schema(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i64 {
    if (class.as_str(), field.as_str()) == ("CCSGameRules", "m_iRoundTime") {
        115
    } else {
        unsafe { takeover_get_schema(entity, class, field, index) }
    }
}
unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
    match name.as_str() {
        "mp_ignore_round_win_conditions" => 1,
        "mp_teammates_are_enemies" => 2,
        "mp_respawn_on_death_t" => 3,
        "mp_respawn_on_death_ct" => 4,
        _ => u16::MAX.into(),
    }
}
unsafe extern "C" fn get(handle: u64) -> plugify::Str {
    plugify::Str::from_str(&world(|w| w.vars[handle as usize - 1]).to_string())
}
unsafe extern "C" fn set(handle: u64, value: &plugify::Str, _: bool, _: bool) {
    world(|w| {
        let value = value.as_str().parse().unwrap();
        w.vars[handle as usize - 1] = value;
        w.var_writes.push((handle, value));
    });
}
unsafe extern "C" fn freeze(enable: bool, eligible: imomoe_native_base::PlayerMovementEligibility) -> bool {
    world(|w| {
        w.hook_calls.push(enable);
        if enable {
            // The native side may have installed part of the hook before refusing.
            w.movement = Some(eligible);
            !w.reject_attach
        } else if w.reject_detach {
            false
        } else {
            w.movement = None;
            true
        }
    })
}

fn imports() -> impl Drop {
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEventPlayerSlot = event_player;
            s2sdk::__s2sdk_GetEventString = deferred_test_event_string;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_IsClientAlive = alive;
            s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_SwitchClientTeam = switch;
            s2sdk::__s2sdk_RespawnClient = respawn;
            s2sdk::__s2sdk_IsFakeClient = fake;
            s2sdk::__s2sdk_PrintToConsole = console;
            s2sdk::__s2sdk_GetFirstActiveEntity = first_entity;
            s2sdk::__s2sdk_GetClientName = player_name;
            s2sdk::__s2sdk_GetEntSchema2 = schema;
            s2sdk::__s2sdk_FindConVar = find;
            s2sdk::__s2sdk_GetConVarValue = get;
            s2sdk::__s2sdk_SetConVarValue = set;
            imomoe_native_base::__imomoe_native_base_SetPlayerFreezeMovement = freeze;
            imomoe_native_base::__imomoe_native_base_FinishNativeTeamRound = finish;
        }
    }
}

fn begin_prestart(rt: &mut Runtime, tick: i32) {
    rt.controller.force_next(NextMode::Id("boss".into())).unwrap();
    TAKEOVER_TICK.store(tick, Relaxed);
    rt.event("round_prestart", 1);
    let context = rt.take_prestart_context().unwrap();
    rt.finish_round_prestart(context);
}

fn open(rt: &mut Runtime, tick: i32, slots: &[i32]) {
    for &slot in slots {
        rt.event("player_spawn", slot as usize);
    }
    TAKEOVER_TICK.store(tick + 1, Relaxed);
    rt.event("round_start", 1);
    assert_eq!(rt.controller.current_mode().unwrap().id, "boss");
}

fn boss_capability(rt: &mut Runtime) {
    let mut caps = rt.faults.capabilities();
    caps.boss_battle = true;
    rt.faults = crate::fault::Faults::new(caps);
    rt.publish_capabilities();
}

fn unlocked(rt: Runtime, f: impl FnOnce()) -> Runtime {
    let active = crate::ACTIVE.swap(true, Relaxed);
    let pending = crate::PANIC_PENDING.swap(false, Relaxed);
    let previous = crate::RUNTIME.lock().unwrap().replace(rt);
    f();
    let rt = std::mem::replace(&mut *crate::RUNTIME.lock().unwrap(), previous).unwrap();
    crate::ACTIVE.store(active, Relaxed);
    assert!(!crate::PANIC_PENDING.swap(pending, Relaxed));
    rt
}

fn assert_untouched() {
    world(|w| {
        assert_eq!(w.vars, HOST);
        assert!(w.var_writes.is_empty() && w.switches.is_empty() && w.hook_calls.is_empty() && w.respawns.is_empty());
    });
}

#[test]
fn boss_opening_uses_the_reported_birth_once_during_freeze() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let time = TAKEOVER_GAME_TIME.load(Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(time, Relaxed));
    for (pawn, reverse) in [(200, 102), (0, 102), (200, 105)] {
        world(|w| *w = World::new());
        let (mut rt, _base) = composed_runtime(SOURCE);
        let _imports = imports();
        boss_capability(&mut rt);
        begin_prestart(&mut rt, 20);
        TAKEOVER_SECOND_PAWN.store(500, Relaxed);
        TAKEOVER_PAWN.store(pawn, Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(reverse, Relaxed);
        open(&mut rt, 20, &[2, 5]);
        let generation = rt.controller.generation();
        rt = unlocked(rt, crate::process_boss_battle_work);

        let immediate = (pawn, reverse) == (200, 102);
        let expected = if immediate { BATTLE } else { HOST };
        assert_eq!(world(|w| w.vars), expected);
        assert_eq!(rt.boss.battle_opening.is_some(), !immediate);
        if !immediate {
            assert_untouched();
            assert!(!rt.boss_battle_needs_cleanup());
        }
        let mut grants = rt.apply_pending(22);
        assert_eq!(grants.len(), if immediate { 2 } else { 1 });
        if !immediate {
            assert_untouched();
            TAKEOVER_PAWN.store(200, Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
            grants.extend(rt.apply_pending(23));
        }
        let mut grants = grants
            .into_iter()
            .map(|action| match action {
                EngineAction::Loadout(task, _, _) => task.player.slot,
                _ => panic!("expected a birth loadout"),
            })
            .collect::<Vec<_>>();
        grants.sort_unstable();
        assert_eq!(grants, [2, 5]);
        rt = unlocked(rt, crate::process_boss_battle_work);
        let (boss, ct) = world(|w| {
            assert_eq!(w.vars, BATTLE);
            assert_eq!(w.var_writes, [(1, 1), (2, 0), (3, 0), (4, 0)]);
            assert_eq!(w.hook_calls, [true]);
            let [(ct, CSTeam::CT)] = w.switches.as_slice() else {
                panic!("exactly one defender even though count=3")
            };
            let boss = if *ct == 2 { 5 } else { 2 };
            assert_eq!(w.teams[index(boss)], CSTeam::T);
            (boss, *ct)
        });
        let movement = world(|w| w.movement.unwrap());
        let [boss_player, ct_player] = [boss, ct].map(|slot| LivePlayer::resolve(slot).unwrap());
        assert!(rt.apply_pending(24).is_empty());
        rt = unlocked(rt, || unsafe {
            assert!(movement(boss, boss_player.pawn_handle, boss_player.controller_handle));
            assert!(!movement(ct, ct_player.pawn_handle, ct_player.controller_handle));
            crate::process_boss_battle_work();
        });
        assert_eq!(rt.controller.generation(), generation);
        assert_eq!(world(|w| (w.switches.len(), w.var_writes.len(), w.hook_calls.len())), (1, 4, 1));

        TAKEOVER_GAME_TIME.store(30.0f32.to_bits(), Relaxed);
        rt.event("round_freeze_end", 1);
        assert_eq!(rt.controller.phase(), Phase::Running);
        rt = unlocked(rt, crate::process_boss_battle_work);
        world(|w| {
            assert_eq!(w.hook_calls, [true, false]);
            assert!(w.movement.is_none());
            w.alive[index(ct)] = false;
        });
        rt.event("player_death", ct as usize);
        let mut due = Vec::new();
        rt.collect_respawn_actions(34., &mut due);
        assert!(due.is_empty());
        TAKEOVER_GAME_TIME.store(35.0f32.to_bits(), Relaxed);
        rt.collect_respawn_actions(35., &mut due);
        let [EngineAction::Respawn(respawn::Action::Player(task, _, 3))] = due.as_slice() else {
            panic!("expected one actual CT respawn")
        };
        assert_eq!(task.player.slot, ct);
        let EngineAction::Respawn(action) = due.pop().unwrap() else {
            unreachable!()
        };
        rt = unlocked(rt, || respawn::execute(action).unwrap());
        assert_eq!(world(|w| w.respawns.clone()), [ct]);

        world(|w| w.alive[index(boss)] = false);
        rt.event("player_death", boss as usize);
        rt = unlocked(rt, crate::process_boss_battle_work);
        assert_eq!(world(|w| w.winners.clone()), [3]);
        rt.event("round_end", 1);
        rt = unlocked(rt, crate::process_boss_battle_work);
        assert!(!rt.boss_battle_needs_cleanup());
        world(|w| {
            assert_eq!(w.vars, HOST);
            assert_eq!(w.teams, [CSTeam::T; 2]);
            assert_eq!(w.switches, [(ct, CSTeam::CT), (ct, CSTeam::T)]);
        });
    }
}

#[test]
fn boss_opening_does_not_admit_replacements_or_survive_round_exit() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for stop in ["solo", "spectator", "freeze", "slot reuse", "new life", "round end", "disable"] {
        world(|w| *w = World::new());
        let (mut rt, _base) = composed_runtime(SOURCE);
        let _imports = imports();
        boss_capability(&mut rt);
        begin_prestart(&mut rt, 20);
        TAKEOVER_SECOND_PAWN.store(500, Relaxed);
        TAKEOVER_PAWN.store(0, Relaxed);
        match stop {
            "solo" => world(|w| w.present[0] = false),
            "spectator" => world(|w| w.teams[0] = CSTeam::Spectator),
            _ => {}
        }
        open(&mut rt, 20, if stop == "solo" { &[5] } else { &[2, 5] });
        assert_eq!(rt.boss.battle_opening.is_some(), !matches!(stop, "solo" | "spectator"));
        assert!(!rt.boss_battle_needs_cleanup());
        match stop {
            "freeze" => rt.event("round_freeze_end", 1),
            "slot reuse" => {
                rt.event("player_disconnect", 2);
                TAKEOVER_CONTROLLER_HANDLE.store(104, Relaxed);
                TAKEOVER_PAWN_CONTROLLER.store(104, Relaxed);
            }
            "new life" => {
                TAKEOVER_PAWN.store(200, Relaxed);
                rt.event("player_spawn", 2);
            }
            "round end" => rt.event("round_end", 1),
            "disable" => {
                rt.command(crate::commands::Command::Enable(false), -1).unwrap();
            }
            _ => {}
        }
        assert!(rt.boss.battle_opening.is_none());
        TAKEOVER_PAWN.store(200, Relaxed);
        if matches!(stop, "solo" | "spectator" | "slot reuse") {
            // A different admission after round_start must not replace a captured birth.
            world(|w| {
                w.present[0] = true;
                w.teams[0] = CSTeam::T;
            });
            rt.event("player_spawn", 2);
        }
        rt.apply_pending(22);
        rt = unlocked(rt, crate::process_boss_battle_work);
        assert_untouched();
        assert!(!rt.boss_battle_needs_cleanup());
        if stop == "round end" {
            begin_prestart(&mut rt, 40);
            open(&mut rt, 40, &[2, 5]);
            rt = unlocked(rt, crate::process_boss_battle_work);
            assert!(rt.boss_battle_needs_cleanup());
            assert_eq!(world(|w| w.vars), BATTLE);
            rt.event("round_end", 1);
            rt = unlocked(rt, crate::process_boss_battle_work);
            assert!(!rt.boss_battle_needs_cleanup());
            assert_eq!(world(|w| w.vars), HOST);
        }
    }
}

#[test]
fn a_shared_failure_at_deferred_boss_opening_keeps_the_cleanup_debt() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    world(|w| {
        *w = World {
            reject_attach: true,
            reject_detach: true,
            ..World::new()
        }
    });
    let (mut rt, _base) = composed_runtime(SOURCE);
    let _imports = imports();
    boss_capability(&mut rt);
    begin_prestart(&mut rt, 20);
    TAKEOVER_SECOND_PAWN.store(500, Relaxed);
    TAKEOVER_PAWN.store(0, Relaxed);
    open(&mut rt, 20, &[2, 5]);
    assert_untouched();
    TAKEOVER_PAWN.store(200, Relaxed);
    rt.apply_pending(22);
    assert!(!rt.controller.capabilities().boss_battle);
    assert!(rt.boss.battle_opening.is_none());
    assert!(rt.boss_battle_needs_cleanup());
    assert_eq!(rt.take_boss_battle_work().err().unwrap().scope, crate::fault::Scope::Global);
    assert_eq!(world(|w| w.vars), BATTLE);
    world(|w| w.reject_detach = false);
    rt = unlocked(rt, crate::process_boss_battle_work);
    assert!(!rt.boss_battle_needs_cleanup());
    assert_eq!(world(|w| w.vars), HOST);
}
