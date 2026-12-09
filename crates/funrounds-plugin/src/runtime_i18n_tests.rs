// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct CapturedOutput {
    channel: &'static str,
    slot: i32,
    message: String,
}

static CAPTURED_OUTPUTS: OnceLock<Mutex<Vec<CapturedOutput>>> = OnceLock::new();
static REMOVED_ENTITIES: OnceLock<Mutex<Vec<i32>>> = OnceLock::new();
static SLOT_TWO_LANGUAGE: AtomicU8 = AtomicU8::new(0);
static PREFIX_DRAWS: AtomicUsize = AtomicUsize::new(0);
static GAME_TIME_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct TestImportsGuard;

impl Drop for TestImportsGuard {
    fn drop(&mut self) {
        clear_output_imports();
        unsafe { crate::s2sdk::__s2sdk_RemoveEntity = None };
        unsafe { clear_takeover_imports() };
    }
}

fn take_removed_entities() -> Vec<i32> {
    std::mem::take(&mut *REMOVED_ENTITIES.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap())
}

unsafe extern "C" fn test_remove_entity(handle: i32) {
    REMOVED_ENTITIES.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push(handle);
}

unsafe extern "C" fn test_game_time() -> f32 {
    f32::from_bits(GAME_TIME_BITS.load(Ordering::Relaxed))
}

fn outputs() -> &'static Mutex<Vec<CapturedOutput>> {
    CAPTURED_OUTPUTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn take_outputs() -> Vec<CapturedOutput> {
    std::mem::take(&mut *outputs().lock().unwrap())
}

unsafe extern "C" fn test_client_language(slot: i32) -> plugify::Str {
    match slot {
        2 if SLOT_TWO_LANGUAGE.load(Ordering::Relaxed) == 0 => plugify::Str::from_str("en"),
        2 if SLOT_TWO_LANGUAGE.load(Ordering::Relaxed) == 2 => plugify::Str::from_str("ja"),
        2 | 5 => plugify::Str::from_str("zh-CN"),
        _ => plugify::Str::from_str("unsupported"),
    }
}

unsafe extern "C" fn test_print_chat(slot: i32, message: &plugify::Str) {
    outputs().lock().unwrap().push(CapturedOutput {
        channel: "chat",
        slot,
        message: message.to_string(),
    });
}

unsafe extern "C" fn test_print_console(slot: i32, message: &plugify::Str) {
    outputs().lock().unwrap().push(CapturedOutput {
        channel: "console",
        slot,
        message: message.to_string(),
    });
}

unsafe extern "C" fn test_print_center(slot: i32, message: &plugify::Str, _: i32) {
    outputs().lock().unwrap().push(CapturedOutput {
        channel: "center",
        slot,
        message: message.to_string(),
    });
}

unsafe extern "C" fn test_fake_client(slot: i32) -> bool {
    slot == 7
}

unsafe extern "C" fn test_no_first_entity() -> i32 {
    -1
}

fn install_output_imports() {
    unsafe {
        crate::s2sdk::__s2sdk_GetClientLanguageCode = Some(test_client_language);
        crate::s2sdk::__s2sdk_PrintToChat = Some(test_print_chat);
        crate::s2sdk::__s2sdk_PrintToConsole = Some(test_print_console);
        crate::s2sdk::__s2sdk_PrintCentreHtml = Some(test_print_center);
        crate::s2sdk::__s2sdk_IsFakeClient = Some(test_fake_client);
        crate::s2sdk::__s2sdk_GetGameTime = Some(test_game_time);
        crate::s2sdk::__s2sdk_GetFirstActiveEntity = Some(test_no_first_entity);
    }
}

fn clear_output_imports() {
    unsafe {
        crate::i18n::__imomoe_chat_prefix_GetChatPrefix = None;
        crate::s2sdk::__s2sdk_GetClientLanguageCode = None;
        crate::s2sdk::__s2sdk_PrintToChat = None;
        crate::s2sdk::__s2sdk_PrintToConsole = None;
        crate::s2sdk::__s2sdk_PrintCentreHtml = None;
        crate::s2sdk::__s2sdk_IsFakeClient = None;
        crate::s2sdk::__s2sdk_GetGameTime = None;
        crate::s2sdk::__s2sdk_GetFirstActiveEntity = None;
    }
    SLOT_TWO_LANGUAGE.store(0, Ordering::Relaxed);
    GAME_TIME_BITS.store(0, Ordering::Relaxed);
    take_outputs();
}

