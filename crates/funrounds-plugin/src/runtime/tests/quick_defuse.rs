// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{imomoe_native_base, quick_defuse_hud as hud, s2sdk};
use funrounds_core::{Phase, PlayerTask};
use plugify::{Str, Vec3};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::{cell::RefCell, sync::atomic::Ordering::Relaxed};

const BOMB: i32 = 411_992_534;
const WEAPON_C4: i32 = 889;
const OTHER_BOMB: i32 = -810_188_323;
const OTHER_WEAPON: i32 = 891;
const HELPER: i32 = 892;
const BLAST: i32 = 893;
const CHOICE_LAYOUT: &str = "panorama/layout/custom_game/imomoe_ui/choice_card.vxml_c";
const LAYOUT: &str = "panorama/layout/custom_game/imomoe_ui/quick_defuse.vxml_c";

#[derive(Default)]
struct Engine {
    click: Option<imomoe_native_base::HudClickCallback>,
    closed: Option<imomoe_native_base::HudClosedCallback>,
    next_hud: u64,
    layouts: HashMap<u64, i32>,
    registrations: usize,
    unregisters: Vec<u64>,
    updates: Vec<String>,
    fail_step: &'static str,
    chat: Vec<(i32, String)>,
    prefix_draws: usize,
    writes: Vec<(String, f64)>,
    entity_writes: Vec<(usize, String, f64)>,
    integers: HashMap<(usize, String), i64>,
    slot: i32,
    event_bomb_handle: i32,
    origin_override: HashMap<i32, Vec3>,
    missing_planter_origins: &'static [i32],
    reject_timing_bomb: Option<i32>,
    reject_blast_creations: usize,
    multi: bool,
    planted: bool,
    stopped: bool,
    defused: bool,
    other_stopped: bool,
    other_defused: bool,
    helper_alive: bool,
    blast_alive: bool,
    blast_owner: i32,
    blast_inflictor: i32,
    blasts: Vec<(i32, Vec3)>,
    blast_origin: Vec3,
    removed: Vec<i32>,
    other_bomb_present: bool,
    other_bomb_defused_by: Option<i32>,
    arming: bool,
    reject_arming_write: bool,
    being_defused: bool,
    defuser: i32,
    kit: bool,
    teams_swapped: bool,
    provider_unavailable: bool,
    unmounted_layout: bool,
    layout_reads: Vec<(String, String)>,
    lose_bomb_after_defuser_check: bool,
    reject_deadline_write: bool,
    rejected_deadline_writes: usize,
    progress_duration: i64,
    reject_progress_restore: bool,
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::default();
}

unsafe extern "C" fn register(click: imomoe_native_base::HudClickCallback, closed: imomoe_native_base::HudClosedCallback) -> u64 {
    ENGINE.with_borrow_mut(|engine| {
        engine.registrations += 1;
        engine.click = Some(click);
        engine.closed = Some(closed);
    });
    42
}

unsafe extern "C" fn unregister(owner: u64) {
    let handles = ENGINE.with_borrow_mut(|engine| {
        engine.unregisters.push(owner);
        engine.layouts.keys().copied().collect::<Vec<_>>()
    });
    for id in handles {
        retire(id, 7);
    }
    ENGINE.with_borrow_mut(|engine| {
        engine.click = None;
        engine.closed = None;
    });
}

unsafe extern "C" fn open(owner: u64, slot: i32, resource: &Str) -> u64 {
    ENGINE.with_borrow_mut(|engine| {
        engine.updates.push(format!("open:{owner}:{slot}:{}", resource.as_str()));
        engine.next_hud += 1;
        engine.layouts.insert(engine.next_hud, slot);
        engine.next_hud
    })
}

fn retire(hud: u64, reason: i32) {
    let retired = ENGINE.with_borrow_mut(|engine| {
        engine.updates.push(format!("close:{hud}:{reason}"));
        Some((engine.layouts.remove(&hud)?, engine.closed?))
    });
    if let Some((slot, closed)) = retired {
        unsafe { closed(hud, slot, reason) };
    }
}

unsafe extern "C" fn close(hud: u64) {
    retire(hud, 0);
}

unsafe extern "C" fn class(_: u64, panel: &Str, class: &Str, enabled: bool) -> bool {
    ENGINE.with_borrow_mut(|engine| {
        engine.updates.push(format!("class:{}:{}:{enabled}", panel.as_str(), class.as_str()));
        class.as_str() != engine.fail_step
    })
}

unsafe extern "C" fn text(_: u64, panel: &Str, variable: &Str, value: &Str) -> bool {
    ENGINE.with_borrow_mut(|engine| {
        engine
            .updates
            .push(format!("text:{}:{}:{}", panel.as_str(), variable.as_str(), value.as_str()));
        panel.as_str() != engine.fail_step
    })
}

unsafe extern "C" fn capture(_: u64, enabled: bool) -> bool {
    ENGINE.with_borrow_mut(|engine| {
        engine.updates.push(format!("capture:{enabled}"));
        engine.fail_step != "capture"
    })
}

unsafe extern "C" fn chat(slot: i32, value: &Str) {
    ENGINE.with_borrow_mut(|engine| engine.chat.push((slot, value.to_string())));
}

unsafe extern "C" fn language(slot: i32) -> Str {
    Str::from_str(if slot == 5 { "en" } else { "zh-CN" })
}

unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
    if (matches!(slot, 5 | 6)) ^ ENGINE.with_borrow(|engine| engine.teams_swapped) {
        s2sdk::CSTeam::CT
    } else {
        s2sdk::CSTeam::T
    }
}

unsafe extern "C" fn team_event(_: usize, key: &Str) -> i32 {
    match key.as_str() {
        "c4" => ENGINE.with_borrow(|engine| engine.event_bomb_handle),
        "oldteam" => 2,
        "team" => 3,
        _ => 0,
    }
}

unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
    if ENGINE.with_borrow(|engine| engine.arming) {
        if slot == 3 { OTHER_WEAPON } else { WEAPON_C4 }
    } else {
        unsafe { takeover_active_weapon(slot) }
    }
}

unsafe extern "C" fn human(_: i32) -> bool {
    false
}

unsafe extern "C" fn event_slot(_: usize, name: &Str) -> i32 {
    if name.as_str() == "attacker" {
        -1
    } else {
        ENGINE.with_borrow(|engine| engine.slot)
    }
}

unsafe extern "C" fn event_weapon(_: usize, _: &Str) -> Str {
    Str::from_str("ak47")
}

unsafe extern "C" fn event_kit(_: usize, _: &Str) -> bool {
    ENGINE.with_borrow(|engine| engine.kit)
}

unsafe extern "C" fn first() -> i32 {
    ENGINE.with_borrow(|engine| {
        if engine.other_bomb_present {
            OTHER_BOMB
        } else if engine.planted {
            BOMB
        } else {
            -1
        }
    })
}

unsafe extern "C" fn next(handle: i32) -> i32 {
    if handle == OTHER_BOMB && ENGINE.with_borrow(|engine| engine.planted) {
        BOMB
    } else {
        -1
    }
}

unsafe extern "C" fn valid(handle: i32) -> bool {
    if handle == BOMB {
        ENGINE.with_borrow(|engine| engine.planted)
    } else if handle == OTHER_BOMB {
        ENGINE.with_borrow(|engine| engine.other_bomb_present)
    } else if matches!(handle, WEAPON_C4 | OTHER_WEAPON | 103 | 106 | 300 | 600) {
        true
    } else if handle == HELPER {
        ENGINE.with_borrow(|engine| engine.helper_alive)
    } else if handle == BLAST {
        ENGINE.with_borrow(|engine| engine.blast_alive)
    } else {
        unsafe { takeover_valid(handle) }
    }
}

unsafe extern "C" fn classname(handle: i32) -> Str {
    if matches!(handle, BOMB | OTHER_BOMB) {
        Str::from_str("planted_c4")
    } else if matches!(handle, WEAPON_C4 | OTHER_WEAPON) {
        Str::from_str("weapon_c4")
    } else {
        unsafe { takeover_class(handle) }
    }
}

unsafe extern "C" fn integer(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
    if matches!(entity as i32, WEAPON_C4 | OTHER_WEAPON) && field.as_str() == "m_bStartedArming" {
        return i64::from(ENGINE.with_borrow(|engine| engine.arming));
    }
    if (entity, class.as_str(), field.as_str()) == (500, "CCSPlayerPawn", "m_iProgressBarDuration") {
        return ENGINE.with_borrow(|engine| engine.progress_duration);
    }
    ENGINE.with_borrow(|engine| match (entity as i32, field.as_str()) {
        (BOMB, "m_bBombTicking") => i64::from(!engine.stopped),
        (OTHER_BOMB, "m_bBombTicking") => i64::from(!engine.other_stopped),
        (BOMB, "m_bBombDefused") => i64::from(engine.defused),
        (OTHER_BOMB, "m_bBombDefused") => i64::from(engine.other_defused),
        (BOMB, "m_bBeingDefused") => i64::from(engine.being_defused),
        (OTHER_BOMB, "m_bBeingDefused") => i64::from(engine.other_bomb_defused_by.is_some()),
        _ => engine
            .integers
            .get(&(entity, field.to_string()))
            .copied()
            .unwrap_or_else(|| unsafe { takeover_get_schema(entity, class, field, index) }),
    })
}

unsafe extern "C" fn set_integer(entity: usize, class: &Str, field: &Str, value: i64, notify: bool, index: i32) {
    if (entity, class.as_str(), field.as_str()) == (500, "CCSPlayerPawn", "m_iProgressBarDuration") {
        ENGINE.with_borrow_mut(|engine| {
            if !(engine.reject_progress_restore && value == 0) {
                engine.progress_duration = value;
            }
        });
    } else if matches!(entity as i32, BOMB | OTHER_BOMB | BLAST | 600) {
        ENGINE.with_borrow_mut(|engine| engine.integers.insert((entity, field.to_string()), value));
    } else {
        unsafe { takeover_set_schema(entity, class, field, value, notify, index) };
    }
}

unsafe extern "C" fn entity(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
    if field.as_str() == "m_hController" && matches!(entity, 300 | 600) {
        100 + entity as i32 / 100
    } else if entity == BLAST as usize && field.as_str() == "m_hInflictor" {
        ENGINE.with_borrow(|engine| engine.blast_inflictor)
    } else if entity == OTHER_BOMB as usize && field.as_str() == "m_hBombDefuser" {
        ENGINE.with_borrow(|engine| engine.other_bomb_defused_by.unwrap_or(-1))
    } else if entity == BOMB as usize && field.as_str() == "m_hBombDefuser" {
        ENGINE.with_borrow_mut(|engine| {
            if engine.lose_bomb_after_defuser_check {
                engine.planted = false;
            }
            engine.defuser
        })
    } else {
        unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
    }
}

impl Engine {
    fn float(&self, field: &str) -> f64 {
        self.writes.iter().rev().find(|(key, _)| key == field).map_or(40.0, |(_, value)| *value)
    }

    fn entity_float(&self, handle: i32, field: &str) -> f64 {
        self.entity_writes
            .iter()
            .rev()
            .find(|(entity, key, _)| *entity == handle as usize && key == field)
            .map_or(40.0, |(_, _, value)| *value)
    }

    fn defuse_fields(&self) -> (f64, f64, i64, f64) {
        (
            self.float("m_flDefuseLength"),
            self.float("m_flDefuseCountDown"),
            self.progress_duration,
            self.float("m_flProgressBarStartTime"),
        )
    }
}

unsafe extern "C" fn read(entity: usize, _: &Str, field: &Str, _: i32) -> f64 {
    ENGINE.with_borrow(|engine| engine.entity_float(entity as i32, field.as_str()))
}

unsafe extern "C" fn write(entity: usize, _: &Str, field: &Str, value: f64, _: bool, _: i32) {
    ENGINE.with_borrow_mut(|engine| {
        if engine.reject_arming_write && field.as_str() == "m_fArmedTime" {
            return;
        }
        if engine.reject_timing_bomb == Some(entity as i32) && matches!(field.as_str(), "m_flC4Blow" | "m_flDefuseCountDown") {
            return;
        }
        if engine.reject_deadline_write && field.as_str() == "m_flDefuseCountDown" && value == 1.0 {
            engine.rejected_deadline_writes += 1;
        } else if !(engine.reject_progress_restore && field.as_str() == "m_flProgressBarStartTime" && value == 40.0) {
            engine.writes.push((field.to_string(), value));
            engine.entity_writes.push((entity, field.to_string(), value));
        }
    });
}

unsafe extern "C" fn read_vpk(path: &Str, search_path: &Str) -> Str {
    ENGINE.with_borrow_mut(|engine| {
        engine.layout_reads.push((path.to_string(), search_path.to_string()));
        let found = !engine.unmounted_layout && matches!(path.as_str(), LAYOUT | CHOICE_LAYOUT) && search_path.as_str() == "GAME";
        Str::from_str(if found { "compiled layout" } else { "" })
    })
}

unsafe extern "C" fn provider_loaded(_: plugify::StrView, _: plugify::StrView) -> bool {
    !ENGINE.with_borrow(|engine| engine.provider_unavailable)
}

unsafe extern "C" fn origin(handle: i32) -> Vec3 {
    if let Some(position) = ENGINE.with_borrow(|engine| engine.origin_override.get(&handle).copied()) {
        return position;
    }
    let x = match handle {
        200 | BOMB => 12.0,
        300 | OTHER_BOMB => 120.0,
        _ => 0.0,
    };
    Vec3 { x, ..Vec3::default() }
}

unsafe extern "C" fn in_game(slot: i32) -> bool {
    (matches!(slot, 3 | 6) && ENGINE.with_borrow(|engine| engine.multi)) || unsafe { takeover_in_game(slot) }
}

unsafe extern "C" fn pawn(slot: i32) -> usize {
    if ENGINE.with_borrow(|engine| engine.missing_planter_origins.contains(&slot)) {
        return 0;
    }
    if matches!(slot, 3 | 6) {
        slot as usize * 100
    } else {
        unsafe { takeover_current_pawn(slot) }
    }
}

unsafe extern "C" fn create_blast(class: &Str) -> i32 {
    if class.as_str() != "env_explosion" {
        return -1;
    }
    ENGINE.with_borrow_mut(|engine| {
        if engine.reject_blast_creations > 0 {
            engine.reject_blast_creations -= 1;
            return -1;
        }
        engine.blast_alive = true;
        BLAST
    })
}

unsafe extern "C" fn assign_entity(handle: usize, _: &Str, field: &Str, target: i32, _: bool, _: i32) {
    if handle == BLAST as usize && field.as_str() == "m_hInflictor" {
        ENGINE.with_borrow_mut(|engine| engine.blast_inflictor = target);
    }
}

unsafe extern "C" fn set_owner(handle: i32, owner: i32) {
    if handle == BLAST {
        ENGINE.with_borrow_mut(|engine| engine.blast_owner = owner);
    }
}

