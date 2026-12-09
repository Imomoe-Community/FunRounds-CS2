// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl Runtime {
    pub(crate) fn text(&self, slot: i32, key: &'static str, args: &[(&str, &str)]) -> String {
        self.texts
            .render_marked(&crate::i18n::language(slot, &self.texts), key, args)
            .expect("validated message template and arguments")
    }

    pub(crate) fn message(&self, slot: i32, message: crate::i18n::Message) -> String {
        message.render(&self.texts, &crate::i18n::language(slot, &self.texts))
    }

    pub(crate) fn say(&self, slot: i32, key: &'static str, args: &[(&str, &str)]) {
        crate::i18n::send_chat(slot, &self.text(slot, key, args));
    }

    pub(crate) fn say_message(&self, slot: i32, message: crate::i18n::Message) {
        crate::i18n::send_chat(slot, &self.message(slot, message));
    }

    pub(crate) fn broadcast(&self, key: &'static str, args: &[(&str, &str)]) {
        self.broadcast_with(|slot| self.text(slot, key, args));
    }

    pub(super) fn broadcast_with(&self, render: impl Fn(i32) -> String) {
        // Render each player's language, but share the first prefix draw for this broadcast.
        let prefix = crate::i18n::ChatPrefix::default();
        for slot in 0..s2sdk::GetMaxClients() {
            if s2sdk::IsClientInGame(slot) {
                let text = render(slot);
                crate::i18n::send_chat_with_prefix(slot, &text, &prefix);
            }
        }
    }

    pub(super) fn team_match_text(&self, slot: i32) -> String {
        self.team_match.as_ref().map_or_else(
            || self.text(slot, "team.waiting", &[]),
            |game| {
                self.text(
                    slot,
                    "team.info",
                    &[
                        ("t", &game.scores()[0].to_string()),
                        ("ct", &game.scores()[1].to_string()),
                        ("seconds", &format!("{:.0}", game.remaining(s2sdk::GetGameTime()))),
                    ],
                )
            },
        )
    }

    pub(crate) fn purchase_error(&self, slot: i32, error: crate::cash::PurchaseError) -> crate::i18n::Message {
        use crate::{
            cash::{Currency, PurchaseError, RefundStatus},
            i18n::Message,
        };
        match error {
            PurchaseError::Insufficient { item, price } => {
                let item = self.text(slot, item.key(), &[]);
                if price.score > 0 {
                    Message::new("purchase.insufficient_or_score")
                        .arg("item", item)
                        .arg("cash", price.cash)
                        .arg("score", price.score)
                } else {
                    Message::new("purchase.insufficient").arg("item", item).arg("price", price.cash)
                }
            }
            PurchaseError::Debit(error) => Message::new("purchase.debit").arg("error", error),
            PurchaseError::Rejected(key) => Message::new(key),
            PurchaseError::Delivery { detail, currency, refund } => match (currency, refund) {
                (Currency::Cash, RefundStatus::Refunded) => Message::new("purchase.refunded").arg("error", detail),
                (Currency::Score, RefundStatus::Refunded) => Message::new("purchase.refunded_score").arg("error", detail),
                (Currency::Cash, RefundStatus::OwnershipChanged) => Message::new("purchase.ownership_changed").arg("error", detail),
                (Currency::Score, RefundStatus::OwnershipChanged) => Message::new("purchase.ownership_changed_score").arg("error", detail),
                (_, RefundStatus::RefundFailed(error)) => Message::new("purchase.refund_failed").arg("error", format!("{detail}; {error}")),
            },
        }
    }

    pub(crate) fn menu_snapshot(&mut self, slot: i32, account: Option<u64>, include_admin_next: bool, include_admin: bool) -> crate::menu::Snapshot {
        self.connect(slot);
        let connection_id = self.command_connection_id(slot);
        let language = crate::i18n::language(slot, &self.texts);
        let phase_key = match self.controller.phase() {
            Phase::Preparing => "phase.preparing",
            Phase::Running => "phase.running",
            Phase::Warmup => "phase.warmup",
            Phase::Idle => "phase.ordinary",
        };
        let phase_label = crate::i18n::plain_text(&self.text(slot, phase_key, &[]));
        let mut info_rows = Vec::new();
        if let Some(mode) = self.controller.current_mode() {
            let name = mode.localized_name(&self.texts, &language).unwrap_or_else(|_| mode.id.clone());
            let description = mode.localized_description(&self.texts, &language).unwrap_or_default().trim().to_owned();
            info_rows.push(crate::i18n::plain_text(&self.text(
                slot,
                "menu.info.mode",
                &[("phase", &phase_label), ("id", &mode.id), ("name", &name)],
            )));
            if !description.is_empty() {
                info_rows.push(crate::i18n::plain_text(&description));
            }
            if let Some(effect) = self.effects.get(&slot).filter(|e| {
                Some(e.identity) == self.players.identity(slot)
                    && LivePlayer::resolve(slot).is_some_and(|p| p.pawn_handle as u32 == e.identity.pawn_handle)
            }) {
                let movement = effect.personal_movement();
                if let Some(speed) = movement.speed {
                    info_rows.push(crate::i18n::plain_text(&self.text(
                        slot,
                        "menu.info.speed",
                        &[("value", &speed.to_string())],
                    )));
                }
                if let Some(gravity) = movement.gravity {
                    info_rows.push(crate::i18n::plain_text(&self.text(
                        slot,
                        "menu.info.gravity",
                        &[("value", &gravity.to_string())],
                    )));
                }
            }
            for grant in self.active_personal_grants_for_slot(slot) {
                info_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.info.grant_row", &[("grant", &grant)])));
            }
            if let Some(mutators) = self.mutators.as_ref() {
                let keys = mutators.occupied_world_keys();
                if !keys.is_empty() {
                    info_rows.push(crate::i18n::plain_text(&self.text(
                        slot,
                        "menu.info.world_mutators",
                        &[("count", &keys.len().to_string())],
                    )));
                    let names: Vec<String> = keys
                        .iter()
                        .map(|key| {
                            let text_key = match key {
                                funrounds_core::v2::MutatorKey::Speed => "mutator.all.speed",
                                funrounds_core::v2::MutatorKey::Gravity => "mutator.all.gravity",
                                funrounds_core::v2::MutatorKey::Friction => "mutator.all.friction",
                                funrounds_core::v2::MutatorKey::GroundAcceleration => "mutator.all.acceleration",
                                funrounds_core::v2::MutatorKey::BigHead => "mutator.all.big_head",
                                funrounds_core::v2::MutatorKey::SelfPush => "mutator.you.self_push",
                            };
                            let plain = crate::i18n::plain_text(&self.text(slot, text_key, &[]));
                            crate::custom_hud::strip_sentence_punct(&plain).to_owned()
                        })
                        .collect();
                    if !names.is_empty() {
                        info_rows.push(crate::i18n::plain_text(&self.text(
                            slot,
                            "menu.info.mutator_row",
                            &[("summary", &names.join(" · "))],
                        )));
                    }
                }
            }
            if mode.world.win_condition == funrounds_core::WinCondition::TeamDeathmatch {
                let team_summary = crate::i18n::plain_text(&self.team_match_text(slot))
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                if !team_summary.is_empty() {
                    info_rows.push(team_summary);
                }
            }
        } else {
            info_rows.push(crate::i18n::plain_text(&self.text(
                slot,
                "menu.info.ordinary",
                &[("phase", &phase_label)],
            )));
        }

        let classic_enabled = self.classic_enabled();
        let knock = self.preferences.as_mut().map_or_default(|prefs| prefs.value(slot, account));
        let nvg_configured = self.controller.config().is_some_and(|config| config.night_vision.is_some());
        let nvg_active = nvg_configured && self.night_vision.is_active(slot);
        let can_nvg = nvg_configured && self.controller.enabled() && self.faults.recovery == Recovery::Ready && self.night_vision.can_use(slot);
        let combat_phase = active_combat_phase(self.controller.phase());
        let live_player = LivePlayer::resolve(slot);
        let live_team = live_player.map(|_| s2sdk::GetClientTeam(slot) as i32);
        let combat_task = live_player.and_then(|player| self.combat_task(player));
        let has_qualifying_c4 = live_player.is_some_and(|player| self.qualifying_c4(player).is_some());
        let suicide_inactive = live_player.is_some_and(|player| !self.suicides.active(player));
        let can_buy_c4 = live_player.is_some()
            && self.c4_purchase_enabled(false)
            && combat_task.is_some()
            && suicide_inactive
            && !has_qualifying_c4
            && live_team == Some(2);
        let can_suicide = live_player.is_some_and(|player| self.suicide_settings(player).is_some())
            && self.c4_purchase_enabled(true)
            && combat_task.is_some()
            && suicide_inactive
            && (has_qualifying_c4 || live_team == Some(2));
        let can_buy_chicken = live_player.is_some()
            && self.ordinary_chickens.ready
            && classic_enabled
            && combat_phase
            && self.ordinary_chickens_enabled()
            && matches!(live_team, Some(2 | 3))
            && combat_task.is_some();
        let can_buy_healthshot = live_player.is_some_and(|player| {
            self.healthshot_active()
                && self.healthshot.override_active
                && combat_phase
                && self.player_state(player).is_some_and(|state| state.mechanisms.healthshot.is_some())
                && matches!(live_team, Some(2 | 3))
                && combat_task.is_some()
                && !Self::owns_healthshot(player)
        });
        let prices = self.controller.config().map(|config| config.prices).unwrap_or_default();
        let score_enabled = crate::cash::score_available();
        let show_shop = can_buy_c4 || can_suicide || can_buy_chicken || can_buy_healthshot;
        let shop_account = if show_shop {
            live_player.and_then(|player| crate::cash::Account::resolve(player).ok())
        } else {
            None
        };
        let player_cash = shop_account.and_then(|account| account.balance().ok());
        let any_score_price = score_enabled && (prices.c4_score > 0 || prices.chicken_score > 0 || prices.healthshot_score > 0);
        let player_score = if any_score_price {
            shop_account.and_then(|account| account.score_balance().ok())
        } else {
            None
        };
        let shop_cash_line = player_cash.map(|cash| match player_score {
            Some(score) => crate::i18n::plain_text(&self.text(
                slot,
                "menu.shop.cash_and_score_balance",
                &[("cash", &cash.to_string()), ("score", &score.to_string())],
            )),
            None => crate::i18n::plain_text(&self.text(slot, "menu.shop.cash_balance", &[("cash", &cash.to_string())])),
        });
        let affordable = |cash_price: u32, score_price: u32| {
            player_cash.is_none_or(|cash| cash >= i64::from(cash_price))
                || (score_enabled && score_price > 0 && player_score.is_some_and(|score| score >= i64::from(score_price)))
        };
        let shop_c4_affordable = affordable(prices.c4_cash, prices.c4_score);
        let shop_suicide_affordable = has_qualifying_c4 || affordable(prices.c4_cash, prices.c4_score);
        let shop_chicken_affordable = affordable(prices.chicken_cash, prices.chicken_score);
        let shop_healthshot_affordable = affordable(prices.healthshot_cash, prices.healthshot_score);
        let shop_c4_allow_score = score_enabled && prices.c4_score > 0;
        let shop_suicide_allow_score = !has_qualifying_c4 && shop_c4_allow_score;
        let shop_chicken_allow_score = score_enabled && prices.chicken_score > 0;
        let shop_healthshot_allow_score = score_enabled && prices.healthshot_score > 0;

        let mut help_rows = vec![
            crate::i18n::plain_text(&self.text(slot, "menu.help.entry.menu", &[])),
            crate::i18n::plain_text(&self.text(slot, "menu.help.entry.info", &[])),
        ];
        if classic_enabled {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.knock", &[])));
        }
        if nvg_configured {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.nvg", &[])));
        }
        if self.c4_purchase_enabled(false) {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.c4", &[])));
        }
        if self.c4_purchase_enabled(true) {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.suicide", &[])));
        }
        if self.ordinary_chickens_enabled() {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.chicken", &[])));
        }
        if self.healthshot_override_wanted() {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.healthshot", &[])));
        }
        if include_admin {
            help_rows.push(crate::i18n::plain_text(&self.text(slot, "menu.help.entry.admin", &[])));
        }

        let knock_item = |label_key: &'static str| {
            let label = self.text(slot, label_key, &[]);
            crate::i18n::plain_text(&self.text(slot, "menu.settings.knock_item", &[("label", &label)]))
        };
        let knock_options = [
            (crate::preferences::Knock::Off, knock_item("knock.off")),
            (crate::preferences::Knock::Always, knock_item("knock.always")),
            (crate::preferences::Knock::Airborne, knock_item("knock.airborne")),
        ];
        let nvg_label = crate::i18n::plain_text(&self.text(
            slot,
            if !nvg_configured {
                "menu.settings.nvg_unconfigured"
            } else if nvg_active {
                "menu.settings.nvg_on"
            } else {
                "menu.settings.nvg_off"
            },
            &[],
        ));

        let enabled = self.controller.enabled();
        let current_mode_id = self.controller.current_mode().map(|mode| mode.id.clone());
        let forced_next = self.controller.forced_next().map(str::to_owned);
        let pending_reload = self.controller.pending_config().is_some();

        let mut modes = Vec::new();
        if include_admin && include_admin_next {
            self.refresh_next_mode_eligibility(football::LayoutQuery::Preview);
            if let Some(config) = self.controller.next_config() {
                let texts = self.pending_texts.as_ref().unwrap_or(&self.texts);
                modes = config
                    .modes
                    .iter()
                    .map(|mode| crate::menu::AdminModeEntry {
                        id: mode.id.clone(),
                        name: crate::i18n::plain_text(&mode.localized_name(texts, &language).unwrap_or_else(|_| mode.id.clone())),
                        status: match self.controller.mode_eligibility(mode, config) {
                            v2::ModeEligibility::Eligible => crate::menu::ModeStatus::Eligible,
                            v2::ModeEligibility::Disabled => crate::menu::ModeStatus::Disabled,
                            v2::ModeEligibility::Missing(_) => crate::menu::ModeStatus::Missing,
                        },
                        is_current: current_mode_id.as_deref() == Some(mode.id.as_str()),
                        is_forced_next: forced_next.as_deref() == Some(mode.id.as_str()),
                    })
                    .collect();
            }
        }

        let excluded_count = if include_admin {
            self.controller.config().map_or(0, |config| {
                config
                    .modes
                    .iter()
                    .filter(|mode| mode.enabled && !self.controller.missing_for_mode(mode, config).is_empty())
                    .count()
            })
        } else {
            0
        };
        let fault_count = usize::from(self.faults.recovery != Recovery::Ready) + self.faults.operation_warning_count();
        let (cap_ready, cap_total, _) = summarize_capabilities(self.controller.capabilities());
        let yes = self.text(slot, "menu.common.yes", &[]);
        let no = self.text(slot, "menu.common.no", &[]);
        let random_label = self.text(slot, "menu.common.random", &[]);
        let ordinary_label = self.text(slot, "phase.ordinary", &[]);
        let flag = |value: bool| if value { yes.as_str() } else { no.as_str() };

        let labels = crate::menu::MenuLabels {
            title: crate::i18n::plain_text(&self.text(slot, "menu.title", &[])),
            footer_toggle: crate::i18n::plain_text(&self.text(slot, "menu.footer_toggle", &[])),
            active_suffix: crate::i18n::plain_text(&self.text(slot, "menu.common.active_suffix", &[])),
            root_round_info: crate::i18n::plain_text(&self.text(slot, "menu.root.round_info", &[])),
            root_settings: crate::i18n::plain_text(&self.text(slot, "menu.root.settings", &[])),
            root_shop: crate::i18n::plain_text(&self.text(slot, "menu.root.shop", &[])),
            root_help: crate::i18n::plain_text(&self.text(slot, "menu.root.help", &[])),
            root_admin: crate::i18n::plain_text(&self.text(slot, "menu.root.admin", &[])),
            info_title: crate::i18n::plain_text(&self.text(slot, "menu.info.title", &[])),
            info_print_chat: crate::i18n::plain_text(&self.text(slot, "menu.info.print_chat", &[])),
            settings_title: crate::i18n::plain_text(&self.text(slot, "menu.settings.title", &[])),
            knock_options,
            nvg_label,
            shop_title: crate::i18n::plain_text(&self.text(slot, "menu.shop.title", &[])),
            shop_c4: crate::i18n::plain_text(&if shop_c4_allow_score {
                self.text(
                    slot,
                    "menu.shop.c4_or_score",
                    &[("cash", &prices.c4_cash.to_string()), ("score", &prices.c4_score.to_string())],
                )
            } else {
                self.text(slot, "menu.shop.c4", &[("price", &prices.c4_cash.to_string())])
            }),
            shop_suicide: crate::i18n::plain_text(&if shop_c4_allow_score {
                self.text(
                    slot,
                    "menu.shop.suicide_or_score",
                    &[("cash", &prices.c4_cash.to_string()), ("score", &prices.c4_score.to_string())],
                )
            } else {
                self.text(slot, "menu.shop.suicide", &[("price", &prices.c4_cash.to_string())])
            }),
            shop_chicken: crate::i18n::plain_text(&if shop_chicken_allow_score {
                self.text(
                    slot,
                    "menu.shop.chicken_or_score",
                    &[("cash", &prices.chicken_cash.to_string()), ("score", &prices.chicken_score.to_string())],
                )
            } else {
                self.text(slot, "menu.shop.chicken", &[("price", &prices.chicken_cash.to_string())])
            }),
            shop_healthshot: crate::i18n::plain_text(&if shop_healthshot_allow_score {
                self.text(
                    slot,
                    "menu.shop.healthshot_or_score",
                    &[
                        ("cash", &prices.healthshot_cash.to_string()),
                        ("score", &prices.healthshot_score.to_string()),
                    ],
                )
            } else {
                self.text(slot, "menu.shop.healthshot", &[("price", &prices.healthshot_cash.to_string())])
            }),
            shop_insufficient_suffix: crate::i18n::plain_text(&self.text(slot, "menu.shop.insufficient_suffix", &[])),
            shop_insufficient_or_score_suffix: crate::i18n::plain_text(&self.text(slot, "menu.shop.insufficient_or_score_suffix", &[])),
            help_title: crate::i18n::plain_text(&self.text(slot, "menu.help.title", &[])),
            admin_title: crate::i18n::plain_text(&self.text(slot, "menu.admin.title", &[])),
            admin_next_item: crate::i18n::plain_text(&match forced_next.as_deref() {
                Some(mode) => self.text(slot, "menu.admin.next_forced", &[("mode", mode)]),
                None => self.text(slot, "menu.admin.next_random", &[]),
            }),
            admin_enable_item: crate::i18n::plain_text(&self.text(
                slot,
                if enabled { "menu.admin.enabled_on" } else { "menu.admin.enabled_off" },
                &[],
            )),
            admin_reload_item: crate::i18n::plain_text(&self.text(
                slot,
                if pending_reload {
                    "menu.admin.reload_pending"
                } else {
                    "menu.admin.reload"
                },
                &[],
            )),
            admin_status_item: crate::i18n::plain_text(&self.text(slot, "menu.admin.status", &[])),
            admin_next_title: crate::i18n::plain_text(&self.text(slot, "menu.admin.next_title", &[])),
            admin_random_reset: crate::i18n::plain_text(&self.text(slot, "menu.admin.random_reset", &[])),
            admin_next_bucket_template: crate::i18n::plain_text(&self.text(
                slot,
                "menu.admin.next_bucket_item",
                &[("start", "{start}"), ("end", "{end}"), ("count", "{count}")],
            )),
            admin_next_unavailable_item: crate::i18n::plain_text(&self.text(slot, "menu.admin.next_unavailable_item", &[("count", "{count}")])),
            admin_next_unavailable_title: crate::i18n::plain_text(&self.text(slot, "menu.admin.next_unavailable_title", &[])),
            admin_status_title: crate::i18n::plain_text(&self.text(slot, "menu.admin.status_title", &[])),
            tag_current: crate::i18n::plain_text(&self.text(slot, "menu.admin.tag_current", &[])),
            tag_next: crate::i18n::plain_text(&self.text(slot, "menu.admin.tag_next", &[])),
            tag_disabled: crate::i18n::plain_text(&self.text(slot, "menu.admin.tag_disabled", &[])),
            tag_missing: crate::i18n::plain_text(&self.text(slot, "menu.admin.tag_missing", &[])),
            admin_status_lines: [
                crate::i18n::plain_text(&self.text(
                    slot,
                    "menu.admin.status_enabled",
                    &[("version", funrounds_core::VERSION), ("state", flag(enabled)), ("phase", &phase_label)],
                )),
                crate::i18n::plain_text(&self.text(
                    slot,
                    "menu.admin.status_modes",
                    &[
                        ("current", current_mode_id.as_deref().unwrap_or(ordinary_label.as_str())),
                        ("next", forced_next.as_deref().unwrap_or(random_label.as_str())),
                    ],
                )),
                crate::i18n::plain_text(&self.text(
                    slot,
                    "menu.admin.status_health",
                    &[("reload", flag(pending_reload)), ("ready", flag(self.effects_ready))],
                )),
                crate::i18n::plain_text(&self.text(
                    slot,
                    "menu.admin.status_capabilities",
                    &[("ready", &cap_ready.to_string()), ("total", &cap_total.to_string())],
                )),
                crate::i18n::plain_text(&self.text(
                    slot,
                    "menu.admin.status_issues",
                    &[("faults", &fault_count.to_string()), ("excluded", &excluded_count.to_string())],
                )),
            ],
        };

        crate::menu::Snapshot {
            connection_id,
            account,
            can_knock: classic_enabled,
            knock,
            can_nvg,
            can_buy_c4,
            can_suicide,
            can_buy_chicken,
            can_buy_healthshot,
            shop_c4_affordable,
            shop_suicide_affordable,
            shop_chicken_affordable,
            shop_healthshot_affordable,
            shop_c4_allow_score,
            shop_suicide_allow_score,
            shop_chicken_allow_score,
            shop_healthshot_allow_score,
            shop_cash_line,
            info_rows,
            help_rows,
            forced_next_is_random: forced_next.is_none(),
            target_enabled_after_toggle: !enabled,
            modes,
            labels,
        }
    }

    pub(super) fn build_round_banner(&self, slot: i32) -> Option<crate::round_banner_hud::BannerView> {
        let mode = self.controller.current_mode()?;
        let language = crate::i18n::language(slot, &self.texts);
        let name = mode.localized_name(&self.texts, &language).unwrap_or_else(|_| mode.id.clone());
        let desc = mode.localized_description(&self.texts, &language).unwrap_or_default();
        Some(crate::round_banner_hud::BannerView {
            badge: self.text(slot, "banner.badge", &[]),
            meta: self.text(slot, "banner.meta.mode", &[("id", &mode.id)]),
            title: name,
            desc,
            grant: self.banner_grant_text(slot),
            hint: self.text(slot, "banner.hint", &[]),
        })
    }

    pub(super) fn show_round_banner_for_slot(&self, slot: i32) -> bool {
        let Some(view) = self.build_round_banner(slot) else {
            return false;
        };
        crate::round_banner_hud::show(slot, &view, std::time::Duration::from_secs(8))
    }

    pub(crate) fn info_text(&self, slot: i32) -> Result<String, String> {
        let mut information = format!("FunRounds {}\n", funrounds_core::VERSION);
        let language = crate::i18n::language(slot, &self.texts);
        if let Some(mode) = self.controller.current_mode() {
            let phase = self.text(
                slot,
                match self.controller.phase() {
                    Phase::Preparing => "phase.preparing",
                    Phase::Running => "phase.running",
                    Phase::Warmup => "phase.warmup",
                    Phase::Idle => "phase.ordinary",
                },
                &[],
            );
            let name = mode.localized_name(&self.texts, &language)?;
            let description = mode.localized_description(&self.texts, &language)?;
            information += &self.text(
                slot,
                "info.mode",
                &[("phase", &phase), ("id", &mode.id), ("name", &name), ("description", &description)],
            );
            if let Some(effect) = self.effects.get(&slot).filter(|e| {
                Some(e.identity) == self.players.identity(slot)
                    && LivePlayer::resolve(slot).is_some_and(|p| p.pawn_handle as u32 == e.identity.pawn_handle)
            }) {
                let movement = effect.personal_movement();
                for (key, value) in [("mutator.info.speed", movement.speed), ("mutator.info.gravity", movement.gravity)] {
                    if let Some(value) = value {
                        information.push('\n');
                        information += &self.text(slot, key, &[("value", &value.to_string())]);
                    }
                }
            }
        } else {
            information += &self.text(slot, "info.ordinary", &[]);
        }
        if self
            .controller
            .current_mode()
            .is_some_and(|mode| mode.world.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
        {
            information += &self.team_match_text(slot);
        }
        Ok(information)
    }

    pub(crate) fn command_connection_id(&self, slot: i32) -> Option<u64> {
        self.players.connection_identity(slot).map(PlayerIdentity::connection_generation)
    }

    pub fn command(&mut self, command: Command, slot: i32) -> Result<String, String> {
        match command {
            Command::Status => {
                let logging = logging::settings();
                let summary = format!(
                    "[FunRounds] {} enabled={} phase={:?} current={} next={} pending_reload={} effects_ready={} log_file_level={} log_console_level={}",
                    funrounds_core::VERSION,
                    self.controller.enabled(),
                    self.controller.phase(),
                    self.controller.current_mode().map_or("ordinary", |mode| mode.id.as_str()),
                    self.controller.forced_next().unwrap_or("random"),
                    self.controller.pending_config().is_some(),
                    self.effects_ready,
                    logging.file_level,
                    logging.console_level,
                );
                let (hostage_rescue_available, hostage_rescue_reason) = self.hostage_rescue_status();
                let cap_summary = format_capabilities(self.controller.capabilities());
                let details = format!(
                    "config={}\n{}\ncommand_permissions_api={}\ncapabilities={}\nexcluded={}\nfootball_auto={}\ncapability_reasons={}\nhostage_rescue_compat_enabled={}\nhostage_rescue_compat_available={}\nhostage_rescue_compat_reason={}\nhostage_rescue_compat_owner={}",
                    self.config_path.display(),
                    self.mutators.as_ref().map_or_else(
                        || "world_mutators=none".to_owned(),
                        |state| format!(
                            "world_mutators={:?} uncertain={:?}",
                            state.occupied_world_keys(),
                            state.indeterminate_world_keys()
                        )
                    ),
                    crate::permissions::available(),
                    cap_summary,
                    self.controller
                        .config()
                        .map(|config| self.excluded_mode_reasons(config))
                        .unwrap_or_default(),
                    self.football.discovery_status(),
                    self.capability_reasons.join(";"),
                    self.controller.hostage_rescue_compat_enabled()
                        && !crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES),
                    hostage_rescue_available,
                    hostage_rescue_reason,
                    if crate::compat::server_fixes::external_owns(crate::compat::server_fixes::HOSTAGES) {
                        "imomoe_server_fixes"
                    } else {
                        "funrounds"
                    },
                );
                Ok(format_status(
                    &summary,
                    &self.faults,
                    !self.effects_ready && !self.cleanup_complete(),
                    &details,
                ))
            }
            Command::List => Ok(self.controller.config().map_or_else(
                || self.text(slot, "command.no_config", &[]),
                |config| {
                    config
                        .modes
                        .iter()
                        .map(|mode| {
                            format!(
                                "{} enabled={} {}",
                                mode.id,
                                mode.enabled,
                                mode.localized_name(&self.texts, self.texts.default_language())
                                    .expect("validated mode name")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            )),
            Command::ListNext => {
                use funrounds_core::v2::ModeEligibility;
                self.refresh_next_mode_eligibility(football::LayoutQuery::Preview);
                let Some(config) = self.controller.next_config() else {
                    return Ok(self.text(slot, "command.no_config", &[]));
                };
                let texts = self.pending_texts.as_ref().unwrap_or(&self.texts);
                Ok(config
                    .modes
                    .iter()
                    .map(|mode| {
                        let name = mode.localized_name(texts, texts.default_language()).expect("validated mode name");
                        let eligibility = match self.controller.mode_eligibility(mode, config) {
                            ModeEligibility::Eligible => "eligibility=eligible".into(),
                            ModeEligibility::Disabled => "eligibility=disabled".into(),
                            ModeEligibility::Missing(missing) => format!("eligibility=missing missing={}", missing.join(",")),
                        };
                        format!("{} {eligibility} {name}", mode.id)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            Command::Next(next) => {
                if let funrounds_core::NextMode::Id(id) = &next {
                    self.refresh_next_mode_eligibility(football::LayoutQuery::Named(id));
                } else {
                    self.refresh_map_name();
                }
                self.controller.force_next(next)?;
                Ok(self.text(slot, "command.next", &[("mode", self.controller.forced_next().unwrap_or("random"))]))
            }
            Command::Reload => {
                let candidate = (|| {
                    let config = Config::load(&self.config_path)?;
                    let texts = crate::i18n::load(&self.i18n_path, &config.default_language, true, Some(&config))?;
                    texts.validate_v2_config(&config)?;
                    Ok::<_, String>((config, texts))
                })();
                let (candidate, texts) = candidate.inspect_err(|error| {
                    logging::event(
                        LogLevel::Error,
                        "config",
                        &format!("event=reload_rejected Configuration reload rejected: {error}"),
                    );
                })?;
                weapon_charge::set_pending_particles(Some(&candidate), true);
                crate::night_vision::queue_tint(candidate.night_vision.as_ref());
                let settings = candidate.logging;
                logging::configure(settings);
                report_config_warnings(&candidate);
                if self.controller.config().and_then(|config| config.quick_defuse.as_ref()) != candidate.quick_defuse.as_ref() {
                    self.close_quick_defuse();
                }
                self.cancel_personal_choices();
                self.controller.queue_config(candidate);
                self.pending_texts = Some(texts);
                logging::event(
                    LogLevel::Info,
                    "config",
                    &format!(
                        "event=reload_queued file_level={} console_level={} retention_days={} Logging settings applied; gameplay reload queued",
                        settings.file_level, settings.console_level, settings.retention_days
                    ),
                );
                Ok(self.text(slot, "command.reload", &[]))
            }
            Command::Enable(enabled) => {
                let was_enabled = self.controller.enabled();
                if was_enabled != enabled {
                    logging::event(
                        LogLevel::Info,
                        "lifecycle",
                        &format!("event=plugin_enabled_changed enabled={enabled} Administrator changed gameplay activation"),
                    );
                    self.prestarted_round = None;
                    self.warmup_activation_pending = enabled && self.warmup_active;
                }
                if !enabled {
                    self.ground_reverse.retry_cleanup();
                    self.player_ground_support.retry_cleanup();
                    self.reload_sync.retry_cleanup();
                    self.air_strafe.retry_cleanup();
                    self.pose_motion.retry_cleanup();
                    self.player_bunnyhop.retry_cleanup();
                    self.cleanup_effects(false);
                    self.restore_team_names();
                    self.welcomes.clear();
                    self.hostage_rescue.clear_attempts();
                }
                if enabled && !was_enabled {
                    self.public_properties.restore_all();
                }
                self.controller.set_enabled(enabled);
                if !enabled {
                    self.restore_c4_defuse();
                    self.public_properties.restore_all();
                    self.finish_recovery();
                    self.summarize_round_warnings();
                }
                Ok(self.text(slot, "command.enabled", &[("enabled", &enabled.to_string())]))
            }
            Command::Info => {
                if slot >= 0
                    && crate::round_banner_hud::is_available()
                    && unsafe { s2sdk::__s2sdk_IsFakeClient }.is_some_and(|is_fake| !unsafe { is_fake(slot) })
                    && self.show_round_banner_for_slot(slot)
                {
                    return Ok(String::new());
                }
                self.info_text(slot)
            }
            Command::C4 | Command::Suicide | Command::Chicken | Command::Healthshot if slot < 0 => Err(self.text(slot, "menu.player_only", &[])),
            Command::C4 => self.request_suicide(slot, false),
            Command::Suicide => self.request_suicide(slot, true),
            Command::Chicken => self.request_chicken(slot),
            Command::Healthshot => self.request_healthshot(slot),
            Command::NightVision => {
                use crate::night_vision::NvgToggleResult;
                if !self.controller.enabled() || self.faults.recovery != Recovery::Ready {
                    return Ok(self.text(slot, "nvg.unavailable", &[]));
                }
                let Some(settings) = self.controller.config().and_then(|config| config.night_vision.as_ref()) else {
                    return Ok(self.text(slot, "nvg.unconfigured", &[]));
                };
                let key = match self.night_vision.toggle(slot, settings) {
                    NvgToggleResult::Enabled => {
                        if let Some(cue) = &settings.cue_on {
                            crate::sounds::play(cue, slot);
                        }
                        return Ok(String::new());
                    }
                    NvgToggleResult::Disabled => {
                        if let Some(cue) = &settings.cue_off {
                            crate::sounds::play(cue, slot);
                        }
                        return Ok(String::new());
                    }
                    NvgToggleResult::Cooldown => "nvg.cooldown",
                    NvgToggleResult::NotAlive => "nvg.not_alive",
                    NvgToggleResult::Unavailable => "nvg.unavailable",
                };
                Ok(self.text(slot, key, &[]))
            }
            Command::Menu | Command::Pick(_) => Ok(String::new()),
            Command::Knock(enabled) => {
                if !self.classic_enabled() {
                    return Err(self.text(slot, "public.unavailable", &[]));
                }
                self.connect(slot);
                if self.players.connection_identity(slot).is_none() {
                    return Err("fr_knock requires an in-game player".into());
                }
                let feedback = self.preferences.as_mut().ok_or_else(|| "player preferences are closing".to_owned())?.set(
                    slot,
                    crate::preferences::authenticated_id(slot),
                    enabled,
                );
                Ok(match feedback {
                    Some(result) => self.knock_feedback(slot, result),
                    None => self.text(slot, "preference.loading", &[]),
                })
            }
        }
    }

    pub(super) fn knock_feedback(&mut self, slot: i32, feedback: Result<crate::preferences::PreferenceFeedback, String>) -> String {
        use crate::preferences::PreferencePersistence;
        match feedback {
            Ok(feedback) => {
                let value = self.text(slot, feedback.value.key(), &[]);
                match feedback.persistence {
                    PreferencePersistence::SessionOnly => self.text(slot, "preference.session", &[("value", &value)]),
                    PreferencePersistence::Unchanged => self.text(slot, "preference.unchanged", &[("value", &value)]),
                    PreferencePersistence::Queued => self.text(slot, "preference.queued", &[("value", &value)]),
                    PreferencePersistence::Failed(error) => {
                        self.record_fault(Fault::operation_for_slot("preferences.save", slot, error.clone()));
                        self.text(slot, "preference.failed", &[("value", &value), ("error", &error)])
                    }
                }
            }
            Err(error) => {
                self.record_fault(Fault::operation_for_slot("preferences.load", slot, error.clone()));
                self.text(slot, "preference.load_failed", &[("error", &error)])
            }
        }
    }
}
