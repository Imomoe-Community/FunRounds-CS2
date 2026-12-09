// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    choice_hud,
    commands::Command,
    custom_hud, i18n, imomoe_native_base, logging,
    preferences::{self, Knock},
    quick_defuse_hud,
    s2sdk::{self, MenuAction, MenuHandlerCallback, MenuId, MenuItemStyle},
};
use funrounds_core::{LogLevel, NextMode};
use plugify::Str;
use std::{
    collections::{HashMap, HashSet},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

const HUD_TYPE: &str = "custom_hud";
const MENU_LAYOUT: &str = "panorama/layout/custom_game/imomoe_ui/menu.vxml_c";
const MENU_STYLE: &str = "panorama/styles/custom_game/imomoe_ui/menu.vcss_c";
const PAGE_SIZE: i32 = 7;
const NEXT_MODE_BUCKET_SIZE: usize = 21;
const TIMEOUT_SECONDS: u64 = 30;
// MenuHandlerCallback delivers MenuCancelReason in an untyped i32 param.
const CANCEL_INTERRUPTED: i32 = 3;
const CANCEL_EXIT_BACK: i32 = 5;

const ADMIN_ENTRY_ID: &str = "funrounds";
const ADMIN_OWNER_PLUGIN: &str = "funrounds";
const ADMIN_TITLE_ZH: &str = "趣味回合管理";
const ADMIN_TITLE_EN: &str = "FunRounds Admin";

type AdminAccessCallback = unsafe extern "C" fn(i32) -> bool;
type AdminOpenCallback = unsafe extern "C" fn(i32);
type RegisterAdminMenuEntryFn = unsafe extern "C" fn(&Str, &Str, &Str, &Str, AdminAccessCallback, AdminOpenCallback) -> bool;
type UnregisterAdminMenuEntryFn = unsafe extern "C" fn(&Str) -> bool;
type OpenAdminMenuFn = unsafe extern "C" fn(i32) -> bool;

#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
static mut __imomoe_admin_RegisterAdminMenuEntry: Option<RegisterAdminMenuEntryFn> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
static mut __imomoe_admin_UnregisterAdminMenuEntry: Option<UnregisterAdminMenuEntryFn> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
static mut __imomoe_admin_OpenAdminMenu: Option<OpenAdminMenuFn> = None;

fn admin_provider_loaded() -> bool {
    #[cfg(test)]
    {
        true
    }
    #[cfg(not(test))]
    {
        plugify::is_loaded(plugify::StrView::new("imomoe_admin"), plugify::StrView::new(">=0.5.0"))
    }
}

fn subtitle_provider_loaded() -> bool {
    #[cfg(test)]
    {
        true
    }
    #[cfg(not(test))]
    {
        plugify::is_loaded(plugify::StrView::new("imomoe_native_base"), plugify::StrView::new(">=0.7.1"))
    }
}

pub(crate) fn register_admin_entry() {
    if !admin_provider_loaded() {
        return;
    }
    let Some(register) = (unsafe { std::ptr::addr_of!(__imomoe_admin_RegisterAdminMenuEntry).read() }) else {
        return;
    };
    let registered = unsafe {
        register(
            &Str::from_str(ADMIN_ENTRY_ID),
            &Str::from_str(ADMIN_OWNER_PLUGIN),
            &Str::from_str(ADMIN_TITLE_ZH),
            &Str::from_str(ADMIN_TITLE_EN),
            on_admin_can_access,
            on_admin_open,
        )
    };
    if !registered {
        logging::event(LogLevel::Warn, "menu", "event=admin_menu_register_failed");
    }
}

fn unregister_admin_entry() {
    if !admin_provider_loaded() {
        return;
    }
    if let Some(unregister) = unsafe { std::ptr::addr_of!(__imomoe_admin_UnregisterAdminMenuEntry).read() } {
        unsafe { unregister(&Str::from_str(ADMIN_ENTRY_ID)) };
    }
}

fn open_admin_root(slot: i32) -> bool {
    if !admin_provider_loaded() {
        return false;
    }
    unsafe { std::ptr::addr_of!(__imomoe_admin_OpenAdminMenu).read() }.is_some_and(|open| unsafe { open(slot) })
}

unsafe extern "C" fn on_admin_can_access(slot: i32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        crate::callbacks_active() && live_human_in_game(slot) && has_admin_access(slot)
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn on_admin_open(slot: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() {
            return;
        }
        if let Some(message) = open_route_for_slot(slot, Route::Admin, true)
            && !message.is_empty()
        {
            i18n::send_chat(slot, &message);
        }
    }));
}

#[derive(Clone, Copy)]
struct MenuBridge {
    is_registered: s2sdk::_IsMenuTypeRegistered,
    create: s2sdk::_CreateMenu,
    set_pagination: s2sdk::_SetMenuPagination,
    set_exit_back: s2sdk::_SetMenuExitBackButton,
    set_close_on_select: s2sdk::_SetMenuCloseOnSelect,
    add_item: s2sdk::_AddMenuItem,
    set_item_display: s2sdk::_SetMenuItemDisplay,
    set_item_style: s2sdk::_SetMenuItemStyle,
    display: s2sdk::_DisplayMenu,
    get_client_menu: s2sdk::_GetClientMenu,
    get_client_offset: s2sdk::_GetClientMenuOffset,
    next_page: s2sdk::_MenuNextPage,
    set_toggle: imomoe_native_base::_SetCustomHudMenuToggle,
    set_subtitle: Option<imomoe_native_base::_SetCustomHudMenuSubtitle>,
    set_timeout: Option<imomoe_native_base::_SetCustomHudMenuTimeout>,
    set_root_class: Option<imomoe_native_base::_SetCustomHudMenuRootClass>,
    refresh: imomoe_native_base::_RefreshCustomHudMenu,
}

impl MenuBridge {
    fn probe() -> Option<Self> {
        let bridge = unsafe {
            Self {
                is_registered: s2sdk::__s2sdk_IsMenuTypeRegistered?,
                create: s2sdk::__s2sdk_CreateMenu?,
                set_pagination: s2sdk::__s2sdk_SetMenuPagination?,
                set_exit_back: s2sdk::__s2sdk_SetMenuExitBackButton?,
                set_close_on_select: s2sdk::__s2sdk_SetMenuCloseOnSelect?,
                add_item: s2sdk::__s2sdk_AddMenuItem?,
                set_item_display: s2sdk::__s2sdk_SetMenuItemDisplay?,
                set_item_style: s2sdk::__s2sdk_SetMenuItemStyle?,
                display: s2sdk::__s2sdk_DisplayMenu?,
                get_client_menu: s2sdk::__s2sdk_GetClientMenu?,
                get_client_offset: s2sdk::__s2sdk_GetClientMenuOffset?,
                next_page: s2sdk::__s2sdk_MenuNextPage?,
                set_toggle: imomoe_native_base::__imomoe_native_base_SetCustomHudMenuToggle?,
                set_subtitle: subtitle_provider_loaded()
                    .then_some(imomoe_native_base::__imomoe_native_base_SetCustomHudMenuSubtitle)
                    .flatten(),
                set_timeout: None,
                set_root_class: None,
                refresh: imomoe_native_base::__imomoe_native_base_RefreshCustomHudMenu?,
            }
        };
        if !custom_hud::provider_loaded() {
            return None;
        }
        let loaded_072 = custom_hud::provider_072_loaded();
        Some(Self {
            set_timeout: loaded_072
                .then_some(unsafe { imomoe_native_base::__imomoe_native_base_SetCustomHudMenuTimeout })
                .flatten(),
            set_root_class: loaded_072
                .then_some(unsafe { imomoe_native_base::__imomoe_native_base_SetCustomHudMenuRootClass })
                .flatten(),
            ..bridge
        })
    }

    fn backend_ready(self) -> bool {
        (unsafe { (self.is_registered)(&Str::from_str(HUD_TYPE)) })
            && custom_hud::layout_mounted(&Str::from_str(MENU_LAYOUT))
            && custom_hud::layout_mounted(&Str::from_str(MENU_STYLE))
    }