pub(super) fn with_feedback_config(source: &str, mode: &str, run: impl FnOnce(&mut Runtime, fn() -> Vec<String>)) {
    with_owned_feedback_config(source, mode, |mut runtime, take_chat| run(&mut runtime, take_chat));
}

pub(super) fn with_owned_feedback_config(source: &str, mode: &str, run: impl FnOnce(Runtime, fn() -> Vec<String>)) {
    fn take_chat() -> Vec<String> {
        take_outputs().into_iter().filter(|line| line.slot == 2 && line.channel == "chat").map(|line| line.message).collect()
    }
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
    }
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    install_output_imports();
    run(running_chicken_runtime(source, mode), take_chat);
}

pub(super) fn with_feedback_scene(run: impl FnOnce(&mut Runtime, fn() -> Vec<String>)) {
    with_feedback_config(
        r#"{
    "modes": [
        {
            "id": "feedback",
            "enabled": true,
            "name": "Feedback",
            "description": "Feedback test"
        }
    ]
}"#,
        "feedback",
        run,
    );
}

#[test]
fn localized_broadcast_draws_one_prefix_each_time_and_removes_markers_without_provider() {
    unsafe extern "C" fn prefix(out: &mut plugify::Str) -> bool {
        let draw = PREFIX_DRAWS.fetch_add(1, Ordering::Relaxed) + 1;
        out.set(&format!(" \x0A[Test {draw}]\x01 "));
        true
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    install_output_imports();
    let mut runtime = running_chicken_runtime(&runtime_config("test"), "test");
    runtime.texts = text_bundle(
        "模式",
        "Mode",
        "帮助",
        "Help",
        "{brand} 欢迎 {version}",
        "【server】 Welcome {version}",
    );

    PREFIX_DRAWS.store(0, Ordering::Relaxed);
    unsafe { crate::i18n::__imomoe_chat_prefix_GetChatPrefix = Some(prefix) };
    runtime.broadcast("menu.help.title", &[]);
    assert_eq!(PREFIX_DRAWS.load(Ordering::Relaxed), 0);
    take_outputs();

    let args = &[("version", "1")];
    for draw in 1..=2 {
        runtime.broadcast("welcome", args);
        assert_eq!(PREFIX_DRAWS.load(Ordering::Relaxed), draw);
        let chat = take_outputs();
        for (slot, body) in [(2, "Welcome 1"), (5, "欢迎 1"), (7, "欢迎 1")] {
            assert!(chat.contains(&CapturedOutput {
                channel: "chat",
                slot,
                message: format!(" \x0A[Test {draw}]\x01 {body}"),
            }));
        }
    }

    unsafe extern "C" fn invalid(out: &mut plugify::Str) -> bool {
        out.set(" \x01 ");
        true
    }
    for provider in [None, Some(invalid as unsafe extern "C" fn(&mut plugify::Str) -> bool)] {
        unsafe { crate::i18n::__imomoe_chat_prefix_GetChatPrefix = provider };
        runtime.broadcast("welcome", args);
        let chat = take_outputs();
        assert!(chat.iter().any(|line| line.slot == 2 && line.message == "Welcome 1"));
        assert!(chat.iter().any(|line| line.slot == 5 && line.message == "欢迎 1"));
    }
}

fn text_bundle(zh_name: &str, en_name: &str, zh_help: &str, en_help: &str, zh_welcome: &str, en_welcome: &str) -> funrounds_core::TextBundle {
    let catalog = |marker: &str, name: &str, help: &str, welcome: &str| {
        funrounds_core::TextCatalog::parse(&format!(
            r#"{{"chat_prefix_placeholder": "{marker}","messages": {{"menu.help.title": {help:?},"welcome": {welcome:?},"mode.name": {name:?},"mode.description": "Runtime localization test","team.waiting": "waiting","team.info": "{{t}}:{{ct}} ({{seconds}}s)"}}}}"#
        ))
        .unwrap()
    };
    funrounds_core::TextBundle::load(
        "zh-CN",
        [
            ("zh-CN".to_owned(), catalog("{brand}", zh_name, zh_help, zh_welcome)),
            ("en".to_owned(), catalog("【server】", en_name, en_help, en_welcome)),
        ],
    )
    .unwrap()
}

fn runtime_config(id: &str) -> String {
    format!(
        r#"{{
    "schema_version": 2,
    "i18n": {{
        "default_language": "zh-CN"
    }},
    "modes": [
        {{
            "id": "{id}",
            "enabled": true,
            "name_key": "mode.name",
            "description_key": "mode.description"
        }}
    ]
}}"#
    )
}