unsafe extern "C" fn owner(handle: i32) -> i32 {
    if handle == BLAST {
        ENGINE.with_borrow(|engine| engine.blast_owner)
    } else {
        -1
    }
}

unsafe extern "C" fn no_parent(_: i32) -> i32 {
    -1
}
unsafe extern "C" fn spawn(_: i32) {}

unsafe extern "C" fn teleport(handle: i32, origin: &Vec3, _: &Vec3, _: &Vec3) {
    if handle == BLAST {
        ENGINE.with_borrow_mut(|engine| engine.blast_origin = *origin);
    }
}

unsafe extern "C" fn input(handle: i32, name: &Str, _: i32, _: i32, _: &plugify::Var, _: s2sdk::FieldType, _: i32) {
    if handle == BLAST && name.as_str() == "Explode" {
        ENGINE.with_borrow_mut(|engine| engine.blasts.push((engine.blast_inflictor, engine.blast_origin)));
    }
}

unsafe extern "C" fn remove(handle: i32) {
    ENGINE.with_borrow_mut(|engine| {
        engine.removed.push(handle);
        match handle {
            BLAST => engine.blast_alive = false,
            HELPER => engine.helper_alive = false,
            _ => {}
        }
    });
}

fn install_blast() -> impl Drop {
    // Explosion inputs pass an empty Variant.
    unsafe extern "C" fn destroy_empty_variant(_: *mut plugify::Var) {}
    plugify::variant::init_destroy_variant(destroy_empty_variant as *const () as usize);
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_CreateEntityByName = create_blast;
            s2sdk::__s2sdk_SetEntSchemaEnt2 = assign_entity;
            s2sdk::__s2sdk_SetEntityOwner = set_owner;
            s2sdk::__s2sdk_GetEntityOwner = owner;
            s2sdk::__s2sdk_GetEntityParent = no_parent;
            s2sdk::__s2sdk_DispatchSpawn = spawn;
            s2sdk::__s2sdk_TeleportEntity = teleport;
            s2sdk::__s2sdk_AcceptEntityInput = input;
            s2sdk::__s2sdk_RemoveEntity = remove;
        }
    }
}

fn install() -> impl Drop {
    plugify::init_is_loaded(provider_loaded as *const () as usize);
    unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_HudRegisterOwner = register;
            imomoe_native_base::__imomoe_native_base_HudUnregisterOwner = unregister;
            imomoe_native_base::__imomoe_native_base_HudOpen = open;
            imomoe_native_base::__imomoe_native_base_HudClose = close;
            imomoe_native_base::__imomoe_native_base_HudSetClass = class;
            imomoe_native_base::__imomoe_native_base_HudSetText = text;
            imomoe_native_base::__imomoe_native_base_HudSetCapture = capture;
            s2sdk::__s2sdk_ReadFileVPK = read_vpk;
            s2sdk::__s2sdk_GetEventPlayerSlot = event_slot;
            s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_GetClientPawn = pawn;
            s2sdk::__s2sdk_GetEventBool = event_kit;
            s2sdk::__s2sdk_GetEventInt = team_event;
            s2sdk::__s2sdk_GetEventString = event_weapon;
            s2sdk::__s2sdk_GetFirstActiveEntity = first;
            s2sdk::__s2sdk_GetNextActiveEntity = next;
            s2sdk::__s2sdk_GetEntityClassname = classname;
            s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntSchema2 = integer;
            s2sdk::__s2sdk_SetEntSchema2 = set_integer;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = entity;
            s2sdk::__s2sdk_GetEntSchemaFloat2 = read;
            s2sdk::__s2sdk_SetEntSchemaFloat2 = write;
            s2sdk::__s2sdk_IsFakeClient = human;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetClientLanguageCode = language;
            s2sdk::__s2sdk_PrintToChat = chat;
        }
    }
}

fn runtime(settings: &str) -> (Runtime, ComposedImports) {
    ENGINE.with_borrow_mut(|engine| {
        *engine = Engine {
            defuser: -1,
            ..Engine::default()
        }
    });
    TAKEOVER_TICK.store(20, Relaxed);
    let (mut runtime, imports) = composed_runtime(&format!(
        r#"{{{settings}"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C"}}]}}"#,
    ));
    let english = funrounds_core::TextCatalog::parse(include_str!("../../../../../configs/i18n/en.jsonc")).unwrap();
    runtime.texts = funrounds_core::TextBundle::load("zh-CN", [("en".into(), english)]).unwrap();
    let mut caps = runtime.controller.capabilities();
    caps.bomb_timing = true;
    caps.chicken_bomb = true;
    caps.carry_bomb = true;
    runtime.controller.set_capabilities(caps);
    TAKEOVER_SECOND_PAWN.store(500, Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);
    (runtime, imports)
}

fn enabled() -> String {
    format!(r#""quick_defuse":{{"layout_resource":"{LAYOUT}"}},"#)
}

pub(super) fn in_runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> T {
    f(crate::RUNTIME.lock().unwrap().as_mut().unwrap())
}

pub(super) struct ActiveRuntime(bool);
impl ActiveRuntime {
    pub(super) fn install(runtime: Runtime) -> Self {
        assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
        Self(crate::ACTIVE.swap(true, Relaxed))
    }
}

impl Drop for ActiveRuntime {
    fn drop(&mut self) {
        crate::ACTIVE.store(self.0, Relaxed);
        crate::choice_hud::unregister();
        hud::unregister();
        crate::RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).take();
    }
}

fn event(name: &str, slot: i32) {
    ENGINE.with_borrow_mut(|engine| engine.slot = slot);
    in_runtime(|runtime| runtime.event(name, 1));
}

fn current_hud(slot: i32) -> Option<u64> {
    ENGINE.with_borrow(|engine| engine.layouts.iter().find(|(_, player)| **player == slot).map(|(hud, _)| *hud))
}

fn click(hud: u64, slot: i32, button: &str) {
    let click = ENGINE.with_borrow(|engine| engine.click.unwrap());
    unsafe { click(hud, slot, &Str::from_str(button)) };
}

fn complete_plant(slot: i32) {
    event("bomb_planted", slot);
    ENGINE.with_borrow_mut(|engine| engine.planted = true);
    update_bombs();
}

fn update_bombs() {
    update_bomb_frame().unwrap();
}

fn update_bomb_frame() -> Result<(), crate::fault::Fault> {
    TAKEOVER_TICK.fetch_add(1, Relaxed);
    update_bombs_at_current_tick()
}

fn update_bombs_at_current_tick() -> Result<(), crate::fault::Fault> {
    in_runtime(|runtime| {
        let settings = runtime.controller.current_mode().and_then(|mode| mode.world.bomb.as_ref());
        let result = runtime
            .bombs
            .update(settings, false, runtime.controller.generation(), &runtime.players, &mut runtime.rng);
        for handle in result.retired.into_iter().chain(result.replaced_defuses) {
            hud::close_bomb(handle);
        }
        runtime.report_applied_plant_time();
        result.faults.into_iter().next().map_or(Ok(()), Err)
    })
}

fn begin_defuse(slot: i32, kit: bool) {
    ENGINE.with_borrow_mut(|engine| {
        engine.kit = kit;
        engine.being_defused = true;
    });
    event("bomb_begindefuse", slot);
    assert!(current_hud(slot).is_none(), "the event alone is not proof of the native defuser");
}

fn poll_defuse_next_tick() {
    update_bombs();
    in_runtime(|rt| rt.update_quick_defuse(s2sdk::GetGameTime()));
}

#[test]
fn quick_defuse_waits_for_native_fields_after_a_team_swap() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    click(current_hud(2).unwrap(), 2, "WireRed");
    complete_plant(2);

    let before = in_runtime(|rt| rt.players.identity(2).unwrap());
    ENGINE.with_borrow_mut(|engine| engine.teams_swapped = true);
    event("player_team", 2);
    let after = in_runtime(|rt| rt.players.identity(2).unwrap());
    assert!(after.same_connection(before));
    assert_eq!(after.pawn_handle, before.pawn_handle);
    assert_ne!(after, before);
    begin_defuse(2, true);
    ENGINE.with_borrow_mut(|engine| engine.being_defused = false);
    update_bombs_at_current_tick().unwrap();
    in_runtime(|rt| rt.update_quick_defuse(s2sdk::GetGameTime()));
    assert!(current_hud(2).is_none());

    // An action without a settled handle is still pending on later ticks.
    ENGINE.with_borrow_mut(|engine| engine.being_defused = true);
    poll_defuse_next_tick();
    assert!(current_hud(2).is_none());
    ENGINE.with_borrow_mut(|engine| engine.defuser = 200);
    poll_defuse_next_tick();
    click(current_hud(2).unwrap(), 2, "WireRed");
    ENGINE.with_borrow(|engine| assert_eq!(engine.writes, [("m_flDefuseCountDown".into(), 1.0)]));
}

#[test]
fn quick_defuse_pending_request_expires_and_cancels_on_death() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    complete_plant(2);
    begin_defuse(5, true);
    TAKEOVER_TICK.fetch_add(64, Relaxed);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_none());

    begin_defuse(5, true);
    event("player_death", 5);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_none());
}

#[test]
fn quick_defuse_planter_can_replace_the_fallback_during_grace() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for decorrelate in [false, true] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        let previous = TAKEOVER_GAME_TIME.swap(10f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
        event("bomb_beginplant", 2);
        let plant = current_hud(2).unwrap();
        let fallback = crate::bombs::WireColor::random(&mut StdRng::seed_from_u64(7));
        in_runtime(|rt| rt.rng = StdRng::seed_from_u64(7));
        let (wire, button) = if fallback == crate::bombs::WireColor::Red {
            (crate::bombs::WireColor::Green, "WireGreen")
        } else {
            (crate::bombs::WireColor::Red, "WireRed")
        };
        event("bomb_planted", 2);
        ENGINE.with_borrow_mut(|engine| engine.planted = true);
        if decorrelate {
            update_bombs();
        }
        TAKEOVER_GAME_TIME.store(14.75f32.to_bits(), Relaxed);
        assert_eq!(current_hud(2), Some(plant));
        click(plant, 5, button);
        assert_eq!(current_hud(2), Some(plant));
        click(plant, 2, button);
        assert!(current_hud(2).is_none());
        if !decorrelate {
            update_bombs();
        }
        begin_defuse(5, true);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        poll_defuse_next_tick();
        click(current_hud(5).unwrap(), 5, button);
        ENGINE.with_borrow(|engine| {
            assert_eq!(engine.writes, [("m_flDefuseCountDown".into(), 1.0)], "{wire:?} replaced {fallback:?}");
            assert_eq!(engine.chat.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(), [2, 2, 5, 7]);
        });
    }
}

#[test]
fn quick_defuse_plant_grace_closes_and_preserves_random_wire() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for action in [
        "ignore while planting",
        "Ignore",
        "timeout",
        "player_death",
        "player_team",
        "bomb_begindefuse",
    ] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        let previous = TAKEOVER_GAME_TIME.swap(10f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
        event("bomb_beginplant", 2);
        let plant = current_hud(2).unwrap();
        if action == "ignore while planting" {
            click(plant, 2, "Ignore");
        }
        complete_plant(2);
        if action != "ignore while planting" {
            assert_eq!(current_hud(2), Some(plant));
        }
        match action {
            "ignore while planting" => {}
            "Ignore" => click(plant, 2, "Ignore"),
            "timeout" => {
                in_runtime(|rt| rt.update_quick_defuse(14.99));
                assert_eq!(current_hud(2), Some(plant));
                in_runtime(|rt| rt.update_quick_defuse(15.0));
            }
            "bomb_begindefuse" => begin_defuse(5, true),
            name => event(name, 2),
        }
        assert!(current_hud(2).is_none(), "still open after {action}");
        assert!(!in_runtime(|rt| rt.bombs.plant_wire_grace_open(2)), "{action}");
        click(plant, 2, "WireRed");
        assert!(ENGINE.with_borrow(|engine| engine.chat.is_empty()));
    }
}

#[test]
fn only_defusing_the_tracked_c4_closes_grace_or_rejects_a_late_click() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for settle_on_frame in [false, true] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
        event("bomb_beginplant", 2);
        let plant = current_hud(2).unwrap();
        event("bomb_planted", 2);
        ENGINE.with_borrow_mut(|engine| {
            engine.planted = true;
            engine.other_bomb_defused_by = Some(500);
        });
        event("bomb_begindefuse", 5);
        update_bombs();
        in_runtime(|rt| rt.update_quick_defuse(s2sdk::GetGameTime()));
        assert_eq!(current_hud(2), Some(plant), "foreign defuse must not close the tracked grace HUD");
        event("bomb_abortdefuse", 5);

        // The tracked defuse event can precede the native state update.
        event("bomb_begindefuse", 5);
        assert_eq!(current_hud(2), Some(plant));
        ENGINE.with_borrow_mut(|engine| engine.being_defused = true);
        if settle_on_frame {
            in_runtime(|rt| rt.update_quick_defuse(s2sdk::GetGameTime()));
        } else {
            click(plant, 2, "WireRed");
        }
        assert!(current_hud(2).is_none());
        assert!(!in_runtime(|rt| rt.bombs.plant_wire_grace_open(2)));
        assert!(ENGINE.with_borrow(|engine| engine.chat.is_empty()), "a late click must not select a wire");
    }
}

#[test]
fn wire_click_waits_for_an_unsettled_defuse_to_resolve() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for resolution in ["tracked", "other", "aborted", "expired"] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
        event("bomb_beginplant", 2);
        let plant = current_hud(2).unwrap();
        let fallback = crate::bombs::WireColor::random(&mut StdRng::seed_from_u64(7));
        in_runtime(|rt| rt.rng = StdRng::seed_from_u64(7));
        let (button, wire) = if fallback == crate::bombs::WireColor::Red {
            ("WireGreen", crate::bombs::WireColor::Green)
        } else {
            ("WireRed", crate::bombs::WireColor::Red)
        };
        complete_plant(2);
        ENGINE.with_borrow_mut(|engine| engine.kit = true);
        event("bomb_begindefuse", 5);
        click(plant, 2, button);
        assert!(ENGINE.with_borrow(|engine| engine.chat.is_empty()), "the defuse target is still unknown");
        poll_defuse_next_tick();
        assert!(
            ENGINE.with_borrow(|engine| engine.chat.is_empty()),
            "an unsettled tick must not commit the click"
        );

        match resolution {
            "tracked" => ENGINE.with_borrow_mut(|engine| {
                engine.being_defused = true;
                engine.defuser = 500;
            }),
            "other" => ENGINE.with_borrow_mut(|engine| engine.other_bomb_defused_by = Some(500)),
            "aborted" => event("bomb_abortdefuse", 5),
            "expired" => {
                for _ in 0..16 {
                    poll_defuse_next_tick();
                }
            }
            _ => unreachable!(),
        }
        poll_defuse_next_tick();
        if matches!(resolution, "other" | "aborted") {
            let label = in_runtime(|rt| rt.text(2, wire.text_key(), &[]));
            assert!(ENGINE.with_borrow(|engine| engine.chat.iter().any(|(slot, text)| *slot == 2 && text.contains(&label))));
            ENGINE.with_borrow_mut(|engine| engine.other_bomb_defused_by = None);
            begin_defuse(5, true);
            ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
            poll_defuse_next_tick();
        } else {
            assert!(
                ENGINE.with_borrow(|engine| engine.chat.is_empty()),
                "{resolution} defuse must reject the held wire"
            );
            assert!(!in_runtime(|rt| rt.bombs.plant_wire_grace_open(2)));
            if resolution == "expired" {
                begin_defuse(5, true);
                ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
                poll_defuse_next_tick();
            }
        }
        click(current_hud(5).unwrap(), 5, button);
        ENGINE.with_borrow(|engine| {
            let expected = if matches!(resolution, "tracked" | "expired") {
                "m_flC4Blow"
            } else {
                "m_flDefuseCountDown"
            };
            assert_eq!(engine.writes, [(expected.to_owned(), 1.0)], "{resolution}");
        });
    }
}

