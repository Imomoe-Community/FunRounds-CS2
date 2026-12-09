// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{choice_hud::Pick, preferences::Knock};
use funrounds_core::NextMode;

pub const NAMES: &[&str] = &[
    "fr_status",
    "fr_list",
    "fr_next",
    "fr_reload",
    "fr_enable",
    "fr_info",
    "fr_knock",
    "fr_c4",
    "fr_suicide",
    "fr_nvg",
    "fr_chicken",
    "fr_healthshot",
    "fr_menu",
    "fr_pick",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    List,
    ListNext,
    Next(NextMode),
    Reload,
    Enable(bool),
    Info,
    C4,
    Suicide,
    Chicken,
    Healthshot,
    NightVision,
    Knock(Option<Knock>),
    Menu,
    Pick(Option<Pick>),
}

pub(crate) struct Invocation {
    pub(super) name: &'static str,
    pub(crate) parsed: Result<Command, &'static str>,
}

#[derive(Debug)]
pub(crate) enum CommandFailure {
    Invalid(&'static str),
    Denied(&'static str),
    Failed(String),
}

pub(crate) struct CommandRecord {
    pub admin: bool,
    pub command: &'static str,
    pub outcome: &'static str,
    pub reason: Option<&'static str>,
    pub mode_id: Option<String>,
}

pub(crate) struct CommandRun {
    pub reply: Result<String, CommandFailure>,
    pub record: Option<CommandRecord>,
    pub sync_touch: bool,
    pub line_reply: bool,
}

impl Invocation {
    pub(crate) fn console<'a>(args: impl IntoIterator<Item = &'a str>) -> Self {
        let mut args = args.into_iter();
        let typed = args.next().unwrap_or_default();
        let name = NAMES
            .iter()
            .copied()
            .find(|name| typed.eq_ignore_ascii_case(name))
            .unwrap_or("unrecognized");
        Self::named(name, args)
    }

    fn named<'a>(name: &'static str, args: impl Iterator<Item = &'a str>) -> Self {
        Self {
            name,
            parsed: Command::parse(&std::iter::once(name).chain(args).collect::<Vec<_>>()),
        }
    }

    pub(crate) fn from_command(command: Command) -> Self {
        let name = match &command {
            Command::Status => "fr_status",
            Command::List | Command::ListNext => "fr_list",
            Command::Next(_) => "fr_next",
            Command::Reload => "fr_reload",
            Command::Enable(_) => "fr_enable",
            Command::Info => "fr_info",
            Command::C4 => "fr_c4",
            Command::Suicide => "fr_suicide",
            Command::Chicken => "fr_chicken",
            Command::Healthshot => "fr_healthshot",
            Command::NightVision => "fr_nvg",
            Command::Knock(_) => "fr_knock",
            Command::Menu => "fr_menu",
            Command::Pick(_) => "fr_pick",
        };
        Self { name, parsed: Ok(command) }
    }

    pub(crate) fn is_management(&self) -> bool {
        matches!(self.name, "fr_status" | "fr_list" | "fr_reload" | "fr_enable" | "fr_next")
    }

    pub(crate) fn dispatch(
        self,
        authorize: impl FnOnce(&Command) -> Result<(), &'static str>,
        execute: impl FnOnce(Command) -> Result<String, String>,
    ) -> CommandRun {
        let admin = self.is_management();
        let line_reply = matches!(self.parsed, Ok(Command::Status | Command::List | Command::ListNext));
        let mut command = self.name;
        let mut mode_id = None;
        let mut sync_touch = false;
        let reply = self.parsed.map_err(CommandFailure::Invalid).and_then(|parsed| {
            command = match &parsed {
                Command::ListNext => "fr_list next",
                Command::Next(NextMode::Random) => "fr_next random",
                Command::Next(NextMode::Id(_)) => "fr_next id",
                Command::Enable(true) => "fr_enable 1",
                Command::Enable(false) => "fr_enable 0",
                _ => command,
            };
            authorize(&parsed).map_err(CommandFailure::Denied)?;
            sync_touch = matches!(parsed, Command::Enable(_));
            if let Command::Next(NextMode::Id(id)) = &parsed {
                mode_id = Some(id.clone());
            }
            execute(parsed).map_err(CommandFailure::Failed)
        });
        let (outcome, reason) = match &reply {
            Ok(_) => ("ok", None),
            Err(CommandFailure::Invalid(key)) => ("invalid", Some(*key)),
            Err(CommandFailure::Denied(key)) => ("denied", Some(*key)),
            Err(CommandFailure::Failed(_)) => ("failed", Some("operation_failed")),
        };
        let record = (admin || reply.is_err()).then(|| CommandRecord {
            admin,
            command,
            outcome,
            reason,
            // Successful selection has validated this ID against the configuration.
            mode_id: if reply.is_ok() { mode_id } else { None },
        });
        CommandRun {
            reply,
            record,
            sync_touch,
            line_reply,
        }
    }
}