fn write_catalogs(directory: &std::path::Path, bundle: &funrounds_core::TextBundle) {
    std::fs::create_dir_all(directory).unwrap();
    for (language, name, help, welcome) in [
        ("zh-CN", "旧模式", "旧帮助", "欢迎回来，{version}"),
        ("en", "<New Mode>", "New help", "Welcome back, {version}"),
    ] {
        let source = format!(
            r#"{{"messages": {{"menu.help.title": {help:?},"welcome": {welcome:?},"mode.name": {name:?},"mode.description": "Reloaded mode description","team.waiting": "waiting","team.info": "{{t}}:{{ct}} ({{seconds}}s)"}}}}"#
        );
        std::fs::write(directory.join(format!("{language}.jsonc")), source).unwrap();
    }
    let _ = bundle;
}

fn with_console_runtime(runtime: Runtime, run: impl FnOnce(fn(&[&str]) -> Vec<String>)) {
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_string_vectors();
    unsafe extern "C" fn reply(_: crate::s2sdk::ConCommandContext, slot: i32, message: &plugify::Str) {
        unsafe { test_print_console(slot, message) };
    }
    struct Restore {
        runtime: Option<Runtime>,
        active: bool,
        pending: bool,
        reply: Option<crate::s2sdk::_ReplyToCommand>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            *crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = self.runtime.take();
            crate::RUNTIME.clear_poison();
            crate::ACTIVE.store(self.active, Ordering::Release);
            crate::PANIC_PENDING.store(self.pending, Ordering::Release);
            unsafe { crate::s2sdk::__s2sdk_ReplyToCommand = self.reply };
            take_outputs();
        }
    }
    let _restore = Restore {
        runtime: crate::RUNTIME.lock().unwrap().replace(runtime),
        active: crate::ACTIVE.swap(true, Ordering::AcqRel),
        pending: crate::PANIC_PENDING.swap(false, Ordering::AcqRel),
        reply: unsafe { crate::s2sdk::__s2sdk_ReplyToCommand },
    };
    unsafe { crate::s2sdk::__s2sdk_ReplyToCommand = Some(reply) };
    take_outputs();
    run(|args| {
        let args = plugify::Arr::from(args.iter().map(|arg| plugify::Str::from_str(arg)).collect::<Vec<_>>());
        unsafe { crate::on_command(-1, crate::s2sdk::ConCommandContext::Console, &args) };
        assert!(!crate::PANIC_PENDING.load(Ordering::Acquire));
        let replies = take_outputs();
        assert!(replies.iter().all(|output| output.slot == -1));
        replies.into_iter().map(|output| output.message).collect()
    });
}