fn select_timed_bomb_mode(runtime: &mut Runtime, settings: &str, root: &str) {
    runtime.controller.queue_config(
        super::parse_test_config(&format!(
            r#"{{{root}"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","rules":{{"bomb":{settings}}}}}]}}"#,
        ))
        .unwrap(),
    );
    let key = runtime.controller.round_key(2);
    assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
    assert!(runtime.controller.freeze_end(key));
    runtime.round = Some(key);
}

#[test]
fn chicken_and_carry_quick_defuse_complete_with_their_own_native_timer_and_helpers() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for kind in ["chicken", "carry"] {
        for correct in [true, false] {
            let (mut runtime, _base) = runtime(&enabled());
            let _imports = install();
            let _blast = install_blast();
            select_timed_bomb_mode(&mut runtime, &format!(r#"{{"kind":"{kind}"}}"#), &enabled());
            let _active = ActiveRuntime::install(runtime);
            let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
            let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
            event("bomb_beginplant", 2);
            click(current_hud(2).unwrap(), 2, "WireRed");
            complete_plant(2);
            // Acknowledge the existing engine helper action, then exercise real retirement.
            ENGINE.with_borrow_mut(|engine| engine.helper_alive = true);
            in_runtime(|rt| {
                let [spawn]: [_; 1] = rt.bombs.take_actions().try_into().expect("one helper spawn");
                let helper = if kind == "chicken" {
                    crate::bombs::ActionResult::Chicken(HELPER)
                } else {
                    crate::bombs::ActionResult::Proxy(HELPER)
                };
                rt.bombs.action_finished(spawn, Ok(helper), true).unwrap();
            });
            begin_defuse(5, true);
            ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
            poll_defuse_next_tick();
            click(current_hud(5).unwrap(), 5, if correct { "WireRed" } else { "WireBlue" });
            let field = if correct { "m_flDefuseCountDown" } else { "m_flC4Blow" };
            assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(BOMB, field)), 1.0);
            ENGINE.with_borrow_mut(|engine| {
                engine.being_defused = false;
                engine.defused = correct;
                engine.stopped = !correct;
            });
            if correct {
                event("bomb_defused", 5);
            } else {
                event("bomb_exploded", 2);
                event("bomb_exploded", 2);
                crate::apply_pending_bomb_explosion();
                assert_eq!(ENGINE.with_borrow(|engine| engine.blasts.clone()), [(BOMB, unsafe { origin(BOMB) })]);
            }
            update_bombs();
            in_runtime(|rt| {
                assert!(!rt.bombs.is_live_planted(BOMB));
                for action in rt.bombs.take_actions() {
                    if action.is_cleanup() {
                        assert_eq!((kind, correct), ("carry", true));
                        rt.bombs.action_finished(action, crate::bombs::execute(action), true).unwrap();
                    } else {
                        rt.bombs.action_cancelled(action);
                    }
                }
            });
            assert_eq!(ENGINE.with_borrow(|engine| engine.helper_alive), !(kind == "carry" && correct));
            if kind == "chicken" && correct {
                assert_eq!(
                    unsafe { integer(BOMB as usize, &Str::from_str("CBaseEntity"), &Str::from_str("m_fEffects"), 0) },
                    32
                );
            }
            // Run the plugin-owned cleanup and native removal against the same full entity handle.
            in_runtime(|rt| {
                rt.bombs.cleanup().unwrap();
                for action in rt.bombs.take_actions() {
                    let result = crate::bombs::execute(action);
                    rt.bombs.action_finished(action, result, true).unwrap();
                }
                assert!(rt.bombs.is_clean());
            });
            if kind == "chicken" && correct {
                assert_eq!(
                    unsafe { integer(BOMB as usize, &Str::from_str("CBaseEntity"), &Str::from_str("m_fEffects"), 0) },
                    0
                );
            }
            assert_eq!(
                ENGINE.with_borrow(|engine| engine.removed.clone()),
                if correct { vec![HELPER] } else { vec![BLAST, HELPER] }
            );
        }
    }
}

#[test]
fn carrier_drop_and_zero_second_defuse_do_not_present_or_accept_a_cut() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (drop, kit) in [
        (Some("settled"), true),
        (Some("same tick"), true),
        (Some("native only"), true),
        (None, true),
        (None, false),
    ] {
        let carrier_drop = drop.is_some();
        let settled = drop.is_none_or(|stage| stage == "settled");
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        let settings = if carrier_drop {
            r#"{"defuse_kit_time":5}"#
        } else {
            r#"{"defuse_kit_time":0,"defuse_time":0}"#
        };
        select_timed_bomb_mode(&mut runtime, settings, &enabled());
        let _active = ActiveRuntime::install(runtime);
        let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        complete_plant(2);
        if drop != Some("native only") {
            begin_defuse(5, kit);
        }
        ENGINE.with_borrow_mut(|engine| {
            engine.being_defused = true;
            engine.defuser = 500;
        });
        if settled {
            poll_defuse_next_tick();
        }
        if carrier_drop {
            assert_eq!(current_hud(5).is_some(), settled);
            let expected = if settled { (5.0, 55.0, 5, 50.0) } else { (40.0, 40.0, 0, 40.0) };
            assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), expected);
            TAKEOVER_GAME_TIME.store(51f32.to_bits(), Relaxed);
            in_runtime(|rt| rt.arm_instant_carrier_drop(rt.controller.generation(), BOMB));
            assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), (0.0, 51.0, 0, 51.0));
        }
        assert!(current_hud(5).is_none());
        in_runtime(|rt| {
            let live = LivePlayer::resolve(5).unwrap();
            let task = PlayerTask {
                player: rt.players.identity(5).unwrap(),
                round: rt.controller.generation(),
            };
            let cut = crate::bombs::QuickCutRequest::new(live, task, BOMB, crate::bombs::WireColor::Red);
            assert!(matches!(
                rt.bombs.quick_cut(cut, &rt.players, &mut rt.rng),
                Err(crate::bombs::QuickCutError::Rejected(_))
            ));
        });
        assert_eq!(
            ENGINE.with_borrow(|engine| engine.entity_float(BOMB, "m_flDefuseCountDown")),
            if carrier_drop { 51.0 } else { 50.0 }
        );
        if !settled {
            event("bomb_abortdefuse", 5);
            assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), (40.0, 40.0, 0, 40.0));
        }
    }
}

#[test]
fn concurrent_plants_defuses_and_huds_stay_bound_to_their_bombs() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    ENGINE.with_borrow_mut(|engine| {
        engine.multi = true;
        engine.arming = true;
    });
    select_timed_bomb_mode(&mut runtime, r#"{"plant_time":5}"#, &enabled());
    for (slot, handle) in [(3, 300), (6, 600)] {
        runtime.players.connect(slot);
        runtime.players.spawn(slot, 1, handle).unwrap();
        runtime.controllers.insert(slot, 100 + slot);
    }
    let round = runtime.controller.generation();
    let _active = ActiveRuntime::install(runtime);
    let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
    event("bomb_beginplant", 2);
    let plant_a = current_hud(2).unwrap();
    event("bomb_beginplant", 3);
    update_bombs();
    assert_eq!(current_hud(2), Some(plant_a));
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.chat.iter().map(|(slot, _)| *slot).collect::<Vec<_>>()),
        [2, 3]
    );
    event("bomb_abortplant", 3);
    assert_eq!(current_hud(2), Some(plant_a));
    assert!(current_hud(3).is_none());
    ENGINE.with_borrow(|engine| {
        assert_eq!(engine.entity_float(WEAPON_C4, "m_fArmedTime"), 55.0);
        assert_eq!(engine.entity_float(OTHER_WEAPON, "m_fArmedTime"), 40.0);
    });
    event("bomb_beginplant", 3);
    click(plant_a, 2, "WireRed");
    let plant_b = current_hud(3).unwrap();
    // Completion order differs from entity enumeration order.
    event("bomb_planted", 2);
    event("bomb_planted", 3);
    ENGINE.with_borrow_mut(|engine| {
        engine.planted = true;
        engine.other_bomb_present = true;
    });
    update_bombs();

    begin_defuse(5, true);
    let _ = current_hud(3).unwrap();
    click(plant_b, 3, "WireBlue"); // A's defuse is settling; hold B's grace click.
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    let defuse_a = current_hud(5).unwrap();
    event("bomb_beginplant", 3);
    event("bomb_abortplant", 3);
    assert_eq!(current_hud(5), Some(defuse_a));
    event("bomb_beginplant", 3);
    event("bomb_planted", 3); // no new entity: retire just this completion at the deadline.

    ENGINE.with_borrow_mut(|engine| engine.other_bomb_defused_by = Some(600));
    event("bomb_begindefuse", 6);
    poll_defuse_next_tick();
    let defuse_b = current_hud(6).unwrap();
    let warning = update_bomb_frame().unwrap_err();
    assert!(matches!(warning.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
    assert_eq!(current_hud(5), Some(defuse_a));
    assert_eq!(current_hud(6), Some(defuse_b));

    in_runtime(|rt| {
        let task = PlayerTask {
            player: rt.players.identity(5).unwrap(),
            round,
        };
        let cut = crate::bombs::QuickCutRequest::new(LivePlayer::resolve(5).unwrap(), task, OTHER_BOMB, crate::bombs::WireColor::Blue);
        assert!(matches!(
            rt.bombs.quick_cut(cut, &rt.players, &mut rt.rng),
            Err(crate::bombs::QuickCutError::Rejected(_))
        ));
    });
    let correct_red = in_runtime(|rt| rt.text(5, crate::bombs::WireColor::Red.text_key(), &[]));
    click(defuse_a, 5, "WireBlue");
    ENGINE.with_borrow_mut(|engine| {
        assert_eq!(engine.entity_float(BOMB, "m_flC4Blow"), 1.0);
        assert_ne!(engine.entity_float(OTHER_BOMB, "m_flC4Blow"), 1.0);
        assert!(engine.chat.iter().any(|(slot, text)| *slot == 5 && text.contains(&correct_red)));
        engine.stopped = true;
    });
    event("bomb_exploded", 2);
    poll_defuse_next_tick();
    assert_eq!(current_hud(6), Some(defuse_b));
    click(defuse_b, 6, "WireBlue");
    assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(OTHER_BOMB, "m_flDefuseCountDown")), 1.0);
    in_runtime(|rt| {
        assert_eq!(rt.controller.generation(), round);
        assert_eq!(rt.controller.phase(), Phase::Running);
        assert!(!rt.bombs.is_live_planted(BOMB));
        assert!(rt.bombs.is_live_planted(OTHER_BOMB));
    });
}

#[test]
fn replacing_a_native_defuser_closes_the_old_hud_without_an_abort_event() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    click(current_hud(2).unwrap(), 2, "WireRed");
    complete_plant(2);

    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    let old_hud = current_hud(5).unwrap();

    begin_defuse(2, true);
    assert_eq!(current_hud(5), Some(old_hud));
    ENGINE.with_borrow_mut(|engine| engine.defuser = 200);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_none());
    click(current_hud(2).unwrap(), 2, "WireRed");
    assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(BOMB, "m_flDefuseCountDown")), 1.0);
}

#[test]
fn new_plant_cannot_claim_a_late_entity_or_lose_its_own_to_an_expiring_plant() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for late_entity_visible_before_second_begin in [false, true] {
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        ENGINE.with_borrow_mut(|engine| engine.multi = true);
        runtime.players.connect(3);
        runtime.players.spawn(3, 1, 300).unwrap();
        runtime.controllers.insert(3, 103);
        let _active = ActiveRuntime::install(runtime);
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        event("bomb_planted", 2);
        update_bombs();
        if late_entity_visible_before_second_begin {
            assert!(update_bomb_frame().is_err());
            ENGINE.with_borrow_mut(|engine| engine.planted = true);
        } else {
            TAKEOVER_TICK.fetch_add(1, Relaxed);
        }
        event("bomb_beginplant", 3);
        click(current_hud(3).unwrap(), 3, "WireBlue");
        event("bomb_planted", 3);
        if late_entity_visible_before_second_begin {
            update_bombs(); // The old entity must not satisfy this fresh completion.
            ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
            update_bombs();
        } else {
            ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
            let fault = update_bombs_at_current_tick().unwrap_err();
            assert!(matches!(fault.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
        }
        in_runtime(|rt| {
            assert!(!rt.bombs.is_live_planted(BOMB));
            assert!(rt.bombs.is_live_planted(OTHER_BOMB));
        });
        ENGINE.with_borrow_mut(|engine| {
            engine.other_bomb_defused_by = Some(500);
            engine.kit = true;
        });
        event("bomb_begindefuse", 5);
        poll_defuse_next_tick();
        click(current_hud(5).unwrap(), 5, "WireBlue");
        assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(OTHER_BOMB, "m_flDefuseCountDown")), 1.0);
    }
}

#[test]
fn moving_explosion_events_queue_only_the_named_bomb_even_when_both_fuses_are_due() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    complete_plant(2);
    event("bomb_beginplant", 2);
    event("bomb_planted", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
    update_bombs();
    let previous = TAKEOVER_GAME_TIME.swap(150f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));

    ENGINE.with_borrow_mut(|engine| engine.event_bomb_handle = OTHER_BOMB);
    event("bomb_exploded", 2);
    event("bomb_exploded", 2);
    in_runtime(|rt| {
        assert!(!rt.blocks_native_bomb_damage(BOMB));
        assert!(rt.blocks_native_bomb_damage(OTHER_BOMB));
    });
    ENGINE.with_borrow_mut(|engine| engine.event_bomb_handle = BOMB);
    event("bomb_exploded", 2);
    ENGINE.with_borrow_mut(|engine| engine.event_bomb_handle = 0);
    crate::apply_pending_bomb_explosion();
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.blasts.clone()),
        [(OTHER_BOMB, unsafe { origin(OTHER_BOMB) }), (BOMB, unsafe { origin(BOMB) })]
    );
    assert_eq!(ENGINE.with_borrow(|engine| engine.removed.clone()), [BLAST, BLAST]);
}

