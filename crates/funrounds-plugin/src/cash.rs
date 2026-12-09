// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    parameters, s2sdk,
};
use plugify::Str;

const CONTROLLER_CLASS: &str = "CCSPlayerController";
const CONTROLLER_SCORE: &str = "m_iScore";
const MONEY_SERVICES: &str = "CCSPlayerController_InGameMoneyServices";
const MONEY_ACCOUNT: &str = "m_iAccount";
const MONEY_LIMIT: &str = "mp_maxmoney";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PurchaseItem {
    Chicken,
    Healthshot,
    C4,
}

impl PurchaseItem {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Chicken => "purchase.item.chicken",
            Self::Healthshot => "purchase.item.healthshot",
            Self::C4 => "purchase.item.c4",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PurchasePrice {
    pub cash: u32,
    pub score: u32,
}

impl PurchasePrice {
    pub(crate) const fn cash_only(cash: u32) -> Self {
        Self { cash, score: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Currency {
    Cash,
    Score,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paid {
    Cash(u32),
    Score(u32),
}

impl Paid {
    pub(crate) const fn currency(self) -> Currency {
        match self {
            Self::Cash(_) => Currency::Cash,
            Self::Score(_) => Currency::Score,
        }
    }

    pub(crate) const fn amount(self) -> u32 {
        match self {
            Self::Cash(amount) | Self::Score(amount) => amount,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RefundStatus {
    Refunded,
    OwnershipChanged,
    RefundFailed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PurchaseError {
    Insufficient {
        item: PurchaseItem,
        price: PurchasePrice,
    },
    Debit(String),
    Rejected(&'static str),
    Delivery {
        detail: String,
        currency: Currency,
        refund: RefundStatus,
    },
}

pub fn probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_GetClientPawn,
        __s2sdk_PlayerSlotToEntHandle, __s2sdk_EntPointerToEntHandle, __s2sdk_IsValidEntHandle,
        __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2,
    );
    probe.schema(CONTROLLER_CLASS, "m_pInGameMoneyServices");
    probe.schema(MONEY_SERVICES, MONEY_ACCOUNT);
    probe
}

pub fn score_available() -> bool {
    let has_schema = unsafe {
        std::ptr::addr_of!(s2sdk::__s2sdk_GetEntSchema2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_SetEntSchema2).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetSchemaOffset).read().is_some()
    };
    has_schema && s2sdk::GetSchemaOffset(&Str::from_str(CONTROLLER_CLASS), &Str::from_str(CONTROLLER_SCORE)) >= 0
}

pub fn reward_probe() -> Probe {
    let mut probe = probe();
    crate::capability::imports!(probe; __s2sdk_FindConVar, __s2sdk_GetConVarValue);
    let can_find_convars = unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_FindConVar).read().is_some() };
    probe.require(can_find_convars && parameters::has_convar(MONEY_LIMIT), "convar:mp_maxmoney");
    probe
}

#[derive(Clone, Copy)]
pub struct Account {
    slot: i32,
    controller_handle: i32,
    player: Option<LivePlayer>,
    services: usize,
}

pub struct PurchaseDebit {
    account: Account,
    paid: Paid,
    before: i64,
    after: i64,
}

impl PurchaseDebit {
    /// Charge cash first, falling back to `m_iScore` when enabled (`price.score > 0`).
    pub fn charge(player: LivePlayer, price: PurchasePrice, item: PurchaseItem) -> Result<Self, PurchaseError> {
        let account = Account::resolve(player).map_err(PurchaseError::Debit)?;
        let cash_before = account.balance().map_err(PurchaseError::Debit)?;
        if cash_before >= i64::from(price.cash) {
            let after = cash_before - i64::from(price.cash);
            if after != cash_before {
                account
                    .write(after)
                    .map_err(|error| PurchaseError::Debit(format!("cash debit failed: {error}")))?;
            }
            return Ok(Self {
                account,
                paid: Paid::Cash(price.cash),
                before: cash_before,
                after,
            });
        }
        if price.score > 0 && score_available() {
            let score_before = account.score_balance().map_err(PurchaseError::Debit)?;
            if score_before >= i64::from(price.score) {
                let after = score_before - i64::from(price.score);
                account
                    .write_score(after)
                    .map_err(|error| PurchaseError::Debit(format!("score debit failed: {error}")))?;
                return Ok(Self {
                    account,
                    paid: Paid::Score(price.score),
                    before: score_before,
                    after,
                });
            }
            return Err(PurchaseError::Insufficient { item, price });
        }
        Err(PurchaseError::Insufficient {
            item,
            price: PurchasePrice::cash_only(price.cash),
        })
    }

    /// Refund only while the same buyer still owns the exact balance written by this purchase.
    pub fn refund_if_unchanged(self, same_buyer: impl FnOnce() -> bool) -> RefundStatus {
        if !same_buyer() {
            return RefundStatus::OwnershipChanged;
        }
        match self.paid {
            Paid::Cash(_) => match self.account.balance() {
                Err(error) => RefundStatus::RefundFailed(error),
                Ok(balance) if balance != self.after => RefundStatus::OwnershipChanged,
                Ok(_) => match self.account.write(self.before) {
                    Ok(()) => RefundStatus::Refunded,
                    Err(error) => RefundStatus::RefundFailed(error),
                },
            },
            Paid::Score(_) => match self.account.score_balance() {
                Err(error) => RefundStatus::RefundFailed(error),
                Ok(score) if score != self.after => RefundStatus::OwnershipChanged,
                Ok(_) => match self.account.write_score(self.before) {
                    Ok(()) => RefundStatus::Refunded,
                    Err(error) => RefundStatus::RefundFailed(error),
                },
            },
        }
    }
}

/// Reuse the exact cash/score ownership/refund contract for C4 and public purchases. `deliver` must
/// clean up any partially created engine item before returning an error.
pub(crate) fn purchase<T>(
    player: LivePlayer,
    price: PurchasePrice,
    item: PurchaseItem,
    same_buyer: impl FnOnce() -> bool,
    deliver: impl FnOnce() -> Result<T, String>,
) -> Result<(T, Paid), PurchaseError> {
    let debit = PurchaseDebit::charge(player, price, item)?;
    let currency = debit.paid.currency();
    let paid = debit.paid;
    match deliver() {
        Ok(value) => Ok((value, paid)),
        Err(detail) => Err(PurchaseError::Delivery {
            detail,
            currency,
            refund: debit.refund_if_unchanged(same_buyer),
        }),
    }
}

impl Account {
    pub fn resolve(player: LivePlayer) -> Result<Self, String> {
        if LivePlayer::resolve_present(player.slot) != Some(player) {
            return Err("player identity changed before cash access".into());
        }
        let account = Self::resolve_slot(player.slot)?;
        if account.controller_handle != player.controller_handle || LivePlayer::resolve_present(player.slot) != Some(player) {
            return Err("player identity changed before cash access".into());
        }
        Ok(Self {
            player: Some(player),
            ..account
        })
    }

    pub fn resolve_slot(slot: i32) -> Result<Self, String> {
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) {
            return Err("player is not connected".into());
        }
        let controller_handle = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller_handle) {
            return Err("player controller is unavailable".into());
        }
        let controller = s2sdk::EntHandleToEntPointer(controller_handle);
        if controller == 0 {
            return Err("player controller is unavailable".into());
        }
        let services = s2sdk::GetEntSchema2(
            controller,
            &Str::from_str("CCSPlayerController"),
            &Str::from_str("m_pInGameMoneyServices"),
            0,
        ) as usize;
        if services == 0 || !s2sdk::IsClientInGame(slot) || s2sdk::PlayerSlotToEntHandle(slot) != controller_handle {
            return Err("player cash service is unavailable".into());
        }
        Ok(Self {
            slot,
            controller_handle,
            player: None,
            services,
        })
    }

    fn current(self) -> bool {
        if self.slot < 0
            || self.slot >= s2sdk::GetMaxClients()
            || !s2sdk::IsClientInGame(self.slot)
            || s2sdk::PlayerSlotToEntHandle(self.slot) != self.controller_handle
            || self.player.is_some_and(|player| LivePlayer::resolve_present(self.slot) != Some(player))
        {
            return false;
        }
        let controller = s2sdk::EntHandleToEntPointer(self.controller_handle);
        controller != 0
            && s2sdk::GetEntSchema2(
                controller,
                &Str::from_str("CCSPlayerController"),
                &Str::from_str("m_pInGameMoneyServices"),
                0,
            ) as usize
                == self.services
    }

    fn controller(self) -> Result<usize, String> {
        if !self.current() {
            return Err("player identity changed during controller access".into());
        }
        let controller = s2sdk::EntHandleToEntPointer(self.controller_handle);
        if controller == 0 {
            return Err("player controller is unavailable".into());
        }
        Ok(controller)
    }

    pub fn score_balance(self) -> Result<i64, String> {
        let controller = self.controller()?;
        let score = s2sdk::GetEntSchema2(controller, &Str::from_str(CONTROLLER_CLASS), &Str::from_str(CONTROLLER_SCORE), 0);
        self.current()
            .then_some(score)
            .ok_or_else(|| "player identity changed during score access".into())
    }

    pub fn write_score(self, score: i64) -> Result<(), String> {
        let controller = self.controller()?;
        s2sdk::SetEntSchema2(
            controller,
            &Str::from_str(CONTROLLER_CLASS),
            &Str::from_str(CONTROLLER_SCORE),
            score,
            true,
            0,
        );
        let actual = self.score_balance()?;
        if actual == score {
            Ok(())
        } else {
            Err(format!("score update readback failed: target={score} actual={actual}"))
        }
    }

    pub fn balance(self) -> Result<i64, String> {
        if !self.current() {
            return Err("player identity changed during cash access".into());
        }
        let balance = s2sdk::GetEntSchema2(self.services, &Str::from_str(MONEY_SERVICES), &Str::from_str(MONEY_ACCOUNT), 0);
        self.current()
            .then_some(balance)
            .ok_or_else(|| "player identity changed during cash access".into())
    }

    pub fn write(self, amount: i64) -> Result<(), String> {
        if !self.current() {
            return Err("player identity changed before cash update".into());
        }
        s2sdk::SetEntSchema2(
            self.services,
            &Str::from_str(MONEY_SERVICES),
            &Str::from_str(MONEY_ACCOUNT),
            amount,
            true,
            0,
        );
        let actual = self.balance()?;
        if actual == amount {
            Ok(())
        } else {
            Err(format!("cash update readback failed: target={amount} actual={actual}"))
        }
    }
}

pub fn reward_limit() -> Result<i64, Fault> {
    let handle = s2sdk::FindConVar(&Str::from_str(MONEY_LIMIT));
    if handle as u16 == u16::MAX {
        return Err(Fault::mechanism(Mechanism::Money, "mp_maxmoney is unavailable"));
    }
    parse_limit(&s2sdk::GetConVarValue(handle).to_string()).map_err(|error| Fault::mechanism(Mechanism::Money, error))
}

fn parse_limit(value: &str) -> Result<i64, &'static str> {
    let value = value.parse::<f64>().map_err(|_| "mp_maxmoney is not numeric")?;
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > i64::MAX as f64 {
        return Err("mp_maxmoney must be a nonnegative integer");
    }
    Ok(value as i64)
}

pub fn raise_to_floor(slot: i32, floor: u32, limit: i64) -> Result<(), Fault> {
    let warning = |controller, error| Fault::operation_for_slot("money.floor", slot, format!("controller={controller}: {error}"));
    let account = Account::resolve_slot(slot).map_err(|error| warning(s2sdk::PlayerSlotToEntHandle(slot), error))?;
    reward(account, |current| funrounds_core::money_floor(current, floor, limit)).map_err(|error| warning(account.controller_handle, error))
}

pub fn grant_income(player: LivePlayer, amount: u32, limit: i64) -> Result<(), Fault> {
    Account::resolve(player)
        .and_then(|account| reward(account, |current| funrounds_core::money_income_credit(current, amount, limit)))
        .map_err(|error| Fault::operation_for_slot("money.income", player.slot, format!("pawn={}: {error}", player.pawn_handle)))
}

fn reward(account: Account, next_balance: impl FnOnce(i64) -> i64) -> Result<(), String> {
    let current = account.balance()?;
    let next = next_balance(current);
    if next != current {
        account.write(next)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purchase_items_have_stable_message_keys() {
        assert_eq!(PurchaseItem::Chicken.key(), "purchase.item.chicken");
        assert_eq!(PurchaseItem::Healthshot.key(), "purchase.item.healthshot");
        assert_eq!(PurchaseItem::C4.key(), "purchase.item.c4");
    }

    #[test]
    fn c4_account_probe_has_no_cash_limit_dependency_but_rewards_do() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let mut account_reasons = Vec::new();
        probe().record("c4_purchase", &mut account_reasons);
        assert!(
            !account_reasons
                .iter()
                .any(|reason| { reason.contains("mp_maxmoney") || reason.contains("FindConVar") || reason.contains("GetConVarValue") })
        );

        let mut reward_reasons = Vec::new();
        reward_probe().record("money", &mut reward_reasons);
        assert!(reward_reasons[0].contains("FindConVar"));
        assert!(reward_reasons[0].contains("GetConVarValue"));
        assert!(reward_reasons[0].contains("mp_maxmoney"));
    }

    #[test]
    fn effective_cash_limit_accepts_integer_cvar_renderings_only() {
        assert_eq!(parse_limit("16000"), Ok(16000));
        assert_eq!(parse_limit("65535.0"), Ok(65535));
        assert!(parse_limit("-1").is_err());
        assert!(parse_limit("12.5").is_err());
        assert!(parse_limit("nan").is_err());
    }

    mod mock_score_payment {
        use super::*;
        use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};

        static MOCK_CASH: AtomicI64 = AtomicI64::new(0);
        static MOCK_SCORE: AtomicI64 = AtomicI64::new(0);
        static MOCK_SCORE_OFFSET: AtomicI32 = AtomicI32::new(64);

        unsafe extern "C" fn max_clients() -> i32 {
            16
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            slot == 2
        }
        unsafe extern "C" fn is_alive(slot: i32) -> bool {
            slot == 2
        }
        unsafe extern "C" fn client_pawn(slot: i32) -> usize {
            if slot == 2 { 200 } else { 0 }
        }
        unsafe extern "C" fn slot_controller(slot: i32) -> i32 {
            if slot == 2 { 102 } else { -1 }
        }
        unsafe extern "C" fn ptr_to_handle(ptr: usize) -> i32 {
            match ptr {
                200 | 102 => ptr as i32,
                _ => -1,
            }
        }
        unsafe extern "C" fn valid_handle(handle: i32) -> bool {
            matches!(handle, 200 | 102)
        }
        unsafe extern "C" fn handle_to_ptr(handle: i32) -> usize {
            match handle {
                200 => 200,
                102 => 102,
                _ => 0,
            }
        }
        unsafe extern "C" fn schema_offset(class: &Str, field: &Str) -> i32 {
            if class.as_str() == CONTROLLER_CLASS && field.as_str() == CONTROLLER_SCORE {
                MOCK_SCORE_OFFSET.load(Ordering::Relaxed)
            } else {
                0
            }
        }
        unsafe extern "C" fn get_schema(entity: usize, class: &Str, field: &Str, _: i32) -> i64 {
            match (entity, class.as_str(), field.as_str()) {
                (102, CONTROLLER_CLASS, "m_pInGameMoneyServices") => 300,
                (102, CONTROLLER_CLASS, CONTROLLER_SCORE) => MOCK_SCORE.load(Ordering::Relaxed),
                (300, MONEY_SERVICES, MONEY_ACCOUNT) => MOCK_CASH.load(Ordering::Relaxed),
                _ => 0,
            }
        }
        unsafe extern "C" fn get_schema_handle(entity: usize, class: &Str, field: &Str, _: i32) -> i32 {
            if entity == 200 && class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" {
                102
            } else {
                -1
            }
        }
        unsafe extern "C" fn set_schema(entity: usize, class: &Str, field: &Str, value: i64, _: bool, _: i32) {
            match (entity, class.as_str(), field.as_str()) {
                (300, MONEY_SERVICES, MONEY_ACCOUNT) => MOCK_CASH.store(value, Ordering::Relaxed),
                (102, CONTROLLER_CLASS, CONTROLLER_SCORE) => MOCK_SCORE.store(value, Ordering::Relaxed),
                _ => {}
            }
        }