    fn push_subtitle(self, id: MenuId, secs: u32) -> bool {
        let Some(set_subtitle) = self.set_subtitle else {
            return false;
        };
        let label = format!("{secs}s");
        unsafe { set_subtitle(id, &Str::from_str(&label)) }
    }
}

fn remaining_seconds(deadline: Instant, now: Instant) -> Option<u32> {
    let remaining = deadline.checked_duration_since(now)?;
    if remaining.is_zero() {
        return None;
    }
    Some(remaining.as_secs().saturating_add(u64::from(remaining.subsec_nanos() > 0)) as u32)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AdminAccess {
    pub next: bool,
    pub enable: bool,
    pub reload: bool,
}

impl AdminAccess {
    fn for_slot(slot: i32) -> Self {
        Self {
            next: Command::Next(NextMode::Random).authorize(slot).is_ok(),
            enable: Command::Enable(true).authorize(slot).is_ok(),
            reload: Command::Reload.authorize(slot).is_ok(),
        }
    }

    pub(crate) fn any(self) -> bool {
        self.next || self.enable || self.reload
    }
}

pub(crate) fn has_admin_access(slot: i32) -> bool {
    AdminAccess::for_slot(slot).any()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeStatus {
    Eligible,
    Disabled,
    Missing,
}

#[derive(Clone, Debug)]
pub(crate) struct AdminModeEntry {
    pub id: String,
    pub name: String,
    pub status: ModeStatus,
    pub is_current: bool,
    pub is_forced_next: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct MenuLabels {
    pub title: String,
    pub footer_toggle: String,
    pub active_suffix: String,
    pub root_round_info: String,
    pub root_settings: String,
    pub root_shop: String,
    pub root_help: String,
    pub root_admin: String,
    pub info_title: String,
    pub info_print_chat: String,
    pub settings_title: String,
    pub knock_options: [(Knock, String); 3],
    pub nvg_label: String,
    pub shop_title: String,
    pub shop_c4: String,
    pub shop_suicide: String,
    pub shop_chicken: String,
    pub shop_healthshot: String,
    pub shop_insufficient_suffix: String,
    pub shop_insufficient_or_score_suffix: String,
    pub help_title: String,
    pub admin_title: String,
    pub admin_next_item: String,
    pub admin_enable_item: String,
    pub admin_reload_item: String,
    pub admin_status_item: String,
    pub admin_next_title: String,
    pub admin_random_reset: String,
    pub admin_next_bucket_template: String,
    pub admin_next_unavailable_item: String,
    pub admin_next_unavailable_title: String,
    pub admin_status_title: String,
    pub tag_current: String,
    pub tag_next: String,
    pub tag_disabled: String,
    pub tag_missing: String,
    pub admin_status_lines: [String; 5],
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub connection_id: Option<u64>,
    pub account: Option<u64>,
    pub can_knock: bool,
    pub knock: Knock,
    pub can_nvg: bool,
    pub can_buy_c4: bool,
    pub can_suicide: bool,
    pub can_buy_chicken: bool,
    pub can_buy_healthshot: bool,
    pub shop_c4_affordable: bool,
    pub shop_suicide_affordable: bool,
    pub shop_chicken_affordable: bool,
    pub shop_healthshot_affordable: bool,
    pub shop_c4_allow_score: bool,
    pub shop_suicide_allow_score: bool,
    pub shop_chicken_allow_score: bool,
    pub shop_healthshot_allow_score: bool,
    pub shop_cash_line: Option<String>,
    pub info_rows: Vec<String>,
    pub help_rows: Vec<String>,
    pub forced_next_is_random: bool,
    pub target_enabled_after_toggle: bool,
    pub modes: Vec<AdminModeEntry>,
    pub labels: MenuLabels,
}

impl Snapshot {
    fn has_settings(&self) -> bool {
        self.can_knock || self.can_nvg
    }

    fn has_shop(&self) -> bool {
        self.can_buy_c4 || self.can_suicide || self.can_buy_chicken || self.can_buy_healthshot
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Root,
    RoundInfo,
    Settings,
    Shop,
    Help,
    Admin,
    AdminNextMode,
    AdminNextBucket(usize),
    AdminNextUnavailable,
    AdminStatus,
}

impl Route {
    fn parent(self) -> Option<Self> {
        match self {
            Self::Root => None,
            Self::RoundInfo | Self::Settings | Self::Shop | Self::Help | Self::Admin => Some(Self::Root),
            Self::AdminNextMode | Self::AdminStatus => Some(Self::Admin),
            Self::AdminNextBucket(_) | Self::AdminNextUnavailable => Some(Self::AdminNextMode),
        }
    }

    fn is_admin(self) -> bool {
        matches!(
            self,
            Self::Admin | Self::AdminNextMode | Self::AdminNextBucket(_) | Self::AdminNextUnavailable | Self::AdminStatus
        )
    }

    fn is_admin_next(self) -> bool {
        matches!(self, Self::AdminNextMode | Self::AdminNextBucket(_) | Self::AdminNextUnavailable)
    }

    fn is_info_view(self) -> bool {
        matches!(self, Self::RoundInfo | Self::Help | Self::AdminStatus)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowAction {
    None,
    Navigate(Route),
    Command(MenuCommand),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuCommand {
    PrintInfo,
    Knock(Knock),
    NightVision,
    C4,
    Suicide,
    Chicken,
    Healthshot,
    NextRandom,
    NextMode(String),
    Enable(bool),
    Reload,
}

impl MenuCommand {
    fn into_command(self) -> Option<Command> {
        Some(match self {
            Self::PrintInfo => return None,
            Self::Knock(knock) => Command::Knock(Some(knock)),
            Self::NightVision => Command::NightVision,
            Self::C4 => Command::C4,
            Self::Suicide => Command::Suicide,
            Self::Chicken => Command::Chicken,
            Self::Healthshot => Command::Healthshot,
            Self::NextRandom => Command::Next(NextMode::Random),
            Self::NextMode(id) => Command::Next(NextMode::Id(id)),
            Self::Enable(enabled) => Command::Enable(enabled),
            Self::Reload => Command::Reload,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ViewItem {
    label: String,
    style: MenuItemStyle,
    action: RowAction,
}

impl ViewItem {
    fn row(label: impl Into<String>, action: RowAction) -> Self {
        Self {
            label: label.into(),
            style: MenuItemStyle::Default,
            action,
        }
    }

    fn disabled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: MenuItemStyle::Disabled,
            action: RowAction::None,
        }
    }

    fn spacer() -> Self {
        Self {
            label: String::new(),
            style: MenuItemStyle::Spacer,
            action: RowAction::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct View {
    title: String,
    items: Vec<ViewItem>,
}

fn format_mode_label(entry: &AdminModeEntry, labels: &MenuLabels) -> String {
    let mut tags = Vec::new();
    if entry.is_current {
        tags.push(labels.tag_current.as_str());
    }
    if entry.is_forced_next {
        tags.push(labels.tag_next.as_str());
    }
    match entry.status {
        ModeStatus::Eligible => {}
        ModeStatus::Disabled => tags.push(labels.tag_disabled.as_str()),
        ModeStatus::Missing => tags.push(labels.tag_missing.as_str()),
    }
    let prefix = if tags.is_empty() {
        String::new()
    } else {
        format!("[{}] ", tags.join("/"))
    };
    if entry.name.is_empty() || entry.name == entry.id {
        format!("{prefix}{}", entry.id)
    } else {
        format!("{prefix}{} · {}", entry.id, entry.name)
    }
}

fn build_view(route: Route, snapshot: &Snapshot, access: AdminAccess) -> Option<View> {
    let labels = &snapshot.labels;
    match route {
        Route::Root => {
            let mut items = vec![ViewItem::row(&labels.root_round_info, RowAction::Navigate(Route::RoundInfo))];
            if snapshot.has_settings() {
                items.push(ViewItem::row(&labels.root_settings, RowAction::Navigate(Route::Settings)));
            }
            if snapshot.has_shop() {
                items.push(ViewItem::row(&labels.root_shop, RowAction::Navigate(Route::Shop)));
            }
            items.push(ViewItem::row(&labels.root_help, RowAction::Navigate(Route::Help)));
            if access.any() {
                items.push(ViewItem::spacer());
                items.push(ViewItem::row(&labels.root_admin, RowAction::Navigate(Route::Admin)));
            }
            Some(View {
                title: labels.title.clone(),
                items,
            })
        }
        Route::RoundInfo => {
            let mut items: Vec<ViewItem> = snapshot.info_rows.iter().map(ViewItem::disabled).collect();
            items.push(ViewItem::spacer());
            items.push(ViewItem::row(&labels.info_print_chat, RowAction::Command(MenuCommand::PrintInfo)));
            Some(View {
                title: labels.info_title.clone(),
                items,
            })
        }
        Route::Help => Some(View {
            title: labels.help_title.clone(),
            items: snapshot.help_rows.iter().map(ViewItem::disabled).collect(),
        }),
        Route::Settings => {
            if !snapshot.has_settings() {
                return None;
            }
            let mut items = Vec::new();
            if snapshot.can_knock {
                for (value, label) in &labels.knock_options {
                    let text = if snapshot.knock == *value {
                        format!("{label}{}", labels.active_suffix)
                    } else {
                        label.clone()
                    };
                    items.push(ViewItem::row(text, RowAction::Command(MenuCommand::Knock(*value))));
                }
            }
            if snapshot.can_knock && snapshot.can_nvg {
                items.push(ViewItem::spacer());
            }
            if snapshot.can_nvg {
                items.push(ViewItem::row(&labels.nvg_label, RowAction::Command(MenuCommand::NightVision)));
            }
            Some(View {
                title: labels.settings_title.clone(),
                items,
            })
        }
        Route::Shop => {
            if !snapshot.has_shop() {
                return None;
            }
            let mut items = Vec::new();
            if let Some(cash_line) = &snapshot.shop_cash_line {
                items.push(ViewItem::disabled(cash_line));
            }
            for (enabled, affordable, allow_score, label, command) in [
                (
                    snapshot.can_buy_c4,
                    snapshot.shop_c4_affordable,
                    snapshot.shop_c4_allow_score,
                    &labels.shop_c4,
                    MenuCommand::C4,
                ),
                (
                    snapshot.can_suicide,
                    snapshot.shop_suicide_affordable,
                    snapshot.shop_suicide_allow_score,
                    &labels.shop_suicide,
                    MenuCommand::Suicide,
                ),
                (
                    snapshot.can_buy_chicken,
                    snapshot.shop_chicken_affordable,
                    snapshot.shop_chicken_allow_score,
                    &labels.shop_chicken,
                    MenuCommand::Chicken,
                ),
                (
                    snapshot.can_buy_healthshot,
                    snapshot.shop_healthshot_affordable,
                    snapshot.shop_healthshot_allow_score,
                    &labels.shop_healthshot,
                    MenuCommand::Healthshot,
                ),
            ] {
                if !enabled {
                    continue;
                }
                if affordable {
                    items.push(ViewItem::row(label, RowAction::Command(command)));
                } else {
                    let suffix = if allow_score {
                        &labels.shop_insufficient_or_score_suffix
                    } else {
                        &labels.shop_insufficient_suffix
                    };
                    items.push(ViewItem::disabled(format!("{label}{suffix}")));
                }
            }
            Some(View {
                title: labels.shop_title.clone(),
                items,
            })
        }
        Route::Admin => {
            if !access.any() {
                return None;
            }
            let mut items = Vec::new();
            if access.next {
                items.push(ViewItem::row(&labels.admin_next_item, RowAction::Navigate(Route::AdminNextMode)));
            }
            if access.enable {
                items.push(ViewItem::row(
                    &labels.admin_enable_item,
                    RowAction::Command(MenuCommand::Enable(snapshot.target_enabled_after_toggle)),
                ));
            }
            if access.reload {
                items.push(ViewItem::row(&labels.admin_reload_item, RowAction::Command(MenuCommand::Reload)));
            }
            items.push(ViewItem::row(&labels.admin_status_item, RowAction::Navigate(Route::AdminStatus)));
            Some(View {
                title: labels.admin_title.clone(),
                items,
            })
        }
        Route::AdminNextMode => {
            if !access.next {
                return None;
            }
            let random_label = if snapshot.forced_next_is_random {
                format!("{}{}", labels.admin_random_reset, labels.active_suffix)
            } else {
                labels.admin_random_reset.clone()
            };
            let eligible: Vec<&AdminModeEntry> = snapshot.modes.iter().filter(|mode| mode.status == ModeStatus::Eligible).collect();
            let unavailable_count = snapshot.modes.len().saturating_sub(eligible.len());
            let mut items = Vec::new();
            items.push(ViewItem::row(random_label, RowAction::Command(MenuCommand::NextRandom)));
            if eligible.len() > NEXT_MODE_BUCKET_SIZE {
                for mode in eligible.iter().filter(|mode| mode.is_current || mode.is_forced_next) {
                    items.push(ViewItem::row(
                        format_mode_label(mode, labels),
                        RowAction::Command(MenuCommand::NextMode(mode.id.clone())),
                    ));
                }
                for (bucket_idx, chunk) in eligible.chunks(NEXT_MODE_BUCKET_SIZE).enumerate() {
                    let start = bucket_idx * NEXT_MODE_BUCKET_SIZE + 1;
                    let end = start + chunk.len() - 1;
                    let label = labels
                        .admin_next_bucket_template
                        .replace("{start}", &start.to_string())
                        .replace("{end}", &end.to_string())
                        .replace("{count}", &chunk.len().to_string());
                    items.push(ViewItem::row(label, RowAction::Navigate(Route::AdminNextBucket(bucket_idx))));
                }
            } else {
                for mode in eligible {
                    items.push(ViewItem::row(
                        format_mode_label(mode, labels),
                        RowAction::Command(MenuCommand::NextMode(mode.id.clone())),
                    ));
                }
            }
            if unavailable_count > 0 {
                items.push(ViewItem::spacer());
                items.push(ViewItem::row(
                    labels.admin_next_unavailable_item.replace("{count}", &unavailable_count.to_string()),
                    RowAction::Navigate(Route::AdminNextUnavailable),
                ));
            }
            Some(View {
                title: labels.admin_next_title.clone(),
                items,
            })
        }
        Route::AdminNextBucket(bucket_idx) => {
            if !access.next {
                return None;
            }
            let eligible: Vec<&AdminModeEntry> = snapshot.modes.iter().filter(|mode| mode.status == ModeStatus::Eligible).collect();
            let chunk = eligible.chunks(NEXT_MODE_BUCKET_SIZE).nth(bucket_idx)?;
            let start = bucket_idx * NEXT_MODE_BUCKET_SIZE + 1;
            let end = start + chunk.len() - 1;
            Some(View {
                title: format!("{} ({start}–{end})", labels.admin_next_title),
                items: chunk
                    .iter()
                    .map(|mode| {
                        ViewItem::row(
                            format_mode_label(mode, labels),
                            RowAction::Command(MenuCommand::NextMode(mode.id.clone())),
                        )
                    })
                    .collect(),
            })
        }
        Route::AdminNextUnavailable => {
            if !access.next {
                return None;
            }
            let items: Vec<ViewItem> = snapshot
                .modes
                .iter()
                .filter(|mode| mode.status != ModeStatus::Eligible)
                .map(|mode| ViewItem::disabled(format_mode_label(mode, labels)))
                .collect();
            if items.is_empty() {
                return None;
            }
            Some(View {
                title: labels.admin_next_unavailable_title.clone(),
                items,
            })
        }
        Route::AdminStatus => {
            if !access.any() {
                return None;
            }
            Some(View {
                title: labels.admin_status_title.clone(),
                items: labels.admin_status_lines.iter().map(ViewItem::disabled).collect(),
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PreferenceKey {
    Account(u64),
    Connection(u64),
}

impl PreferenceKey {
    fn from_identity(account: Option<u64>, connection_id: Option<u64>) -> Option<Self> {
        account.map(Self::Account).or_else(|| connection_id.map(Self::Connection))
    }
}

#[derive(Clone)]
struct Session {
    id: MenuId,
    route: Route,
    view: View,
    offset: i32,
    close_on_select: bool,
    return_to_admin: bool,
    account: Option<u64>,
    connection_id: Option<u64>,
    footer_label: String,
    deadline: Instant,
    last_shown_seconds: Option<u32>,
    last_live_refresh: Instant,
}

impl Session {
    fn identity_matches(&self, account: Option<u64>, connection_id: Option<u64>) -> bool {
        self.connection_id.is_some() && self.connection_id == connection_id && self.account == account
    }
}

enum MenuEvent {
    Select { id: MenuId, slot: i32, param: i32 },
    Cancel { id: MenuId, slot: i32, param: i32 },
    End { id: MenuId, slot: i32 },
    Toggle { id: MenuId, slot: i32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PendingDisconnect {
    slot: i32,
    account: Option<u64>,
    connection_id: Option<u64>,
}

#[derive(Default)]
struct PendingCloses {
    close_all: bool,
    disconnects: Vec<PendingDisconnect>,
}

#[derive(Default)]
struct MenuState {
    sessions: HashMap<i32, Session>,
    close_preferences: HashMap<PreferenceKey, bool>,
}

static EVENTS: Mutex<Vec<MenuEvent>> = Mutex::new(Vec::new());
static PENDING_CLOSES: Mutex<PendingCloses> = Mutex::new(PendingCloses {
    close_all: false,
    disconnects: Vec::new(),
});
static STATE: LazyLock<Mutex<MenuState>> = LazyLock::new(Mutex::default);

pub(crate) fn queue_close_all() {
    let mut pending = PENDING_CLOSES.lock().unwrap_or_else(|p| p.into_inner());
    pending.close_all = true;
    pending.disconnects.clear();
}

pub(crate) fn queue_close_slot(slot: i32, account: Option<u64>, connection_id: Option<u64>) {
    let mut pending = PENDING_CLOSES.lock().unwrap_or_else(|p| p.into_inner());
    let entry = PendingDisconnect {
        slot,
        account,
        connection_id,
    };
    if !pending.close_all && !pending.disconnects.contains(&entry) {
        pending.disconnects.push(entry);
    }
}

pub(crate) fn bound_authenticated_id(slot: i32) -> Option<u64> {
    let (max_clients, in_game, fake_client, authorized, steam_id) = unsafe {
        (
            s2sdk::__s2sdk_GetMaxClients,
            s2sdk::__s2sdk_IsClientInGame,
            s2sdk::__s2sdk_IsFakeClient,
            s2sdk::__s2sdk_IsClientAuthorized,
            s2sdk::__s2sdk_GetClientSteamID64,
        )
    };
    if max_clients.is_some() && in_game.is_some() && fake_client.is_some() && authorized.is_some() && steam_id.is_some() {
        preferences::authenticated_id(slot)
    } else {
        None
    }
}

fn destroy_menu(bridge: Option<MenuBridge>, id: MenuId) {
    if id == 0 {
        return;
    }
    if let Some(bridge) = bridge {
        unsafe { (bridge.set_toggle)(id, &Str::new(), false, on_toggle) };
        if let Some(set_subtitle) = bridge.set_subtitle {
            unsafe { set_subtitle(id, &Str::new()) };
        }
    }
    // Destroy the S2SDK menu handle even if imomoe_native_base has unloaded.
    if let Some(destroy) = unsafe { s2sdk::__s2sdk_DestroyMenu } {
        unsafe { destroy(id) };
    }
}

fn live_human_in_game(slot: i32) -> bool {
    let (Some(max_clients), Some(in_game), Some(fake_client)) =
        (unsafe { (s2sdk::__s2sdk_GetMaxClients, s2sdk::__s2sdk_IsClientInGame, s2sdk::__s2sdk_IsFakeClient) })
    else {
        return false;
    };
    slot >= 0 && slot < unsafe { max_clients() } && unsafe { in_game(slot) } && !unsafe { fake_client(slot) }
}

fn preference_for(account: Option<u64>, connection_id: Option<u64>) -> bool {
    let state = STATE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(account) = account
        && let Some(&pref) = state.close_preferences.get(&PreferenceKey::Account(account))
    {
        return pref;
    }
    if let Some(conn) = connection_id
        && let Some(&pref) = state.close_preferences.get(&PreferenceKey::Connection(conn))
    {
        return pref;
    }
    true
}

fn save_preference(account: Option<u64>, connection_id: Option<u64>, value: bool) {
    if let Some(key) = PreferenceKey::from_identity(account, connection_id) {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).close_preferences.insert(key, value);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_and_display(
    bridge: MenuBridge,
    slot: i32,
    route: Route,
    snapshot: &Snapshot,
    access: AdminAccess,
    offset: i32,
    close_on_select: bool,
    return_to_admin: bool,
    existing_deadline: Option<Instant>,
) -> Option<Session> {
    let view = build_view(route, snapshot, access)?;
    let callback: MenuHandlerCallback = on_menu;
    let id = unsafe { (bridge.create)(&Str::from_str(&view.title), callback, &Str::from_str(HUD_TYPE)) };
    if id == 0 {
        return None;
    }
    let page_offset = offset.clamp(0, (view.items.len().saturating_sub(1) as i32) / PAGE_SIZE * PAGE_SIZE);
    let empty_info = Str::new();
    let built = unsafe {
        (bridge.set_pagination)(id, PAGE_SIZE)
            && (bridge.set_exit_back)(id, route.parent().is_some())
            && (bridge.set_close_on_select)(id, false)
            && view
                .items
                .iter()
                .enumerate()
                .all(|(idx, item)| (bridge.add_item)(id, &empty_info, &Str::from_str(&item.label), item.style) == idx as i32)
    };
    let now = Instant::now();
    let deadline = existing_deadline.unwrap_or_else(|| now + Duration::from_secs(TIMEOUT_SECONDS));
    let initial_secs = remaining_seconds(deadline, now).unwrap_or(1);
    let mut last_shown_seconds = None;
    if built {
        if let Some(set_root_class) = bridge.set_root_class {
            let _ = unsafe { set_root_class(id, &Str::from_str("info-view"), route.is_info_view()) };
        }
        if let Some(set_timeout) = bridge.set_timeout {
            let _ = unsafe { set_timeout(id, initial_secs as i32) };
        } else if bridge.push_subtitle(id, initial_secs) {
            last_shown_seconds = Some(initial_secs);
        }
    }
    let footer_label = snapshot.labels.footer_toggle.clone();
    let displayed = built
        && unsafe {
            (bridge.set_toggle)(id, &Str::from_str(&footer_label), close_on_select, on_toggle)
                && (bridge.display)(id, slot, 0)
                && (bridge.get_client_menu)(slot) == id
                && (0..page_offset / PAGE_SIZE).all(|_| (bridge.next_page)(slot) && (bridge.get_client_menu)(slot) == id)
        };
    if displayed {
        Some(Session {
            id,
            route,
            view,
            offset: page_offset,
            close_on_select,
            return_to_admin,
            account: snapshot.account,
            connection_id: snapshot.connection_id,
            footer_label,
            deadline,
            last_shown_seconds,
            last_live_refresh: now,
        })
    } else {
        destroy_menu(Some(bridge), id);
        None
    }
}

pub(crate) fn open_for_slot(slot: i32) -> Option<String> {
    open_route_for_slot(slot, Route::Root, false)
}

fn open_route_for_slot(slot: i32, route: Route, return_to_admin: bool) -> Option<String> {
    if slot < 0 {
        return crate::menu_text(slot, "menu.player_only");
    }
    if !live_human_in_game(slot) {
        return None;
    }
    if quick_defuse_hud::is_open(slot) {
        return crate::menu_text(slot, "menu.busy_quick_defuse");
    }
    if choice_hud::is_captured(slot) {
        return crate::menu_text(slot, "menu.busy_choice_card");
    }
    let Some(bridge) = MenuBridge::probe().filter(|bridge| bridge.backend_ready()) else {
        return crate::menu_text(slot, "menu.unavailable");
    };
    let previous = STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.remove(&slot);
    if let Some(previous) = previous {
        destroy_menu(Some(bridge), previous.id);
    }
    if custom_hud::has_hud_capture(slot) && unsafe { (bridge.get_client_menu)(slot) } == 0 {
        return crate::menu_text(slot, "menu.busy");
    }

    let access = AdminAccess::for_slot(slot);
    let snapshot = crate::menu_snapshot(slot, route.is_admin_next(), access.any())?;
    if route != Route::Root && build_view(route, &snapshot, access).is_none() {
        return if route.is_admin() {
            crate::menu_text(slot, "command.permission_denied")
        } else {
            None
        };
    }
    let close_on_select = preference_for(snapshot.account, snapshot.connection_id);
    let Some(session) = build_and_display(bridge, slot, route, &snapshot, access, 0, close_on_select, return_to_admin, None) else {
        logging::event(LogLevel::Warn, "menu", &format!("event=menu_display_failed slot={slot}"));
        return crate::menu_text(slot, "menu.unavailable");
    };
    STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
    None
}

pub(crate) fn disconnect(slot: i32, account: Option<u64>, connection_id: Option<u64>) {
    disconnect_internal(slot, account, connection_id, false);
}

fn disconnect_internal(slot: i32, account: Option<u64>, connection_id: Option<u64>, match_identity: bool) {
    let mut removed_session_id = None;
    {
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        let matches_occupant = !match_identity
            || state
                .sessions
                .get(&slot)
                .is_some_and(|session| session.connection_id.is_some() && session.connection_id == connection_id);
        let removed = if matches_occupant { state.sessions.remove(&slot) } else { None };
        for acc in [account, removed.as_ref().and_then(|s| s.account)].into_iter().flatten() {
            state.close_preferences.remove(&PreferenceKey::Account(acc));
        }
        for conn in [connection_id, removed.as_ref().and_then(|s| s.connection_id)].into_iter().flatten() {
            state.close_preferences.remove(&PreferenceKey::Connection(conn));
        }
        if let Some(session) = removed {
            removed_session_id = Some(session.id);
        }
    }
    if let Some(id) = removed_session_id {
        destroy_menu(MenuBridge::probe(), id);
        EVENTS.lock().unwrap_or_else(|p| p.into_inner()).retain(|event| match event {
            MenuEvent::Select { id: event_id, .. }
            | MenuEvent::Cancel { id: event_id, .. }
            | MenuEvent::End { id: event_id, .. }
            | MenuEvent::Toggle { id: event_id, .. } => *event_id != id,
        });
    } else if !match_identity {
        EVENTS.lock().unwrap_or_else(|p| p.into_inner()).retain(|event| match event {
            MenuEvent::Select { slot: s, .. }
            | MenuEvent::Cancel { slot: s, .. }
            | MenuEvent::End { slot: s, .. }
            | MenuEvent::Toggle { slot: s, .. } => *s != slot,
        });
    }
}

pub(super) fn is_open(slot: i32) -> bool {
    STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.contains_key(&slot)
}

pub(crate) fn close_all() {
    EVENTS.lock().unwrap_or_else(|p| p.into_inner()).clear();
    {
        let mut pending = PENDING_CLOSES.lock().unwrap_or_else(|p| p.into_inner());
        pending.close_all = false;
        pending.disconnects.clear();
    }
    let sessions: Vec<Session> = {
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        state.sessions.drain().map(|(_, session)| session).collect()
    };
    let bridge = MenuBridge::probe();
    for session in sessions {
        destroy_menu(bridge, session.id);
    }
}

pub(crate) fn shutdown() {
    unregister_admin_entry();
    close_all();
    STATE.lock().unwrap_or_else(|p| p.into_inner()).close_preferences.clear();
}

pub(crate) fn process_pending_closes() {
    let (close_all_flag, disconnects) = {
        let mut pending = PENDING_CLOSES.lock().unwrap_or_else(|p| p.into_inner());
        let all = std::mem::take(&mut pending.close_all);
        let disconnects = std::mem::take(&mut pending.disconnects);
        (all, disconnects)
    };
    if close_all_flag {
        close_all();
        return;
    }
    for entry in disconnects {
        disconnect_internal(entry.slot, entry.account, entry.connection_id, true);
    }
}

pub(crate) fn process_events() {
    process_pending_closes();
    let events: Vec<MenuEvent> = {
        let mut queue = EVENTS.lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *queue)
    };
    if !events.is_empty() {
        let Some(bridge) = MenuBridge::probe() else {
            close_all();
            return;
        };
        let mut refreshed_menus: HashSet<MenuId> = HashSet::new();
        let mut toggled_menus: HashSet<MenuId> = HashSet::new();
        for event in events {
            match event {
                MenuEvent::Toggle { id, slot } => {
                    if toggled_menus.insert(id) {
                        handle_toggle(bridge, slot, id);
                    }
                }
                MenuEvent::Select { id, slot, param } => {
                    if refreshed_menus.contains(&id) {
                        continue;
                    }
                    if handle_select(bridge, slot, id, param) {
                        refreshed_menus.insert(id);
                    }
                }
                MenuEvent::Cancel { id, slot, param } => handle_cancel(bridge, slot, id, param),
                MenuEvent::End { id, slot } => handle_end(bridge, slot, id),
            }
        }
    }
    tick_sessions();
}

fn tick_sessions() {
    let active: Vec<(i32, MenuId)> = {
        let state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        if state.sessions.is_empty() {
            return;
        }
        state.sessions.iter().map(|(&slot, session)| (slot, session.id)).collect()
    };
    let Some(bridge) = MenuBridge::probe() else {
        close_all();
        return;
    };
    let now = Instant::now();
    for (slot, id) in active {
        let current_menu = unsafe { (bridge.get_client_menu)(slot) };
        let Some(mut session) = take_matching_session(slot, id) else {
            continue;
        };
        if current_menu != id {
            if bridge.set_timeout.is_none() && remaining_seconds(session.deadline, now).is_none() {
                destroy_menu(Some(bridge), id);
            } else {
                STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
            }
            continue;
        }
        if !session_identity_valid(slot, &session) {
            destroy_menu(Some(bridge), id);
            continue;
        }
        let offset = unsafe { (bridge.get_client_offset)(slot) }.max(0);
        if offset != session.offset {
            session.offset = offset;
            session.deadline = now + Duration::from_secs(TIMEOUT_SECONDS);
        }
        if bridge.set_timeout.is_none() {
            let Some(secs) = remaining_seconds(session.deadline, now) else {
                destroy_menu(Some(bridge), id);
                continue;
            };
            if Some(secs) != session.last_shown_seconds && bridge.push_subtitle(id, secs) {
                session.last_shown_seconds = Some(secs);
            }
        }
        if now.saturating_duration_since(session.last_live_refresh) < Duration::from_secs(1) {
            STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
            continue;
        }
        session.last_live_refresh = now;
        let access = AdminAccess::for_slot(slot);
        let Some(snapshot) = crate::menu_snapshot(slot, session.route.is_admin_next(), access.any()) else {
            STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
            continue;
        };
        apply_live_view_update(bridge, slot, session, &snapshot, access, now, true);
    }
}

fn take_matching_session(slot: i32, id: MenuId) -> Option<Session> {
    let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
    if state.sessions.get(&slot).is_some_and(|session| session.id == id) {
        state.sessions.remove(&slot)
    } else {
        None
    }
}

fn current_connection_id(slot: i32) -> Option<u64> {
    let guard = crate::RUNTIME.try_lock().ok()?;
    guard.as_ref().and_then(|runtime| runtime.command_connection_id(slot))
}

fn session_identity_valid(slot: i32, session: &Session) -> bool {
    live_human_in_game(slot) && session.identity_matches(preferences::authenticated_id(slot), current_connection_id(slot))
}

fn handle_toggle(bridge: MenuBridge, slot: i32, id: MenuId) {
    if unsafe { (bridge.get_client_menu)(slot) } != id {
        return;
    }
    let Some(mut session) = take_matching_session(slot, id) else {
        return;
    };
    if !session_identity_valid(slot, &session) {
        destroy_menu(Some(bridge), id);
        return;
    }
    session.close_on_select = !session.close_on_select;
    save_preference(session.account, session.connection_id, session.close_on_select);
    let admin_ok = match session.route {
        Route::Admin | Route::AdminStatus => AdminAccess::for_slot(slot).any(),
        route if route.is_admin_next() => AdminAccess::for_slot(slot).next,
        _ => true,
    };
    if !admin_ok {
        if session.return_to_admin {
            destroy_menu(Some(bridge), id);
        } else {
            show_route(bridge, slot, Some(session), Route::Root, 0, None);
        }
        return;
    }
    let now = Instant::now();
    session.deadline = now + Duration::from_secs(TIMEOUT_SECONDS);
    if bridge.set_timeout.is_none()
        && let Some(secs) = remaining_seconds(session.deadline, now)
        && Some(secs) != session.last_shown_seconds
        && bridge.push_subtitle(id, secs)
    {
        session.last_shown_seconds = Some(secs);
    }
    let ok =
        unsafe { (bridge.set_toggle)(id, &Str::from_str(&session.footer_label), session.close_on_select, on_toggle) && (bridge.refresh)(slot, id) };
    if ok {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
    } else {
        destroy_menu(Some(bridge), id);
    }
}

fn handle_select(bridge: MenuBridge, slot: i32, id: MenuId, param: i32) -> bool {
    if unsafe { (bridge.get_client_menu)(slot) } != id {
        return false;
    }
    let Some(mut session) = take_matching_session(slot, id) else {
        return false;
    };
    if !session_identity_valid(slot, &session) {
        destroy_menu(Some(bridge), id);
        return false;
    }
    let Ok(row) = usize::try_from(param) else {
        destroy_menu(Some(bridge), id);
        return false;
    };
    let Some(item) = session.view.items.get(row) else {
        destroy_menu(Some(bridge), id);
        return false;
    };
    if item.style != MenuItemStyle::Default {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
        return false;
    }
    session.offset = unsafe { (bridge.get_client_offset)(slot) }.max(0);
    match item.action.clone() {
        RowAction::None => {
            STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
            false
        }
        RowAction::Navigate(target_route) => {
            show_route(bridge, slot, Some(session), target_route, 0, None);
            false
        }
        RowAction::Command(menu_cmd) => {
            let reply = match menu_cmd.into_command() {
                Some(command) => crate::run_menu_command(slot, command),
                None => crate::menu_info_text(slot),
            };
            if let Some(message) = reply.filter(|m| !m.is_empty()) {
                i18n::send_chat(slot, &message);
            }
            if session.close_on_select {
                destroy_menu(Some(bridge), id);
                return false;
            }
            refresh_or_redisplay(bridge, slot, session)
        }
    }
}

fn can_refresh_in_place(old_view: &View, new_view: &View) -> bool {
    new_view.items.len() == old_view.items.len() && old_view.items.iter().zip(&new_view.items).all(|(old, new)| old.action == new.action)
}

fn refresh_or_redisplay(bridge: MenuBridge, slot: i32, mut session: Session) -> bool {
    if !session_identity_valid(slot, &session) {
        destroy_menu(Some(bridge), session.id);
        return false;
    }
    let access = AdminAccess::for_slot(slot);
    let Some(snapshot) = crate::menu_snapshot(slot, session.route.is_admin_next(), access.any()) else {
        destroy_menu(Some(bridge), session.id);
        return false;
    };
    let now = Instant::now();
    session.deadline = now + Duration::from_secs(TIMEOUT_SECONDS);
    session.last_live_refresh = now;
    apply_live_view_update(bridge, slot, session, &snapshot, access, now, false)
}

fn apply_live_view_update(
    bridge: MenuBridge,
    slot: i32,
    mut session: Session,
    snapshot: &Snapshot,
    access: AdminAccess,
    now: Instant,
    skip_if_unchanged: bool,
) -> bool {
    let Some(new_view) = build_view(session.route, snapshot, access) else {
        if session.route.is_admin() && session.return_to_admin {
            destroy_menu(Some(bridge), session.id);
            return false;
        }
        let deadline = skip_if_unchanged.then_some(session.deadline);
        show_route(bridge, slot, Some(session), Route::Root, 0, deadline);
        return false;
    };
    if skip_if_unchanged && new_view == session.view {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
        return false;
    }
    if can_refresh_in_place(&session.view, &new_view) && unsafe { (bridge.get_client_menu)(slot) } == session.id {
        let updated = new_view.items.iter().enumerate().all(|(idx, item)| unsafe {
            (bridge.set_item_style)(session.id, idx as i32, item.style)
                && (bridge.set_item_display)(session.id, idx as i32, &Str::from_str(&item.label))
        });
        if updated && unsafe { (bridge.refresh)(slot, session.id) } {
            if bridge.set_timeout.is_none()
                && let Some(secs) = remaining_seconds(session.deadline, now)
                && Some(secs) != session.last_shown_seconds
                && bridge.push_subtitle(session.id, secs)
            {
                session.last_shown_seconds = Some(secs);
            }
            session.view = new_view;
            STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
            return true;
        }
    }
    let route = session.route;
    let offset = session.offset;
    let close_on_select = session.close_on_select;
    let return_to_admin = session.return_to_admin;
    let existing_deadline = skip_if_unchanged.then_some(session.deadline);
    destroy_menu(Some(bridge), session.id);
    if let Some(reopened) = build_and_display(
        bridge,
        slot,
        route,
        snapshot,
        access,
        offset,
        close_on_select,
        return_to_admin,
        existing_deadline,
    ) {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, reopened);
    }
    false
}

fn show_route(bridge: MenuBridge, slot: i32, previous: Option<Session>, route: Route, offset: i32, existing_deadline: Option<Instant>) {
    let close_on_select = previous.as_ref().is_none_or(|s| s.close_on_select);
    let return_to_admin = previous.as_ref().is_some_and(|s| s.return_to_admin);
    if let Some(prev) = previous {
        destroy_menu(Some(bridge), prev.id);
    }
    if !live_human_in_game(slot) {
        return;
    }
    let access = AdminAccess::for_slot(slot);
    let Some(snapshot) = crate::menu_snapshot(slot, route.is_admin_next(), access.any()) else {
        return;
    };
    let target_route = if build_view(route, &snapshot, access).is_some() {
        route
    } else {
        if route.is_admin() {
            if let Some(denied) = crate::menu_text(slot, "command.permission_denied") {
                i18n::send_chat(slot, &denied);
            }
            if return_to_admin {
                return;
            }
        }
        Route::Root
    };
    if let Some(session) = build_and_display(
        bridge,
        slot,
        target_route,
        &snapshot,
        access,
        offset,
        close_on_select,
        return_to_admin,
        existing_deadline,
    ) {
        STATE.lock().unwrap_or_else(|p| p.into_inner()).sessions.insert(slot, session);
    } else if let Some(msg) = crate::menu_text(slot, "menu.unavailable") {
        i18n::send_chat(slot, &msg);
    }
}

fn handle_cancel(bridge: MenuBridge, slot: i32, id: MenuId, param: i32) {
    let Some(session) = take_matching_session(slot, id) else {
        return;
    };
    let current = unsafe { (bridge.get_client_menu)(slot) };
    if current == 0 && param == CANCEL_EXIT_BACK {
        if session.route == Route::Admin && session.return_to_admin {
            destroy_menu(Some(bridge), session.id);
            open_admin_root(slot);
            return;
        }
        if let Some(parent) = session.route.parent() {
            show_route(bridge, slot, Some(session), parent, 0, None);
            return;
        }
    }
    destroy_menu(Some(bridge), session.id);
    if current == 0
        && param == CANCEL_INTERRUPTED
        && !quick_defuse_hud::is_open(slot)
        && !choice_hud::is_captured(slot)
        && !bridge.backend_ready()
        && let Some(msg) = crate::menu_text(slot, "menu.unavailable")
    {
        i18n::send_chat(slot, &msg);
    }
}

fn handle_end(bridge: MenuBridge, slot: i32, id: MenuId) {
    if let Some(session) = take_matching_session(slot, id) {
        destroy_menu(Some(bridge), session.id);
    }
}

unsafe extern "C" fn on_menu(id: MenuId, action: MenuAction, slot: i32, param: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() || action == MenuAction::Start {
            return;
        }
        let event = match action {
            MenuAction::Select => MenuEvent::Select { id, slot, param },
            MenuAction::Cancel => MenuEvent::Cancel { id, slot, param },
            MenuAction::End => MenuEvent::End { id, slot },
            MenuAction::Start => return,
        };
        EVENTS.lock().unwrap_or_else(|p| p.into_inner()).push(event);
    }));
}

unsafe extern "C" fn on_toggle(slot: i32, id: MenuId) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() {
            return;
        }
        EVENTS.lock().unwrap_or_else(|p| p.into_inner()).push(MenuEvent::Toggle { id, slot });
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_labels() -> MenuLabels {
        MenuLabels {
            title: "FunRounds Menu".into(),
            footer_toggle: "Close after action".into(),
            active_suffix: " [Active]".into(),
            root_round_info: "Round info".into(),
            root_settings: "Personal settings".into(),
            root_shop: "In-round shop".into(),
            root_help: "Command help".into(),
            root_admin: "Admin control".into(),
            info_title: "Round info".into(),
            info_print_chat: "Print full !info to chat".into(),
            settings_title: "Personal settings".into(),
            knock_options: [
                (Knock::Off, "Self-push: Off".into()),
                (Knock::Always, "Self-push: Ground and air".into()),
                (Knock::Airborne, "Self-push: Airborne only".into()),
            ],
            nvg_label: "Night vision: [OFF] (click to toggle)".into(),
            shop_title: "In-round shop".into(),
            shop_c4: "Buy C4 ($10000)".into(),
            shop_suicide: "Start suicide blast ($10000)".into(),
            shop_chicken: "Buy chicken ($1000)".into(),
            shop_healthshot: "Buy healthshot ($4000)".into(),
            shop_insufficient_suffix: " [Insufficient cash]".into(),
            shop_insufficient_or_score_suffix: " [Insufficient cash/score]".into(),
            help_title: "Commands & help".into(),
            admin_title: "Admin control".into(),
            admin_next_item: "Next mode: [Random]".into(),
            admin_enable_item: "FunRounds: [Enabled] (click to disable)".into(),
            admin_reload_item: "Reload configuration".into(),
            admin_status_item: "Runtime status".into(),
            admin_next_title: "Select next mode".into(),
            admin_random_reset: "Restore random rotation".into(),
            admin_next_bucket_template: "Eligible modes {start}–{end} ({count})".into(),
            admin_next_unavailable_item: "Unavailable / disabled modes ({count})".into(),
            admin_next_unavailable_title: "Unavailable / disabled modes".into(),
            admin_status_title: "Runtime status".into(),
            tag_current: "Current".into(),
            tag_next: "Next".into(),
            tag_disabled: "Disabled".into(),
            tag_missing: "Unavailable".into(),
            admin_status_lines: ["line1".into(), "line2".into(), "line3".into(), "line4".into(), "line5".into()],
        }
    }

    fn sample_snapshot() -> Snapshot {
        Snapshot {
            connection_id: Some(7),
            account: Some(76561198000000001),
            can_knock: true,
            knock: Knock::Airborne,
            can_nvg: true,
            can_buy_c4: true,
            can_suicide: true,
            can_buy_chicken: true,
            can_buy_healthshot: true,
            shop_c4_affordable: true,
            shop_suicide_affordable: true,
            shop_chicken_affordable: true,
            shop_healthshot_affordable: true,
            shop_c4_allow_score: false,
            shop_suicide_allow_score: false,
            shop_chicken_allow_score: false,
            shop_healthshot_allow_score: false,
            shop_cash_line: Some("Cash: $16000".into()),
            info_rows: vec!["[Running] example-rifle · Rifle practice".into()],
            help_rows: vec!["!fr / fr_menu — Open the FunRounds menu".into()],
            forced_next_is_random: false,
            target_enabled_after_toggle: false,
            modes: vec![
                AdminModeEntry {
                    id: "example-rifle".into(),
                    name: "Rifle practice".into(),
                    status: ModeStatus::Eligible,
                    is_current: true,
                    is_forced_next: false,
                },
                AdminModeEntry {
                    id: "example-vip".into(),
                    name: "Dual VIP".into(),
                    status: ModeStatus::Eligible,
                    is_current: false,
                    is_forced_next: true,
                },
                AdminModeEntry {
                    id: "disabled-mode".into(),
                    name: "Disabled".into(),
                    status: ModeStatus::Disabled,
                    is_current: false,
                    is_forced_next: false,
                },
                AdminModeEntry {
                    id: "missing-cap".into(),
                    name: String::new(),
                    status: ModeStatus::Missing,
                    is_current: false,
                    is_forced_next: false,
                },
            ],
            labels: sample_labels(),
        }
    }

    #[test]
    fn root_view_gates_admin_entry_by_permission_and_fits_one_page() {
        let snapshot = sample_snapshot();
        let player = build_view(Route::Root, &snapshot, AdminAccess::default()).unwrap();
        assert_eq!(player.items.len(), 4);
        assert!(!player.items.iter().any(|item| item.label == "Admin control"));

        let partial = build_view(
            Route::Root,
            &snapshot,
            AdminAccess {
                next: true,
                enable: false,
                reload: false,
            },
        )
        .unwrap();
        assert_eq!(partial.items.len(), 6);
        assert!(partial.items.len() <= PAGE_SIZE as usize);
        assert_eq!(partial.items[4].style, MenuItemStyle::Spacer);
        assert_eq!(partial.items[5].action, RowAction::Navigate(Route::Admin));
    }

    #[test]
    fn admin_routes_enforce_fine_grained_permissions_and_tag_modes() {
        let snapshot = sample_snapshot();
        assert!(build_view(Route::Admin, &snapshot, AdminAccess::default()).is_none());
        let next_only = AdminAccess {
            next: true,
            enable: false,
            reload: false,
        };
        let admin = build_view(Route::Admin, &snapshot, next_only).unwrap();
        assert_eq!(admin.items.len(), 2);
        assert_eq!(admin.items[0].action, RowAction::Navigate(Route::AdminNextMode));
        assert_eq!(admin.items[1].action, RowAction::Navigate(Route::AdminStatus));

        assert!(
            build_view(
                Route::AdminNextMode,
                &snapshot,
                AdminAccess {
                    next: false,
                    enable: true,
                    reload: true,
                }
            )
            .is_none()
        );

        let modes = build_view(Route::AdminNextMode, &snapshot, next_only).unwrap();
        assert_eq!(modes.items.len(), 5);
        assert_eq!(modes.items[0].label, "Restore random rotation");
        assert_eq!(modes.items[0].action, RowAction::Command(MenuCommand::NextRandom));
        assert_eq!(modes.items[1].label, "[Current] example-rifle · Rifle practice");
        assert_eq!(modes.items[1].style, MenuItemStyle::Default);
        assert_eq!(modes.items[2].label, "[Next] example-vip · Dual VIP");
        assert_eq!(modes.items[3].style, MenuItemStyle::Spacer);
        assert_eq!(modes.items[4].action, RowAction::Navigate(Route::AdminNextUnavailable));

        let unavailable = build_view(Route::AdminNextUnavailable, &snapshot, next_only).unwrap();
        assert_eq!(unavailable.items.len(), 2);
        assert_eq!(unavailable.items[0].label, "[Disabled] disabled-mode · Disabled");
        assert_eq!(unavailable.items[0].style, MenuItemStyle::Disabled);
        assert_eq!(unavailable.items[1].label, "[Unavailable] missing-cap");
        assert_eq!(unavailable.items[1].style, MenuItemStyle::Disabled);
    }

    #[test]
    fn settings_shop_and_root_hide_unavailable_items() {
        let mut snapshot = sample_snapshot();
        let settings = build_view(Route::Settings, &snapshot, AdminAccess::default()).unwrap();
        assert_eq!(settings.items.len(), 5);
        assert_eq!(settings.items[2].label, "Self-push: Airborne only [Active]");
        assert_eq!(settings.items[3].style, MenuItemStyle::Spacer);
        assert_eq!(settings.items[4].style, MenuItemStyle::Default);

        snapshot.can_nvg = false;
        let knock_only = build_view(Route::Settings, &snapshot, AdminAccess::default()).unwrap();
        assert_eq!(knock_only.items.len(), 3);
        assert!(knock_only.items.iter().all(|item| item.style == MenuItemStyle::Default));

        snapshot.can_knock = false;
        snapshot.can_nvg = true;
        let nvg_only = build_view(Route::Settings, &snapshot, AdminAccess::default()).unwrap();
        assert_eq!(nvg_only.items.len(), 1);
        assert_eq!(nvg_only.items[0].action, RowAction::Command(MenuCommand::NightVision));

        snapshot.can_nvg = false;
        assert!(build_view(Route::Settings, &snapshot, AdminAccess::default()).is_none());

        let mut shop_snapshot = sample_snapshot();
        shop_snapshot.can_buy_c4 = false;
        shop_snapshot.can_buy_chicken = false;
        shop_snapshot.shop_cash_line = Some("Cash: $3500".into());
        shop_snapshot.shop_healthshot_affordable = false;
        let partial_shop = build_view(Route::Shop, &shop_snapshot, AdminAccess::default()).unwrap();
        assert_eq!(partial_shop.items.len(), 3);
        assert_eq!(partial_shop.items[0].label, "Cash: $3500");
        assert_eq!(partial_shop.items[0].style, MenuItemStyle::Disabled);
        assert_eq!(partial_shop.items[1].action, RowAction::Command(MenuCommand::Suicide));
        assert_eq!(partial_shop.items[2].label, "Buy healthshot ($4000) [Insufficient cash]");
        assert_eq!(partial_shop.items[2].style, MenuItemStyle::Disabled);

        shop_snapshot.shop_healthshot_allow_score = true;
        let score_shop = build_view(Route::Shop, &shop_snapshot, AdminAccess::default()).unwrap();
        assert_eq!(score_shop.items[2].label, "Buy healthshot ($4000) [Insufficient cash/score]");
        assert_eq!(score_shop.items[2].style, MenuItemStyle::Disabled);

        shop_snapshot.can_suicide = false;
        shop_snapshot.can_buy_healthshot = false;
        assert!(build_view(Route::Shop, &shop_snapshot, AdminAccess::default()).is_none());

        let hidden_root = Snapshot {
            can_knock: false,
            can_nvg: false,
            ..shop_snapshot
        };
        let minimal_root = build_view(Route::Root, &hidden_root, AdminAccess::default()).unwrap();
        assert_eq!(minimal_root.items.len(), 2);
        assert_eq!(minimal_root.items[0].action, RowAction::Navigate(Route::RoundInfo));
        assert_eq!(minimal_root.items[1].action, RowAction::Navigate(Route::Help));

        let help = build_view(Route::Help, &hidden_root, AdminAccess::default()).unwrap();
        assert_eq!(help.items.len(), 1);
        assert_eq!(help.items[0].style, MenuItemStyle::Disabled);
        assert!(Route::RoundInfo.is_info_view());
        assert!(Route::Help.is_info_view());
        assert!(Route::AdminStatus.is_info_view());
        assert!(!Route::Root.is_info_view());

        let mut bucket_snapshot = sample_snapshot();
        bucket_snapshot.modes = (1..=25)
            .map(|idx| AdminModeEntry {
                id: format!("mode-{idx:02}"),
                name: format!("Mode {idx}"),
                status: ModeStatus::Eligible,
                is_current: idx == 1,
                is_forced_next: idx == 24,
            })
            .collect();
        let next_only = AdminAccess {
            next: true,
            enable: false,
            reload: false,
        };
        let bucket_dir = build_view(Route::AdminNextMode, &bucket_snapshot, next_only).unwrap();
        assert_eq!(bucket_dir.items[0].action, RowAction::Command(MenuCommand::NextRandom));
        assert_eq!(bucket_dir.items[1].action, RowAction::Command(MenuCommand::NextMode("mode-01".into())));
        assert_eq!(bucket_dir.items[2].action, RowAction::Command(MenuCommand::NextMode("mode-24".into())));
        assert_eq!(bucket_dir.items[3].label, "Eligible modes 1–21 (21)");
        assert_eq!(bucket_dir.items[3].action, RowAction::Navigate(Route::AdminNextBucket(0)));
        assert_eq!(bucket_dir.items[4].label, "Eligible modes 22–25 (4)");
        assert_eq!(bucket_dir.items[4].action, RowAction::Navigate(Route::AdminNextBucket(1)));
        let bucket_two = build_view(Route::AdminNextBucket(1), &bucket_snapshot, next_only).unwrap();
        assert_eq!(bucket_two.items.len(), 4);
        assert_eq!(bucket_two.items[0].action, RowAction::Command(MenuCommand::NextMode("mode-22".into())));
        assert!(build_view(Route::AdminNextBucket(2), &bucket_snapshot, next_only).is_none());

        let now = Instant::now();
        assert_eq!(remaining_seconds(now + Duration::from_secs(30), now), Some(30));
        assert_eq!(remaining_seconds(now + Duration::from_millis(1200), now), Some(2));
        assert_eq!(remaining_seconds(now + Duration::from_millis(1), now), Some(1));
        assert_eq!(remaining_seconds(now, now), None);
        assert_eq!(remaining_seconds(now, now + Duration::from_millis(1)), None);

        assert_eq!(Route::Root.parent(), None);
        assert_eq!(Route::RoundInfo.parent(), Some(Route::Root));
        assert_eq!(Route::Help.parent(), Some(Route::Root));
        assert_eq!(Route::Admin.parent(), Some(Route::Root));
        assert_eq!(Route::AdminNextMode.parent(), Some(Route::Admin));
        assert_eq!(Route::AdminNextBucket(0).parent(), Some(Route::AdminNextMode));
        assert_eq!(Route::AdminNextUnavailable.parent(), Some(Route::AdminNextMode));
        assert_eq!(Route::AdminStatus.parent(), Some(Route::Admin));

        let session = Session {
            id: 9,
            route: Route::Root,
            view: settings,
            offset: 0,
            close_on_select: true,
            return_to_admin: false,
            account: Some(12345),
            connection_id: Some(7),
            footer_label: "Close after action".into(),
            deadline: now + Duration::from_secs(TIMEOUT_SECONDS),
            last_shown_seconds: Some(TIMEOUT_SECONDS as u32),
            last_live_refresh: now,
        };
        assert!(session.identity_matches(Some(12345), Some(7)));
        assert!(!session.identity_matches(Some(12345), Some(8)));
        assert!(!session.identity_matches(Some(12345), None));
        assert!(!session.identity_matches(Some(99999), Some(7)));
        assert!(!session.identity_matches(None, Some(7)));
        let no_conn = Session {
            connection_id: None,
            ..session.clone()
        };
        assert!(!no_conn.identity_matches(Some(12345), None));

        // Action mismatch (e.g. pending-reload mode list reorder) forces MenuId rebuild instead of in-place refresh.
        let next_only = AdminAccess {
            next: true,
            enable: false,
            reload: false,
        };
        let mut reordered = snapshot.clone();
        reordered.modes.swap(0, 1);
        let original_modes = build_view(Route::AdminNextMode, &snapshot, next_only).unwrap();
        let reordered_modes = build_view(Route::AdminNextMode, &reordered, next_only).unwrap();
        assert!(!can_refresh_in_place(&original_modes, &reordered_modes));
        assert!(can_refresh_in_place(&original_modes, &original_modes));

        // Deferred disconnect only removes matching occupant sessions and cleans saved preferences.
        shutdown();
        save_preference(Some(42), Some(7), false);
        save_preference(None, Some(8), false);
        STATE.lock().unwrap().sessions.insert(
            1,
            Session {
                account: Some(99),
                connection_id: Some(8),
                view: original_modes,
                ..session
            },
        );
        queue_close_slot(1, Some(42), Some(7));
        process_pending_closes();
        // Cleared preference defaults back to true while the new occupant stays active.
        assert!(preference_for(Some(42), Some(7)));
        assert!(!preference_for(None, Some(8)));
        assert_eq!(STATE.lock().unwrap().sessions.get(&1).and_then(|s| s.connection_id), Some(8));
        disconnect(1, None, Some(8));
        assert!(!STATE.lock().unwrap().sessions.contains_key(&1));
        assert!(preference_for(None, Some(8)));
        shutdown();
    }
}