impl Command {
    pub fn parse(args: &[&str]) -> Result<Self, &'static str> {
        match args {
            ["fr_c4"] => Ok(Self::C4),
            ["fr_suicide"] => Ok(Self::Suicide),
            ["fr_chicken"] => Ok(Self::Chicken),
            ["fr_healthshot"] => Ok(Self::Healthshot),
            ["fr_nvg"] => Ok(Self::NightVision),
            ["fr_menu"] => Ok(Self::Menu),
            ["fr_status"] => Ok(Self::Status),
            ["fr_list"] => Ok(Self::List),
            ["fr_list", "next"] => Ok(Self::ListNext),
            ["fr_info"] => Ok(Self::Info),
            ["fr_knock"] => Ok(Self::Knock(None)),
            ["fr_knock", "0"] => Ok(Self::Knock(Some(Knock::Off))),
            ["fr_knock", "1"] => Ok(Self::Knock(Some(Knock::Always))),
            ["fr_knock", "2"] => Ok(Self::Knock(Some(Knock::Airborne))),
            ["fr_reload"] => Ok(Self::Reload),
            ["fr_enable", "0"] => Ok(Self::Enable(false)),
            ["fr_enable", "1"] => Ok(Self::Enable(true)),
            ["fr_next", "id", id] if !id.is_empty() => Ok(Self::Next(NextMode::Id((*id).into()))),
            ["fr_next", "random"] => Ok(Self::Next(NextMode::Random)),
            ["fr_next", id] if !id.is_empty() => Ok(Self::Next(NextMode::Id((*id).into()))),
            ["fr_pick"] => Ok(Self::Pick(None)),
            ["fr_pick", arg] => match arg.to_ascii_lowercase().as_str() {
                "1" => Ok(Self::Pick(Some(Pick::Card(0)))),
                "2" => Ok(Self::Pick(Some(Pick::Card(1)))),
                "3" => Ok(Self::Pick(Some(Pick::Card(2)))),
                "4" => Ok(Self::Pick(Some(Pick::Card(3)))),
                "random" | "skip" | "0" => Ok(Self::Pick(Some(Pick::Random))),
                _ => Err("command.usage.pick"),
            },
            ["fr_pick", ..] => Err("command.usage.pick"),
            ["fr_list", ..] => Err("command.usage.list"),
            ["fr_knock", ..] => Err("command.usage.knock"),
            ["fr_enable", ..] => Err("command.usage.enable"),
            ["fr_next", ..] => Err("command.usage.next"),
            _ => Err("command.usage"),
        }
    }

    pub fn permits_player(&self) -> bool {
        matches!(
            self,
            Self::Info
                | Self::Knock(_)
                | Self::C4
                | Self::Suicide
                | Self::Chicken
                | Self::Healthshot
                | Self::NightVision
                | Self::Menu
                | Self::Pick(_)
        )
    }

    pub(crate) fn admin_permission(&self) -> Option<&'static str> {
        match self {
            Self::Next(_) => Some("funrounds.admin.next"),
            Self::Reload => Some("funrounds.admin.reload"),
            Self::Enable(_) => Some("funrounds.admin.enable"),
            _ => None,
        }
    }

    pub(crate) fn authorize(&self, slot: i32) -> Result<(), &'static str> {
        if slot == -1 || self.permits_player() {
            return Ok(());
        }
        crate::permissions::authorize(slot, self.admin_permission().ok_or("command.server_only")?)
    }
}

