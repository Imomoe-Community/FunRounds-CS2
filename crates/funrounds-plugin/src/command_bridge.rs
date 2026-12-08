// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

pub(super) unsafe extern "C" fn on_chat(slot: i32, context: ConCommandContext, args: &Arr<Str>) -> ResultType {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() || slot < 0 {
            return ResultType::Continue;
        }
        if !s2sdk::IsClientInGame(slot) {
            // ClientCommand Pre still carries the real slot before SDK alias conversion.
            // Console context also describes client binds; only slot -1 is the server.
            let chat = context == ConCommandContext::Chat
                || args
                    .iter()
                    .next()
                    .is_some_and(|arg| arg.as_str().eq_ignore_ascii_case("say") || arg.as_str().eq_ignore_ascii_case("say_team"));
            if chat && !compat::server_fixes::external_owns(compat::server_fixes::CHAT) {
                logging::warning(
                    "commands",
                    i64::from(slot),
                    "pre_ingame_chat",
                    &format!("Blocked pre-ingame chat slot={slot}"),
                );
                return ResultType::Stop;
            }
            return ResultType::Continue;
        }
        let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
        if context == ConCommandContext::Console
            && let Some(cmd) = args.first()
            && choice_hud::has_passive_hud(slot)
            && unsafe { s2sdk::__s2sdk_GetClientMenu }.is_none_or(|get_menu| unsafe { get_menu(slot) } == 0)
        {
            let matched = RUNTIME
                .try_lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|rt| (rt.on_game_thread(), rt.choice_capture_triggers())))
                .is_some_and(|(on_thread, triggers)| on_thread && triggers.iter().any(|trigger| trigger.eq_ignore_ascii_case(cmd)));
            if matched {
                if choice_hud::toggle_passive_capture(slot, false) == choice_hud::CaptureToggleResult::BusyOtherHud
                    && let Some(msg) = menu_text(slot, "choice.pick.busy")
                {
                    i18n::send_chat(slot, &msg);
                }
                return ResultType::Stop;
            }
        }
        let Some(command) = commands::parse_chat(&args, context == ConCommandContext::Chat) else {
            if let Some(raw_text) = commands::raw_chat_message(&args, context == ConCommandContext::Chat) {
                let belly = {
                    let guard = match RUNTIME.try_lock() {
                        Ok(guard) => guard,
                        Err(_) => return ResultType::Continue,
                    };
                    let Some(runtime) = guard.as_ref() else {
                        return ResultType::Continue;
                    };
                    assert!(runtime.on_game_thread(), "FunRounds chat is not on the game thread");
                    runtime.devour_belly_chat(slot, &raw_text).map(|(text, recipients)| {
                        recipients
                            .into_iter()
                            .map(|recipient| (recipient, runtime.render_devour_belly_chat(slot, recipient, &text)))
                            .collect::<Vec<_>>()
                    })
                };
                if let Some(messages) = belly {
                    for (recipient, rendered) in messages {
                        if !rendered.is_empty() {
                            i18n::send_chat(recipient, &rendered);
                        }
                    }
                    return ResultType::Stop;
                }
            }
            return ResultType::Continue;
        };
        let mut guard = match RUNTIME.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return ResultType::Continue,
            Err(TryLockError::Poisoned(_)) => {
                contain_failure("chat runtime poisoned");
                return ResultType::Handled;
            }
        };
        let Some(runtime) = guard.as_mut() else { return ResultType::Continue };
        assert!(runtime.on_game_thread(), "FunRounds chat is not on the game thread");
        if matches!(command.parsed, Ok(commands::Command::Menu)) {
            let enabled = runtime.chat_commands_enabled();
            drop(guard);
            if !enabled && !menu::has_admin_access(slot) {
                return ResultType::Continue;
            }
            if let Some(message) = menu::open_for_slot(slot)
                && !message.is_empty()
            {
                i18n::send_chat(slot, &message);
            }
            return ResultType::Handled;
        }
        if !runtime.chat_commands_enabled() {
            return ResultType::Continue;
        }
        if let Ok(commands::Command::Pick(pick)) = command.parsed {
            let outcome = runtime.pick_choice_command(slot, pick);
            drop(guard);
            handle_pick_outcome(slot, context, true, outcome);
            return ResultType::Stop;
        }
        let run = command.dispatch(|command| command.authorize(slot), |command| runtime.command(command, slot));
        let message = command_message(runtime, slot, None, run);
        drop(guard);
        if !message.is_empty() {
            i18n::send_chat(slot, &message);
        }
        ResultType::Handled
    }))
    .unwrap_or_else(|_| {
        contain_failure("chat callback panic contained");
        ResultType::Handled
    })
}

