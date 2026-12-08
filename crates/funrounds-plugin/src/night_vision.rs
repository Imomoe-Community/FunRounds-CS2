// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    game::{self, LivePlayer},
    imomoe_native_base, s2sdk,
};
use funrounds_core::NightVisionSettings;
use plugify::{Any, Arr, Str};
use std::{
    collections::HashMap,
    ffi::{CStr, c_char},
    sync::Mutex,
};

const CLASS: &str = "CPostProcessingVolume";
const CLASSNAME: &str = "post_processing_volume";
const POST_SETTINGS: &str = "m_hPostSettings";

#[derive(Default)]
struct TintManifest {
    pending: Option<String>,
    active: Option<String>,
}

static TINT_MANIFEST: Mutex<TintManifest> = Mutex::new(TintManifest { pending: None, active: None });

pub(crate) fn queue_tint(settings: Option<&NightVisionSettings>) {
    TINT_MANIFEST.lock().unwrap().pending = settings.and_then(|s| s.post_processing_resource.clone());
}

pub(crate) fn clear_tint_manifest() {
    *TINT_MANIFEST.lock().unwrap() = TintManifest::default();
}

pub(crate) fn precache_tint() {
    let mut manifest = TINT_MANIFEST.lock().unwrap();
    // GAME lookup checks the server's mount, not individual client installations.
    // S2SDK adds queued resources after the manifest callbacks return.
    manifest.active = manifest
        .pending
        .as_ref()
        .filter(|path| {
            let (Some(read), Some(precache)) = (unsafe { (s2sdk::__s2sdk_ReadFileVPK, s2sdk::__s2sdk_Precache) }) else {
                return false;
            };
            if unsafe { read(&Str::from_str(&format!("{path}_c")), &Str::from_str("GAME")) }.is_empty() {
                return false;
            }
            unsafe { precache(&Str::from_str(path)) };
            true
        })
        .cloned();
}

#[derive(Clone, Copy)]
struct Volume {
    player: LivePlayer,
    handle: i32,
}