fn enable_second_planter_and_defuser(runtime: &mut Runtime) {
    ENGINE.with_borrow_mut(|engine| engine.multi = true);
    for (slot, handle) in [(3, 300), (6, 600)] {
        runtime.players.connect(slot);
        runtime.players.spawn(slot, 1, handle).unwrap();
        runtime.controllers.insert(slot, 100 + slot);
    }
}

fn bomb_event(name: &str, slot: i32, bomb_handle: i32) {
    ENGINE.with_borrow_mut(|engine| engine.event_bomb_handle = bomb_handle);
    event(name, slot);
    ENGINE.with_borrow_mut(|engine| engine.event_bomb_handle = 0);
}

#[test]
fn same_tick_plants_require_distinct_origins_or_authoritative_event_handles() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for evidence in ["tied", "missing", "partial", "distinct", "event"] {
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        enable_second_planter_and_defuser(&mut runtime);
        let _active = ActiveRuntime::install(runtime);

        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        event("bomb_beginplant", 3);
        click(current_hud(3).unwrap(), 3, "WireBlue");
        ENGINE.with_borrow_mut(|engine| {
            engine.planted = true;
            engine.other_bomb_present = true;
            engine.missing_planter_origins = match evidence {
                "missing" => &[2, 3],
                "partial" => &[2],
                _ => &[],
            };
            if evidence == "tied" {
                engine.origin_override.extend([(200, Vec3::default()), (300, Vec3::default())]);
            }
        });
        // Supply handles opposite the position guesses to demonstrate authority.
        bomb_event("bomb_planted", 2, if evidence == "event" { OTHER_BOMB } else { 0 });
        bomb_event("bomb_planted", 3, if evidence == "event" { BOMB } else { 0 });
        ENGINE.with_borrow_mut(|engine| engine.missing_planter_origins = &[]);
        update_bombs();
        if matches!(evidence, "tied" | "missing" | "partial") {
            let fault = update_bomb_frame().unwrap_err();
            assert!(matches!(fault.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
            in_runtime(|rt| {
                assert!(!rt.bombs.is_live_planted(BOMB));
                assert!(!rt.bombs.is_live_planted(OTHER_BOMB));
            });
            continue;
        }

        begin_defuse(5, true);
        ENGINE.with_borrow_mut(|engine| {
            engine.defuser = 500;
            engine.other_bomb_defused_by = Some(600);
        });
        event("bomb_begindefuse", 6);
        poll_defuse_next_tick();
        let (a, b) = if evidence == "event" {
            ("WireBlue", "WireRed")
        } else {
            ("WireRed", "WireBlue")
        };
        click(current_hud(5).unwrap(), 5, a);
        click(current_hud(6).unwrap(), 6, b);
        ENGINE.with_borrow(|engine| {
            assert_eq!(engine.entity_float(BOMB, "m_flDefuseCountDown"), 1.0);
            assert_eq!(engine.entity_float(OTHER_BOMB, "m_flDefuseCountDown"), 1.0);
        });
    }
}

#[test]
fn an_older_plant_expiring_does_not_make_its_ambiguous_entity_available_to_the_next_planter() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    enable_second_planter_and_defuser(&mut runtime);
    ENGINE.with_borrow_mut(|engine| {
        engine.origin_override.extend([(200, Vec3::default()), (300, Vec3::default())]);
    });
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    event("bomb_planted", 2);
    update_bombs();
    event("bomb_beginplant", 3);
    event("bomb_planted", 3);
    ENGINE.with_borrow_mut(|engine| engine.planted = true);
    for _ in 0..2 {
        let fault = update_bomb_frame().unwrap_err();
        assert!(matches!(fault.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
        assert!(!in_runtime(|rt| rt.bombs.is_live_planted(BOMB)));
    }
}

#[test]
fn distant_unresolved_defuse_cannot_discard_another_bombs_grace_click() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for pending_at_click in [false, true] {
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        enable_second_planter_and_defuser(&mut runtime);
        ENGINE.with_borrow_mut(|engine| {
            engine.origin_override.insert(OTHER_BOMB, Vec3 { x: 192.0, ..Vec3::default() });
        });
        let _active = ActiveRuntime::install(runtime);
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        complete_plant(2);
        event("bomb_beginplant", 3);
        event("bomb_planted", 3);
        ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
        if !pending_at_click {
            update_bombs();
        }
        event("bomb_begindefuse", 5); // Near A, but native never binds the attempt.
        ENGINE.with_borrow_mut(|engine| engine.chat.clear());
        click(current_hud(3).unwrap(), 3, "WireBlue");
        assert_eq!(ENGINE.with_borrow(|engine| engine.chat.is_empty()), pending_at_click);
        if pending_at_click {
            update_bombs(); // Bind B before the original uncertainty expires.
        }
        TAKEOVER_TICK.fetch_add(17, Relaxed);
        poll_defuse_next_tick();
        assert!(ENGINE.with_borrow(|engine| engine.chat.iter().any(|(slot, _)| *slot == 3)));
        ENGINE.with_borrow_mut(|engine| {
            engine.kit = true;
            engine.other_bomb_defused_by = Some(600);
        });
        event("bomb_begindefuse", 6);
        poll_defuse_next_tick();
        click(current_hud(6).unwrap(), 6, "WireBlue");
        assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(OTHER_BOMB, "m_flDefuseCountDown")), 1.0);
    }
}

#[test]
fn rejected_bomb_timing_leaves_the_other_bombs_live_defuse_intact() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    enable_second_planter_and_defuser(&mut runtime);
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"native","defuse_kit_time":7}"#, &enabled());
    let round = runtime.controller.generation();
    let _active = ActiveRuntime::install(runtime);
    let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));

    event("bomb_beginplant", 3);
    event("bomb_planted", 3);
    ENGINE.with_borrow_mut(|engine| {
        engine.other_bomb_present = true;
        engine.other_bomb_defused_by = Some(600);
        engine.kit = true;
    });
    update_bombs();
    event("bomb_begindefuse", 6);
    poll_defuse_next_tick();
    let hud_b = current_hud(6).unwrap();

    event("bomb_beginplant", 2);
    event("bomb_planted", 2);
    ENGINE.with_borrow_mut(|engine| {
        engine.planted = true;
        engine.reject_timing_bomb = Some(BOMB);
    });
    let install_error = update_bomb_frame().unwrap_err();
    assert!(matches!(install_error.scope, crate::fault::Scope::Operation("bomb_tracking.property")));
    in_runtime(|rt| rt.handle_fault(install_error));

    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    let defuse_error = update_bomb_frame().unwrap_err();
    assert!(matches!(defuse_error.scope, crate::fault::Scope::Operation("bomb_tracking.property")));
    in_runtime(|rt| {
        rt.handle_fault(defuse_error);
        rt.update_quick_defuse(s2sdk::GetGameTime());
        assert_eq!(rt.controller.generation(), round);
        assert!(rt.controller.capabilities().bomb_timing);
    });
    assert!(current_hud(5).is_none());
    assert_eq!(current_hud(6), Some(hud_b));
    ENGINE.with_borrow(|engine| {
        assert_eq!(engine.entity_float(OTHER_BOMB, "m_flC4Blow"), 95.0);
        assert_eq!(engine.entity_float(OTHER_BOMB, "m_flDefuseCountDown"), 57.0);
        assert_eq!(engine.entity_float(BOMB, "m_flDefuseLength"), 7.0);
    });
    event("bomb_abortdefuse", 5);
    assert_eq!(ENGINE.with_borrow(|engine| engine.entity_float(BOMB, "m_flDefuseLength")), 40.0);
    assert_eq!(current_hud(6), Some(hud_b));
}

#[test]
fn failed_moving_blast_does_not_flush_the_next_blast() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    let round = runtime.controller.generation();
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    complete_plant(2);
    event("bomb_beginplant", 2);
    event("bomb_planted", 2);
    ENGINE.with_borrow_mut(|engine| {
        engine.other_bomb_present = true;
        engine.reject_blast_creations = 1;
    });
    update_bombs();
    bomb_event("bomb_exploded", 2, BOMB);
    bomb_event("bomb_exploded", 2, OTHER_BOMB);
    crate::apply_pending_bomb_explosion();
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.blasts.clone()),
        [(OTHER_BOMB, unsafe { origin(OTHER_BOMB) })]
    );
    in_runtime(|rt| {
        assert!(!rt.blocks_native_bomb_damage(BOMB));
        assert!(rt.blocks_native_bomb_damage(OTHER_BOMB));
        assert_eq!(rt.faults.operation_warning_count(), 1);
        assert_eq!(rt.controller.generation(), round);
        assert!(rt.controller.capabilities().chicken_bomb);
    });
}

#[test]
fn legacy_explosion_events_skip_already_replayed_bombs_from_the_same_planter() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    let _active = ActiveRuntime::install(runtime);
    let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
    event("bomb_beginplant", 2);
    complete_plant(2);
    event("bomb_beginplant", 2);
    event("bomb_planted", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
    update_bombs();

    ENGINE.with_borrow_mut(|engine| engine.stopped = true);
    event("bomb_exploded", 2); // Terminal engine evidence wins before the fuse deadline.
    crate::apply_pending_bomb_explosion();
    update_bombs(); // A remains in the round-end display, but is no longer a candidate.
    TAKEOVER_GAME_TIME.store(100f32.to_bits(), Relaxed); // B's fuse is due, but it has not stopped.
    event("bomb_exploded", 2); // A's duplicate must not claim B.
    crate::apply_pending_bomb_explosion();
    assert!(!in_runtime(|rt| rt.blocks_native_bomb_damage(OTHER_BOMB)));
    assert_eq!(ENGINE.with_borrow(|engine| engine.blasts.clone()), [(BOMB, unsafe { origin(BOMB) })]);

    ENGINE.with_borrow_mut(|engine| engine.planted = false);
    update_bombs(); // The display still tracks A's capture after the native entity disappears.
    event("bomb_exploded", 2);
    assert!(!in_runtime(|rt| rt.blocks_native_bomb_damage(OTHER_BOMB)));

    ENGINE.with_borrow_mut(|engine| engine.other_stopped = true);
    event("bomb_exploded", 2);
    crate::apply_pending_bomb_explosion();
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.blasts.clone()),
        [(BOMB, unsafe { origin(BOMB) }), (OTHER_BOMB, unsafe { origin(OTHER_BOMB) })]
    );
}

#[test]
fn legacy_explosion_of_an_untracked_bomb_does_not_close_a_tracked_hud_or_replay_its_blast() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    let _active = ActiveRuntime::install(runtime);
    let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
    event("bomb_beginplant", 2);
    complete_plant(2);
    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    let hud_a = current_hud(5).unwrap();

    // Refuse both an untracked terminal bomb and a pre-stop event with two due fuses.
    ENGINE.with_borrow_mut(|engine| engine.other_stopped = true);
    event("bomb_exploded", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_stopped = false);
    TAKEOVER_GAME_TIME.store(100f32.to_bits(), Relaxed);
    event("bomb_exploded", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = false);
    bomb_event("bomb_exploded", 2, OTHER_BOMB); // An explicit but vanished entity is not a legacy event.
    bomb_event("bomb_exploded", 2, 999_999);
    crate::apply_pending_bomb_explosion();
    assert_eq!(current_hud(5), Some(hud_a));
    assert!(ENGINE.with_borrow(|engine| engine.blasts.is_empty()));
}

#[test]
fn bomb_events_decode_signed_handles_and_treat_zero_or_minus_one_as_legacy_missing() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    enable_second_planter_and_defuser(&mut runtime);
    let _active = ActiveRuntime::install(runtime);

    event("bomb_beginplant", 2);
    complete_plant(2);
    event("bomb_beginplant", 3);
    ENGINE.with_borrow_mut(|engine| {
        engine.planted = true;
        engine.other_bomb_present = true;
    });
    bomb_event("bomb_planted", 3, OTHER_BOMB);
    update_bombs();

    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| {
        engine.defuser = 500;
        engine.other_bomb_defused_by = Some(600);
    });
    event("bomb_begindefuse", 6);
    poll_defuse_next_tick();
    let hud_a = current_hud(5).unwrap();
    let hud_b = current_hud(6).unwrap();

    // Non-planted handles (weapon_c4 or vanished handle) must neither close an active HUD nor fall back.
    bomb_event("bomb_defused", 5, WEAPON_C4);
    bomb_event("bomb_defused", 5, 999_999);
    assert_eq!(current_hud(5), Some(hud_a));
    assert_eq!(current_hud(6), Some(hud_b));

    // Negative CHandle closes only OTHER_BOMB; positive CHandle closes only BOMB (even with mismatched userid).
    bomb_event("bomb_defused", 5, OTHER_BOMB);
    assert_eq!(current_hud(5), Some(hud_a));
    assert_eq!(current_hud(6), None);

    event("bomb_begindefuse", 6);
    poll_defuse_next_tick();
    let hud_b_pos = current_hud(6).unwrap();
    bomb_event("bomb_defused", 6, BOMB);
    assert_eq!(current_hud(5), None);
    assert_eq!(current_hud(6), Some(hud_b_pos));

    // Reopen slot 5 on BOMB, then verify missing c4 (0 and -1) falls back to the defuser slot only.
    event("bomb_begindefuse", 5);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_some());
    bomb_event("bomb_defused", 5, -1);
    assert_eq!(current_hud(5), None);
    assert_eq!(current_hud(6), Some(hud_b_pos));

    event("bomb_begindefuse", 5);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_some());
    bomb_event("bomb_defused", 5, 0);
    assert_eq!(current_hud(5), None);
    assert_eq!(current_hud(6), Some(hud_b_pos));
}