pub(super) fn register_commands() -> Result<(), Box<dyn Error>> {
    for (index, name) in commands::NAMES.iter().enumerate() {
        if !s2sdk::AddConsoleCommand(
            &Str::from_str(name),
            &Str::from_str("FunRounds"),
            if commands::client_executable(name) {
                ConVarFlag::ClientCanExecute
            } else {
                ConVarFlag::None
            },
            on_command,
            HookMode::Pre,
        ) {
            return Err(format!("FunRounds: cannot register {name}").into());
        }
        COMMANDS.fetch_or(1 << index, Ordering::Release);
    }
    Ok(())
}

pub(super) fn reply_to_command(slot: i32, context: ConCommandContext, line_reply: bool, message: &str) {
    if slot >= 0 && context == ConCommandContext::Chat {
        i18n::send_chat(slot, message);
        return;
    }
    let message = i18n::plain_text(message);
    let reply = |part| s2sdk::ReplyToCommand(context, slot, &Str::from_str(part));
    if line_reply {
        commands::line_reply_parts(&message).for_each(reply);
    } else {
        i18n::console_parts(&message).for_each(reply);
    }
}

pub(super) fn audit_actor_with_account(runtime: &runtime::Runtime, slot: i32, account: Option<u64>) -> String {
    if slot == -1 {
        "actor=server_console".to_owned()
    } else if let Some(account) = account {
        format!("actor=steamid64:{account} slot={slot}")
    } else if let Some(connection) = runtime.command_connection_id(slot) {
        format!("actor=connection slot={slot} connection_id={connection}")
    } else {
        format!("actor=connection slot={slot}")
    }
}

pub(super) fn audit_actor(runtime: &runtime::Runtime, slot: i32) -> String {
    audit_actor_with_account(runtime, slot, (slot >= 0).then(|| preferences::authenticated_id(slot)).flatten())
}

pub(super) fn command_message(runtime: &mut runtime::Runtime, slot: i32, audit_actor: Option<String>, run: commands::CommandRun) -> String {
    if let Some(record) = run.record {
        if record.admin {
            let actor = audit_actor.expect("management invocation captured its actor");
            let mut message = format!("{actor} command={:?} result={}", record.command, record.outcome);
            if let Some(reason) = record.reason {
                message.push_str(&format!(" reason={reason}"));
            }
            if let Some(id) = record.mode_id {
                message.push_str(&format!(" mode_id={id:?}"));
            }
            logging::audit(&message);
        } else {
            let reason = record.reason.expect("personal command logs are failures");
            runtime.record_fault(fault::Fault::operation_for_slot(
                record.command,
                slot,
                format!("Personal command failed result={} reason={reason}", record.outcome),
            ));
        }
    }

    run.reply.unwrap_or_else(|failure| {
        let error = match failure {
            commands::CommandFailure::Invalid(key) | commands::CommandFailure::Denied(key) => runtime.text(slot, key, &[]),
            commands::CommandFailure::Failed(error) => error,
        };
        let error = i18n::plain_text(&error);
        runtime.text(slot, "feedback.error", &[("error", &error)])
    })
}

pub(crate) fn menu_text(slot: i32, key: &'static str) -> Option<String> {
    let guard = match RUNTIME.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return None,
        Err(TryLockError::Poisoned(_)) => {
            contain_failure("menu text runtime poisoned");
            return None;
        }
    };
    let runtime = guard.as_ref()?;
    assert!(runtime.on_game_thread(), "FunRounds menu text is not on the game thread");
    Some(runtime.text(slot, key, &[]))
}

pub(crate) fn menu_info_text(slot: i32) -> Option<String> {
    let guard = match RUNTIME.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return None,
        Err(TryLockError::Poisoned(_)) => {
            contain_failure("menu info runtime poisoned");
            return None;
        }
    };
    let runtime = guard.as_ref()?;
    assert!(runtime.on_game_thread(), "FunRounds menu info is not on the game thread");
    runtime.info_text(slot).ok()
}

pub(crate) fn menu_snapshot(slot: i32, include_admin_next: bool, include_admin: bool) -> Option<menu::Snapshot> {
    let account = preferences::authenticated_id(slot);
    let mut guard = match RUNTIME.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return None,
        Err(TryLockError::Poisoned(_)) => {
            contain_failure("menu snapshot runtime poisoned");
            return None;
        }
    };
    let runtime = guard.as_mut()?;
    assert!(runtime.on_game_thread(), "FunRounds menu snapshot is not on the game thread");
    Some(runtime.menu_snapshot(slot, account, include_admin_next, include_admin))
}

