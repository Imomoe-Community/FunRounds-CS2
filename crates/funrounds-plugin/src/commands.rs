// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{bombs::WireColor, preferences::Knock};
use funrounds_core::NextMode;

pub const NAMES: &[&str] = &[
    "fr_status",
    "fr_list",
    "fr_next",
    "fr_reload",
    "fr_enable",
    "fr_info",
    "fr_help",
    "fr_knock",
    "fr_c4",
    "fr_suicide",
    "fr_nvg",
    "fr_wire",
    "fr_chicken",
    "fr_healthshot",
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
    Help,
    C4,
    Suicide,
    Chicken,
    Healthshot,
    NightVision,
    Wire(WireColor),
    Knock(Option<Knock>),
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
            ["fr_wire", color] => WireColor::parse(color).map(Self::Wire).ok_or("command.wire_usage"),
            ["fr_status"] => Ok(Self::Status),
            ["fr_list"] => Ok(Self::List),
            ["fr_list", "next"] => Ok(Self::ListNext),
            ["fr_info"] => Ok(Self::Info),
            ["fr_help"] => Ok(Self::Help),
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
            _ => Err("command.usage"),
        }
    }

    pub fn permits_player(&self) -> bool {
        matches!(
            self,
            Self::Info
                | Self::Help
                | Self::Knock(_)
                | Self::C4
                | Self::Suicide
                | Self::Chicken
                | Self::Healthshot
                | Self::NightVision
                | Self::Wire(_)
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
            | "fr_help"
            | "fr_knock"
            | "fr_c4"
            | "fr_suicide"
            | "fr_chicken"
            | "fr_healthshot"
            | "fr_nvg"
            | "fr_wire"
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

pub(crate) fn parse_chat(args: &[String], chat_context: bool) -> Option<Invocation> {
    let text = if chat_context {
        args.join(" ")
    } else if matches!(args.first().map(String::as_str), Some("say" | "say_team")) {
        args[1..].join(" ").trim_matches('"').to_owned()
    } else {
        return None;
    };
    let mut words = text.split_whitespace();
    let name = match (chat_context, words.next()?) {
        (true, "info" | "frinfo") | (false, "!info" | "!frinfo") => "fr_info",
        (true, "help" | "frhelp") | (false, "!help" | "!frhelp") => "fr_help",
        (true, "c4") | (false, "!c4") => "fr_c4",
        (true, "suicide") | (false, "!suicide") => "fr_suicide",
        (true, "chicken") | (false, "!chicken") => "fr_chicken",
        (true, "healthshot") | (false, "!healthshot") => "fr_healthshot",
        (true, "nvg") | (false, "!nvg") => "fr_nvg",
        (true, "wire") | (false, "!wire") => "fr_wire",
        (true, "knock") | (false, "!knock") => "fr_knock",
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
    fn quickdefuse_wire_is_a_bindable_player_command_with_four_exact_choices() {
        let aliases = [
            ("blue", WireColor::Blue),
            ("yellow", WireColor::Yellow),
            ("red", WireColor::Red),
            ("green", WireColor::Green),
        ];
        for (color, wire) in aliases {
            let bind = Invocation::console(["Fr_WiRe", color]);
            assert_eq!(bind.name, "fr_wire");
            assert_eq!(bind.parsed, Ok(Command::Wire(wire)));
            assert_eq!(
                parse_chat(&["say".into(), format!("!wire {color}")], false),
                Some(Ok(Command::Wire(wire)))
            );
            assert_eq!(parse_chat(&[format!("wire {color}")], true), Some(Ok(Command::Wire(wire))));
        }
        assert_eq!(Command::parse(&["fr_wire", "BLUE"]), Ok(Command::Wire(WireColor::Blue)));
        assert!(Command::parse(&["fr_wire"]).is_err());
        assert!(Command::parse(&["fr_wire", "purple"]).is_err());
        assert!(Command::parse(&["fr_wire", "blue", "red"]).is_err());
        assert!(Command::Wire(WireColor::Blue).permits_player());
        assert!(client_executable("fr_wire"));
        assert!(NAMES.contains(&"fr_wire"));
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
    fn info_help_and_knock_validate_arguments_and_ignore_unrelated_chat() {
        let args = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(parse_chat(&args(&["frinfo"]), true), Some(Ok(Command::Info)));
        assert_eq!(parse_chat(&args(&["say", "!frhelp"]), false), Some(Ok(Command::Help)));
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
        for name in ["fr_help", "fr_knock"] {
            assert!(client_executable(name));
            assert!(Command::parse(&[name]).unwrap().permits_player());
        }
        for words in [vec!["fr_knock", "3"], vec!["fr_knock", "1", "extra"], vec!["fr_help", "extra"]] {
            assert!(Command::parse(&words).is_err());
        }
    }

    #[test]
    fn short_information_aliases_keep_legacy_names_and_argument_validation() {
        for (short, legacy, expected) in [("info", "frinfo", Command::Info), ("help", "frhelp", Command::Help)] {
            for name in [short, legacy] {
                assert_eq!(parse_chat(&[name.into()], true).unwrap().unwrap(), expected);
                for say in ["say", "say_team"] {
                    assert_eq!(parse_chat(&[say.into(), format!("\"!{name}\"")], false).unwrap().unwrap(), expected);
                    assert!(parse_chat(&[say.into(), format!("!{name} extra")], false).unwrap().is_err());
                }
                assert!(parse_chat(&[name.into()], false).is_none());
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
}