#[test]
fn explicit_invalid_bomb_planted_handle_does_not_fall_back_to_heuristic() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for explicit_bad in [WEAPON_C4, 999_999] {
        let (mut rt, _base) = runtime(&enabled());
        let _imports = install();
        select_timed_bomb_mode(&mut rt, r#"{"kind":"chicken"}"#, &enabled());
        let _active = ActiveRuntime::install(rt);
        event("bomb_beginplant", 2);
        ENGINE.with_borrow_mut(|engine| engine.planted = true);
        bomb_event("bomb_planted", 2, explicit_bad);
        assert!(update_bomb_frame().is_ok());
        assert!(!in_runtime(|rt| rt.bombs.is_live_planted(BOMB)));
        let fault = update_bomb_frame().unwrap_err();
        assert!(matches!(fault.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
        assert!(!in_runtime(|rt| rt.bombs.is_live_planted(BOMB)));
    }
}

#[test]
fn legacy_minus_one_bomb_exploded_falls_back_when_sole_due_bomb_matches() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _blast = install_blast();
    select_timed_bomb_mode(&mut runtime, r#"{"kind":"chicken"}"#, &enabled());
    let _active = ActiveRuntime::install(runtime);

    event("bomb_beginplant", 2);
    complete_plant(2);
    update_bombs();
    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_some());

    ENGINE.with_borrow_mut(|engine| engine.stopped = true);
    update_bombs();
    bomb_event("bomb_exploded", 2, -1);
    crate::apply_pending_bomb_explosion();
    assert_eq!(current_hud(5), None);
    assert_eq!(ENGINE.with_borrow(|engine| engine.blasts.clone()), [(BOMB, unsafe { origin(BOMB) })]);
}

#[test]
fn a_spent_carrier_with_a_ticking_bomb_does_not_block_the_next_offer() {
    unsafe extern "C" fn look_button_released(_: i32) -> i32 {
        0
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _button = unsafe {
        mock_imports! { imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = look_button_released; }
    };
    enable_second_planter_and_defuser(&mut runtime);
    let mut caps = runtime.controller.capabilities();
    caps.chicken_pose = true;
    caps.recipe_inspect = true;
    caps.target_attack_hold = true;
    runtime.controller.set_capabilities(caps);
    select_timed_bomb_mode(
        &mut runtime,
        r#"{"kind":"native","carrier_chicken":{"on_carrier_death":"drop_instant_defuse"}}"#,
        &enabled(),
    );
    let _active = ActiveRuntime::install(runtime);
    event("bomb_beginplant", 2);
    complete_plant(2);
    event("bomb_beginplant", 3);
    event("bomb_planted", 3);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
    update_bombs();
    in_runtime(|rt| rt.assert_carrier_handoff_after_instant_drop((OTHER_BOMB, 3), (BOMB, 2)));
}

#[test]
fn configured_defuse_duration_waits_until_tick_plus_two_for_either_kit_state() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (kit, duration) in [(true, 7.5_f64), (false, 13.5)] {
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        select_timed_bomb_mode(&mut runtime, r#"{"defuse_kit_time":7.5,"defuse_time":13.5}"#, &enabled());
        let _active = ActiveRuntime::install(runtime);
        let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
        event("bomb_beginplant", 2);
        complete_plant(2);
        let native = ENGINE.with_borrow(Engine::defuse_fields);
        begin_defuse(5, kit);
        update_bombs();
        assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), native);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        update_bombs();
        assert_eq!(
            ENGINE.with_borrow(Engine::defuse_fields),
            (duration, 50.0 + duration, duration.ceil() as i64, 50.0)
        );
        in_runtime(|rt| rt.update_quick_defuse(s2sdk::GetGameTime()));
        assert!(current_hud(5).is_some());
        event("bomb_abortdefuse", 5);
        assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), native);
    }
}

#[test]
fn defuse_before_plant_entity_correlation_keeps_the_original_settling_window() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for settle_at in [1, 16, 17] {
        let (mut runtime, _base) = runtime(&enabled());
        let _imports = install();
        select_timed_bomb_mode(&mut runtime, r#"{"defuse_kit_time":7.5}"#, &enabled());
        let _active = ActiveRuntime::install(runtime);
        let previous = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(previous, Relaxed));
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        event("bomb_planted", 2);
        begin_defuse(5, true);
        let event_tick = TAKEOVER_TICK.load(Relaxed);
        ENGINE.with_borrow_mut(|engine| engine.planted = true);
        if settle_at > 1 {
            poll_defuse_next_tick(); // Correlate the bomb before the defuser fields arrive.
            assert!(current_hud(5).is_none());
            assert_eq!(ENGINE.with_borrow(|engine| engine.float("m_flDefuseCountDown")), 40.0);
        }
        TAKEOVER_TICK.store(event_tick + settle_at - 1, Relaxed);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        poll_defuse_next_tick();
        let within_window = settle_at <= 16;
        assert_eq!(current_hud(5).is_some(), within_window);
        assert_eq!(
            ENGINE.with_borrow(|engine| engine.float("m_flDefuseCountDown")),
            if within_window { 57.5 } else { 40.0 }
        );
    }
}

#[test]
fn foreign_begin_and_abort_do_not_touch_the_tracked_defuse_hud_or_timer() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();
    select_timed_bomb_mode(&mut runtime, r#"{"defuse_kit_time":7.5}"#, &enabled());
    let _active = ActiveRuntime::install(runtime);
    let prior_time = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(prior_time, Relaxed));
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_present = true);
    event("bomb_beginplant", 2);
    click(current_hud(2).unwrap(), 2, "WireRed");
    complete_plant(2);
    let native = ENGINE.with_borrow(Engine::defuse_fields);
    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    let tracked_hud = current_hud(5).unwrap();
    let tracked_writes = ENGINE.with_borrow(|engine| engine.writes.clone());
    assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), (7.5, 57.5, 8, 50.0));

    event("bomb_begindefuse", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_defused_by = Some(200));
    poll_defuse_next_tick();
    assert_eq!(current_hud(5), Some(tracked_hud));
    assert!(current_hud(2).is_none());
    event("bomb_abortdefuse", 2);
    ENGINE.with_borrow_mut(|engine| engine.other_bomb_defused_by = None);
    poll_defuse_next_tick();
    assert_eq!(current_hud(5), Some(tracked_hud));
    ENGINE.with_borrow(|engine| assert_eq!(engine.writes, tracked_writes));

    event("bomb_abortdefuse", 5);
    assert!(current_hud(5).is_none());
    assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), native);
}

#[test]
fn plant_time_hint_uses_the_actual_fixed_or_random_duration_without_quick_defuse() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (setting, random_sample, hint) in [("3.0", 0.0, None), ("5.0", 0.0, Some("5")), ("\"random\"", 1.5, Some("1.5"))] {
        let (mut runtime, _base) = runtime("");
        let _imports = install();
        select_timed_bomb_mode(&mut runtime, &format!(r#"{{"plant_time":{setting}}}"#), "");
        let prior_time = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
        let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(prior_time, Relaxed));
        let sampled = if random_sample != 0.0 {
            let task = PlayerTask {
                round: runtime.controller.generation(),
                player: runtime.players.identity(5).unwrap(),
            };
            let draw = &runtime.controller.current_mode().unwrap().world.bomb.as_ref().unwrap().plant_time;
            let sampled = runtime.bombs.plant_duration(draw, task, &runtime.players, &mut runtime.rng);
            assert!((sampled - 3.0).abs() > 0.05);
            Some(sampled)
        } else {
            None
        };
        let _active = ActiveRuntime::install(runtime);
        ENGINE.with_borrow_mut(|engine| engine.arming = true);
        event("bomb_beginplant", 5);
        assert!(current_hud(5).is_none());
        assert!(ENGINE.with_borrow(|engine| engine.chat.is_empty()));
        update_bombs();
        ENGINE.with_borrow(|engine| {
            if let Some(sampled) = sampled {
                let seconds = format!("{sampled:.2}");
                let seconds = seconds.trim_end_matches('0').trim_end_matches('.');
                assert!(engine.chat[0].1.ends_with(&format!("Plant time: {seconds}s")));
                assert_eq!(engine.float("m_fArmedTime"), f64::from(50.0 + sampled));
            } else if let Some(seconds) = hint {
                assert!(engine.chat[0].1.ends_with(&format!("Plant time: {seconds}s")));
                assert_eq!(engine.float("m_fArmedTime"), 55.0);
            } else {
                assert!(engine.chat.is_empty());
                assert_eq!(engine.float("m_fArmedTime"), 53.0);
            }
        });
    }
}

#[test]
fn incomplete_or_rejected_arming_does_not_announce_a_plant_time() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for outcome in ["aborted", "inactive weapon", "write rejected"] {
        let (mut runtime, _base) = runtime("");
        let _imports = install();
        select_timed_bomb_mode(&mut runtime, r#"{"plant_time":5}"#, "");
        let _active = ActiveRuntime::install(runtime);
        ENGINE.with_borrow_mut(|engine| engine.arming = true);
        event("bomb_beginplant", 5);
        match outcome {
            "aborted" => event("bomb_abortplant", 5),
            "inactive weapon" => ENGINE.with_borrow_mut(|engine| engine.arming = false),
            "write rejected" => ENGINE.with_borrow_mut(|engine| engine.reject_arming_write = true),
            _ => unreachable!(),
        }
        assert_eq!(update_bomb_frame().is_err(), outcome == "write rejected");
        ENGINE.with_borrow(|engine| {
            assert!(engine.chat.is_empty(), "{outcome}");
            assert!(engine.writes.is_empty(), "{outcome}");
        });
    }
}

#[test]
fn quick_defuse_both_teams_use_localized_cards_and_only_one_native_cut() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (planter, defuser, plant_title, defuse_title, wire_label) in [
        (2, 5, "选择安全线", "Cut a wire", "Red"),
        (5, 2, "Choose the safe wire", "剪断一根线", "红"),
    ] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);

        event("bomb_beginplant", planter);
        let plant_hud = current_hud(planter).unwrap();
        ENGINE.with_borrow(|engine| {
            assert_eq!(engine.updates[0], format!("open:42:{planter}:{LAYOUT}"));
            assert_eq!(engine.updates[2], format!("text:Title:title:{plant_title}"));
            assert_eq!(
                &engine.updates[9..],
                [
                    "class:QuickDefuseRoot:mode-plant:true",
                    "class:QuickDefuseRoot:mode-defuse:false",
                    "class:QuickDefuseRoot:has-kit:false",
                    "class:QuickDefuseRoot:no-kit:false",
                    "class:QuickDefuseRoot:hidden:false",
                    "capture:true",
                ]
            );
            assert!(engine.chat.is_empty());
        });
        click(plant_hud, defuser, "WireBlue");
        click(plant_hud, planter, "WirePurple");
        assert_eq!(current_hud(planter), Some(plant_hud));
        click(plant_hud, planter, "WireRed");
        assert!(current_hud(planter).is_none());
        complete_plant(planter);

        begin_defuse(defuser, true);
        ENGINE.with_borrow_mut(|engine| engine.defuser = if planter == 2 { 200 } else { 500 });
        poll_defuse_next_tick();
        assert!(current_hud(defuser).is_none(), "must match the engine's actual defuser pawn");

        begin_defuse(defuser, false);
        ENGINE.with_borrow_mut(|engine| engine.defuser = if defuser == 2 { 200 } else { 500 });
        poll_defuse_next_tick();
        let ignored = current_hud(defuser).unwrap();
        ENGINE.with_borrow(|engine| assert!(engine.updates.iter().any(|change| change == "class:QuickDefuseRoot:no-kit:true")));
        click(ignored, defuser, "Ignore");
        click(ignored, defuser, "WireGreen");
        ENGINE.with_borrow(|engine| {
            assert!(engine.writes.is_empty());
            assert_eq!(engine.chat.len(), 1);
            assert_eq!(engine.chat[0].0, planter);
        });

        event("bomb_abortdefuse", defuser);
        begin_defuse(defuser, true);
        poll_defuse_next_tick();
        let defuse_hud = current_hud(defuser).unwrap();
        ENGINE.with_borrow(|engine| {
            assert!(engine.updates.iter().any(|change| change == &format!("text:Title:title:{defuse_title}")));
            assert!(
                engine
                    .updates
                    .iter()
                    .any(|change| change == &format!("text:WireRedText:wire_red:{wire_label}"))
            );
            assert!(engine.updates.iter().any(|change| change == "class:QuickDefuseRoot:has-kit:true"));
        });
        click(ignored, defuser, "WireGreen");
        click(defuse_hud, defuser, "WireRed");
        assert!(current_hud(defuser).is_none());
        begin_defuse(defuser, true);
        poll_defuse_next_tick();
        assert!(current_hud(defuser).is_none(), "even restarting the native action cannot cut twice");
        ENGINE.with_borrow(|engine| {
            assert_eq!(engine.registrations, 1);
            assert_eq!(engine.writes, [("m_flDefuseCountDown".into(), 1.0)]);
            assert_eq!(engine.chat[1..].iter().map(|(slot, _)| *slot).collect::<Vec<_>>(), [2, 5, 7]);
        });
    }
}

#[test]
fn quick_defuse_broadcasts_all_cut_results_in_each_recipients_language() {
    unsafe extern "C" fn name(slot: i32) -> Str {
        Str::from_str(if slot == 5 { "Robin" } else { "Planter" })
    }

    unsafe extern "C" fn prefix(out: &mut Str) -> bool {
        ENGINE.with_borrow_mut(|engine| {
            engine.prefix_draws += 1;
            out.set(&format!(" \x04[Test {}]\x01 ", engine.prefix_draws));
        });
        true
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (button, kit, defused, zh, en) in [
        (
            "WireRed",
            true,
            true,
            "Robin 剪断了正确的红线，拆包即将完成！",
            "Robin cut the right Red wire. Defuse completing!",
        ),
        (
            "WireRed",
            false,
            true,
            "Robin 无钳拔对了红线，拆包即将完成！",
            "Robin pulled the right Red wire without a kit. Defuse completing!",
        ),
        (
            "WireBlue",
            false,
            false,
            "Robin 剪断了错误的蓝线（安全线是红线），C4 即将爆炸！",
            "Robin cut the wrong Blue wire (safe wire: Red). C4 is about to explode!",
        ),
        (
            "WireRed",
            false,
            false,
            "Robin 猜对了红线，但没有拆弹钳，拔线失手引爆了 C4！",
            "Robin guessed the right Red wire, but slipped without a kit. C4 is about to explode!",
        ),
    ] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        complete_plant(2);
        ENGINE.with_borrow_mut(|engine| engine.chat.clear());

        begin_defuse(5, kit);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        poll_defuse_next_tick();
        if !kit && button == "WireRed" {
            let seed = (0..)
                .find(|&seed| (StdRng::seed_from_u64(seed).random_range(0..2) == 0) == defused)
                .unwrap();
            in_runtime(|rt| rt.rng = StdRng::seed_from_u64(seed));
        }
        let _branding = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientName = name;
                i18n::__imomoe_chat_prefix_GetChatPrefix = prefix;
            }
        };
        click(current_hud(5).unwrap(), 5, button);
        ENGINE.with_borrow(|engine| {
            let field = if defused { "m_flDefuseCountDown" } else { "m_flC4Blow" };
            assert_eq!(engine.writes, [(field.into(), 1.0)]);
            assert_eq!(engine.prefix_draws, 1);
            assert_eq!(
                engine.chat,
                [(2, zh), (5, en), (7, zh)].map(|(slot, body)| (slot, format!(" \x04[Test 1]\x01 {body}")))
            );
        });
    }
}

#[test]
fn quick_defuse_disabled_or_unavailable_bridge_leaves_c4_native() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (settings, missing_import, provider_unavailable) in [
        ("".into(), false, false),
        (r#""quick_defuse":false,"#.into(), false, false),
        (enabled(), true, false),
        (enabled(), false, true),
    ] {
        let (runtime, _base) = runtime(&settings);
        let _imports = install();
        if missing_import {
            unsafe { imomoe_native_base::__imomoe_native_base_HudSetCapture = None };
        }
        ENGINE.with_borrow_mut(|engine| engine.provider_unavailable = provider_unavailable);
        let _active = ActiveRuntime::install(runtime);
        event("bomb_beginplant", 2);
        complete_plant(2);
        begin_defuse(5, true);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        poll_defuse_next_tick();
        ENGINE.with_borrow(|engine| {
            assert_eq!(engine.registrations, 0);
            assert!(engine.updates.is_empty());
            assert!(engine.writes.is_empty());
            assert!(engine.chat.is_empty());
        });
    }
}