pub(crate) fn run_menu_command(slot: i32, command: commands::Command) -> Option<String> {
    let authorized = command.authorize(slot);
    let invocation = commands::Invocation::from_command(command);
    let account = invocation
        .is_management()
        .then(|| (slot >= 0).then(|| preferences::authenticated_id(slot)).flatten())
        .flatten();
    let (message, sync_touch) = {
        let mut guard = match RUNTIME.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return None,
            Err(TryLockError::Poisoned(_)) => {
                contain_failure("menu command runtime poisoned");
                return None;
            }
        };
        let runtime = guard.as_mut()?;
        assert!(runtime.on_game_thread(), "FunRounds menu command is not on the game thread");
        let actor = invocation.is_management().then(|| audit_actor_with_account(runtime, slot, account));
        let run = invocation.dispatch(|_| authorized, |command| runtime.command(command, slot));
        let sync_touch = run.sync_touch;
        let message = command_message(runtime, slot, actor, run);
        if sync_touch {
            sync_chicken_follow_blocking(runtime);
            legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
        }
        (message, sync_touch)
    };
    if sync_touch {
        sync_hostage_rescue_touch();
    }
    (!message.is_empty()).then_some(message)
}

pub(super) fn handle_pick_outcome(slot: i32, context: ConCommandContext, chat: bool, outcome: Result<bool, String>) {
    let key = match outcome {
        Ok(true) => match choice_hud::toggle_passive_capture(slot, true) {
            choice_hud::CaptureToggleResult::Acquired | choice_hud::CaptureToggleResult::NotOpen => return,
            choice_hud::CaptureToggleResult::BusyOtherHud => "choice.pick.busy",
            choice_hud::CaptureToggleResult::Unavailable | choice_hud::CaptureToggleResult::Released => "choice.pick.unavailable",
        },
        Ok(false) => return,
        Err(message) => {
            if chat {
                i18n::send_chat(slot, &message);
            } else {
                reply_to_command(slot, context, false, &message);
            }
            return;
        }
    };
    if let Some(message) = menu_text(slot, key) {
        if chat {
            i18n::send_chat(slot, &message);
        } else {
            reply_to_command(slot, context, false, &message);
        }
    }
}

pub(super) unsafe extern "C" fn on_command(slot: i32, context: ConCommandContext, args: &Arr<Str>) -> ResultType {
    let invoke = || -> Result<(), Box<dyn Error>> {
        if !callbacks_active() {
            return Ok(());
        }
        let mut guard = match RUNTIME.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => {
                logging::warning("commands", i64::from(slot), "runtime_busy", "FunRounds command skipped: runtime busy");
                return Ok(());
            }
            Err(TryLockError::Poisoned(_)) => return Err("FunRounds: command runtime poisoned".into()),
        };
        let runtime = guard.as_mut().ok_or("FunRounds: runtime unavailable")?;
        if !runtime.on_game_thread() {
            return Err("FunRounds: command is not on the game thread".into());
        }
        let invocation = commands::Invocation::console(args.iter().map(Str::as_str));
        if matches!(invocation.parsed, Ok(commands::Command::Menu)) {
            drop(guard);
            if let Some(message) = menu::open_for_slot(slot)
                && !message.is_empty()
            {
                reply_to_command(slot, context, false, &message);
            }
            return Ok(());
        }
        if let Ok(commands::Command::Pick(pick)) = invocation.parsed {
            let outcome = runtime.pick_choice_command(slot, pick);
            drop(guard);
            handle_pick_outcome(slot, context, false, outcome);
            return Ok(());
        }
        let actor = invocation.is_management().then(|| audit_actor(runtime, slot));
        let run = invocation.dispatch(|command| command.authorize(slot), |command| runtime.command(command, slot));
        let (sync_touch, line_reply) = (run.sync_touch, run.line_reply);
        let message = command_message(runtime, slot, actor, run);
        if sync_touch {
            sync_chicken_follow_blocking(runtime);
            legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
        }
        drop(guard);
        if sync_touch {
            sync_hostage_rescue_touch();
        }
        reply_to_command(slot, context, line_reply, &message);
        Ok(())
    };
    let result = catch_unwind(AssertUnwindSafe(invoke));
    if !matches!(result, Ok(Ok(()))) {
        contain_failure("command callback failed");
    }
    ResultType::Handled
}