#[test]
fn list_command_replies_keep_each_mode_on_its_own_line() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let mut rows = Vec::new();
    let mut expected = Vec::new();
    for index in 0..48 {
        let enabled = index % 3 != 0;
        let name = format!("模式 {index} / A name with spaces");
        rows.push(format!(r#"{{"id":"mode-{index}","enabled":{enabled},"name":"{name}","description":"List entry"}}"#));
        expected.push(format!("mode-{index} enabled={enabled} {name}"));
    }
    let source = format!(r#"{{"modes":[{}]}}"#, rows.join(","));
    assert!(expected.join("\n").len() > 1024);
    let runtime = running_chicken_runtime(&source, "mode-1");
    with_console_runtime(runtime, |command| assert_eq!(command(&["fr_list"]), expected));
}

#[test]
fn next_mode_commands_preview_pending_rules_and_texts_without_advancing_the_round() {
    use rand::{Rng, SeedableRng, rngs::StdRng};
    use std::fs;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _print = unsafe { mock_imports! { s2sdk::__s2sdk_PrintToServer = takeover_print; } };
    let before = r#"{"schema_version":2,"modes":[
        {"id":"before","enabled":true,"name_key":"mode.name","description_key":"mode.description"},
        {"id":"current-excluded","enabled":true,"name":"Current excluded","description":"Fixture","base":{"mechanisms":{"wall_hang":true}}}
    ]}"#;
    let mut runtime = running_chicken_runtime(before, "before");
    runtime.texts = text_bundle("当前模式", "Current mode", "旧帮助", "Old help", "欢迎 {version}", "Welcome {version}");
    runtime.controller.set_map_name("de_other");
    let mut caps = runtime.controller.capabilities();
    caps.football = true;
    runtime.controller.set_capabilities(caps);
    runtime.faults = crate::fault::Faults::new(caps);
    let generation = runtime.controller.generation();
    runtime.rng = StdRng::seed_from_u64(7);
    let root = std::env::temp_dir().join(format!("funrounds-next-list-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    runtime.config_path = root.join("funrounds.jsonc");
    runtime.i18n_path = root.join("i18n");
    write_catalogs(&runtime.i18n_path, &runtime.texts);
    fs::write(&runtime.config_path, r#"{"schema_version":2,"i18n":{"default_language":"en"},"modes":[
        {"id":"after","enabled":true,"name_key":"mode.name","description_key":"mode.description"},
        {"id":"paused","enabled":false,"name":"Paused","description":"Fixture"},
        {"id":"missing","enabled":true,"name":"Missing","description":"Fixture","base":{"mechanisms":{"wall_hang":true}}},
        {"id":"pitch","enabled":true,"name":"Pitch","description":"Fixture","world":{"football":{"auto":"a"}}}
    ]}"#).unwrap();

    with_console_runtime(runtime, |command| {
        let preview = |id: &str| command(&["fr_list", "next"]).into_iter().find(|row| row.starts_with(&format!("{id} "))).unwrap();
        assert_eq!(preview("before"), "before eligibility=eligible 当前模式");
        command(&["fr_reload"]);
        assert_eq!(command(&["fr_list"])[0], "before enabled=true 当前模式");
        let status = command(&["fr_status"]);
        assert!(status[0].contains("phase=Running current=before") && status[0].contains("pending_reload=true"));
        assert!(status.contains(&"excluded=current-excluded:[wall_hang]".into()));
        assert_eq!(preview("after"), "after eligibility=eligible <New Mode>");
        assert!(preview("paused").contains("eligibility=disabled"));
        for (id, detail) in [("before", "unknown mode"), ("paused", "mode is disabled"), ("missing", "missing=wall_hang"), ("pitch", "missing=football_layout")] {
            if matches!(id, "missing" | "pitch") {
                assert!(preview(id).contains(detail));
            }
            assert!(command(&["fr_next", id]).join("\n").contains(detail), "{id}");
        }
        assert!(command(&["fr_next", "after"]).join("\n").contains("=after"));
        command(&["fr_next", "random"]);
        assert!(command(&["fr_status"])[0].contains("next=random"));
        command(&["fr_next", "after"]);
        {
            let mut guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_mut().unwrap();
            assert_eq!(runtime.controller.generation(), generation);
            assert_eq!(runtime.rng.next_u64(), StdRng::seed_from_u64(7).next_u64());
            let next = runtime.controller.round_key(2);
            assert!(runtime.select_round(next, false, true));
            assert!(runtime.controller.freeze_end(next));
        }
        assert_eq!(command(&["fr_list"])[0], "after enabled=true <New Mode>");
        assert_eq!(preview("after"), "after eligibility=eligible <New Mode>");
        let status = command(&["fr_status"]);
        assert!(status[0].contains("phase=Running current=after") && status[0].contains("pending_reload=false"));
        assert!(status.contains(&"excluded=missing:[wall_hang];pitch:[football_layout]".into()));
        assert!(command(&["fr_next", "after"]).join("\n").contains("=after"));
    });
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn first_simulation_config_replaces_startup_tint_for_next_manifest() {
    use crate::night_vision;
    use funrounds_core::NightVisionSettings;
    use plugify::Str;
    use std::fs;

    static PRECACHED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    unsafe extern "C" fn record_precache(resource: &Str) {
        PRECACHED.lock().unwrap().push(resource.to_string());
    }
    unsafe extern "C" fn mounted_resource(_: &Str, _: &Str) -> Str {
        Str::from_str("mounted")
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_ReadFileVPK = mounted_resource;
            s2sdk::__s2sdk_Precache = record_precache;
        }
    };
    let _manifest = RestoreImports(|| {
        night_vision::clear_tint_manifest();
        super::weapon_charge::clear_particle_manifest();
    });
    let old = NightVisionSettings {
        post_processing_resource: Some("postprocess/old.vpost".into()),
        ..Default::default()
    };
    night_vision::queue_tint(Some(&old));
    night_vision::precache_tint();
    assert_eq!(std::mem::take(&mut *PRECACHED.lock().unwrap()), ["postprocess/old.vpost"]);

    let root = std::env::temp_dir().join(format!("funrounds-startup-tint-{}", std::process::id()));
    let config = root.join("funrounds.jsonc");
    let i18n = root.join("i18n");
    fs::create_dir_all(&i18n).unwrap();
    fs::write(
        &config,
        r#"{
            "schema_version":2,
            "night_vision": {"post_processing_resource": "postprocess/new.vpost"},
            "modes": [{"id":"baseline","enabled":true,"name":"Baseline","description":"Test mode"}]
        }"#,
    )
    .unwrap();
    let loaded = super::load_startup_config(&config, &i18n);
    fs::remove_file(config).unwrap();
    fs::remove_dir(i18n).unwrap();
    fs::remove_dir(root).unwrap();

    loaded.unwrap().0.unwrap();
    assert!(PRECACHED.lock().unwrap().is_empty());
    night_vision::precache_tint();
    assert_eq!(std::mem::take(&mut *PRECACHED.lock().unwrap()), ["postprocess/new.vpost"]);
}