#[test]
fn quick_defuse_retires_leases_on_failures_preemption_and_lifecycle_events() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);

    for step in ["Title", "hidden", "capture"] {
        ENGINE.with_borrow_mut(|engine| engine.fail_step = step);
        event("bomb_beginplant", 2);
        assert!(current_hud(2).is_none());
        ENGINE.with_borrow(|engine| assert_eq!(engine.updates.last().unwrap(), &format!("close:{}:0", engine.next_hud)));
        event("bomb_abortplant", 2);
    }
    ENGINE.with_borrow_mut(|engine| engine.fail_step = "");

    event("bomb_beginplant", 2);
    let retired = current_hud(2).unwrap();
    retire(retired, 1); // Another owner's capture synchronously retires this layout.
    click(retired, 2, "WireRed");
    event("bomb_abortplant", 2);
    ENGINE.with_borrow(|engine| {
        assert!(engine.chat.is_empty());
        assert_eq!(
            engine
                .updates
                .iter()
                .filter(|entry| entry.starts_with(&format!("close:{retired}:")))
                .count(),
            1
        );
    });

    event("bomb_beginplant", 2);
    let aborted = current_hud(2).unwrap();
    event("bomb_abortplant", 2);
    assert!(current_hud(2).is_none());
    click(aborted, 2, "WireRed");

    event("bomb_beginplant", 2);
    assert!(current_hud(2).is_some());
    event("player_death", 2);
    assert!(current_hud(2).is_none());
    in_runtime(|rt| {
        rt.players.spawn(2, 1, 200).unwrap();
    });

    event("bomb_beginplant", 2);
    complete_plant(2);
    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    event("bomb_abortdefuse", 5);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_none(), "abort cancels a show queued before engine state settled");

    begin_defuse(5, true);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_some());
    event("bomb_abortdefuse", 5);
    assert!(current_hud(5).is_none());

    begin_defuse(5, true);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_some());
    event("round_end", -1);
    assert!(current_hud(5).is_none());
    hud::unregister();
    ENGINE.with_borrow(|engine| {
        assert_eq!(engine.unregisters, [42]);
        assert!(engine.chat.is_empty());
        assert!(engine.writes.is_empty());
    });
}

#[test]
fn quick_defuse_unmounted_layout_never_opens_or_captures() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = runtime(&enabled());
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    ENGINE.with_borrow_mut(|engine| engine.unmounted_layout = true);

    event("bomb_beginplant", 2);
    complete_plant(2);
    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();

    ENGINE.with_borrow(|engine| {
        assert_eq!(engine.layout_reads, vec![(LAYOUT.into(), "GAME".into()); 2]);
        assert_eq!(engine.registrations, 0);
        assert!(engine.updates.is_empty(), "no HUD open or capture calls");
        assert!(engine.writes.is_empty(), "native deadlines were left alone");
        assert!(engine.chat.is_empty());
    });
}

#[test]
fn quick_defuse_failed_cut_consumes_the_attempt_without_clearing_the_round() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for lost_bomb in [false, true] {
        let (runtime, _base) = runtime(&enabled());
        let _imports = install();
        let _active = ActiveRuntime::install(runtime);
        event("bomb_beginplant", 2);
        click(current_hud(2).unwrap(), 2, "WireRed");
        complete_plant(2);
        begin_defuse(5, true);
        ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
        poll_defuse_next_tick();
        let defuse_hud = current_hud(5).unwrap();
        let round = in_runtime(|runtime| runtime.controller.generation());

        ENGINE.with_borrow_mut(|engine| {
            engine.lose_bomb_after_defuser_check = lost_bomb;
            engine.reject_deadline_write = !lost_bomb;
        });
        click(defuse_hud, 5, "WireRed");

        in_runtime(|runtime| {
            assert_eq!(runtime.controller.generation(), round);
            assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
            assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
            assert!(runtime.controller.capabilities().bomb_timing);
            assert_eq!(runtime.faults.operation_warning_count(), 1);
        });
        assert!(current_hud(5).is_none());
        ENGINE.with_borrow_mut(|engine| {
            assert!(engine.writes.is_empty());
            assert_eq!(engine.rejected_deadline_writes, usize::from(!lost_bomb));
            assert_eq!(engine.chat.len(), 1, "only the original plant selection got feedback");
            engine.planted = true;
            engine.lose_bomb_after_defuser_check = false;
            engine.reject_deadline_write = false;
        });
        event("bomb_abortdefuse", 5);
        begin_defuse(5, true);
        poll_defuse_next_tick();
        assert!(current_hud(5).is_none(), "the same tracked bomb cannot reroll a failed cut");
    }
}

#[test]
fn quick_defuse_abort_restores_mode_overrides_after_a_failed_cut() {
    check_quick_defuse_cleanup_retry(false);
}

#[test]
fn quick_defuse_abort_retries_remaining_progress_snapshots_after_a_successful_cut() {
    check_quick_defuse_cleanup_retry(true);
}

fn check_quick_defuse_cleanup_retry(fail_restore: bool) {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = runtime(&enabled());
    let _imports = install();

    // Select the timed mode after installing the fixture's BombTiming capability.
    runtime.controller.queue_config(
        super::parse_test_config(&format!(
            r#"{{{}"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","rules":{{"bomb":{{"defuse_kit_time":7.5}}}}}}]}}"#,
            enabled()
        ))
        .unwrap(),
    );
    let key = runtime.controller.round_key(2);
    assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
    assert!(runtime.controller.freeze_end(key));
    runtime.round = Some(key);
    let round = runtime.controller.generation();
    let _active = ActiveRuntime::install(runtime);

    let prior_time = TAKEOVER_GAME_TIME.swap(50f32.to_bits(), Relaxed);
    let _time = RestoreImports(|| TAKEOVER_GAME_TIME.store(prior_time, Relaxed));
    event("bomb_beginplant", 2);
    click(current_hud(2).unwrap(), 2, "WireRed");
    complete_plant(2);
    let native = ENGINE.with_borrow(Engine::defuse_fields);

    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    update_bombs();
    poll_defuse_next_tick();
    let overridden = (7.5, 57.5, 8, 50.0);
    assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), overridden);

    ENGINE.with_borrow_mut(|engine| {
        engine.reject_deadline_write = !fail_restore;
        engine.reject_progress_restore = fail_restore;
    });
    click(current_hud(5).unwrap(), 5, "WireRed");
    let after_cut = if fail_restore {
        (native.0, 1.0, overridden.2, overridden.3)
    } else {
        overridden
    };
    ENGINE.with_borrow(|engine| {
        assert_eq!(engine.rejected_deadline_writes, usize::from(!fail_restore));
        assert_eq!(engine.defuse_fields(), after_cut);
        assert_eq!(engine.chat.len(), 1, "only the original plant selection got feedback");
        assert_eq!(engine.chat[0].0, 2);
    });

    ENGINE.with_borrow_mut(|engine| {
        engine.defuser = -1;
        engine.reject_progress_restore = false;
    });
    event("bomb_abortdefuse", 5);
    let restored = (native.0, if fail_restore { 1.0 } else { native.1 }, native.2, native.3);
    assert_eq!(ENGINE.with_borrow(Engine::defuse_fields), restored);
    in_runtime(|runtime| {
        assert_eq!(runtime.controller.generation(), round);
        assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
        assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
        assert!(runtime.controller.capabilities().bomb_timing);
        assert_eq!(runtime.faults.operation_warning_count(), 1);
    });

    begin_defuse(5, true);
    ENGINE.with_borrow_mut(|engine| engine.defuser = 500);
    poll_defuse_next_tick();
    assert!(current_hud(5).is_none(), "aborting after a cut error must not grant another cut");
}

fn personal_runtime(lifecycle: &str, choice: bool) -> (Runtime, ComposedImports) {
    let choice_settings = if choice { r#""choice_card":{},"# } else { "" };
    let source = format!(
        r#"{{
            "schema_version": 2,
            {choice_settings}
            "presets": {{
                "soft": {{ "modifiers": {{ "damage_taken_multiplier": {{ "mul": 0.8 }} }} }},
                "strong": {{ "tone": "wild", "modifiers": {{ "damage_taken_multiplier": {{ "mul": 1.2 }} }} }}
            }},
            "modes": [{{
                "id": "composed", "enabled": true, "name": "C", "description": "Grant test",
                "grants": [{{
                    "id": "skill", "layer": "skill_pick",
                    "select": {{ "kind": "all_players" }},
                    "delivery": {{ "kind": "{}"{} }},
                    "lifecycle": "{}",
                    "payload": {{ "self_pool": ["soft", "strong"] }}
                }}]
            }}]
        }}"#,
        if choice { "choice_card" } else { "auto" },
        if choice {
            r#", "offer_count": 2, "timeout_seconds": 5.0, "allow_skip_random": true"#
        } else {
            ""
        },
        lifecycle,
    );
    let (mut runtime, imports) = composed_runtime(&source);
    add_composed_second(&mut runtime);
    runtime.schedule_personal_round();
    (runtime, imports)
}

fn current_v2_skill(runtime: &Runtime, slot: i32) -> f32 {
    runtime
        .birth_layers
        .get(&slot)
        .map(|(_, _, state)| state.modifiers.damage_taken_multiplier)
        .or_else(|| runtime.effects.get(&slot).map(|effect| effect.state.modifiers.damage_taken_multiplier))
        .expect("tracked player state")
}

#[test]
fn v2_choice_card_keeps_quick_defuse_hud_owner_and_uses_timeout_fallback() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = personal_runtime("round", true);
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    let now = s2sdk::GetGameTime();
    in_runtime(|runtime| runtime.update_personal_round(now));
    let choice = current_hud(2).expect("v2 choice card opened");
    retire(choice, 1);
    in_runtime(|runtime| {
        let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
        hud::open(
            crate::custom_hud::Bridge::probe().unwrap(),
            &funrounds_core::QuickDefuseSettings {
                layout_resource: LAYOUT.into(),
            },
            task,
            hud::View::Defuse { bomb: BOMB, kit: true },
            |key| runtime.text(2, key, &[]),
        );
    });
    let defuse = current_hud(2).expect("quick-defuse HUD opened");
    in_runtime(|runtime| runtime.update_personal_round(now + 5.0));
    assert_eq!(
        current_hud(2),
        Some(defuse),
        "choice timeout must not close or replace the active defuse HUD"
    );
    let multiplier = in_runtime(|runtime| current_v2_skill(runtime, 2));
    assert!(multiplier == 0.8 || multiplier == 1.2);
}

#[test]
fn v2_round_grant_persists_for_the_connection_but_alive_bound_does_not() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (lifecycle, persists) in [("round", true), ("alive_bound", false)] {
        let (mut runtime, _base) = personal_runtime(lifecycle, false);
        let initial = runtime.players.identity(2).unwrap();
        let now = s2sdk::GetGameTime();
        runtime.update_personal_round(now);
        assert!(matches!(current_v2_skill(&runtime, 2), 0.8 | 1.2));
        runtime.spawn(2, 102, true);
        capture_test_life(&mut runtime, 2);
        runtime.update_personal_round(now + 1.0);
        assert_eq!(current_v2_skill(&runtime, 2) != 1.0, persists, "lifecycle={lifecycle}");
        assert_eq!(
            runtime.players.identity(2).unwrap().connection_generation(),
            initial.connection_generation()
        );
    }
}

#[test]
fn v2_periodic_leader_handoff_revokes_the_previous_incumbent_pack() {
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    static VACANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    unsafe extern "C" fn team(_: i32) -> s2sdk::CSTeam {
        if VACANT.load(Relaxed) { s2sdk::CSTeam::None } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn name(_: i32) -> plugify::Str {
        plugify::Str::from_str("Boss candidate")
    }
    static LEADER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(2);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == LEADER.load(std::sync::atomic::Ordering::Relaxed) {
            240
        } else {
            80
        }
    }
    let source = r#"{
        "schema_version": 2,
        "presets": {
            "soft": { "modifiers": { "damage_taken_multiplier": { "mul": 0.8 } } },
            "evolved": { "modifiers": { "fall_damage_scale": 0.25 } }
        },
        "modes": [{
            "id": "composed", "enabled": true, "name": "C", "description": "Handoff",
            "world": {"boss_evolution": {"heal_interval_seconds":1,"boss_pool":["evolved"]}},
            "grants": [{
                "id": "leader", "layer": "boss",
                "select": { "kind": "periodic_leader" },
                "delivery": { "kind": "auto" },
                "lifecycle": "incumbent_handoff",
                "payload": { "self_pool": ["soft"] }
            }]
        }]
    }"#;
    let (mut runtime, _base) = composed_runtime(source);
    add_composed_second(&mut runtime);
    runtime.schedule_personal_round();
    LEADER.store(2, Relaxed);
    VACANT.store(false, Relaxed);
    runtime.start_boss_evolution();
    let _health = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_GetClientName = name; }
    };
    let now = s2sdk::GetGameTime();
    runtime.update_personal_round(now);
    assert_eq!(current_v2_skill(&runtime, 2), 1.0, "no election at generic grant setup");
    runtime.update_boss_evolution(now + 1.0).unwrap();
    assert_eq!(current_v2_skill(&runtime, 2), 0.8);
    assert_eq!(runtime.life_state(2).unwrap().modifiers.fall_damage_scale, Some(0.25));
    assert_eq!(current_v2_skill(&runtime, 5), 1.0);
    runtime.update_boss_evolution(now + 2.0).unwrap();
    assert_eq!(current_v2_skill(&runtime, 2), 0.8, "an unchanged incumbent must keep its pack");
    LEADER.store(5, Relaxed);
    runtime.update_personal_round(now + 2.5);
    assert_eq!(current_v2_skill(&runtime, 2), 0.8, "only a boss election may hand off the grant");
    runtime.update_boss_evolution(now + 3.0).unwrap();
    assert_eq!(current_v2_skill(&runtime, 2), 1.0, "former leader pack is revoked");
    assert_eq!(current_v2_skill(&runtime, 5), 0.8, "handoff grants the new leader");
    assert_eq!(runtime.life_state(2).unwrap().modifiers.fall_damage_scale, None);
    assert_eq!(runtime.life_state(5).unwrap().modifiers.fall_damage_scale, Some(0.25));
    VACANT.store(true, Relaxed);
    runtime.update_boss_evolution(now + 4.0).unwrap();
    assert_eq!(current_v2_skill(&runtime, 5), 1.0, "the vacant seat revokes its pack");
    VACANT.store(false, Relaxed);
    runtime.update_boss_evolution(now + 5.0).unwrap();
    assert_eq!(current_v2_skill(&runtime, 2), 1.0);
    assert_eq!(current_v2_skill(&runtime, 5), 0.8, "vacating and electing again must leave one grant");
}