fn live_owner(slot: i32) -> Option<LivePlayer> {
    let player = LivePlayer::resolve(slot)?;
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != player.pawn_handle {
        return None;
    }
    let life = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_lifeState"), 0);
    let controller = s2sdk::GetEntSchemaEnt2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_hController"), 0);
    (life == 0 && controller == player.controller_handle && s2sdk::GetEntityClassname(player.pawn_handle).as_str() == "player").then_some(player)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NvgToggleResult {
    Enabled,
    Disabled,
    Cooldown,
    NotAlive,
    Unavailable,
}

#[derive(Default)]
pub(crate) struct NightVision {
    volumes: HashMap<i32, Volume>,
    retired: Vec<Volume>,
    cooldown: HashMap<i32, (LivePlayer, f64)>,
    available: Option<bool>,
    tint_offset: Option<Option<usize>>,
    faulted: bool,
}

fn probe() -> Probe {
    let mut probe = game::bot_takeover_probe();
    imports!(probe;
        __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn, __s2sdk_RemoveEntity,
        __s2sdk_SetEntSchema2, __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2, __s2sdk_GetGameTime,
    );
    probe.require(
        unsafe { imomoe_native_base::__imomoe_native_base_SetPrivateVolumeRecipient }.is_some(),
        "native:SetPrivateVolumeRecipient",
    );
    for field in [
        "m_bMaster",
        "m_bExposureControl",
        "m_flMinExposure",
        "m_flMaxExposure",
        "m_flFadeDuration",
    ] {
        probe.schema(CLASS, field);
    }
    probe.require(
        unsafe { imomoe_native_base::__imomoe_native_base_RetirePrivateVolume }.is_some(),
        "native:RetirePrivateVolume",
    );
    probe
}

impl NightVision {
    #[cfg(test)]
    pub(crate) fn track_active_volume(&mut self, player: LivePlayer, handle: i32) {
        self.volumes.insert(player.slot, Volume { player, handle });
    }

    pub(crate) fn discard_map_state(&mut self) {
        self.volumes.clear();
        self.retired.clear();
        self.cooldown.clear();
        self.available = None;
        self.tint_offset = None;
        self.faulted = false;
    }

    fn ready(&mut self) -> bool {
        !self.faulted
            && *self.available.get_or_insert_with(|| {
                let mut reasons = Vec::new();
                let available = probe().record("night_vision", &mut reasons);
                if !available {
                    crate::logging::emit!(Error, "night_vision", "{}", reasons.join(", "));
                }
                available
            })
    }

    pub(crate) fn is_active(&self, slot: i32) -> bool {
        live_owner(slot).is_some_and(|player| self.volumes.get(&slot).is_some_and(|volume| volume.player == player))
    }

    pub(crate) fn can_use(&mut self, slot: i32) -> bool {
        self.ready() && live_owner(slot).is_some()
    }

    pub(crate) fn toggle(&mut self, slot: i32, settings: &NightVisionSettings) -> NvgToggleResult {
        if !self.ready() {
            return NvgToggleResult::Unavailable;
        }
        let Some(player) = live_owner(slot) else {
            return NvgToggleResult::NotAlive;
        };
        if let Some(&(owner, until)) = self.cooldown.get(&slot)
            && owner == player
            && until > f64::from(s2sdk::GetGameTime())
        {
            return NvgToggleResult::Cooldown;
        }
        if self.volumes.get(&slot).is_some_and(|volume| volume.player == player) {
            self.remove_player(slot);
            if self.faulted {
                return NvgToggleResult::Unavailable;
            }
            self.start_cooldown(player, settings.cooldown_seconds);
            return NvgToggleResult::Disabled;
        }
        self.remove_player(slot);
        if self.faulted {
            return NvgToggleResult::Unavailable;
        }
        if self.retired.iter().any(|retired| retired.player == player) {
            return NvgToggleResult::Cooldown;
        }

        let tint = settings.post_processing_resource.as_deref().and_then(|path| {
            let active = TINT_MANIFEST.lock().unwrap().active.as_deref() == Some(path);
            if !active {
                crate::logging::emit!(
                    Warn,
                    "night_vision",
                    "slot={slot} tint {path} is not in this map's resource manifest; using exposure only"
                );
                return None;
            }
            let offset = *self.tint_offset.get_or_insert_with(|| {
                unsafe { s2sdk::__s2sdk_DispatchSpawn2 }?;
                usize::try_from(s2sdk::GetSchemaOffset(&Str::from_str(CLASS), &Str::from_str(POST_SETTINGS))).ok()
            });
            if offset.is_none() {
                crate::logging::emit!(
                    Warn,
                    "night_vision",
                    "slot={slot} tint {path} binding is unavailable; using exposure only"
                );
            }
            offset.map(|offset| (path, offset))
        });
        let Some((volume, loaded)) = self.spawn_volume(player, settings, tint) else {
            return NvgToggleResult::Unavailable;
        };
        let volume = if let Some((path, _)) = tint {
            match loaded {
                TintBinding::Bound { id, payload } => {
                    crate::logging::emit!(
                        Debug,
                        "night_vision",
                        "slot={slot} volume={} bound tint {path} resource_id={id:#018x} server_payload={payload}",
                        volume.handle
                    );
                    volume
                }
                TintBinding::Absent => {
                    crate::logging::emit!(
                        Warn,
                        "night_vision",
                        "slot={slot} volume={} did not bind tint {path}; using exposure only",
                        volume.handle
                    );
                    volume
                }
                TintBinding::Invalid => {
                    crate::logging::emit!(
                        Warn,
                        "night_vision",
                        "slot={slot} volume={} has an invalid binding for tint {path}; using exposure only",
                        volume.handle
                    );
                    self.retire(volume);
                    let Some((fallback, _)) = self.spawn_volume(player, settings, None) else {
                        return NvgToggleResult::Unavailable;
                    };
                    fallback
                }
            }
        } else {
            volume
        };
        if live_owner(slot) != Some(player) {
            self.retire(volume);
            return NvgToggleResult::NotAlive;
        }
        if !set_recipient(volume.handle, Some(player)) {
            self.retire(volume);
            self.report_fault(&format!("could not publish owner for volume {}", volume.handle));
            return NvgToggleResult::Unavailable;
        }
        self.volumes.insert(slot, volume);
        self.start_cooldown(player, settings.cooldown_seconds);
        NvgToggleResult::Enabled
    }

    fn spawn_volume(&mut self, player: LivePlayer, settings: &NightVisionSettings, tint: Option<(&str, usize)>) -> Option<(Volume, TintBinding)> {
        let slot = player.slot;
        let handle = s2sdk::CreateEntityByName(&Str::from_str(CLASSNAME));
        if !s2sdk::IsValidEntHandle(handle) {
            crate::logging::emit!(Warn, "night_vision", "slot={slot} could not create private volume");
            return None;
        }
        // The NativeBase filter, rather than the round-scoped SDK hidden table,
        // owns the deny rule before spawn and until the full handle is invalid.
        if !set_recipient(handle, None) {
            s2sdk::RemoveEntity(handle);
            self.report_fault(&format!("could not protect unspawned volume {handle}"));
            return None;
        }
        let volume = Volume { player, handle };
        match initialize_volume(handle, settings, tint) {
            Ok(loaded) => Some((volume, loaded)),
            Err(error) => {
                crate::logging::emit!(Warn, "night_vision", "slot={slot} volume initialization failed: {error}");
                self.retire(volume);
                None
            }
        }
    }

    fn start_cooldown(&mut self, player: LivePlayer, seconds: f64) {
        if seconds > 0.0 {
            self.cooldown.insert(player.slot, (player, f64::from(s2sdk::GetGameTime()) + seconds));
        }
    }

    pub(crate) fn remove_player(&mut self, slot: i32) {
        self.cooldown.remove(&slot);
        let removed = self.volumes.remove(&slot);
        if let Some(volume) = removed {
            self.retire(volume);
        }
        self.reconcile_retired();
    }

    pub(crate) fn cleanup_all(&mut self) {
        for (_, volume) in std::mem::take(&mut self.volumes) {
            self.retire(volume);
        }
        self.cooldown.clear();
        self.reconcile_retired();
    }

    pub(crate) fn update(&mut self) {
        let stale = self
            .volumes
            .values()
            .filter(|volume| !s2sdk::IsValidEntHandle(volume.handle) || live_owner(volume.player.slot) != Some(volume.player))
            .copied()
            .collect::<Vec<_>>();
        for volume in stale {
            self.volumes.remove(&volume.player.slot);
            self.cooldown.remove(&volume.player.slot);
            self.retire(volume);
        }
        if !self.cooldown.is_empty() {
            let now = f64::from(s2sdk::GetGameTime());
            self.cooldown.retain(|_, (_, until)| now < *until);
        }
        self.reconcile_retired();
    }

    fn report_fault(&mut self, reason: &str) {
        if !self.faulted {
            crate::logging::emit!(Error, "night_vision", "night vision disabled: {reason}");
            self.faulted = true;
        }
    }

    fn retire(&mut self, volume: Volume) {
        imomoe_native_base::RetirePrivateVolume(volume.handle);
        self.retired.push(volume);
    }

    fn reconcile_retired(&mut self) {
        self.retired.retain(|volume| s2sdk::IsValidEntHandle(volume.handle));
    }
}

fn set_recipient(handle: i32, player: Option<LivePlayer>) -> bool {
    let (slot, controller, pawn) = player.map_or((-1, -1, -1), |p| (p.slot, p.controller_handle, p.pawn_handle));
    imomoe_native_base::SetPrivateVolumeRecipient(handle, slot, controller, pawn)
}

enum TintBinding {
    Absent,
    Invalid,
    Bound { id: u64, payload: bool },
}

// ResourceBindingBase_t prefix from SourceSDK resourcefile/resourcetype.h.
#[repr(C)]
struct ResourceBinding {
    data: *const (),
    name: *const *const c_char,
    id: u64,
    flags: u16,
}

fn read_tint_binding(entity: usize, offset: usize, path: &str) -> TintBinding {
    // CStrongHandle owns the binding throughout this game-thread read. The server
    // can replicate its resource identity without loading the client's rendering data.
    let handle = (entity + offset) as *const *const ResourceBinding;
    let Some(binding) = (unsafe { handle.read_unaligned().as_ref() }) else {
        return TintBinding::Absent;
    };
    const ERROR_FLAGS: u16 = 0x02 | 0x40;
    if binding.id == 0 || binding.flags & ERROR_FLAGS != 0 {
        return TintBinding::Invalid;
    }
    // ResourceNameInfo_t holds a CUtlSymbolLarge (an interned C string).
    let Some(&name) = (unsafe { binding.name.as_ref() }) else {
        return TintBinding::Invalid;
    };
    if name.is_null() || !unsafe { CStr::from_ptr(name) }.to_bytes().eq_ignore_ascii_case(path.as_bytes()) {
        return TintBinding::Invalid;
    }
    TintBinding::Bound {
        id: binding.id,
        payload: !binding.data.is_null(),
    }
}

fn initialize_volume(handle: i32, settings: &NightVisionSettings, tint: Option<(&str, usize)>) -> Result<TintBinding, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err("night-vision volume became invalid before spawn".into());
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 {
        return Err("night-vision volume pointer is unavailable before spawn".into());
    }

    s2sdk::SetEntSchema2(pointer, &Str::from_str(CLASS), &Str::from_str("m_bMaster"), 1, false, 0);
    s2sdk::SetEntSchema2(pointer, &Str::from_str(CLASS), &Str::from_str("m_bExposureControl"), 1, false, 0);
    s2sdk::SetEntSchemaFloat2(
        pointer,
        &Str::from_str(CLASS),
        &Str::from_str("m_flFadeDuration"),
        settings.fade_seconds,
        false,
        0,
    );
    s2sdk::SetEntSchemaFloat2(
        pointer,
        &Str::from_str(CLASS),
        &Str::from_str("m_flMinExposure"),
        settings.exposure_min,
        false,
        0,
    );
    s2sdk::SetEntSchemaFloat2(
        pointer,
        &Str::from_str(CLASS),
        &Str::from_str("m_flMaxExposure"),
        settings.exposure_max,
        false,
        0,
    );

    if let Some((path, _)) = tint {
        let keys = Arr::from(vec!["postprocessing".to_owned()]);
        let values = Arr::from(vec![Any::from(path)]);
        s2sdk::DispatchSpawn2(handle, &keys, &values);
    } else {
        s2sdk::DispatchSpawn(handle);
    }
    if !s2sdk::IsValidEntHandle(handle) {
        return Err("night-vision volume disappeared during spawn".into());
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
        return Err("night-vision volume identity failed after spawn".into());
    }
    if s2sdk::GetEntityClassname(handle).as_str() != CLASSNAME
        || s2sdk::GetEntSchema2(pointer, &Str::from_str(CLASS), &Str::from_str("m_bMaster"), 0) != 1
        || s2sdk::GetEntSchema2(pointer, &Str::from_str(CLASS), &Str::from_str("m_bExposureControl"), 0) != 1
        || !near(
            s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(CLASS), &Str::from_str("m_flFadeDuration"), 0),
            settings.fade_seconds,
        )
        || !near(
            s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(CLASS), &Str::from_str("m_flMinExposure"), 0),
            settings.exposure_min,
        )
        || !near(
            s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(CLASS), &Str::from_str("m_flMaxExposure"), 0),
            settings.exposure_max,
        )
    {
        return Err("night-vision volume schema readback failed".into());
    }
    Ok(tint.map_or(TintBinding::Absent, |(path, offset)| read_tint_binding(pointer, offset, path)))
}