#[test]
fn map_tick_discards_old_chicken_tracking_and_cleanup_before_reused_handles_reach_update() {
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_TICK.store(22280, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
        crate::s2sdk::__s2sdk_RemoveEntity = Some(test_remove_entity);
    }

    let source = r#"{
    "chicken": {
        "spawn": {
            "per_player": 0
        }
    },
    "modes": [
        {
            "id": "map",
            "enabled": true,
            "name": "Map",
            "description": "Map lifecycle"
        }
    ]
}"#;
    let mut runtime = running_chicken_runtime(source, "map");
    runtime.preferences = Some(crate::preferences::Preferences::test_empty());
    let old_round = runtime.controller.generation();

    // This handle is already queued for ordinary same-map cleanup when the map identity changes.
    assert!(runtime.ordinary_chickens.entities.track(502, old_round));
    runtime.cleanup_ordinary_chickens();
    assert_eq!(runtime.ordinary_chickens.cleanup, [502]);
    // Other old-map chicken and blast identities are still live and independently tracked.
    assert!(runtime.track_chicken(old_round, 500));
    assert!(runtime.track_chicken_explosion(old_round, 501, 500));
    assert!(runtime.ordinary_chickens.entities.contains(500, old_round));
    assert!(runtime.ordinary_chickens.entities.is_chicken_explosion(501, old_round));

    TAKEOVER_TICK.store(0, Ordering::Relaxed);
    runtime.observe_tick(None, None);
    assert!(runtime.ordinary_chickens.entities.is_empty());
    assert!(runtime.ordinary_chickens.cleanup.is_empty());

    // The new map may allocate identical complete handles. Its entities must survive update's
    // normal cleanup-to-EngineAction path rather than inheriting an old map's deletion work.
    let new_round = runtime.controller.generation();
    assert!(runtime.ordinary_chickens.entities.track(500, new_round));
    assert!(runtime.ordinary_chickens.entities.track_explosion(501, new_round, 500));
    assert!(runtime.ordinary_chickens.entities.track(502, new_round));
    runtime.ordinary_chickens.ready = false;
    let actions = runtime.update();
    assert!(runtime.take_chicken_cleanup().is_empty());
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, EngineAction::Chicken(chickens::Action::Remove(handle)) if [500, 501, 502].contains(handle)))
    );
    for action in &actions {
        if let EngineAction::Chicken(chickens::Action::Remove(handle)) = action {
            crate::chicken_entities::remove(*handle);
        }
    }
    assert!(take_removed_entities().is_empty());
    assert!(runtime.ordinary_chickens.entities.contains(500, new_round));
    assert!(runtime.ordinary_chickens.entities.is_chicken_explosion(501, new_round));
    assert!(runtime.ordinary_chickens.entities.contains(502, new_round));

    // A same-map cleanup still queues and emits the expected removal action.
    let mut same_map = running_chicken_runtime(source, "map");
    same_map.ordinary_chickens.ready = false;
    let same_round = same_map.controller.generation();
    assert!(same_map.ordinary_chickens.entities.track(600, same_round));
    same_map.cleanup_ordinary_chickens();
    TAKEOVER_CHICKEN_TARGET.store(600, Ordering::Relaxed);
    TAKEOVER_TICK.store(22281, Ordering::Relaxed);
    let actions = same_map.update();
    assert!(actions.iter().any(|action| matches!(action, EngineAction::Chicken(chickens::Action::Remove(600)))));
    for action in &actions {
        if let EngineAction::Chicken(chickens::Action::Remove(handle)) = action {
            crate::chicken_entities::remove(*handle);
        }
    }
    assert_eq!(take_removed_entities(), [600]);

    crate::CHICKEN_DAMAGE_ACTIVE.store(false, Ordering::Release);
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn runtime_localizes_chat_console_center_delayed_welcome_and_private_wire_for_current_connection() {
    use std::sync::atomic::Ordering;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_TICK.store(22280, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
    }
    install_output_imports();

    let source = runtime_config("before");
    let mut runtime = running_chicken_runtime(&source, "before");
    runtime.texts = text_bundle(
        "<旧模式>",
        "<Old Mode>",
        "旧帮助",
        "Old help",
        "欢迎旧版{version}",
        "Old welcome {version}",
    );
    runtime.texts.validate_v2_config(runtime.controller.config().unwrap()).unwrap();

    runtime.team_match = None;
    assert_eq!(runtime.team_match_text(2), "waiting");
    runtime.team_match = Some(funrounds_core::TeamDeathmatch::start(10.0, 60.0).unwrap());
    GAME_TIME_BITS.store(12.0f32.to_bits(), Ordering::Relaxed);
    assert_eq!(runtime.team_match_text(2), "0:0 (58s)");

    runtime.broadcast("menu.help.title", &[]);
    let chat = take_outputs();
    assert!(chat.contains(&CapturedOutput {
        channel: "chat",
        slot: 2,
        message: "Old help".into()
    }));
    assert!(chat.contains(&CapturedOutput {
        channel: "chat",
        slot: 5,
        message: "旧帮助".into()
    }));
    // Unknown client language falls back to the server default.
    assert!(chat.contains(&CapturedOutput {
        channel: "chat",
        slot: 7,
        message: "旧帮助".into()
    }));

    // A queued welcome resolves language when it is delivered, not when the connection queued it.
    let identity = runtime.players.connection_identity(2).unwrap();
    runtime.welcomes.push((identity, -1.0));
    SLOT_TWO_LANGUAGE.store(1, Ordering::Relaxed);
    runtime.send_welcomes();
    let welcome = take_outputs();
    assert_eq!(welcome.len(), 1);
    assert_eq!(welcome[0].slot, 2);
    assert!(welcome[0].message.contains("欢迎旧版"));
    assert_eq!(runtime.text(2, "menu.help.title", &[]), "旧帮助");

    // A stale queued identity must not message a new occupant of the same slot.
    runtime.welcomes.push((identity, -1.0));
    runtime.players.disconnect(2);
    assert!(runtime.players.connect(2));
    runtime.controllers.insert(2, 102);
    runtime.spawn(2, 2, true);
    runtime.send_welcomes();
    assert!(take_outputs().is_empty());

    // Queue a valid, disk-backed candidate. Active text and mode remain untouched until
    // select_round consumes the paired controller/text candidates.
    let root = std::env::temp_dir().join(format!("funrounds-runtime-i18n-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let config_path = root.join("funrounds.jsonc");
    let i18n_path = root.join("i18n");
    let fragment_dir = root.join("modes");
    std::fs::create_dir(&fragment_dir).unwrap();
    let fragment = fragment_dir.join("2-after.jsonc");
    let after = runtime_config("after").replace(
        r#""description_key": "mode.description""#,
        r#""description_key": "mode.description",
            "world": {
                "round_bgm_cue": "funrounds.flavor.knife_round_start",
                "boss_evolution": {"boss_pool":[{"inline":{"mechanisms":{"grapple":{}}}}]}
            }"#,
    );
    let rows = &after[after.find('[').unwrap()..=after.rfind(']').unwrap()];
    std::fs::write(&fragment, rows).unwrap();
    const LISTENER_CONFIG: &str = r#""schema_version": 2,
        "warmup":{"world":{"grenade_guidance":{}}}"#;
    std::fs::write(&config_path, format!("{{{LISTENER_CONFIG}}}")).unwrap();
    write_catalogs(&i18n_path, &runtime.texts);
    runtime.config_path = config_path.clone();
    runtime.i18n_path = i18n_path.clone();
    assert!(runtime.command(crate::commands::Command::Reload, -1).is_ok());
    assert!(!runtime.listener_demand.grenade_guidance && !runtime.wants_use_target_hook());
    assert_eq!(runtime.controller.current_mode().unwrap().id, "before");
    assert_eq!(runtime.texts.render("en", "menu.help.title", &[]).unwrap(), "Old help");
    assert_eq!(runtime.controller.pending_config().unwrap().modes[0].id, "after");
    assert_eq!(
        runtime.pending_texts.as_ref().unwrap().render("en", "menu.help.title", &[]).unwrap(),
        "New help"
    );

    // Discover an added locale and remove English without losing mode loading or per-key fallback.
    let custom_default_source = format!(r#"{{"i18n":{{"default_language":"ja"}},{LISTENER_CONFIG}}}"#);
    std::fs::write(&config_path, custom_default_source).unwrap();
    std::fs::rename(i18n_path.join("en.jsonc"), i18n_path.join("ja.jsonc")).unwrap();
    std::fs::write(i18n_path.join("README.txt"), "ignored").unwrap();
    std::fs::create_dir(i18n_path.join("backup.jsonc")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("missing.jsonc", i18n_path.join("broken.jsonc")).unwrap();
    let candidate = funrounds_core::v2::Config::load(&config_path).unwrap();
    let startup = crate::i18n::load(&i18n_path, "ja", false, Some(&candidate)).unwrap();
    startup.validate_v2_config(&candidate).unwrap();
    assert_eq!(startup.render("ja", "mode.name", &[]).unwrap(), "<New Mode>");
    #[cfg(unix)]
    {
        assert!(runtime.command(crate::commands::Command::Reload, -1).unwrap_err().contains("broken.jsonc"));
        assert_eq!(runtime.pending_texts.as_ref().unwrap().default_language(), "zh-CN");
        std::fs::remove_file(i18n_path.join("broken.jsonc")).unwrap();
    }
    assert!(runtime.command(crate::commands::Command::Reload, -1).is_ok());
    assert_eq!(runtime.pending_texts.as_ref().unwrap().default_language(), "ja");
    assert_eq!(runtime.texts.default_language(), "zh-CN");
    assert_eq!(
        runtime.pending_texts.as_ref().unwrap().render("en", "menu.help.title", &[]).unwrap(),
        "New help"
    );

    std::fs::write(&fragment, r#"[{"id":"broken"}]"#).unwrap();
    assert!(runtime.command(crate::commands::Command::Reload, -1).is_err());
    assert_eq!(runtime.controller.pending_config().unwrap().modes[0].id, "after");
    assert_eq!(
        runtime.pending_texts.as_ref().unwrap().render("en", "menu.help.title", &[]).unwrap(),
        "New help"
    );

    std::fs::write(&fragment, rows).unwrap();
    std::fs::write(i18n_path.join("ja.jsonc"), r#"{"messages": {"welcome": "wrong {placeholder}"}}"#).unwrap();
    assert!(runtime.command(crate::commands::Command::Reload, -1).is_err());
    assert_eq!(runtime.controller.pending_config().unwrap().modes[0].id, "after");
    assert_eq!(
        runtime.pending_texts.as_ref().unwrap().render("en", "menu.help.title", &[]).unwrap(),
        "New help"
    );
    assert!(!runtime.listener_demand.grenade_guidance && !runtime.wants_use_target_hook());

    take_outputs();
    runtime.effects_ready = true;
    let mut capabilities = runtime.controller.capabilities();
    capabilities.bomb_timing = true;
    capabilities.boss_evolution = true;
    capabilities.random_damage = true;
    capabilities.grapple = true;
    runtime.controller.set_capabilities(capabilities);
    let next = runtime.controller.round_key(2);
    assert!(runtime.select_round(next, false, true));
    assert_eq!(runtime.controller.current_mode().unwrap().id, "after");
    assert_eq!(runtime.texts.default_language(), "ja");
    assert!(runtime.pending_texts.is_none());
    assert!(runtime.listener_demand.grenade_guidance && runtime.wants_use_target_hook());
    take_outputs();
    runtime.pending.clear();
    runtime.prestarted_round = Some(next);
    SLOT_TWO_LANGUAGE.store(2, Ordering::Relaxed);
    runtime.event("round_start", 0);
    let start = take_outputs();
    assert!(start.iter().any(|line| line.slot == 2 && line.channel == "chat" && line.message.contains("<New Mode>")));
    assert!(start.iter().any(|line| line.slot == 2 && line.channel == "console" && line.message.contains("New Mode")));
    assert_eq!(runtime.pending_round_bgm.as_deref(), Some("funrounds.flavor.knife_round_start"));
    assert!(!runtime.hud_running());
    assert!(!runtime.hud.due(12.0, false));
    runtime.refresh_hud();
    assert!(take_outputs().is_empty());
    assert!(runtime.controller.freeze_end(next));
    SLOT_TWO_LANGUAGE.store(2, Ordering::Relaxed);
    runtime.broadcast("mode.name", &[]);
    let mode_chat = take_outputs();
    assert!(
        mode_chat
            .iter()
            .any(|output| output.channel == "chat" && output.slot == 2 && output.message == "<New Mode>")
    );
    assert!(
        mode_chat
            .iter()
            .any(|output| output.channel == "chat" && output.slot == 5 && output.message == "旧模式")
    );
    assert_eq!(runtime.text(2, "menu.help.title", &[]), "New help");
    assert_eq!(runtime.text(5, "menu.help.title", &[]), "旧帮助");

    take_outputs();
    runtime.refresh_hud();
    assert_eq!(take_outputs(), [CapturedOutput {
        channel: "center",
        slot: 2,
        message: "Evolution 5s".into(),
    }]);

    // Removing both abilities takes effect only at the next accepted round boundary,
    // even when normal mode selection is suppressed.
    std::fs::remove_file(i18n_path.join("ja.jsonc")).unwrap();
    std::fs::remove_file(fragment).unwrap();
    std::fs::write(&config_path, runtime_config("plain")).unwrap();
    runtime.command(crate::commands::Command::Reload, -1).unwrap();
    assert!(!runtime.select_round(next, false, true));
    std::fs::write(&config_path, "invalid").unwrap();
    assert!(runtime.command(crate::commands::Command::Reload, -1).is_err());
    assert!(runtime.listener_demand.grenade_guidance && runtime.wants_use_target_hook());
    runtime.controller.set_enabled(false);
    assert!(runtime.select_round(runtime.controller.round_key(3), true, true));
    assert!(!runtime.listener_demand.grenade_guidance && !runtime.wants_use_target_hook());

    clear_output_imports();
    unsafe { clear_takeover_imports() };
    std::fs::remove_dir_all(root).unwrap();
}