#[test]
fn choice_defers_while_another_capture_hud_is_open_then_opens_after_close() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = personal_runtime("round", true);
    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    let now = s2sdk::GetGameTime();
    in_runtime(|runtime| {
        let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
        hud::open(
            crate::custom_hud::Bridge::probe().unwrap(),
            &funrounds_core::QuickDefuseSettings {
                layout_resource: LAYOUT.into(),
            },
            task,
            hud::View::Defuse { bomb: BOMB, kit: true },
            |key| runtime.text(2, key, &[]),
        );
    });
    let defuse = current_hud(2).expect("defuse HUD owns the slot");
    in_runtime(|runtime| {
        runtime.update_personal_round(now);
        assert_eq!(
            current_v2_skill(runtime, 2),
            1.0,
            "choice offer must defer while defuse HUD holds capture"
        );
        runtime.update_personal_round(now + 5.0);
        assert_eq!(current_v2_skill(runtime, 2), 1.0, "timeout does not start before the card actually opens");
    });
    assert_eq!(current_hud(2), Some(defuse));
    hud::close_slot(2);
    in_runtime(|runtime| runtime.update_personal_round(now + 6.0));
    let choice = current_hud(2).expect("choice card opens once capture clears");
    assert_ne!(choice, defuse);
}

#[test]
fn choice_defers_when_has_hud_capture_reports_external_capture() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static EXTERNAL_CAPTURE: AtomicBool = AtomicBool::new(true);
    unsafe extern "C" fn check_capture(slot: i32) -> bool {
        slot == 2 && EXTERNAL_CAPTURE.load(Ordering::Relaxed)
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = personal_runtime("round", true);
    let _imports = install();
    let _capture = unsafe {
        mock_imports! { imomoe_native_base::__imomoe_native_base_HasHudCapture = check_capture; }
    };
    let _active = ActiveRuntime::install(runtime);
    let now = s2sdk::GetGameTime();

    EXTERNAL_CAPTURE.store(true, Ordering::Relaxed);
    in_runtime(|runtime| runtime.update_personal_round(now));
    assert!(current_hud(2).is_none(), "HasHudCapture=true defers opening the choice card");

    EXTERNAL_CAPTURE.store(false, Ordering::Relaxed);
    in_runtime(|runtime| runtime.update_personal_round(now + 1.0));
    assert!(current_hud(2).is_some(), "choice card opens as soon as external capture clears");
}

#[test]
fn no_kit_defuse_hud_renders_percent_and_tracks_live_blow_countdown() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = format!(
        r#"{{
            "schema_version": 2,
            "quick_defuse": {{"layout_resource": "{LAYOUT}"}},
            "modes": [
                {{"id": "composed", "enabled": true, "name": "C", "description": "C"}},
                {{
                    "id": "with-chance", "enabled": true, "name": "W", "description": "W",
                    "world": {{"bomb": {{"kind": "native", "quick_defuse_no_kit_chance": 0.35}}}}
                }}
            ]
        }}"#
    );
    let (mut runtime, _base) = composed_runtime(&source);
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    let mut caps = runtime.controller.capabilities();
    caps.bomb_timing = true;
    runtime.controller.set_capabilities(caps);
    runtime.controller.force_next(funrounds_core::NextMode::Id("with-chance".into())).unwrap();
    let round = runtime.controller.round_key(2);
    assert!(runtime.controller.start_round(round, false, &mut runtime.rng));
    assert!(runtime.controller.freeze_end(round));
    runtime.round = Some(round);
    TAKEOVER_SECOND_PAWN.store(500, Relaxed);
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 500).unwrap();
    runtime.controllers.insert(5, 105);

    let _imports = install();
    let _active = ActiveRuntime::install(runtime);
    let now = s2sdk::GetGameTime();
    ENGINE.with_borrow_mut(|engine| {
        engine.slot = 5;
        engine.arming = true;
        engine.kit = false;
        engine.defuser = 500;
        engine.entity_writes.push((BOMB as usize, "m_flC4Blow".into(), f64::from(now + 15.0)));
    });
    event("bomb_beginplant", 5);
    complete_plant(5);
    ENGINE.with_borrow_mut(|engine| {
        engine.arming = false;
        engine.updates.clear();
    });
    begin_defuse(5, false);
    poll_defuse_next_tick();
    let updates = ENGINE.with_borrow_mut(|engine| std::mem::take(&mut engine.updates));
    assert!(
        updates.iter().any(|u| u.starts_with("text:Subtitle:subtitle:") && u.contains("35%")),
        "expected {{percent}} interpolated subtitle in {updates:?}"
    );
    assert!(
        updates.iter().any(|u| u.starts_with("text:Subtitle:subtitle:") && u.contains("45s")),
        "expected initial live bomb countdown (45s) in {updates:?}"
    );
    ENGINE.with_borrow_mut(|engine| engine.entity_writes.push((BOMB as usize, "m_flC4Blow".into(), f64::from(now + 4.2))));
    in_runtime(|runtime| runtime.update_quick_defuse(now));
    let next_updates = ENGINE.with_borrow(|engine| engine.updates.clone());
    assert!(
        next_updates.iter().any(|u| u.starts_with("text:Subtitle:subtitle:") && u.contains("5s")),
        "expected updated live bomb countdown (ceil(4.2)=5s) in {next_updates:?}"
    );
}

#[test]
fn round_banner_opens_for_all_connected_humans_updates_grants_and_reopens_on_info() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BANNER_MOUNTED: AtomicBool = AtomicBool::new(false);
    static LIVE_STATE: AtomicBool = AtomicBool::new(false);
    static HUMAN_MASK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    unsafe extern "C" fn open_conn(owner: u64, slot: i32, resource: &Str) -> u64 {
        unsafe { open(owner, slot, resource) }
    }
    unsafe extern "C" fn read_banner_vpk(path: &Str, search_path: &Str) -> Str {
        if BANNER_MOUNTED.load(Ordering::Relaxed)
            && search_path.as_str() == "GAME"
            && matches!(
                path.as_str(),
                crate::round_banner_hud::BANNER_LAYOUT | crate::round_banner_hud::BANNER_STYLE
            )
        {
            Str::from_str("compiled banner")
        } else {
            unsafe { read_vpk(path, search_path) }
        }
    }
    unsafe extern "C" fn slot_in_game(slot: i32) -> bool {
        matches!(slot, 2 | 5)
    }
    unsafe extern "C" fn slot_alive(slot: i32) -> bool {
        LIVE_STATE.load(Ordering::Relaxed) && slot == 5
    }
    unsafe extern "C" fn slot_is_fake(slot: i32) -> bool {
        (HUMAN_MASK.load(Ordering::Relaxed) & (1u32 << slot)) == 0
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
            "schema_version": 2,
            "modes": [{
                "id": "composed",
                "enabled": true,
                "name": "Banner Mode",
                "description": "Visible to dead and spectators"
            }]
        }"#,
    );
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    runtime.players.connect(2);
    runtime.players.connect(5);
    runtime.controllers.insert(2, 102);
    runtime.controllers.insert(5, 105);

    let _imports = install();
    BANNER_MOUNTED.store(true, Ordering::Relaxed);
    LIVE_STATE.store(true, Ordering::Relaxed);
    // Slot 5 = alive human, Slot 2 = dead/spectator human.
    HUMAN_MASK.store((1 << 5) | (1 << 2), Ordering::Relaxed);
    let _banner_imports = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_HudOpenConnection = open_conn;
            s2sdk::__s2sdk_ReadFileVPK = read_banner_vpk;
            s2sdk::__s2sdk_IsClientInGame = slot_in_game;
            s2sdk::__s2sdk_IsClientAlive = slot_alive;
            s2sdk::__s2sdk_IsFakeClient = slot_is_fake;
        }
    };
    let _active = ActiveRuntime::install(runtime);

    in_runtime(|runtime| {
        assert!(crate::round_banner_hud::is_available());
        assert!(runtime.show_round_banner_for_slot(5));
        assert!(
            runtime.show_round_banner_for_slot(2),
            "spectators/dead players must also receive the banner"
        );
    });
    let huds: Vec<u64> = ENGINE.with_borrow(|engine| {
        assert!(
            engine
                .updates
                .iter()
                .any(|u| u.starts_with("open:") && u.ends_with(crate::round_banner_hud::BANNER_LAYOUT))
        );
        assert!(
            !engine.updates.iter().any(|u| u.starts_with("capture:true")),
            "round banner must not capture mouse"
        );
        assert!(engine.updates.iter().any(|u| u == "text:BannerTitle:banner_title:Banner Mode"));
        engine.layouts.keys().copied().collect()
    });
    assert_eq!(huds.len(), 2);

    crate::round_banner_hud::update_grant(2, "Granted: Sprint");
    assert!(ENGINE.with_borrow(|engine| engine.updates.iter().any(|u| u == "text:BannerGrant:banner_grant:Granted: Sprint")));

    in_runtime(|runtime| {
        assert_eq!(
            runtime.command(crate::commands::Command::Info, 2).unwrap(),
            "",
            "!info reopens banner quietly"
        );
        assert!(runtime.command(crate::commands::Command::Info, -1).unwrap().contains("Banner Mode"));
    });

    BANNER_MOUNTED.store(false, Ordering::Relaxed);
    in_runtime(|runtime| {
        assert!(!crate::round_banner_hud::is_available());
        assert!(runtime.command(crate::commands::Command::Info, 2).unwrap().contains("Banner Mode"));
    });
    crate::round_banner_hud::close_all();
    crate::round_banner_hud::unregister();
}