        struct ImportGuard;
        impl Drop for ImportGuard {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_GetMaxClients = None;
                    s2sdk::__s2sdk_IsClientInGame = None;
                    s2sdk::__s2sdk_IsClientAlive = None;
                    s2sdk::__s2sdk_GetClientPawn = None;
                    s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
                    s2sdk::__s2sdk_EntPointerToEntHandle = None;
                    s2sdk::__s2sdk_IsValidEntHandle = None;
                    s2sdk::__s2sdk_EntHandleToEntPointer = None;
                    s2sdk::__s2sdk_GetSchemaOffset = None;
                    s2sdk::__s2sdk_GetEntSchema2 = None;
                    s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
                    s2sdk::__s2sdk_SetEntSchema2 = None;
                }
            }
        }

        fn setup_imports() -> ImportGuard {
            crate::test_support::init_plugify_strings();
            unsafe {
                s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
                s2sdk::__s2sdk_IsClientInGame = Some(in_game);
                s2sdk::__s2sdk_IsClientAlive = Some(is_alive);
                s2sdk::__s2sdk_GetClientPawn = Some(client_pawn);
                s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(slot_controller);
                s2sdk::__s2sdk_EntPointerToEntHandle = Some(ptr_to_handle);
                s2sdk::__s2sdk_IsValidEntHandle = Some(valid_handle);
                s2sdk::__s2sdk_EntHandleToEntPointer = Some(handle_to_ptr);
                s2sdk::__s2sdk_GetSchemaOffset = Some(schema_offset);
                s2sdk::__s2sdk_GetEntSchema2 = Some(get_schema);
                s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(get_schema_handle);
                s2sdk::__s2sdk_SetEntSchema2 = Some(set_schema);
            }
            ImportGuard
        }

        #[test]
        fn purchase_prefers_cash_falls_back_to_score_and_refunds_score_atomically() {
            let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
            let _guard = setup_imports();
            MOCK_SCORE_OFFSET.store(64, Ordering::Relaxed);
            let player = LivePlayer::resolve(2).expect("resolved mock player");
            let price = PurchasePrice { cash: 10_000, score: 5 };

            // Cash-first when player has enough cash AND score.
            MOCK_CASH.store(12_000, Ordering::Relaxed);
            MOCK_SCORE.store(8, Ordering::Relaxed);
            let (_, paid) = purchase(player, price, PurchaseItem::C4, || true, || Ok(42)).unwrap();
            assert_eq!(paid, Paid::Cash(10_000));
            assert_eq!(MOCK_CASH.load(Ordering::Relaxed), 2_000);
            assert_eq!(MOCK_SCORE.load(Ordering::Relaxed), 8);

            // Score fallback when cash is insufficient.
            let (_, paid) = purchase(player, price, PurchaseItem::C4, || true, || Ok(43)).unwrap();
            assert_eq!(paid, Paid::Score(5));
            assert_eq!(MOCK_CASH.load(Ordering::Relaxed), 2_000);
            assert_eq!(MOCK_SCORE.load(Ordering::Relaxed), 3);

            // Insufficient both cash and score reports combined requirement.
            let err = purchase(player, price, PurchaseItem::C4, || true, || Ok(44)).unwrap_err();
            assert_eq!(
                err,
                PurchaseError::Insufficient {
                    item: PurchaseItem::C4,
                    price
                }
            );

            // score = 0 disables score fallback and reports cash-only requirement.
            MOCK_SCORE.store(99, Ordering::Relaxed);
            let err = purchase(player, PurchasePrice::cash_only(10_000), PurchaseItem::C4, || true, || Ok(45)).unwrap_err();
            assert_eq!(
                err,
                PurchaseError::Insufficient {
                    item: PurchaseItem::C4,
                    price: PurchasePrice::cash_only(10_000),
                }
            );

            // Delivery failure after score debit refunds exact score when unchanged.
            let err = purchase(player, price, PurchaseItem::C4, || true, || Err::<i32, _>("boom".into())).unwrap_err();
            assert_eq!(
                err,
                PurchaseError::Delivery {
                    detail: "boom".into(),
                    currency: Currency::Score,
                    refund: RefundStatus::Refunded,
                }
            );
            assert_eq!(MOCK_SCORE.load(Ordering::Relaxed), 99);
        }
    }
}