pub fn client_executable(name: &str) -> bool {
    matches!(
        name,
        "fr_info"
            | "fr_knock"
            | "fr_c4"
            | "fr_suicide"
            | "fr_chicken"
            | "fr_healthshot"
            | "fr_nvg"
            | "fr_menu"
            | "fr_pick"
            | "fr_next"
            | "fr_reload"
            | "fr_enable"
    )
}

pub fn line_reply_parts(message: &str) -> impl Iterator<Item = &str> {
    // The recovery fixture exposed native single-reply truncation at 2047 bytes.
    message.lines().flat_map(|mut line| {
        std::iter::from_fn(move || {
            if line.is_empty() {
                return None;
            }
            let mut end = line.floor_char_boundary(1024.min(line.len()));
            if end < line.len()
                && let Some(separator) = line[..end].rfind(';')
            {
                end = separator + 1;
            }
            let (part, remaining) = line.split_at(end);
            line = remaining;
            Some(part)
        })
    })
}

pub(crate) fn raw_chat_message(args: &[String], chat_context: bool) -> Option<String> {
    if chat_context {
        Some(args.join(" "))
    } else if matches!(args.first().map(String::as_str), Some("say" | "say_team")) {
        Some(args[1..].join(" ").trim_matches('"').to_owned())
    } else {
        None
    }
}