#[test]
fn menu_open_blocks_non_menu_hud_capture_but_replaces_external_menu() {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
    static CAPTURE_HELD: AtomicBool = AtomicBool::new(false);
    static CLIENT_MENU: AtomicU32 = AtomicU32::new(0);
    static NEXT_MENU: AtomicU32 = AtomicU32::new(100);
    static DISPLAY_CALLS: AtomicI32 = AtomicI32::new(0);
    static MENU_MOUNTED: AtomicBool = AtomicBool::new(true);

    unsafe extern "C" fn menu_registered(kind: &Str) -> bool {
        kind.as_str() == "custom_hud"
    }
    unsafe extern "C" fn menu_create(_: &Str, _: s2sdk::MenuHandlerCallback, _: &Str) -> s2sdk::MenuId {
        NEXT_MENU.fetch_add(1, Ordering::Relaxed)
    }
    unsafe extern "C" fn menu_bool_ok(_: s2sdk::MenuId, _: bool) -> bool {
        true
    }
    unsafe extern "C" fn menu_page_ok(_: s2sdk::MenuId, _: i32) -> bool {
        true
    }
    unsafe extern "C" fn menu_add(id: s2sdk::MenuId, _: &Str, _: &Str, _: s2sdk::MenuItemStyle) -> i32 {
        use std::sync::Mutex;
        static ITEMS: Mutex<(s2sdk::MenuId, i32)> = Mutex::new((0, 0));
        let mut state = ITEMS.lock().unwrap();
        if state.0 != id {
            *state = (id, 0);
        }
        let idx = state.1;
        state.1 += 1;
        idx
    }
    unsafe extern "C" fn menu_item_ok(_: s2sdk::MenuId, _: i32, _: &Str) -> bool {
        true
    }
    unsafe extern "C" fn menu_style_ok(_: s2sdk::MenuId, _: i32, _: s2sdk::MenuItemStyle) -> bool {
        true
    }
    unsafe extern "C" fn menu_display(id: s2sdk::MenuId, slot: i32, _: i32) -> bool {
        assert_eq!(slot, 2);
        DISPLAY_CALLS.fetch_add(1, Ordering::Relaxed);
        CLIENT_MENU.store(id, Ordering::Relaxed);
        true
    }
    unsafe extern "C" fn menu_client(slot: i32) -> s2sdk::MenuId {
        if slot == 2 { CLIENT_MENU.load(Ordering::Relaxed) } else { 0 }
    }
    unsafe extern "C" fn menu_offset(_: i32) -> i32 {
        0
    }
    unsafe extern "C" fn menu_next(_: i32) -> bool {
        true
    }
    unsafe extern "C" fn menu_destroy(id: s2sdk::MenuId) -> bool {
        if CLIENT_MENU.load(Ordering::Relaxed) == id {
            CLIENT_MENU.store(0, Ordering::Relaxed);
        }
        true
    }
    unsafe extern "C" fn menu_toggle(_: s2sdk::MenuId, _: &Str, _: bool, _: imomoe_native_base::CustomHudMenuToggleCallback) -> bool {
        true
    }
    unsafe extern "C" fn menu_refresh(_: i32, _: s2sdk::MenuId) -> bool {
        true
    }
    unsafe extern "C" fn menu_capture(slot: i32) -> bool {
        slot == 2 && CAPTURE_HELD.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn read_menu_vpk(path: &Str, search_path: &Str) -> Str {
        if MENU_MOUNTED.load(Ordering::Relaxed)
            && search_path.as_str() == "GAME"
            && matches!(
                path.as_str(),
                "panorama/layout/custom_game/imomoe_ui/menu.vxml_c" | "panorama/styles/custom_game/imomoe_ui/menu.vcss_c"
            )
        {
            Str::from_str("compiled menu")
        } else {
            unsafe { read_vpk(path, search_path) }
        }
    }
    unsafe extern "C" fn slot_in_game(slot: i32) -> bool {
        slot == 2
    }
    unsafe extern "C" fn slot_is_fake(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn slot_is_authorized(slot: i32) -> bool {
        slot == 2
    }
    unsafe extern "C" fn slot_steam_id(_: i32) -> u64 {
        76561198000000002
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) =
        composed_runtime(r#"{"schema_version": 2, "modes": [{"id": "composed", "enabled": true, "name": "Menu Test", "description": "Menu"}]}"#);
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    runtime.players.connect(2);
    runtime.controllers.insert(2, 102);

    let _imports = install();
    CAPTURE_HELD.store(false, Ordering::Relaxed);
    CLIENT_MENU.store(0, Ordering::Relaxed);
    DISPLAY_CALLS.store(0, Ordering::Relaxed);
    MENU_MOUNTED.store(true, Ordering::Relaxed);
    let _menu_imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsMenuTypeRegistered = menu_registered;
            s2sdk::__s2sdk_CreateMenu = menu_create;
            s2sdk::__s2sdk_SetMenuPagination = menu_page_ok;
            s2sdk::__s2sdk_SetMenuExitBackButton = menu_bool_ok;
            s2sdk::__s2sdk_SetMenuCloseOnSelect = menu_bool_ok;
            s2sdk::__s2sdk_AddMenuItem = menu_add;
            s2sdk::__s2sdk_SetMenuItemDisplay = menu_item_ok;
            s2sdk::__s2sdk_SetMenuItemStyle = menu_style_ok;
            s2sdk::__s2sdk_DisplayMenu = menu_display;
            s2sdk::__s2sdk_GetClientMenu = menu_client;
            s2sdk::__s2sdk_GetClientMenuOffset = menu_offset;
            s2sdk::__s2sdk_MenuNextPage = menu_next;
            s2sdk::__s2sdk_DestroyMenu = menu_destroy;
            s2sdk::__s2sdk_ReadFileVPK = read_menu_vpk;
            s2sdk::__s2sdk_IsClientInGame = slot_in_game;
            s2sdk::__s2sdk_IsFakeClient = slot_is_fake;
            s2sdk::__s2sdk_IsClientAuthorized = slot_is_authorized;
            s2sdk::__s2sdk_GetClientSteamID64 = slot_steam_id;
            imomoe_native_base::__imomoe_native_base_SetCustomHudMenuToggle = menu_toggle;
            imomoe_native_base::__imomoe_native_base_RefreshCustomHudMenu = menu_refresh;
            imomoe_native_base::__imomoe_native_base_HasHudCapture = menu_capture;
        }
    };
    let _active = ActiveRuntime::install(runtime);
    crate::menu::shutdown();

    // Non-menu HUD capture (GetClientMenu == 0, HasHudCapture == true) must return menu.busy without opening a menu.
    CAPTURE_HELD.store(true, Ordering::Relaxed);
    CLIENT_MENU.store(0, Ordering::Relaxed);
    let busy_reply = crate::menu::open_for_slot(2).expect("busy reply returned for non-menu capture");
    assert_eq!(
        crate::i18n::plain_text(&busy_reply),
        "Another interactive HUD is currently open. Close it before opening the menu."
    );
    assert_eq!(DISPLAY_CALLS.load(Ordering::Relaxed), 0);

    // An external S2SDK menu holding HUD capture (GetClientMenu != 0) can be replaced symmetrically.
    CLIENT_MENU.store(77, Ordering::Relaxed);
    assert_eq!(crate::menu::open_for_slot(2), None);
    assert_eq!(DISPLAY_CALLS.load(Ordering::Relaxed), 1);
    assert_ne!(CLIENT_MENU.load(Ordering::Relaxed), 77);
    crate::menu::shutdown();
}

#[test]
fn v2_clutch_underdog_opens_passive_choice_with_hotkey_toggle_and_pick_fallback() {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    static CLIENT_MENU: AtomicU32 = AtomicU32::new(0);
    static REAL_CAPTURE: AtomicBool = AtomicBool::new(false);
    static T_ALIVE: AtomicBool = AtomicBool::new(true);
    static SLOT3_ALIVE: AtomicBool = AtomicBool::new(true);

    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if matches!(slot, 2 | 3) {
            s2sdk::CSTeam::T
        } else if matches!(slot, 4..=6) {
            s2sdk::CSTeam::CT
        } else {
            s2sdk::CSTeam::None
        }
    }
    unsafe extern "C" fn health(slot: i32) -> i32 {
        match slot {
            2 => 100,
            3 => {
                if SLOT3_ALIVE.load(Ordering::Relaxed) {
                    100
                } else {
                    0
                }
            }
            4..=6 => 100,
            _ => 0,
        }
    }
    unsafe extern "C" fn in_game(slot: i32) -> bool {
        matches!(slot, 2..=6)
    }
    unsafe extern "C" fn is_fake(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn is_alive(slot: i32) -> bool {
        match slot {
            2 => T_ALIVE.load(Ordering::Relaxed),
            3 => SLOT3_ALIVE.load(Ordering::Relaxed),
            4..=6 => true,
            _ => false,
        }
    }
    unsafe extern "C" fn client_pawn(slot: i32) -> usize {
        if is_alive_helper(slot) { 200 + slot as usize } else { 0 }
    }
    fn is_alive_helper(slot: i32) -> bool {
        match slot {
            2 => T_ALIVE.load(Ordering::Relaxed),
            3 => SLOT3_ALIVE.load(Ordering::Relaxed),
            4..=6 => true,
            _ => false,
        }
    }
    unsafe extern "C" fn max_clients() -> i32 {
        8
    }
    unsafe extern "C" fn is_valid(handle: i32) -> bool {
        matches!(handle, 102..=106 | 202..=206)
    }
    unsafe extern "C" fn to_handle(ptr: usize) -> i32 {
        ptr as i32
    }
    unsafe extern "C" fn to_pointer(handle: i32) -> usize {
        if matches!(handle, 102..=106 | 202..=206) { handle as usize } else { 0 }
    }
    unsafe extern "C" fn schema_ent(pawn: usize, class: &Str, field: &Str, _: i32) -> i32 {
        if class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" && (202..=206).contains(&pawn) {
            (pawn - 100) as i32
        } else {
            -1
        }
    }
    unsafe extern "C" fn en_language(_: i32) -> Str {
        Str::from_str("en")
    }
    unsafe extern "C" fn slot_controller(slot: i32) -> i32 {
        100 + slot
    }
    unsafe extern "C" fn menu_client(slot: i32) -> s2sdk::MenuId {
        if slot == 2 { CLIENT_MENU.load(Ordering::Relaxed) } else { 0 }
    }
    unsafe extern "C" fn hud_capture(hud: u64, enabled: bool) -> bool {
        let ok = unsafe { capture(hud, enabled) };
        if ok {
            REAL_CAPTURE.store(enabled, Ordering::Relaxed);
        }
        ok
    }
    unsafe extern "C" fn has_capture(slot: i32) -> bool {
        slot == 2 && REAL_CAPTURE.load(Ordering::Relaxed)
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    ENGINE.with_borrow_mut(|engine| *engine = Engine::default());
    let source = r#"{
        "schema_version": 2,
        "choice_card": {},
        "presets": {
            "tank": { "modifiers": { "damage_taken_multiplier": { "mul": 0.5 } } },
            "swift": { "modifiers": { "damage_taken_multiplier": { "mul": 0.7 } } }
        },
        "modes": [{
            "id": "composed", "enabled": true, "name": "Clutch", "description": "Clutch test",
            "grants": [{
                "id": "comeback", "layer": "skill_pick",
                "select": { "kind": "clutch_underdog", "max_alive": 1, "min_enemy_alive": 3, "require_casualty": true },
                "delivery": { "kind": "choice_card", "offer_count": 2, "timeout_seconds": 15.0 },
                "lifecycle": "alive_bound",
                "payload": { "self_pool": ["tank", "swift"] }
            }]
        }]
    }"#;
    let (mut runtime, _base) = composed_runtime(source);
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    crate::test_support::init_plugify_string_vectors();
    let _imports = install();
    T_ALIVE.store(true, Ordering::Relaxed);
    SLOT3_ALIVE.store(true, Ordering::Relaxed);
    CLIENT_MENU.store(0, Ordering::Relaxed);
    REAL_CAPTURE.store(false, Ordering::Relaxed);
    let _clutch_imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = max_clients;
            s2sdk::__s2sdk_IsValidEntHandle = is_valid;
            s2sdk::__s2sdk_EntPointerToEntHandle = to_handle;
            s2sdk::__s2sdk_EntHandleToEntPointer = to_pointer;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = schema_ent;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_IsFakeClient = is_fake;
            s2sdk::__s2sdk_IsClientAlive = is_alive;
            s2sdk::__s2sdk_GetClientPawn = client_pawn;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = slot_controller;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetClientLanguageCode = en_language;
            s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_GetClientMenu = menu_client;
            imomoe_native_base::__imomoe_native_base_HudSetCapture = hud_capture;
            imomoe_native_base::__imomoe_native_base_HasHudCapture = has_capture;
        }
    };
    runtime.players.disconnect(2);
    for slot in 2..=6 {
        runtime.players.connect(slot);
        runtime.controllers.insert(slot, 100 + slot);
        runtime.players.spawn(slot, 1, 200 + slot as u32).unwrap();
        capture_test_life(&mut runtime, slot);
    }
    runtime.schedule_personal_round();
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
    let _active = ActiveRuntime::install(runtime);
    let now = s2sdk::GetGameTime();

    // 2v3 does not trigger ClutchUnderdog yet, and hotkey fails open cleanly.
    in_runtime(|rt| rt.update_personal_round(now));
    assert!(!crate::choice_hud::is_open(2));
    assert_eq!(
        unsafe {
            crate::on_chat(
                2,
                s2sdk::ConCommandContext::Console,
                &plugify::Arr::from(&[Str::from_str("player_ping")][..]),
            )
        },
        s2sdk::ResultType::Continue
    );

    // Slot 3 dies -> 1v3 triggers unified ChoiceCard in passive mode with trigger hint.
    SLOT3_ALIVE.store(false, Ordering::Relaxed);
    in_runtime(|rt| rt.update_personal_round(now + 1.0));
    assert!(crate::choice_hud::is_open(2));
    assert!(crate::choice_hud::has_passive_hud(2));
    assert!(!crate::choice_hud::is_captured(2));
    let hud = current_hud(2).expect("unified passive choice_card opened");
    ENGINE.with_borrow(|engine| {
        assert!(engine.updates.iter().any(|u| u.ends_with(CHOICE_LAYOUT)));
        assert!(engine.updates.iter().any(|u| u == "class:ChoiceRoot:passive:true"));
        assert!(engine.updates.iter().any(|u| u == "class:Release:hidden:false"));
        assert!(
            engine
                .updates
                .iter()
                .any(|u| u.starts_with("text:PassiveHint:passive_hint:") && u.contains("MOUSE3/F3/F4"))
        );
    });

    // When another SDK menu (!fr/!vote) is open, hotkeys fail open without capturing ChoiceCard.
    CLIENT_MENU.store(99, Ordering::Relaxed);
    assert_eq!(
        unsafe {
            crate::on_chat(
                2,
                s2sdk::ConCommandContext::Console,
                &plugify::Arr::from(&[Str::from_str("player_ping")][..]),
            )
        },
        s2sdk::ResultType::Continue
    );
    assert!(!crate::choice_hud::is_captured(2));
    CLIENT_MENU.store(0, Ordering::Relaxed);

    // Configured hotkey toggles passive capture on/off and consumes the command.
    assert_eq!(
        unsafe {
            crate::on_chat(
                2,
                s2sdk::ConCommandContext::Console,
                &plugify::Arr::from(&[Str::from_str("player_ping")][..]),
            )
        },
        s2sdk::ResultType::Stop
    );
    assert!(crate::choice_hud::is_captured(2));
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.updates.last().cloned()),
        Some("class:ChoiceRoot:passive:false".to_owned())
    );
    assert_eq!(
        unsafe { crate::on_chat(2, s2sdk::ConCommandContext::Console, &plugify::Arr::from(&[Str::from_str("autobuy")][..])) },
        s2sdk::ResultType::Stop
    );
    assert!(!crate::choice_hud::is_captured(2));
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.updates.last().cloned()),
        Some("class:ChoiceRoot:passive:true".to_owned())
    );

    // Expand again, then click Release button -> folds back into passive mode without cancelling the offer.
    assert_eq!(
        unsafe {
            crate::on_chat(
                2,
                s2sdk::ConCommandContext::Console,
                &plugify::Arr::from(&[Str::from_str("player_ping")][..]),
            )
        },
        s2sdk::ResultType::Stop
    );
    assert!(crate::choice_hud::is_captured(2));
    click(hud, 2, "Release");
    assert!(crate::choice_hud::is_open(2));
    assert!(!crate::choice_hud::is_captured(2));
    assert_eq!(
        ENGINE.with_borrow(|engine| engine.updates.last().cloned()),
        Some("class:ChoiceRoot:passive:true".to_owned())
    );

    // !pick 1 selects card and closes ChoiceCard cleanly; channel never re-triggers in the same round.
    in_runtime(|rt| assert!(!rt.pick_choice_command(2, Some(crate::choice_hud::Pick::Card(0))).unwrap()));
    assert!(!crate::choice_hud::is_open(2));
    assert!(current_hud(2).is_none());
    assert!(matches!(in_runtime(|rt| current_v2_skill(rt, 2)), 0.5 | 0.7));
    in_runtime(|rt| rt.update_personal_round(now + 2.0));
    assert!(!crate::choice_hud::is_open(2));
    crate::choice_hud::close_all();
}

#[test]
fn purchase_commands_return_player_only_from_server_console() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    let expected = runtime.text(-1, "menu.player_only", &[]);
    assert_eq!(expected, "Run this command as an in-game player.");
    for make in [
        || crate::commands::Command::C4,
        || crate::commands::Command::Suicide,
        || crate::commands::Command::Chicken,
        || crate::commands::Command::Healthshot,
    ] {
        assert_eq!(runtime.command(make(), -1), Err(expected.clone()));
        assert_eq!(runtime.command(make(), 4), Ok(String::new()));
    }
}

#[test]
fn ghost_hop_auto_jump_allows_only_crouched_ghost_players() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static BUTTONS: AtomicU64 = AtomicU64::new(0);
    unsafe extern "C" fn mock_buttons(_: i32, _: i32) -> u64 {
        BUTTONS.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn mock_team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "composed",
            "enabled": true,
            "name": "Ghost Hop",
            "description": "Ghost hop auto jump test",
            "base": {
                "visual": {
                    "ghost": { "team_filter": "terrorists", "hop_auto_jump": true }
                }
            }
        }]
    }"#;
    let (mut runtime, _base) = composed_runtime(source);
    let _imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientButtons = mock_buttons;
            s2sdk::__s2sdk_GetClientTeam = mock_team;
        }
    };
    let mut caps = runtime.controller.capabilities();
    caps.player_bunnyhop = true;
    caps.ghost_visibility = true;
    runtime.controller.set_capabilities(caps);
    add_composed_second(&mut runtime);
    assert_eq!(runtime.controller.phase(), Phase::Running);

    const IN_DUCK: u64 = 1 << 2;
    const IN_FORWARD: u64 = 1 << 3;
    const IN_BACK: u64 = 1 << 4;
    const IN_MOVELEFT: u64 = 1 << 9;

    BUTTONS.store(0, Ordering::Relaxed);
    assert!(runtime.player_bunnyhop_active());
    assert!(!runtime.player_bunnyhop_allowed(2, 200, 102), "standing ghost must not auto-jump");
    assert!(!runtime.player_bunnyhop_allowed(5, 500, 105), "non-ghost CT must not auto-jump");

    BUTTONS.store(IN_DUCK, Ordering::Relaxed);
    assert!(
        !runtime.player_bunnyhop_allowed(2, 200, 102),
        "crouched ghost without S must not auto-jump under backwards default"
    );

    BUTTONS.store(IN_DUCK | IN_FORWARD, Ordering::Relaxed);
    assert!(
        !runtime.player_bunnyhop_allowed(2, 200, 102),
        "crouched ghost pressing W must not auto-jump under backwards default"
    );

    BUTTONS.store(IN_DUCK | IN_BACK, Ordering::Relaxed);
    assert!(runtime.player_bunnyhop_allowed(2, 200, 102), "crouched ghost pressing S auto-jumps");
    assert!(!runtime.player_bunnyhop_allowed(5, 500, 105), "crouched CT still does not auto-jump");

    BUTTONS.store(IN_DUCK | IN_BACK | IN_MOVELEFT, Ordering::Relaxed);
    assert!(runtime.player_bunnyhop_allowed(2, 200, 102), "crouched ghost pressing S+A auto-jumps");
}