fn near(actual: f64, expected: f64) -> bool {
    actual.is_finite() && (actual - expected).abs() <= 0.0001
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

    static VALID: AtomicBool = AtomicBool::new(false);
    static REMOVE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static RECIPIENT_SLOT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    static WARNINGS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 42 && VALID.load(Relaxed)
    }
    unsafe extern "C" fn max_clients() -> i32 {
        5
    }
    unsafe extern "C" fn offset(_: &Str, _: &Str) -> i32 {
        0
    }
    unsafe extern "C" fn schema_value(_: usize, _: &Str, _: &Str, _: i32) -> i64 {
        0
    }
    unsafe extern "C" fn retire_native_volume(handle: i32) {
        if handle == 42 {
            RECIPIENT_SLOT.store(-1, Relaxed);
            REMOVE_CALLS.fetch_add(1, Relaxed);
        }
    }
    unsafe extern "C" fn warn(_: &Str) {
        WARNINGS.fetch_add(1, Relaxed);
    }
    unsafe extern "C" fn set_native_recipient(handle: i32, slot: i32, _: i32, _: i32) -> bool {
        if handle != 42 {
            return false;
        }
        RECIPIENT_SLOT.store(slot, Relaxed);
        true
    }

    struct Imports;
    impl Imports {
        fn install() -> Self {
            crate::test_support::init_plugify_strings();
            VALID.store(true, Relaxed);
            REMOVE_CALLS.store(0, Relaxed);
            WARNINGS.store(0, Relaxed);
            RECIPIENT_SLOT.store(-1, Relaxed);
            unsafe {
                s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
                s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
                s2sdk::__s2sdk_GetSchemaOffset = Some(offset);
                s2sdk::__s2sdk_GetEntSchema2 = Some(schema_value);
                s2sdk::__s2sdk_PrintToServer = Some(warn);
                imomoe_native_base::__imomoe_native_base_SetPrivateVolumeRecipient = Some(set_native_recipient);
                imomoe_native_base::__imomoe_native_base_RetirePrivateVolume = Some(retire_native_volume);
            }
            Self
        }
    }
    impl Drop for Imports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_IsValidEntHandle = None;
                s2sdk::__s2sdk_GetMaxClients = None;
                s2sdk::__s2sdk_EntHandleToEntPointer = None;
                s2sdk::__s2sdk_GetSchemaOffset = None;
                s2sdk::__s2sdk_GetEntSchema2 = None;
                s2sdk::__s2sdk_PrintToServer = None;
                imomoe_native_base::__imomoe_native_base_SetPrivateVolumeRecipient = None;
                imomoe_native_base::__imomoe_native_base_RetirePrivateVolume = None;
            }
        }
    }

    fn active_volume() -> (NightVision, LivePlayer) {
        let owner = LivePlayer {
            slot: 2,
            controller_handle: 12,
            pawn_handle: 22,
        };
        let mut nvg = NightVision::default();
        nvg.track_active_volume(owner, 42);
        assert!(set_recipient(42, Some(owner)));
        (nvg, owner)
    }

    #[test]
    fn current_bot_takeover_pawn_does_not_require_the_native_old_alive_flag() {
        static REVERSE: AtomicUsize = AtomicUsize::new(12);
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            slot == 2
        }
        unsafe extern "C" fn old_alive(_: i32) -> bool {
            false
        }
        unsafe extern "C" fn health(_: i32) -> i32 {
            100
        }
        unsafe extern "C" fn controller(_: i32) -> i32 {
            12
        }
        unsafe extern "C" fn pawn(_: i32) -> usize {
            22
        }
        unsafe extern "C" fn all_handles(handle: i32) -> bool {
            matches!(handle, 12 | 22)
        }
        unsafe extern "C" fn to_handle(pointer: usize) -> i32 {
            pointer as i32
        }
        unsafe extern "C" fn to_pointer(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn classname(_: i32) -> Str {
            Str::from_str("player")
        }
        unsafe extern "C" fn reverse(_: usize, _: &Str, _: &Str, _: i32) -> i32 {
            REVERSE.load(Relaxed) as i32
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(all_handles);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_pointer);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(old_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(health);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
            s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            s2sdk::__s2sdk_GetEntityClassname = Some(classname);
            s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(reverse);
        }
        REVERSE.store(12, Relaxed);
        let takeover = live_owner(2);
        REVERSE.store(19, Relaxed);
        let stale = live_owner(2);
        unsafe {
            s2sdk::__s2sdk_EntPointerToEntHandle = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsClientAlive = None;
            s2sdk::__s2sdk_GetClientHealth = None;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            s2sdk::__s2sdk_GetClientPawn = None;
            s2sdk::__s2sdk_GetEntityClassname = None;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
        }
        assert_eq!(
            takeover,
            Some(LivePlayer {
                slot: 2,
                controller_handle: 12,
                pawn_handle: 22
            })
        );
        assert_eq!(stale, None);
    }

    #[test]
    fn ordinary_retirement_denies_everyone_until_the_engine_deletes_the_handle() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = Imports::install();
        let (mut nvg, owner) = active_volume();
        nvg.remove_player(owner.slot);
        assert_eq!(RECIPIENT_SLOT.load(Relaxed), -1);
        nvg.update();
        assert_eq!(nvg.retired.len(), 1);
        VALID.store(false, Relaxed);
        nvg.update();
        assert!(nvg.retired.is_empty());
        assert_eq!(REMOVE_CALLS.load(Relaxed), 1);
    }
}