pub(crate) fn parse_chat(args: &[String], chat_context: bool) -> Option<Invocation> {
    let text = raw_chat_message(args, chat_context)?;
    let mut words = text.split_whitespace();
    let name = match (chat_context, words.next()?) {
        (true, "info") | (false, "!info") => "fr_info",
        (true, "c4") | (false, "!c4") => "fr_c4",
        (true, "suicide") | (false, "!suicide") => "fr_suicide",
        (true, "chicken") | (false, "!chicken") => "fr_chicken",
        (true, "healthshot") | (false, "!healthshot") => "fr_healthshot",
        (true, "nvg") | (false, "!nvg") => "fr_nvg",
        (true, "knock") | (false, "!knock") => "fr_knock",
        (true, "fr") | (false, "!fr") => "fr_menu",
        (true, "pick") | (false, "!pick") => "fr_pick",
        _ => return None,
    };
    Some(Invocation::named(name, words))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_chat(args: &[String], chat_context: bool) -> Option<Result<Command, &'static str>> {
        super::parse_chat(args, chat_context).map(|invocation| invocation.parsed)
    }

    #[test]
    fn repeated_management_queries_each_have_their_own_record_and_keep_the_command_reply() {
        for (name, reply) in [("fr_list", "mode-one eligibility=eligible"), ("Fr_LiSt", "mode-two eligibility=eligible")] {
            let run = Invocation::console([name, "next"]).dispatch(
                |command| command.authorize(-1),
                |command| {
                    assert_eq!(command, Command::ListNext);
                    Ok(reply.to_owned())
                },
            );
            assert_eq!(run.reply.unwrap(), reply);
            assert!(run.line_reply);
            let record = run.record.expect("each invocation must be recorded");
            assert!(record.admin);
            assert_eq!(record.command, "fr_list next");
            assert_eq!((record.outcome, record.reason, record.mode_id), ("ok", None, None));
        }
    }

    #[test]
    fn records_rejected_management_requests_without_copying_untrusted_arguments() {
        let denied = Invocation::console(["FR_STATUS"]).dispatch(
            |command| command.authorize(3),
            |_| unreachable!("a server-only query must not be executed for a player"),
        );
        assert!(matches!(denied.reply, Err(CommandFailure::Denied("command.server_only"))));
        let denied = denied.record.expect("denied attempt must be recorded");
        assert!(denied.admin);
        assert_eq!(
            (denied.command, denied.outcome, denied.reason),
            ("fr_status", "denied", Some("command.server_only"))
        );

        let invalid = Invocation::console(["fr_enable", "arbitrary private input"]).dispatch(
            |_| unreachable!("invalid input must not be authorized"),
            |_| unreachable!("invalid input must not be executed"),
        );
        let invalid = invalid.record.expect("invalid attempt must be recorded");
        assert_eq!((invalid.command, invalid.outcome, invalid.mode_id), ("fr_enable", "invalid", None));

        let failed = Invocation::console(["fr_next", "arbitrary private input"]).dispatch(
            |command| command.authorize(-1),
            |_| Err("server reply might mention a typed ID or config detail".into()),
        );
        let failed = failed.record.unwrap();
        assert_eq!((failed.command, failed.outcome, failed.mode_id), ("fr_next id", "failed", None));

        let selected = Invocation::console(["Fr_NeXt", "id", "MiXeD-mode"]).dispatch(
            |command| command.authorize(-1),
            |command| {
                assert_eq!(command, Command::Next(NextMode::Id("MiXeD-mode".into())));
                Ok("Mode selected".into())
            },
        );
        assert_eq!(selected.record.unwrap().mode_id.as_deref(), Some("MiXeD-mode"));
    }

    #[test]
    fn personal_commands_report_failures_but_do_not_record_successes() {
        let args = ["say".into(), "!knock 1".into()];
        let success = super::parse_chat(&args, false).unwrap().dispatch(
            |command| command.authorize(4),
            |command| {
                assert_eq!(command, Command::Knock(Some(Knock::Always)));
                Ok("preference set".into())
            },
        );
        assert_eq!(success.reply.unwrap(), "preference set");
        assert!(success.record.is_none());

        let failed = Invocation::console(["fr_nvg"]).dispatch(|command| command.authorize(4), |_| Err("localized player reply".into()));
        assert!(matches!(&failed.reply, Err(CommandFailure::Failed(reply)) if reply == "localized player reply"));
        let record = failed.record.unwrap();
        assert!(!record.admin);
        assert_eq!(
            (record.command, record.outcome, record.reason),
            ("fr_nvg", "failed", Some("operation_failed"))
        );
    }

    #[test]
    fn c4_and_suicide_are_distinct_player_entries_with_exact_arguments() {
        for (name, expected) in [("fr_c4", Command::C4), ("fr_suicide", Command::Suicide)] {
            assert_eq!(Command::parse(&[name]).as_ref(), Ok(&expected));
            assert!(client_executable(name));
            assert!(Command::parse(&[name]).unwrap().permits_player());
            assert!(Command::parse(&[name, "0"]).is_err());
        }
        assert_eq!(parse_chat(&["say".into(), "!c4".into()], false), Some(Ok(Command::C4)));
        assert_eq!(parse_chat(&["suicide".into()], true), Some(Ok(Command::Suicide)));
    }

    #[test]
    fn chicken_purchase_is_a_player_command_with_console_and_chat_aliases() {
        assert_eq!(Command::parse(&["fr_chicken"]), Ok(Command::Chicken));
        assert!(Command::Chicken.permits_player());
        assert!(client_executable("fr_chicken"));
        assert_eq!(parse_chat(&["say".into(), "!chicken".into()], false), Some(Ok(Command::Chicken)));
        assert_eq!(parse_chat(&["chicken".into()], true), Some(Ok(Command::Chicken)));
        assert!(Command::parse(&["fr_chicken", "1"]).is_err());
    }

    #[test]
    fn healthshot_purchase_is_a_player_command_with_console_and_chat_aliases() {
        assert_eq!(Command::parse(&["fr_healthshot"]), Ok(Command::Healthshot));
        assert!(Command::Healthshot.permits_player());
        assert!(client_executable("fr_healthshot"));
        assert_eq!(parse_chat(&["say".into(), "!healthshot".into()], false), Some(Ok(Command::Healthshot)));
        assert_eq!(parse_chat(&["healthshot".into()], true), Some(Ok(Command::Healthshot)));
        assert!(Command::parse(&["fr_healthshot", "1"]).is_err());
    }

    #[test]
    fn nvg_is_a_player_command_with_console_and_chat_aliases() {
        assert_eq!(Command::parse(&["fr_nvg"]), Ok(Command::NightVision));
        assert!(Command::NightVision.permits_player());
        assert!(client_executable("fr_nvg"));
        assert_eq!(parse_chat(&["say".into(), "!nvg".into()], false), Some(Ok(Command::NightVision)));
        assert_eq!(parse_chat(&["nvg".into()], true), Some(Ok(Command::NightVision)));
        assert!(Command::parse(&["fr_nvg", "1"]).is_err());
    }

    #[test]
    fn status_replies_keep_all_long_unicode_diagnostics_without_native_truncation() {
        let message = format!(
            "faults=Global:[{}];Mechanism(Blue):[{}]",
            "恢复错误".repeat(500),
            "write failed;".repeat(200)
        );
        let parts = line_reply_parts(&message).collect::<Vec<_>>();
        assert!(parts.len() > 2);
        assert!(parts.iter().all(|part| !part.is_empty() && part.len() <= 1024));
        assert_eq!(parts.concat(), message);
        assert_eq!(
            line_reply_parts("recovery=Stopped\nfaults=Global:[failure]\nexcluded=85:[classic]").collect::<Vec<_>>(),
            ["recovery=Stopped", "faults=Global:[failure]", "excluded=85:[classic]",]
        );
    }

    #[test]
    fn info_and_knock_validate_arguments_and_ignore_unrelated_chat() {
        let args = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(parse_chat(&args(&["info"]), true), Some(Ok(Command::Info)));
        assert_eq!(parse_chat(&args(&["say", "!info"]), false), Some(Ok(Command::Info)));
        assert_eq!(
            parse_chat(&args(&["say_team", "!knock 0"]), false),
            Some(Ok(Command::Knock(Some(Knock::Off))))
        );
        assert_eq!(parse_chat(&args(&["knock"]), true), Some(Ok(Command::Knock(None))));
        for words in [vec!["say", "hello"], vec!["say", "!fr_enable 0"], vec!["fr_enable", "0"], vec!["frinfo"]] {
            assert!(parse_chat(&args(&words), false).is_none());
        }
        for words in [vec!["fr_info"], vec!["fr_reload"], vec!["knock;quit"]] {
            assert!(parse_chat(&args(&words), true).is_none());
        }
        assert!(parse_chat(&args(&["say", "!knock 1;quit"]), false).unwrap().is_err());
        assert!(client_executable("fr_knock"));
        assert!(Command::parse(&["fr_knock"]).unwrap().permits_player());
        assert!(!NAMES.contains(&"fr_help"));
        assert!(!client_executable("fr_help"));
        for words in [vec!["fr_knock", "3"], vec!["fr_knock", "1", "extra"], vec!["fr_help"]] {
            assert!(Command::parse(&words).is_err());
        }
        assert_eq!(Command::parse(&["fr_knock", "3"]), Err("command.usage.knock"));
        assert_eq!(Command::parse(&["fr_enable", "true"]), Err("command.usage.enable"));
        assert_eq!(Command::parse(&["fr_list", "extra"]), Err("command.usage.list"));
        assert_eq!(Command::parse(&["fr_next"]), Err("command.usage.next"));
        assert_eq!(Command::parse(&["fr_status", "extra"]), Err("command.usage"));
    }

    #[test]
    fn info_and_retired_aliases_are_handled_strictly() {
        assert_eq!(parse_chat(&["info".into()], true).unwrap().unwrap(), Command::Info);
        for say in ["say", "say_team"] {
            assert_eq!(parse_chat(&[say.into(), "\"!info\"".into()], false).unwrap().unwrap(), Command::Info);
            assert!(parse_chat(&[say.into(), "!info extra".into()], false).unwrap().is_err());
        }
        assert!(parse_chat(&["info".into()], false).is_none());
        for retired in ["help", "frhelp", "frinfo", "funrounds", "frmenu"] {
            assert!(parse_chat(&[retired.into()], true).is_none());
            for say in ["say", "say_team"] {
                assert!(parse_chat(&[say.into(), format!("!{retired}")], false).is_none());
            }
        }
    }

    #[test]
    fn management_commands_reject_ambiguous_arguments() {
        for args in [
            vec![],
            vec!["fr_enable"],
            vec!["fr_enable", "true"],
            vec!["fr_enable", "2"],
            vec!["fr_status", "extra"],
            vec!["fr_next", ""],
        ] {
            assert!(Command::parse(&args).is_err());
        }
        assert_eq!(Command::parse(&["fr_knock", "2"]), Ok(Command::Knock(Some(Knock::Airborne))));
        assert_eq!(Command::parse(&["fr_knock", "1"]), Ok(Command::Knock(Some(Knock::Always))));
        assert_eq!(Command::parse(&["fr_enable", "0"]), Ok(Command::Enable(false)));
        assert_eq!(Command::parse(&["fr_enable", "1"]), Ok(Command::Enable(true)));
        assert_eq!(Command::parse(&["fr_next", "random"]), Ok(Command::Next(NextMode::Random)));
        for id in ["random", "id", "custom"] {
            assert_eq!(Command::parse(&["fr_next", "id", id]), Ok(Command::Next(NextMode::Id(id.into()))));
        }
        assert_eq!(Command::parse(&["fr_next", "id"]), Ok(Command::Next(NextMode::Id("id".into()))));
        assert!(Command::parse(&["fr_next", "id", ""]).is_err());
        assert!(Command::parse(&["fr_next", "id", "random", "extra"]).is_err());
        assert_eq!(
            Command::parse(&["fr_next", "preset-knife-35"]),
            Ok(Command::Next(NextMode::Id("preset-knife-35".into())))
        );
    }

    #[test]
    fn only_the_three_mutating_admin_commands_have_a_client_permission_node() {
        assert!(Command::parse(&["fr_info"]).unwrap().permits_player());
        assert!(client_executable("fr_info"));
        for args in [vec!["fr_status"], vec!["fr_list"]] {
            assert!(!client_executable(args[0]));
            assert_eq!(Command::parse(&args).unwrap().authorize(2), Err("command.server_only"));
        }
        for (args, node) in [
            (vec!["fr_enable", "1"], "funrounds.admin.enable"),
            (vec!["fr_reload"], "funrounds.admin.reload"),
            (vec!["fr_next", "random"], "funrounds.admin.next"),
        ] {
            let command = Command::parse(&args).unwrap();
            assert!(client_executable(args[0]));
            assert_eq!(command.admin_permission(), Some(node));
            assert_eq!(command.authorize(-1), Ok(()));
        }
    }

    #[test]
    fn menu_command_and_chat_aliases_are_player_accessible() {
        assert_eq!(Command::parse(&["fr_menu"]), Ok(Command::Menu));
        assert!(Command::Menu.permits_player());
        assert!(client_executable("fr_menu"));
        assert!(Command::parse(&["fr_menu", "extra"]).is_err());
        assert_eq!(parse_chat(&["fr".into()], true), Some(Ok(Command::Menu)));
        for say in ["say", "say_team"] {
            assert_eq!(parse_chat(&[say.into(), "!fr".into()], false), Some(Ok(Command::Menu)));
            assert!(parse_chat(&[say.into(), "!fr extra".into()], false).unwrap().is_err());
        }
        assert!(parse_chat(&["fr".into()], false).is_none());
    }

    #[test]
    fn pick_command_and_chat_aliases_parse_capture_index_and_random() {
        assert_eq!(Command::parse(&["fr_pick"]), Ok(Command::Pick(None)));
        assert_eq!(Command::parse(&["fr_pick", "1"]), Ok(Command::Pick(Some(Pick::Card(0)))));
        assert_eq!(Command::parse(&["fr_pick", "4"]), Ok(Command::Pick(Some(Pick::Card(3)))));
        assert_eq!(Command::parse(&["fr_pick", "random"]), Ok(Command::Pick(Some(Pick::Random))));
        assert_eq!(Command::parse(&["fr_pick", "skip"]), Ok(Command::Pick(Some(Pick::Random))));
        assert!(Command::parse(&["fr_pick", "5"]).is_err());
        assert!(Command::parse(&["fr_pick", "1", "extra"]).is_err());
        assert!(Command::Pick(None).permits_player());
        assert!(client_executable("fr_pick"));

        assert_eq!(parse_chat(&["pick".into()], true), Some(Ok(Command::Pick(None))));
        for say in ["say", "say_team"] {
            assert_eq!(parse_chat(&[say.into(), "!pick".into()], false), Some(Ok(Command::Pick(None))));
            assert_eq!(
                parse_chat(&[say.into(), "!pick 2".into()], false),
                Some(Ok(Command::Pick(Some(Pick::Card(1)))))
            );
            assert!(parse_chat(&[say.into(), "!pick 9".into()], false).unwrap().is_err());
        }
    }
}
