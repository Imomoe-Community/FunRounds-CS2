// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, escape_html_text, recipes::Participant};
use crate::{game::LivePlayer, s2sdk};
use funrounds_core::Phase;
use plugify::Str;
use std::collections::HashMap;

// The stock center message expires on the client. Refresh while a snapshot is
// present; none of these presentation times drive a gameplay deadline.
const UPDATE_SECONDS: f32 = 0.25;
const MESSAGE_SECONDS: i32 = 1;

#[derive(Default)]
pub(super) struct Display {
    last_update: Option<f32>,
    sent: HashMap<i32, String>,
}

impl Display {
    pub(super) fn forget(&mut self, slot: i32) {
        self.sent.remove(&slot);
    }

    pub(super) fn due(&mut self, now: f32, states: bool) -> bool {
        if (!states && self.sent.is_empty()) || self.last_update.is_some_and(|last| now >= last && now - last < UPDATE_SECONDS) {
            return false;
        }
        self.last_update = Some(now);
        true
    }
}

#[derive(Default)]
pub(super) struct HudSnapshot {
    items: Vec<Item>,
}

enum Item {
    Countdown(&'static str, f32),
    Charge(f64),
    BossHealth(i32),
    Bosses(usize),
    DevourHolding(usize, f32),
    Flag(&'static str),
}

impl HudSnapshot {
    pub(super) fn until(&mut self, key: &'static str, deadline: Option<f32>, now: f32) {
        if let Some(remaining) = deadline.map(|until| until - now).filter(|remaining| *remaining > 0.0) {
            self.items.push(Item::Countdown(key, remaining));
        }
    }

    pub(super) fn flag(&mut self, key: &'static str) {
        self.items.push(Item::Flag(key));
    }

    pub(super) fn boss_health(&mut self, health: i32) {
        self.items.push(Item::BossHealth(health));
    }

    pub(super) fn bosses(&mut self, count: usize) {
        self.items.push(Item::Bosses(count));
    }

    pub(super) fn devour_holding(&mut self, count: usize, remaining: f32) {
        self.items.push(Item::DevourHolding(count, remaining));
    }

    fn render(self, text: impl Fn(&'static str, &[(&str, &str)]) -> String) -> String {
        self.items
            .into_iter()
            .map(|item| {
                escape_html_text(&match item {
                    Item::Countdown(key, remaining) => text(key, &[("seconds", &format!("{:.0}", remaining.ceil()))]),
                    Item::Charge(remaining) if remaining > 0.0 => {
                        text("hud.charge", &[("seconds", &format!("{:.1}", (remaining * 10.0).ceil() / 10.0))])
                    }
                    Item::Charge(_) => text("hud.charge.ready", &[]),
                    Item::BossHealth(hp) => text("hud.boss.health", &[("hp", &hp.to_string())]),
                    Item::Bosses(count) => text("hud.boss.enemies", &[("count", &count.to_string())]),
                    Item::DevourHolding(count, remaining) => text(
                        "hud.devour.holding",
                        &[("count", &count.to_string()), ("seconds", &format!("{:.0}", remaining.ceil()))],
                    ),
                    Item::Flag(key) => text(key, &[]),
                })
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

impl Runtime {
    fn hud_snapshot(&self, player: LivePlayer, now: f32) -> HudSnapshot {
        let mut hud = HudSnapshot::default();
        let Some(actor) = Participant::capture(self, player).filter(|actor| actor.current(self)) else {
            return hud;
        };
        self.hud_boss(actor.task, now, &mut hud);
        if let Some(charge) = self.hud_charge(player, actor.task, now) {
            hud.items.push(Item::Charge(charge));
        }
        if let Some(effect) = self
            .effects
            .get(&player.slot)
            .filter(|effect| effect.identity == actor.task.player && effect.round == actor.task.round)
        {
            for (key, deadline) in effect.hud_effects() {
                hud.until(key, deadline, now);
            }
        }
        self.chrono.hud(actor.task, now, &mut hud);
        self.devour.hud(actor.task, now, &mut hud);
        self.public_properties.hud_body(actor.task, now, &mut hud);
        hud
    }

    pub(crate) fn refresh_hud(&mut self) {
        let now = s2sdk::GetGameTime();
        let states = self.hud_running();
        let diagnostics = self.diagnostics();
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) {
                self.hud.forget(slot);
                continue;
            }
            let snapshot = if states {
                LivePlayer::resolve(slot).map_or_else(HudSnapshot::default, |player| self.hud_snapshot(player, now))
            } else {
                HudSnapshot::default()
            };
            if snapshot.items.is_empty() && !self.hud.sent.contains_key(&slot) {
                continue;
            }
            let language = crate::i18n::language(slot, &self.texts);
            let message = snapshot.render(|key, args| self.texts.render_marked(&language, key, args).expect("validated HUD text"));
            if message.is_empty() {
                // An empty center event can still open the client panel. Let
                // the last timed message expire instead of sending a blank one.
                if self.hud.sent.remove(&slot).is_some() && diagnostics {
                    crate::logging::emit!(Debug, "hud", "hud slot={slot} refresh=ended");
                }
                continue;
            }
            let changed = self.hud.sent.get(&slot) != Some(&message);
            if changed {
                self.hud.sent.insert(slot, message.clone());
            }
            s2sdk::PrintCentreHtml(slot, &Str::from_str(&message), MESSAGE_SECONDS);
            if diagnostics && changed {
                crate::logging::emit!(Debug, "hud", "refreshed slot={slot} bytes={}", message.len());
            }
        }
    }

    pub(super) fn hud_running(&self) -> bool {
        self.effects_ready && self.controller.phase() == Phase::Running && self.classic_enabled() && self.controller.current_mode().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(key: &str, args: &[(&str, &str)]) -> String {
        funrounds_core::TextBundle::embedded("en").unwrap().render("en", key, args).unwrap()
    }

    #[test]
    fn live_states_share_one_payload_with_no_expired_row() {
        let mut view = HudSnapshot::default();
        view.bosses(2);
        view.until("hud.cooldown.inspect", Some(6.0), 1.5);
        view.until("hud.effect.invisible", Some(3.0), 1.5);
        view.until("hud.effect.body", Some(1.5), 1.5);
        assert_eq!(view.render(english), "Bosses remaining: 2 · Inspect 5s · Invisible 2s",);
    }

    #[test]
    fn sender_refreshes_only_live_states_and_retires_the_last_message_when_they_end() {
        let mut display = Display::default();
        assert!(!display.due(10.0, false));
        assert!(display.due(10.125, true));
        assert!(!display.due(10.25, true));
        assert!(display.due(10.375, true));
        display.sent.insert(2, "Invisible 1s".into());
        assert!(display.due(10.625, false));
        display.forget(2);
        assert!(!display.due(11.0, false));
    }
}
